//! WPK 目录和媒体窗口。目录里的偏移相对于 WPK 起点，原序和重复 ID 都有意义。

use crate::source::Source;
use std::fmt;

const HEADER: u64 = 12;
const FIELDS: u64 = 12;
// 最后一项的位置由文件声明，不能因为一个离群偏移把整个容器预读进来。
const MAX_PREFIX: u64 = 1024 * 1024;

#[derive(Debug)]
pub struct Diagnostic {
    pub offset: u64,
    pub reason: String,
    pub header: bool,
}

impl Diagnostic {
    fn format(offset: u64, reason: impl Into<String>) -> Self {
        Self {
            offset,
            reason: reason.into(),
            header: false,
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WPK @ {}: {}", self.offset, self.reason)
    }
}

#[derive(Debug, Default)]
pub struct Directory {
    pub version: Option<u32>,
    pub file_count: Option<u32>,
    pub offsets: Vec<u32>,
    pub files: Vec<Record>,
    pub diagnostics: Vec<Diagnostic>,
    names: String,
    sorted_ids: bool,
}

#[derive(Debug, Default)]
pub struct Record {
    pub id: u32,
    pub offset: u32,
    pub length: u32,
    filename: std::ops::Range<usize>,
}

/// 即使只读前缀也要校验整条媒体。宿主已持有字节流时可直接读取返回的长度。
pub fn read_length(
    size: u64,
    offset: u32,
    length: u32,
    limit: Option<u64>,
) -> Result<usize, &'static str> {
    let length = u64::from(length);
    if u64::from(offset) + length > size {
        return Err("媒体越界");
    }
    Ok(length.min(limit.unwrap_or(length)) as usize)
}

impl Record {
    pub async fn read_wem(
        &self,
        source: &impl Source,
        limit: Option<u64>,
    ) -> Result<Vec<u8>, String> {
        let count = read_length(source.size(), self.offset, self.length, limit)?;
        source.read(u64::from(self.offset), count).await
    }
}

/// 严格模式在第一处错误停止。诊断模式保留声明的数量和通过全部边界检查的记录。
pub async fn parse(source: &impl Source, strict: bool) -> Result<Directory, Diagnostic> {
    let mut dir = Directory::default();
    if let Err(issue) = dir.load(source, strict).await {
        dir.report(issue, strict)?;
    }
    Ok(dir)
}

impl Directory {
    /// 文件名按解码顺序紧密保存，记录顺序仍由偏移表决定。
    pub fn filename(&self, record: &Record) -> &str {
        self.names
            .get(record.filename.clone())
            .expect("目录名称范围无效")
    }

    /// 返回同一媒体的全部位置。常见目录的 ID 已排序，可缩小到连续区间再查。
    pub fn media_indices(&self, id: u32) -> impl Iterator<Item = usize> + '_ {
        let range = if self.sorted_ids {
            let first = self.files.partition_point(|row| row.id < id);
            let n = self.files[first..].partition_point(|row| row.id == id);
            first..first + n
        } else {
            0..self.files.len()
        };
        range.filter(move |&index| self.files[index].id == id)
    }

    fn report(&mut self, issue: Diagnostic, strict: bool) -> Result<(), Diagnostic> {
        if strict {
            return Err(issue);
        }
        self.diagnostics.push(issue);
        Ok(())
    }

    async fn load(&mut self, source: &impl Source, strict: bool) -> Result<(), Diagnostic> {
        let size = source.size();
        let head = source
            .read(0, size.min(HEADER) as usize)
            .await
            .map_err(|e| Diagnostic::format(0, e))?;
        if !head.starts_with(b"r3d2") {
            return Err(Diagnostic {
                offset: 0,
                reason: "无效的 WPK 文件头".into(),
                header: true,
            });
        }
        let [_, version, count] = head.as_chunks::<4>().0 else {
            return Err(Diagnostic::format(head.len() as u64, "WPK 文件头截断"));
        };
        let count = u32::from_le_bytes(*count);
        self.version = Some(u32::from_le_bytes(*version));
        self.file_count = Some(count);
        let base = HEADER + 4 * u64::from(count);
        if base > size || base > u64::from(u32::MAX) || base - HEADER > isize::MAX as u64 {
            return Err(Diagnostic::format(8, format!("{count} 项偏移表越界")));
        }
        if count == 0 {
            if size != base {
                return Err(Diagnostic::format(8, "空目录后仍有数据"));
            }
            return Ok(());
        }
        // 先校验偏移表的实际字节范围，再根据读到的记录分配空间。
        let table = source
            .read(HEADER, (base - HEADER) as usize)
            .await
            .map_err(|e| Diagnostic::format(HEADER, e))?;
        self.offsets = table
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .collect();
        let count = self.offsets.len();
        let mut order = Vec::new();
        if !self.offsets.windows(2).all(|w| w[0] < w[1]) {
            order.extend(0..count);
            // 物理位置相同的记录按目录原序检查，后者报重叠。
            order.sort_unstable_by_key(|&i| (std::cmp::Reverse(self.offsets[i]), i));
        }
        let last = u64::from(self.offsets[order.first().copied().unwrap_or(count - 1)]);
        // 只合并到最后一个描述符的固定字段，读到名称长度后再精确请求剩余字节。
        let prefix = if (base..=base + MAX_PREFIX).contains(&last) && last + FIELDS <= size {
            source
                .read(base, (last + FIELDS - base) as usize)
                .await
                .map_err(|e| Diagnostic::format(base, e))?
        } else {
            Vec::new()
        };
        let mut limit = size;
        let mut end = base;
        // 声明顺序与物理顺序可能不同。按原序号落位，在目录终点确定后再统一检查正文范围。
        let mut records = Vec::new();
        records
            .try_reserve_exact(count)
            .map_err(|_| Diagnostic::format(8, "WPK 目录容量过大"))?;
        records.resize_with(count, Record::default);
        // 常见文件名是 ASCII 数字加后缀，预留目录中全部名称和末项的空间。
        if !prefix.is_empty() {
            self.names
                .reserve(prefix.len().saturating_sub(count * FIELDS as usize) / 2 + 16);
        }
        for i in 0..count {
            let index = order.get(i).copied().unwrap_or(count - 1 - i);
            let pos = u64::from(self.offsets[index]);
            if pos < base || pos + FIELDS > limit {
                self.report(
                    Diagnostic::format(
                        HEADER + 4 * index as u64,
                        format!("记录 #{index} 描述符偏移 {pos} 越界或重叠"),
                    ),
                    strict,
                )?;
                continue;
            }
            let cached = prefix.get((pos - base) as usize..).unwrap_or_default();
            let start = self.names.len();
            match descriptor(source, pos, limit, cached, &mut self.names).await {
                Ok((record, stop)) => {
                    end = end.max(stop);
                    records[index] = record;
                }
                Err(reason) => {
                    self.names.truncate(start);
                    self.report(
                        Diagnostic::format(pos, format!("记录 #{index} {reason}")),
                        strict,
                    )?;
                }
            }
            limit = pos;
        }
        if self.diagnostics.is_empty() {
            // 偏移表和第一个描述符之间只允许最多七个对齐零字节。
            let gap = limit - base;
            let aligned = if gap > 7 {
                false
            } else if let Some(data) = prefix.get(..gap as usize) {
                data.iter().all(|&b| b == 0)
            } else {
                source
                    .read(base, gap as usize)
                    .await
                    .map_err(|e| Diagnostic::format(base, e))?
                    .iter()
                    .all(|&b| b == 0)
            };
            if !aligned {
                self.report(Diagnostic::format(base, "偏移表长度与首项位置不符"), strict)?;
            }
        }
        for (index, record) in records.iter_mut().enumerate() {
            // 合法名称至少一个 UTF-16 单元，空范围标识诊断模式下跳过的记录。
            if record.filename.is_empty() {
                continue;
            }
            if u64::from(record.offset) < end
                || read_length(size, record.offset, record.length, None).is_err()
            {
                self.report(
                    Diagnostic::format(
                        u64::from(self.offsets[index]),
                        format!(
                            "记录 #{index} {} 媒体越界或与目录重叠",
                            self.filename(record)
                        ),
                    ),
                    strict,
                )?;
                record.filename = 0..0;
            }
        }
        // 原序压紧有效记录，避免再为完整目录分配第二份空间。
        if !self.diagnostics.is_empty() {
            records.retain(|row| !row.filename.is_empty());
        }
        self.files = records;
        self.sorted_ids = self.files.is_sorted_by_key(|r| r.id);
        Ok(())
    }
}

async fn descriptor(
    source: &impl Source,
    pos: u64,
    limit: u64,
    cached: &[u8],
    names: &mut String,
) -> Result<(Record, u64), String> {
    let fields;
    let body = if let Some(bytes) = cached.get(..FIELDS as usize) {
        bytes
    } else {
        fields = source.read(pos, FIELDS as usize).await?;
        &fields
    };
    let [offset, length, units] = body.as_chunks::<4>().0 else {
        return Err("描述符截断".into());
    };
    let bytes = 2 * u64::from(u32::from_le_bytes(*units));
    let end = pos + FIELDS + bytes;
    if bytes == 0 || end > limit || bytes > isize::MAX as u64 {
        return Err("文件名为空或越界".into());
    }
    let name;
    let raw = if let Some(data) = cached
        .get(FIELDS as usize..)
        .and_then(|tail| tail.get(..bytes as usize))
    {
        data
    } else {
        name = source.read(pos + FIELDS, bytes as usize).await?;
        &name
    };
    let start = names.len();
    let chars = raw
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes);
    for c in char::decode_utf16(chars) {
        names.push(c.map_err(|_| "无效的 UTF-16LE 文件名")?);
    }
    let filename = names.get(start..).expect("目录名称范围无效");
    let id = match filename.strip_suffix(".wem") {
        Some(stem) => stem
            .trim_ascii()
            .parse::<u32>()
            .map_err(|_| "WEM 文件名缺少有效媒体 ID")?,
        None => 0,
    };
    Ok((
        Record {
            id,
            offset: u32::from_le_bytes(*offset),
            length: u32::from_le_bytes(*length),
            filename: start..names.len(),
        },
        end,
    ))
}
