//! WAD 的逻辑区间与物理区间。宿主负责取数和通用解压，不解释 WAD 字段。

use super::{field, path_hash, Directory, Entry};
use crate::source::Source;
use std::borrow::Cow;
use std::ops::Range;
use xxhash_rust::xxh3::xxh3_64;

/// kind 为 1 时解 gzip，为 3 时解 zstd。size 是解压输出的上限及预期长度。
#[allow(async_fn_in_trait)]
pub trait Codec {
    async fn decompress(&self, kind: u8, data: &[u8], size: usize) -> Result<Vec<u8>, String>;
}

/// 绑定可借用宿主已持有的原始数据。只有读完整条时才有存储校验和。
#[derive(Clone, Copy)]
pub struct StoredRange {
    pub offset: u64,
    pub length: usize,
    pub checksum: Option<u64>,
    path_hash: u64,
}

impl StoredRange {
    pub fn verify(&self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() != self.length {
            return Err("WAD 存储长度不一致".into());
        }
        if self.checksum.is_some_and(|sum| xxh3_64(bytes) != sum) {
            return Err(format!("WAD 条目 {:016x} 校验失败", self.path_hash));
        }
        Ok(())
    }

    async fn read(&self, source: &impl Source) -> Result<Vec<u8>, String> {
        let data = source.read(self.offset, self.length).await?;
        self.verify(&data)?;
        Ok(data)
    }
}

struct Block {
    index: u32,
    offset: u32,
    start: u32,
    stored: u32,
    size: u32,
    checksum: u64,
}

impl Block {
    async fn decode<'a>(
        &self,
        codec: &impl Codec,
        stored: &'a [u8],
    ) -> Result<Cow<'a, [u8]>, String> {
        if xxh3_64(stored) != self.checksum {
            return Err(format!("块 {} 校验失败", self.index));
        }
        if self.stored == self.size {
            return Ok(Cow::Borrowed(stored));
        }
        let bytes = codec.decompress(3, stored, self.size as usize).await?;
        if bytes.len() != self.size as usize {
            return Err(format!("块 {} 解压长度不符", self.index));
        }
        Ok(Cow::Owned(bytes))
    }
}

impl Entry {
    fn stored_range(&self, modern: bool) -> StoredRange {
        // 旧版转写可能没有校验和。只对已核实其含义的 v3.4 非零字段作整条校验。
        StoredRange {
            offset: self.offset,
            length: self.compressed_size as usize,
            checksum: self.checksum.filter(|&sum| modern && sum != 0),
            path_hash: self.path_hash,
        }
    }

    fn table_range(&self, length: usize) -> Result<Range<usize>, String> {
        let first = self.first_subchunk_index.ok_or("缺少子块索引")?;
        let end = u64::from(first) + u64::from(self.subchunk_count);
        if self.subchunk_count == 0 || !length.is_multiple_of(16) || end > (length / 16) as u64 {
            return Err("块表范围无效".into());
        }
        Ok(first as usize * 16..end as usize * 16)
    }

    /// 表中只有长度，没有绝对偏移。必须先验证整组记录的两类长度合计。
    fn blocks(&self, rows: &[u8]) -> Result<Vec<Block>, String> {
        let mut blocks = Vec::with_capacity(self.subchunk_count.into());
        let (mut offset, mut start) = (0u32, 0u32);
        for (i, row) in rows.as_chunks::<16>().0.iter().enumerate() {
            let stored = u32::from_le_bytes(field(row, 0));
            let size = u32::from_le_bytes(field(row, 4));
            blocks.push(Block {
                index: self.first_subchunk_index.unwrap() + i as u32,
                offset,
                start,
                stored,
                size,
                checksum: u64::from_le_bytes(field(row, 8)),
            });
            offset = offset.checked_add(stored).ok_or("子块存储长度溢出")?;
            start = start.checked_add(size).ok_or("子块逻辑长度溢出")?;
        }
        if offset != self.compressed_size || start != self.size {
            return Err("块表与条目长度不符".into());
        }
        Ok(blocks)
    }

    async fn decode_body(
        &self,
        codec: &impl Codec,
        stored: &[u8],
        blocks: &[Block],
    ) -> Result<Vec<u8>, String> {
        let size = self.size as usize;
        let data = match self.kind {
            0 => stored.to_vec(),
            1 | 3 => codec.decompress(self.kind, stored, size).await?,
            4 => {
                let mut data = Vec::new();
                data.try_reserve_exact(size)
                    .map_err(|_| "子块解压长度过大")?;
                for block in blocks {
                    let offset = block.offset as usize;
                    let chunk = &stored[offset..offset + block.stored as usize];
                    data.extend_from_slice(&block.decode(codec, chunk).await?);
                }
                data
            }
            kind => return Err(format!("无法读取条目类型 {kind}")),
        };
        if data.len() != size {
            return Err(format!(
                "WAD 逻辑长度不一致，期望 {size}，实际 {}",
                data.len()
            ));
        }
        Ok(data)
    }

    /// 兼容调用方已经取得存储字节的场景，不接触原始文件。
    pub async fn decode(
        &self,
        codec: &impl Codec,
        stored: &[u8],
        toc: Option<&[u8]>,
    ) -> Result<Vec<u8>, String> {
        if stored.len() != self.compressed_size as usize {
            return Err("WAD 存储长度不一致".into());
        }
        let blocks = if self.kind == 4 {
            let toc = toc.ok_or("缺少子块表")?;
            self.blocks(&toc[self.table_range(toc.len())?])?
        } else {
            Vec::new()
        };
        self.decode_body(codec, stored, &blocks).await
    }
}

impl Directory {
    fn checked(&self, ordinal: usize, size: u64) -> Result<Entry, String> {
        let entry = self.entry(ordinal).ok_or("WAD 条目序号越界")?;
        entry.validate(self.header.header_size, size)?;
        if !matches!(entry.kind, 0 | 1 | 3 | 4) {
            return Err(format!("无法读取条目类型 {}", entry.kind));
        }
        Ok(entry)
    }

    async fn body(
        &self,
        source: &impl Source,
        codec: &impl Codec,
        entry: Entry,
        blocks: &[Block],
    ) -> Result<Vec<u8>, String> {
        let stored = entry.stored_range(self.header.v34()).read(source).await?;
        if entry.kind == 0 {
            Ok(stored)
        } else {
            entry.decode_body(codec, &stored, blocks).await
        }
    }

    /// 仅原始条目允许不经中间缓冲区直接交付。交付前由调用方用同一区间核验。
    pub fn raw_entry(&self, ordinal: usize, size: u64) -> Result<Option<StoredRange>, String> {
        let entry = self.checked(ordinal, size)?;
        Ok((entry.kind == 0).then(|| entry.stored_range(self.header.v34())))
    }

    fn table(&self, name: &str, size: u64) -> Result<(usize, Entry), String> {
        let name = name.to_lowercase().replace('\\', "/");
        let relative = match name.rfind("/data/final/") {
            Some(pos) => &name[pos + 1..],
            None => &name,
        };
        let base = relative.strip_suffix(".client").unwrap_or(relative);
        let key = format!("{base}.subchunktoc");
        if let [ordinal] = self.find(path_hash(&key)).as_slice() {
            let entry = self.checked(*ordinal, size)?;
            if matches!(entry.kind, 0 | 3) {
                return Ok((*ordinal, entry));
            }
        }
        Err(format!("找不到可读取的块表 {key}"))
    }

    async fn load_table(
        &self,
        source: &impl Source,
        codec: &impl Codec,
        ordinal: usize,
        entry: Entry,
    ) -> Result<Cow<'_, [u8]>, String> {
        if let Some((index, data)) = self.toc.get() {
            if *index == ordinal {
                return Ok(Cow::Borrowed(data));
            }
        }
        let data = self.body(source, codec, entry, &[]).await?;
        // 不跨异步取数持锁。并发首次打开或以另一名称取表时沿用各自读取的字节。
        if let Err((_, data)) = self.toc.set((ordinal, data)) {
            return Ok(Cow::Owned(data));
        }
        Ok(Cow::Borrowed(&self.toc.get().unwrap().1))
    }

    /// 显式读取完整子块表，供复制、重命名后的 WAD 使用。
    pub async fn subchunk_toc(
        &self,
        source: &impl Source,
        codec: &impl Codec,
        name: &str,
    ) -> Result<Cow<'_, [u8]>, String> {
        let (ordinal, entry) = self.table(name, source.size())?;
        self.load_table(source, codec, ordinal, entry).await
    }

    async fn blocks(
        &self,
        source: &impl Source,
        codec: &impl Codec,
        entry: Entry,
        name: &str,
        toc: Option<&[u8]>,
    ) -> Result<Vec<Block>, String> {
        if let Some(toc) = toc {
            return entry.blocks(&toc[entry.table_range(toc.len())?]);
        }
        let (ordinal, table) = self.table(name, source.size())?;
        let range = entry.table_range(table.size as usize)?;
        if table.kind == 0 {
            // 未压缩表只需当前条目的若干行，避免为了一个窗口读回整张表。
            let rows = source
                .read(table.offset + range.start as u64, range.len())
                .await?;
            return entry.blocks(&rows);
        }
        let data = self.load_table(source, codec, ordinal, table).await?;
        entry.blocks(&data[range])
    }

    pub async fn read_entry(
        &self,
        source: &impl Source,
        codec: &impl Codec,
        ordinal: usize,
        name: &str,
        toc: Option<&[u8]>,
    ) -> Result<Vec<u8>, String> {
        let entry = self.checked(ordinal, source.size())?;
        let blocks = if entry.kind == 4 {
            self.blocks(source, codec, entry, name, toc).await?
        } else {
            Vec::new()
        };
        self.body(source, codec, entry, &blocks).await
    }

    pub async fn open_entry(
        &self,
        source: &impl Source,
        codec: &impl Codec,
        ordinal: usize,
        name: &str,
        toc: Option<&[u8]>,
    ) -> Result<Window, String> {
        let entry = self.checked(ordinal, source.size())?;
        let contents = match entry.kind {
            0 => Contents::Raw(entry.stored_range(self.header.v34())),
            4 => Contents::Chunks {
                blocks: self.blocks(source, codec, entry, name, toc).await?,
                cache: Vec::new(),
            },
            _ => Contents::Decoded(self.body(source, codec, entry, &[]).await?),
        };
        Ok(Window { entry, contents })
    }
}

enum Contents {
    Raw(StoredRange),
    Decoded(Vec<u8>),
    Chunks {
        blocks: Vec<Block>,
        cache: Vec<(u32, Vec<u8>)>,
    },
}

/// 一个条目独享的解压缓存。逻辑起点相对条目，物理起点相对整个 WAD。
pub struct Window {
    entry: Entry,
    contents: Contents,
}

impl Window {
    /// 原始条目可以在宿主文件中直接定位，其他条目必须经过窗口的解压逻辑。
    pub fn is_raw(&self) -> bool {
        matches!(self.contents, Contents::Raw(_))
    }

    pub fn size(&self) -> u64 {
        u64::from(self.entry.size)
    }

    /// 未压缩条目可直接转交已校验的宿主区间，避免在绑定层复制媒体字节。
    pub fn raw_range(&self, offset: u64, length: usize) -> Result<Option<StoredRange>, String> {
        if offset > self.size() || length as u64 > self.size() - offset {
            return Err("WAD 窗口越界".into());
        }
        let Contents::Raw(range) = self.contents else {
            return Ok(None);
        };
        Ok(Some(StoredRange {
            offset: range.offset + offset,
            length,
            checksum: range.checksum.filter(|_| length == range.length),
            ..range
        }))
    }

    pub async fn read(
        &mut self,
        source: &impl Source,
        codec: &impl Codec,
        offset: u64,
        length: usize,
    ) -> Result<Vec<u8>, String> {
        if let Some(range) = self.raw_range(offset, length)? {
            return range.read(source).await;
        }
        let start = offset as usize;
        let end = start + length;
        let (blocks, cache) = match &mut self.contents {
            Contents::Decoded(data) => return Ok(data[start..end].to_vec()),
            Contents::Chunks { blocks, cache } => (blocks, cache),
            Contents::Raw(_) => unreachable!(),
        };
        let mut data = Vec::new();
        data.try_reserve_exact(length).map_err(|_| "WAD 窗口过大")?;
        for block in blocks {
            let left = block.start as usize;
            let right = left + block.size as usize;
            let lo = left.max(start);
            let hi = right.min(end);
            if lo >= hi {
                continue;
            }
            let bytes = if let Some(i) = cache.iter().position(|(id, _)| *id == block.index) {
                cache.remove(i).1
            } else {
                let pos = self.entry.offset + u64::from(block.offset);
                let stored = source.read(pos, block.stored as usize).await?;
                let decoded = block.decode(codec, &stored).await?.into_owned();
                if cache.len() == 2 {
                    cache.remove(0);
                }
                decoded
            };
            data.extend_from_slice(&bytes[lo - left..hi - left]);
            cache.push((block.index, bytes));
        }
        Ok(data)
    }
}
