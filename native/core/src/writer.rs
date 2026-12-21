//! 写出 v3.4 WAD。重建只复制沿用条目的存储区间，替换内容走与新建相同的编码器。

use crate::source::Source;
use crate::wad::{path_hash, Directory, Entry};
use std::borrow::Cow;
use std::collections::{hash_map::Entry as Slot, BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufWriter, Cursor, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
pub use xxhash_rust::xxh3::xxh3_64 as entry_checksum;
use zstd::bulk::Compressor;

const HEADER_SIZE: usize = 272;
const ROW_SIZE: usize = 32;
const RAW: u8 = 0;
const ZSTD: u8 = 3;
const COPY_BLOCK: u64 = 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Invalid(String),
    Missing(Vec<String>),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

type Result<T> = std::result::Result<T, Error>;

fn field(value: u64, name: &str) -> Result<u32> {
    u32::try_from(value).map_err(|_| Error::Invalid(format!("WAD {name} 超出 32 位范围")))
}

/// v3.4 将子块索引的高字节放到旧版 duplicate 标志所在位置。
pub fn pack_entry(entry: &Entry) -> Result<[u8; ROW_SIZE]> {
    let index = entry.first_subchunk_index.unwrap_or_default();
    if entry.kind > 15 || entry.subchunk_count > 15 || index > 0xff_ffff {
        return Err(Error::Invalid("WAD 类型、子块数量或索引越界".into()));
    }
    let mut row = [0; ROW_SIZE];
    row[..8].copy_from_slice(&entry.path_hash.to_le_bytes());
    row[8..12].copy_from_slice(&field(entry.offset, "条目偏移")?.to_le_bytes());
    row[12..16].copy_from_slice(&entry.compressed_size.to_le_bytes());
    row[16..20].copy_from_slice(&entry.size.to_le_bytes());
    row[20] = entry.kind | (entry.subchunk_count << 4);
    let [lo, mid, hi, _] = index.to_le_bytes();
    row[21..24].copy_from_slice(&[hi, lo, mid]);
    row[24..].copy_from_slice(&entry.checksum.unwrap_or_default().to_le_bytes());
    Ok(row)
}

/// 内存输入可以借用宿主的不可变字节。文件输入在保存到该条目时才读取。
pub enum Payload<B> {
    Bytes(B),
    File(PathBuf),
}

impl<B: AsRef<[u8]>> Payload<B> {
    fn read(&self) -> Result<Cow<'_, [u8]>> {
        match self {
            Self::Bytes(data) => Ok(Cow::Borrowed(data.as_ref())),
            Self::File(path) => {
                field(fs::metadata(path)?.len(), "文件长度")?;
                Ok(Cow::Owned(fs::read(path)?))
            }
        }
    }
}

enum Storage {
    Raw,
    Zstd,
    Invalid(String),
}

impl Storage {
    /// 只记录最终策略，大批量添加时无须一直持有路径字符串。
    fn select(hint: &str, compression: &str) -> Self {
        match compression {
            "raw" => Self::Raw,
            "zstd" => Self::Zstd,
            "auto" => match hint.rsplit_once('.') {
                Some((_, ext))
                    if ext.eq_ignore_ascii_case("bnk") || ext.eq_ignore_ascii_case("wpk") =>
                {
                    Self::Raw
                }
                _ => Self::Zstd,
            },
            other => Self::Invalid(other.to_owned()),
        }
    }
}

/// 同一次打包中的独立 zstd 帧复用压缩上下文，纯原样存储时无须创建。
#[derive(Default)]
struct Encoder(Option<Compressor<'static>>);

impl Encoder {
    fn encode<'a>(&mut self, data: &'a [u8], storage: &Storage) -> Result<(Cow<'a, [u8]>, u8)> {
        match storage {
            Storage::Raw => return Ok((Cow::Borrowed(data), RAW)),
            Storage::Invalid(other) => {
                return Err(Error::Invalid(format!("不支持的压缩方式: {other}")))
            }
            Storage::Zstd => {}
        }
        let compressor = match &mut self.0 {
            Some(compressor) => compressor,
            None => self
                .0
                .insert(Compressor::new(zstd::DEFAULT_COMPRESSION_LEVEL)?),
        };
        Ok((Cow::Owned(compressor.compress(data)?), ZSTD))
    }
}

pub fn compress_for_store<'a>(
    data: &'a [u8],
    hint: &str,
    compression: &str,
) -> Result<(Cow<'a, [u8]>, u8)> {
    Encoder::default().encode(data, &Storage::select(hint, compression))
}

/// 偏移在内存中累计，避免每条记录都对缓冲输出做一次 seek 或 flush。
struct Archive<W> {
    output: W,
    next: u64,
    rows: Vec<[u8; ROW_SIZE]>,
    encoder: Encoder,
    stored: HashMap<(u64, u32), u64>,
}

impl<W: Write + Seek> Archive<W> {
    fn start(mut output: W, count: usize) -> Result<Self> {
        let count = field(count as u64, "目录数量")?;
        let next = HEADER_SIZE as u64 + u64::from(count) * ROW_SIZE as u64;
        field(next, "数据起点")?;
        let mut header = [0; HEADER_SIZE];
        header[..4].copy_from_slice(b"RW\x03\x04");
        header[268..].copy_from_slice(&count.to_le_bytes());
        output.write_all(&header)?;
        output.seek(SeekFrom::Start(next))?;
        Ok(Self {
            output,
            next,
            rows: Vec::with_capacity(count as usize),
            encoder: Encoder::default(),
            stored: HashMap::new(),
        })
    }

    fn add<B: AsRef<[u8]>>(
        &mut self,
        hash: u64,
        payload: &Payload<B>,
        storage: &Storage,
    ) -> Result<()> {
        let data = payload.read()?;
        let size = field(data.len() as u64, "逻辑长度")?;
        let (stored, kind) = self.encoder.encode(&data, storage)?;
        let compressed_size = field(stored.len() as u64, "存储长度")?;
        let checksum = entry_checksum(&stored);
        let offset = match self.stored.entry((checksum, compressed_size)) {
            Slot::Occupied(slot) => *slot.get(),
            Slot::Vacant(slot) => {
                field(self.next, "条目偏移")?;
                let offset = self.next;
                self.output.write_all(&stored)?;
                self.next += u64::from(compressed_size);
                slot.insert(offset);
                offset
            }
        };
        self.rows.push(pack_entry(&Entry {
            path_hash: hash,
            offset,
            compressed_size,
            size,
            kind,
            duplicate: false,
            subchunk_count: 0,
            first_subchunk_index: None,
            checksum: Some(checksum),
        })?);
        Ok(())
    }

    async fn copy(&mut self, source: &impl Source, span: Range<u64>) -> Result<()> {
        let mut start = span.start;
        while start < span.end {
            let size = (span.end - start).min(COPY_BLOCK);
            let bytes = source
                .read(start, size as usize)
                .await
                .map_err(Error::Invalid)?;
            self.output.write_all(&bytes)?;
            start += size;
        }
        self.next += span.end - span.start;
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        self.output.seek(SeekFrom::Start(HEADER_SIZE as u64))?;
        self.output.write_all(self.rows.as_flattened())?;
        self.output.flush()?;
        Ok(())
    }
}

fn temporary(output: &Path) -> Result<NamedTempFile> {
    let parent = output
        .parent()
        .ok_or_else(|| Error::Invalid("缺少 WAD 输出文件名".into()))?;
    if output.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(Error::Invalid("WAD 输出路径包含空字符".into()));
    }
    fs::create_dir_all(parent)?;
    Ok(tempfile::Builder::new()
        .prefix(".wad-")
        .suffix(".tmp")
        .tempfile_in(parent)?)
}

/// 数据和目录已写入临时文件。宿主可先关闭旧源，再提交同目录的原子替换。
pub struct PendingWrite {
    file: NamedTempFile,
    target: PathBuf,
}

impl PendingWrite {
    fn new(file: NamedTempFile, output: &Path) -> Self {
        Self {
            file,
            target: output.to_owned(),
        }
    }

    pub fn commit(self) -> io::Result<()> {
        // 文件析构不会报告延迟的写入错误。替换前显式同步，并在重命名之前释放句柄。
        self.file.as_file().sync_all()?;
        self.file.into_temp_path().persist(self.target)?;
        Ok(())
    }
}

struct Item<B> {
    data: Payload<B>,
    storage: Storage,
}

/// 按哈希排序，同一哈希的后一次添加覆盖前一次。
pub struct Builder<B> {
    entries: BTreeMap<u64, Item<B>>,
}

impl<B> Default for Builder<B> {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }
}

impl<B: AsRef<[u8]>> Builder<B> {
    pub fn add(&mut self, hash: u64, data: Payload<B>, hint: &str, compression: &str) -> bool {
        let storage = Storage::select(hint, compression);
        self.entries.insert(hash, Item { data, storage }).is_some()
    }

    fn write(&self, dest: impl Write + Seek) -> Result<()> {
        let mut archive = Archive::start(dest, self.entries.len())?;
        for (&hash, item) in &self.entries {
            archive.add(hash, &item.data, &item.storage)?;
        }
        archive.finish()
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut output = Cursor::new(Vec::new());
        self.write(&mut output)?;
        Ok(output.into_inner())
    }

    pub fn save(&self, output: &Path) -> Result<()> {
        let mut file = temporary(output)?;
        self.write(BufWriter::new(file.as_file_mut()))?;
        PendingWrite::new(file, output).commit()?;
        Ok(())
    }
}

pub enum Key {
    Path(String),
    Hash(u64),
    /// 宿主允许任意精度的整数。超出文件字段范围的键按未命中处理。
    OutOfRange(String),
}

/// 先核实替换目标唯一，再按物理顺序复制数据，按哈希顺序生成目录。
pub async fn rebuild<B: AsRef<[u8]>>(
    source: &impl Source,
    directory: &Directory,
    replacements: Vec<(Key, Payload<B>)>,
    output: &Path,
    strict: bool,
) -> Result<(PendingWrite, Vec<String>)> {
    let mut resolved = HashMap::with_capacity(replacements.len());
    let mut missing = Vec::new();
    for (key, data) in replacements {
        let (hash, hint) = match key {
            Key::Path(path) => (path_hash(&path), Some(path)),
            Key::Hash(hash) => (hash, None),
            Key::OutOfRange(value) => {
                missing.push(value);
                continue;
            }
        };
        let matches = directory.find(hash);
        if matches.is_empty() {
            missing.push(hint.unwrap_or_else(|| hash.to_string()));
            continue;
        }
        if matches.len() != 1
            || resolved
                .insert(hash, (data, hint.unwrap_or_default()))
                .is_some()
        {
            return Err(Error::Invalid(format!("WAD 替换目标不唯一 {hash:016x}")));
        }
    }
    if strict && !missing.is_empty() {
        return Err(Error::Missing(missing));
    }

    let count = directory.header.count as usize;
    let entry_at = |i| {
        directory
            .entry(i)
            .ok_or_else(|| Error::Invalid(format!("缺少 WAD 目录项 {i}")))
    };
    // LCU 中空条目可与非空条目共用起点，只有完整存储区间相同才允许复用。
    let mut moved = BTreeMap::new();
    for i in 0..count {
        let entry = entry_at(i)?;
        if resolved.contains_key(&entry.path_hash) {
            continue;
        }
        entry
            .validate(directory.header.header_size, source.size())
            .map_err(Error::Invalid)?;
        moved.insert((entry.offset, entry.compressed_size), 0);
    }

    let mut file = temporary(output)?;
    let mut archive = Archive::start(BufWriter::new(file.as_file_mut()), count)?;
    // 只合并首尾相接的区间，跳过空洞和已被替换的旧数据。
    let mut span = 0..0;
    for (&(offset, length), dest) in &mut moved {
        if offset != span.end {
            archive.copy(source, span).await?;
            span = offset..offset;
        }
        *dest = archive.next + (offset - span.start);
        field(*dest, "条目偏移")?;
        span.end += u64::from(length);
    }
    archive.copy(source, span).await?;

    for i in 0..count {
        let mut entry = entry_at(directory.ordinal(i))?;
        if let Some((data, hint)) = resolved.get(&entry.path_hash) {
            let storage = if entry.kind == RAW {
                Storage::Raw
            } else {
                Storage::select(hint, "auto")
            };
            archive.add(entry.path_hash, data, &storage)?;
        } else {
            entry.offset = moved[&(entry.offset, entry.compressed_size)];
            archive.rows.push(pack_entry(&entry)?);
        }
    }
    archive.finish()?;
    Ok((PendingWrite::new(file, output), missing))
}
