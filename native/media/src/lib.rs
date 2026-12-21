//! 只处理已限定来源的 Sound 字段与 WEM 字节。调用方负责目录、读取和来源选择。
#![no_std]

/// 仅采用已核对的 Wwise 145 Sound 枚举，不适用于 MusicTrack。
pub fn is_prefetch_sound(version: u32, stream: u8, source: u32) -> bool {
    version == 145 && stream == 1 && source != 0
}

/// 输入可以只有 12 字节。RIFF 长度不含前 8 字节，求和不能在 wasm32 上回绕。
pub fn declared_size(header: &[u8]) -> Option<u64> {
    let (head, _) = header.split_first_chunk::<12>()?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return None;
    }
    let size = u32::from_le_bytes(head[4..8].try_into().ok()?);
    (size >= 4).then_some(u64::from(size) + 8)
}

/// 只说明物理长度与外层声明的关系，不保证媒体可解码。
pub fn status(length: u64, declared: Option<u64>) -> &'static str {
    match declared {
        None => "unknown",
        Some(n) if length < n => "short",
        Some(n) if length == n => "complete",
        Some(_) => "overlong",
    }
}

/// 只有非零 ID 且确实短于声明的记录才能用于匹配原件。
pub fn match_length(media_id: u32, fragment: &[u8]) -> Option<u64> {
    declared_size(fragment).filter(|&n| media_id != 0 && n > fragment.len() as u64)
}

/// 目录长度不符时无需请求候选正文。命中时只读与短位置等长的前缀。
pub fn candidate_prefix(fragment_len: usize, expected: u64, candidate: u64) -> Option<usize> {
    (expected == candidate).then_some(fragment_len)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Comparison {
    Unknown,
    LengthMismatch,
    Different,
    HashOnly,
    Exact,
}

impl Comparison {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::LengthMismatch => "length_mismatch",
            Self::Different => "different",
            Self::HashOnly => "hash_only",
            Self::Exact => "exact",
        }
    }
}

/// fragment 必须是短位置的全部原件。候选可以只提供等长前缀，size 取自实际目录。
pub fn compare_wem(fragment: &[u8], candidate: &[u8], size: u64) -> Comparison {
    let Some(expected) = declared_size(fragment) else {
        return Comparison::Unknown;
    };
    if expected <= fragment.len() as u64 || candidate.len() as u64 > size {
        return Comparison::Unknown;
    }
    let Some(length) = candidate_prefix(fragment.len(), expected, size) else {
        return Comparison::LengthMismatch;
    };
    let Some(prefix) = candidate.get(..length) else {
        return Comparison::Unknown;
    };
    if fragment == prefix {
        // 逐字节相等已包含 RIFF/WAVE 和声明长度。
        return Comparison::Exact;
    }
    if let Some(hash) = hash_payload(fragment, expected) {
        if fragment[..hash.start] == prefix[..hash.start]
            && fragment[hash.end..] == prefix[hash.end..]
        {
            return Comparison::HashOnly;
        }
    }
    Comparison::Different
}

/// 只有能定位到 fmt、完整的 hash 块和可见的 data 正文才细分差异。
fn hash_payload(data: &[u8], declared: u64) -> Option<core::ops::Range<usize>> {
    let mut pos = 12;
    let mut format = false;
    let mut hash = None;
    loop {
        let (header, _) = data.get(pos..)?.split_first_chunk::<8>()?;
        pos += 8;
        let size = u32::from_le_bytes(header[4..].try_into().ok()?);
        if pos as u64 + u64::from(size) > declared {
            return None;
        }
        if &header[..4] == b"data" {
            return if format && size > 0 && pos < data.len() {
                hash
            } else {
                None
            };
        }
        let end = pos.checked_add(size as usize)?;
        match &header[..4] {
            b"fmt " => format = size != 0,
            b"hash" if hash.is_none() => hash = Some(pos..end),
            b"hash" => return None,
            _ => {}
        }
        pos = end.checked_add((size & 1) as usize)?;
    }
}
