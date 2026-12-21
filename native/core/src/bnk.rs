//! BNK 的区块边界统一用逻辑文件偏移。事件图不读媒体，媒体目录也不解码事件图。

mod recovery;

use crate::model::Bank;
use crate::source::Source;
use std::borrow::Cow;
use std::fmt;

use recovery::Span;

pub const VERSIONS: [u32; 4] = [125, 132, 134, 145];

#[derive(Debug)]
pub enum BnkError {
    Header,
    Version(u32),
    Format(String),
    Section(String, String),
}

impl fmt::Display for BnkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Header => f.write_str("无效的 BNK 文件头，缺少 BKHD"),
            Self::Version(version) => write!(f, "BNK 版本 {version} 不受支持"),
            Self::Format(message) => f.write_str(message),
            Self::Section(name, message) => write!(f, "区块 {name} 解析错误: {message}"),
        }
    }
}

impl std::error::Error for BnkError {}

impl From<String> for BnkError {
    fn from(message: String) -> Self {
        Self::Format(message)
    }
}

#[derive(Debug)]
pub struct Header {
    pub version: u32,
    pub bank_id: u32,
    pub language_id: u32,
    pub alt_values: u32,
    pub project_id: Option<u32>,
    pub bank_type: Option<u32>,
    pub bank_hash: Option<[u8; 16]>,
}

impl Header {
    pub fn alignment(&self) -> u16 {
        self.alt_values as u16
    }

    pub fn device_allocated(&self) -> bool {
        self.alt_values & (1 << 16) != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Media {
    pub id: u32,
    pub offset: u32,
    pub length: u32,
}

impl Media {
    fn end(&self) -> u64 {
        u64::from(self.offset) + u64::from(self.length)
    }

    /// 用于单独打开 DATA 区块的调用方。DIDX 的偏移不能当成整个 BNK 的偏移。
    pub async fn read_data(&self, source: &impl Source) -> Result<Vec<u8>, String> {
        let offset = u64::from(self.offset);
        if offset >= source.size() || self.end() > source.size() {
            return Err(format!("媒体 {} 超出 DATA", self.id));
        }
        source.read(offset, self.length as usize).await
    }
}

#[derive(Debug)]
pub struct RecoveryIssue {
    pub media_id: u32,
    pub offset: u32,
    pub source_offset: u64,
    pub reason: String,
    pub candidates: Option<u64>,
}

/// 文件记录按 DIDX 原序保留。只有 125 错位库还需要逐条的物理范围与还原方案。
pub struct MediaBank {
    pub header: Header,
    pub files: Vec<Media>,
    pub data_start: Option<u64>,
    pub restored_crlf: u64,
    pub recovery_issues: Vec<RecoveryIssue>,
    pub has_index: bool,
    data_len: u32,
    recovered: Vec<Result<Span, usize>>,
}

impl MediaBank {
    /// 普通 DATA 可由宿主直接返回原始字节，避免大媒体在绑定边界重复复制。
    /// 错位库的逻辑记录与物理范围不同，必须走还原路径。
    pub fn plain_range(
        &self,
        file: &Media,
        limit: Option<usize>,
    ) -> Result<Option<(u64, usize)>, String> {
        let start = self.data_start.ok_or("内嵌媒体缺少 DATA")?;
        if file.end() > u64::from(self.data_len) {
            return Err(format!("媒体 {} 超出 DATA", file.id));
        }
        if !self.recovered.is_empty() {
            return Ok(None);
        }
        let count = limit.unwrap_or(usize::MAX).min(file.length as usize);
        let offset = start
            .checked_add(u64::from(file.offset))
            .ok_or("媒体偏移溢出")?;
        Ok(Some((offset, count)))
    }

    /// 正常媒体只读所需前缀。错位库须先核对完整物理记录，再截取逻辑前缀。
    pub async fn read_wem(
        &self,
        source: &impl Source,
        index: usize,
        limit: Option<usize>,
    ) -> Result<Vec<u8>, String> {
        let file = self.files.get(index).ok_or("媒体记录不属于当前目录")?;
        if let Some((offset, count)) = self.plain_range(file, limit)? {
            return source.read(offset, count).await;
        }
        match self.recovered.get(index) {
            None => Err("媒体记录不在恢复目录中".into()),
            Some(Ok(span)) => {
                let mut bytes = span.read(source).await?;
                if let Some(count) = limit {
                    bytes.truncate(count);
                }
                Ok(bytes)
            }
            Some(Err(issue)) => {
                let issue = self.recovery_issues.get(*issue).ok_or("恢复诊断缺失")?;
                Err(format!(
                    "媒体 {} @ {}: {}",
                    file.id, issue.source_offset, issue.reason
                ))
            }
        }
    }
}

// 调用点已确认相应区块或定长记录的最小长度。
fn word(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

/// BKHD 的有效字段至多 40 字节，余下内容为填充或后续版本扩展。
pub fn parse_header(data: &[u8]) -> Result<Header, String> {
    if data.len() < 16 {
        return Err("BKHD 长度异常".into());
    }
    Ok(Header {
        version: word(data, 0),
        bank_id: word(data, 4),
        language_id: word(data, 8),
        alt_values: word(data, 12),
        project_id: (data.len() >= 20).then(|| word(data, 16)),
        bank_type: (data.len() >= 24).then(|| word(data, 20)),
        bank_hash: data.get(24..40).map(|hash| hash.try_into().unwrap()),
    })
}

pub fn parse_index(data: &[u8]) -> Result<Vec<Media>, String> {
    check_index_size(data.len())?;
    let (rows, _) = data.as_chunks::<12>();
    Ok(rows
        .iter()
        .map(|row| Media {
            id: word(row, 0),
            offset: word(row, 4),
            length: word(row, 8),
        })
        .collect())
}

fn check_index_size(size: usize) -> Result<(), String> {
    if size.is_multiple_of(12) {
        Ok(())
    } else {
        Err(format!("DIDX 区块长度 {size} 不是 12 的倍数"))
    }
}

struct Section {
    tag: [u8; 4],
    start: u64,
    size: u32,
}

impl Section {
    fn end(&self) -> u64 {
        self.start + u64::from(self.size)
    }

    async fn read(source: &impl Source, offset: u64) -> Result<Self, BnkError> {
        if source.size().saturating_sub(offset) < 8 {
            return Err(BnkError::Section(
                "header".into(),
                format!("偏移 {offset} 区块头截断"),
            ));
        }
        let header = source.view(offset, 8).await?;
        let tag = *header.first_chunk::<4>().unwrap();
        let size = word(&header, 4);
        let start = offset + 8;
        if u64::from(size) > source.size().saturating_sub(start) {
            return Err(BnkError::Section(
                String::from_utf8_lossy(&tag).into_owned(),
                format!("偏移 {offset} 区块长度 {size} 越界，无法确认后续媒体边界"),
            ));
        }
        Ok(Self { tag, start, size })
    }
}

/// 先验证原始对象边界，避免改动本来就含 CRLF 的正常事件库。
fn framed(data: &[u8]) -> bool {
    let Some((count, mut remaining)) = data.split_first_chunk::<4>() else {
        return false;
    };
    for _ in 0..u32::from_le_bytes(*count) {
        let Some((head, body)) = remaining.split_first_chunk::<5>() else {
            return false;
        };
        let length = word(head, 1) as usize;
        if length < 4 || length > body.len() {
            return false;
        }
        remaining = &body[length..];
    }
    remaining.is_empty()
}

/// 只在末尾 HIRC 多出的字节恰好等于全部 CRLF 对数时恢复。
pub async fn read_hirc_125(
    source: &impl Source,
    start: u64,
    size: u32,
) -> Result<(Vec<u8>, u32), String> {
    let mut data = source.read(start, size as usize).await?;
    if framed(&data) {
        return Ok((data, 0));
    }
    let end = start + u64::from(size);
    let extra = source.size() - end;
    if extra != 0 && extra <= u64::from(size) && data.windows(2).any(|s| s == b"\r\n") {
        let tail = source.read(end, extra as usize).await?;
        data.try_reserve(tail.len()).map_err(|_| "HIRC 长度过大")?;
        data.extend(tail);
        if recovery::fold_crlf(&mut data, false) == Some(extra as usize) && framed(&data) {
            return Ok((data, extra as u32));
        }
    }
    Err(format!(
        "BNK 125 HIRC @ {start} 声明长度 {size} 与对象边界不符，无法无歧义恢复"
    ))
}

/// 只读取 BKHD 身份和 HIRC 正文。没有 HIRC 的库仍保留其身份以支持跨库消歧。
pub async fn read_bank(source: &impl Source) -> Result<Bank, String> {
    let mut bank = Bank::default();
    let mut pos = 0;
    while pos < source.size() {
        let section = Section::read(source, pos)
            .await
            .map_err(|e| e.to_string())?;
        pos = section.end();
        let Section { tag, start, size } = section;
        match &tag {
            b"BKHD" => {
                if bank.version.is_some() || size < 8 {
                    return Err("BKHD 重复或截断".into());
                }
                let data = source.view(start, size.min(24) as usize).await?;
                let version = word(&data, 0);
                bank.version = Some(version);
                bank.bank_id = Some(word(&data, 4));
                if version >= 144 && size >= 24 {
                    bank.bank_type = Some(word(&data, 20));
                }
            }
            b"HIRC" => {
                let version = bank.version.ok_or("缺少 BKHD")?;
                if !VERSIONS.contains(&version) {
                    return Err(format!("未验证的 HIRC 版本 {version}"));
                }
                let data = if version == 125 {
                    let (data, restored) = read_hirc_125(source, start, size).await?;
                    bank.restored_crlf = restored;
                    pos += u64::from(restored);
                    Cow::Owned(data)
                } else {
                    source.view(start, size as usize).await?
                };
                let segment = crate::parse::parse(&data, version)
                    .map_err(|message| format!("BNK {version} HIRC @ {start}: {message}"))?;
                if bank.order.is_empty() {
                    bank.nodes = segment.nodes;
                    bank.order = segment.order;
                } else {
                    // 包括未知类型，不能用后一个区块中的同号节点覆盖前一个。
                    if let Some(id) = segment.order.iter().find(|id| bank.nodes.contains_key(id)) {
                        return Err(format!("Bank 内对象 ID 重复 {id}"));
                    }
                    bank.nodes.extend(segment.nodes);
                    bank.order.extend(segment.order);
                }
            }
            _ => {}
        }
    }
    if bank.version.is_none() {
        return Err("缺少 BKHD".into());
    }
    Ok(bank)
}

/// 打开媒体目录。普通 DATA 按声明长度跳过，只有已判定错位的 125 库需分段扫描。
pub async fn read_media(source: &impl Source) -> Result<MediaBank, BnkError> {
    let first = source.view(0, source.size().min(8) as usize).await?;
    if !first.starts_with(b"BKHD") {
        return Err(BnkError::Header);
    }
    if first.len() < 8 || u64::from(word(&first, 4)) > source.size() - 8 {
        return Err(BnkError::Format("BKHD 长度异常".into()));
    }
    let size = word(&first, 4);
    let header = parse_header(&source.view(8, size.min(40) as usize).await?)?;
    let version = header.version;
    if !VERSIONS.contains(&version) {
        return Err(BnkError::Version(version));
    }
    let mut bank = MediaBank {
        header,
        files: Vec::new(),
        data_start: None,
        restored_crlf: 0,
        recovery_issues: Vec::new(),
        has_index: false,
        data_len: 0,
        recovered: Vec::new(),
    };
    let first_section = 8 + u64::from(size);
    let mut pos = first_section;
    while pos < source.size() {
        let section = Section::read(source, pos).await?;
        let first = pos == first_section;
        pos = section.end();
        let Section { tag, start, size } = section;
        match &tag {
            b"DIDX" => {
                if bank.has_index {
                    return Err(BnkError::Section("DIDX".into(), "重复区块 DIDX".into()));
                }
                // 先核实声明，避免为明显无效的长度请求大段数据。
                check_index_size(size as usize)
                    .map_err(|reason| BnkError::Section("DIDX".into(), reason))?;
                bank.has_index = true;
                if version == 125
                    && first
                    && recovery::recover_directory(source, start, size, &mut bank).await?
                {
                    return Ok(bank);
                }
                bank.files = parse_index(&source.view(start, size as usize).await?)
                    .map_err(|reason| BnkError::Section("DIDX".into(), reason))?;
            }
            b"DATA" => {
                if bank.data_start.is_some() {
                    return Err(BnkError::Section("DATA".into(), "重复区块 DATA".into()));
                }
                bank.data_start = Some(start);
                bank.data_len = size;
            }
            b"HIRC" if version == 125 => {
                let (_, restored) = read_hirc_125(source, start, size).await?;
                bank.restored_crlf = u64::from(restored);
                pos += u64::from(restored);
            }
            _ => {}
        }
    }
    if bank.data_start.is_some() {
        for file in &bank.files {
            if file.end() > u64::from(bank.data_len) {
                return Err(BnkError::Format(format!("媒体 {} 超出 DATA", file.id)));
            }
        }
    }
    Ok(bank)
}
