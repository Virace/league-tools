//! Wwise 125 的单次换行扩展。只交付同时满足目录、RIFF、Vorbis 分包约束的唯一还原。

use super::{parse_index, word, BnkError, MediaBank, RecoveryIssue, Source};
use std::collections::hash_map::{Entry, HashMap};
use xxhash_rust::xxh3::xxh3_64;

pub(super) struct Span {
    start: u64,
    size: usize,
    checksum: u64,
    retained: Vec<usize>,
}

impl Span {
    pub(super) async fn read(&self, source: &impl Source) -> Result<Vec<u8>, String> {
        let mut raw = source.read(self.start, self.size).await?;
        if xxh3_64(&raw) != self.checksum || fold_crlf(&mut raw, true).is_none() {
            return Err(format!("偏移 {} 的媒体在建立目录后发生变化", self.start));
        }
        restore(&mut raw, &self.retained);
        Ok(raw)
    }
}

/// 就地折叠配对的换行。媒体的单次扩展模型还排除 CR CR LF。
pub(super) fn fold_crlf(data: &mut Vec<u8>, reject_double: bool) -> Option<usize> {
    let mut out = 0;
    for index in 0..data.len() {
        let byte = data[index];
        if byte == b'\n' {
            if out == 0
                || data[out - 1] != b'\r'
                || (reject_double && out > 1 && data[out - 2] == b'\r')
            {
                return None;
            }
            out -= 1;
        }
        data[out] = byte;
        out += 1;
    }
    let removed = data.len() - out;
    data.truncate(out);
    Some(removed)
}

fn restore(data: &mut Vec<u8>, retained: &[usize]) {
    let mut end = data.len();
    data.resize(end + retained.len(), 0);
    for (extra, &start) in retained.iter().enumerate().rev() {
        data.copy_within(start..end, start + extra + 1);
        data[start + extra] = b'\r';
        end = start;
    }
}

/// 仅在声明边界没有正常区块标识时尝试。按已知的逻辑长度顺序消费，禁止搜索 DATA 猜偏移。
pub(super) async fn recover_directory(
    source: &impl Source,
    start: u64,
    size: u32,
    bank: &mut MediaBank,
) -> Result<bool, BnkError> {
    let end = start + u64::from(size);
    if size == 0 || !size.is_multiple_of(12) || source.size() - end < 8 {
        return Ok(false);
    }
    let tag = source.read(end, 4).await?;
    if matches!(tag.as_slice(), b"DATA" | b"HIRC" | b"STID" | b"BKHD") {
        return Ok(false);
    }
    let max_prefix = (2 * u64::from(size) + 8).min(source.size() - start);
    let count =
        usize::try_from(max_prefix).map_err(|_| BnkError::Format("DIDX 长度过大".into()))?;
    let mut prefix = source.read(start, count).await?;
    let mut pos = 0usize;
    for _ in 0..size {
        if prefix[pos..].starts_with(b"\r\n") {
            pos += 2;
        } else if prefix.get(pos).is_none_or(|byte| *byte == b'\n') {
            return Ok(false);
        } else {
            pos += 1;
        }
    }
    if pos == size as usize || prefix.len() - pos < 8 || !prefix[pos..].starts_with(b"DATA") {
        return Ok(false);
    }
    let declared = word(&prefix, pos + 4);
    prefix.truncate(pos);
    let extra = pos - size as usize;
    if fold_crlf(&mut prefix, true) != Some(extra) {
        return Ok(false);
    }
    bank.files = parse_index(&prefix)?;
    let data_start = start + pos as u64 + 8;
    bank.data_start = Some(data_start);
    bank.data_len = declared;
    bank.restored_crlf = extra as u64;
    scan(source, data_start, bank).await.map_err(|message| {
        BnkError::Section("DATA".into(), format!("BNK 125 @ {data_start}: {message}"))
    })?;
    Ok(true)
}

/// 只保留当前记录和一次预取。相邻 RIFF、声明长度和零填充必须同时成立。
async fn scan(source: &impl Source, start: u64, bank: &mut MediaBank) -> Result<(), String> {
    let declared = u64::from(bank.data_len);
    if bank.files.is_empty() || !(declared..=2 * declared).contains(&(source.size() - start)) {
        return Err("DATA 物理长度不符合换行扩展".into());
    }
    let mut order: Vec<_> = (0..bank.files.len()).collect();
    order.sort_unstable_by_key(|&i| bank.files[i].offset);
    if bank.files[order[0]].offset != 0 || bank.files[order[order.len() - 1]].end() != declared {
        return Err("DIDX 首末范围与 DATA 声明不符".into());
    }
    bank.recovered.resize_with(order.len(), || Err(0));
    let mut window = Vec::new();
    let mut pos = start;
    for (i, &idx) in order.iter().enumerate() {
        let file = bank.files[idx];
        let id = file.id;
        let next = order.get(i + 1);
        let next_offset = next.map_or(declared, |&j| u64::from(bank.files[j].offset));
        let pad = next_offset
            .checked_sub(file.end())
            .ok_or_else(|| format!("媒体 {id} 的 DIDX 区间重叠"))?;
        let mut search = 4;
        let limit = loop {
            if let Some(found) = window
                .get(search..)
                .and_then(|tail| tail.windows(4).position(|w| w == b"RIFF"))
            {
                break found + search;
            }
            let remaining = source.size() - pos - window.len() as u64;
            if remaining == 0 {
                if next.is_some() {
                    return Err("RIFF 起点数少于 DIDX 记录数".into());
                }
                break window.len();
            }
            if window.len() as u64 > 2 * u64::from(file.length) + pad + 3 {
                return Err(format!("媒体 {id} 无法确定下一条 RIFF 边界"));
            }
            search = window.len().saturating_sub(3).max(4);
            let chunk = source
                .read(pos + window.len() as u64, remaining.min(65536) as usize)
                .await?;
            window
                .try_reserve(chunk.len())
                .map_err(|_| "DATA 记录过大")?;
            window.extend(chunk);
        };
        if (limit as u64) < pad + 12 || window[limit - pad as usize..limit].iter().any(|&b| b != 0)
        {
            return Err(format!("媒体 {id} 边界或填充不符"));
        }
        if &window[..4] != b"RIFF"
            || &window[8..12] != b"WAVE"
            || u64::from(word(&window, 4)) + 8 != u64::from(file.length)
        {
            return Err(format!("媒体 {id} 的 RIFF 头与 DIDX 不符"));
        }
        let raw = &window[..limit - pad as usize];
        let length = file.length as usize;
        let mut count = None;
        let result = candidates(raw, length, &mut count);
        bank.recovered[idx] = match result {
            Ok(retained) => {
                bank.restored_crlf += (raw.len() - length) as u64;
                Ok(Span {
                    start: pos,
                    size: raw.len(),
                    checksum: xxh3_64(raw),
                    retained,
                })
            }
            Err(reason) => {
                let issue = bank.recovery_issues.len();
                bank.recovery_issues.push(RecoveryIssue {
                    media_id: id,
                    offset: file.offset,
                    source_offset: pos,
                    reason,
                    candidates: count,
                });
                Err(issue)
            }
        };
        window.drain(..limit);
        pos += limit as u64;
    }
    if !window.is_empty() || pos != source.size() {
        return Err("DATA 含额外的 RIFF 或尾随数据".into());
    }
    Ok(())
}

/// 维护包正文剩余字节或跨区间的两字节包长。包长自身也可能含换行。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Packet {
    left: usize,
    low: Option<u8>,
    found_max: bool,
    retained: usize,
}

impl Packet {
    fn advance(&mut self, mut bytes: &[u8], maximum: u16) -> bool {
        while !bytes.is_empty() {
            if self.left != 0 {
                let skip = self.left.min(bytes.len());
                self.left -= skip;
                bytes = &bytes[skip..];
                continue;
            }
            let low = self.low.take().unwrap_or_else(|| {
                let byte = bytes[0];
                bytes = &bytes[1..];
                byte
            });
            let Some((&high, rest)) = bytes.split_first() else {
                self.low = Some(low);
                return true;
            };
            let size = u16::from_le_bytes([low, high]);
            if size == 0 || size > maximum {
                return false;
            }
            self.left = usize::from(size);
            self.found_max |= size == maximum;
            bytes = rest;
        }
        true
    }
}

/// 同一分包状态只保留一份示例，累加所有可行路径。只有计数为 1 才使用示例。
fn packet_paths(
    data: &[u8],
    mut start: usize,
    first: usize,
    maximum: u16,
    required: usize,
) -> Result<(u64, Vec<usize>), String> {
    let mut packet = Packet {
        left: first,
        low: None,
        found_max: false,
        retained: 0,
    };
    let goal = Packet {
        left: 0,
        low: None,
        found_max: true,
        retained: required,
    };
    if required == 0 {
        let valid = packet.advance(&data[start..], maximum) && packet == goal;
        return Ok((u64::from(valid), Vec::new()));
    }
    let mut states = HashMap::from([(packet, (1u64, Vec::new()))]);
    let mut following = HashMap::new();
    while start < data.len() && !states.is_empty() {
        let end = data[start + 1..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(data.len(), |pos| start + 1 + pos);
        for (state, (count, kept)) in states.drain() {
            let optional = data[start] == b'\n' && state.retained < required;
            for retain in 0..=usize::from(optional) {
                let mut candidate = state;
                candidate.retained += retain;
                if (retain != 0 && !candidate.advance(b"\r", maximum))
                    || !candidate.advance(&data[start..end], maximum)
                {
                    continue;
                }
                match following.entry(candidate) {
                    Entry::Occupied(mut slot) => {
                        let (paths, _) = slot.get_mut();
                        *paths = count
                            .checked_add(*paths)
                            .ok_or("分包候选数溢出，无法确认唯一性")?;
                    }
                    Entry::Vacant(slot) => {
                        let mut example = kept.clone();
                        if retain != 0 {
                            example.push(start);
                        }
                        slot.insert((count, example));
                    }
                }
            }
        }
        if following.len() > 4096 {
            return Err("分包候选状态过多，无法确认唯一性".into());
        }
        std::mem::swap(&mut states, &mut following);
        start = end;
    }
    Ok(states.remove(&goal).unwrap_or_default())
}

fn half(data: &[u8], pos: usize) -> usize {
    usize::from(u16::from_le_bytes([data[pos], data[pos + 1]]))
}

/// 先移除所有扩展 CR，再按目录长度确定须放回几个。布局与长度不足以证明唯一时保留诊断。
fn candidates(raw: &[u8], length: usize, count: &mut Option<u64>) -> Result<Vec<usize>, String> {
    let mut data = raw.to_vec();
    let removed = fold_crlf(&mut data, true).ok_or("媒体换行不符合单次 CRLF 扩展")?;
    let required = length
        .checked_sub(data.len())
        .filter(|&n| n <= removed)
        .ok_or("物理长度与可移除的 CR 数量不符")?;
    if data.len() < 86 || &data[8..16] != b"WAVEfmt " {
        return Err("缺少 WAVE 或 fmt 区块".into());
    }
    if word(&data, 16) != 66 || half(&data, 20) != 0xffff {
        return Err("未验证的 Wwise Vorbis fmt 布局".into());
    }
    if required != 0 && data[..86].contains(&b'\n') {
        return Err("格式头中存在无法定位的 CR".into());
    }
    let mut pos = 86;
    let size = loop {
        let Some(head) = data.get(pos..).and_then(|tail| tail.first_chunk::<8>()) else {
            return Err("RIFF 子区块边界无效".into());
        };
        if required != 0 && head.contains(&b'\n') {
            return Err("RIFF 区块头存在歧义".into());
        }
        pos += 8;
        let size = word(head, 4) as usize;
        if &head[..4] == b"data" {
            break size;
        }
        pos = pos
            .checked_add(size)
            .and_then(|p| p.checked_add(size & 1))
            .ok_or("RIFF 子区块边界无效")?;
    };
    if pos.checked_add(size) != Some(length)
        || (required != 0 && data.windows(4).filter(|&w| w == b"data").nth(1).is_some())
    {
        return Err("无法确认末尾 data 的唯一位置或长度".into());
    }
    let setup_size = word(&data, 48) as usize;
    let audio_size = word(&data, 52) as usize;
    let setup = word(&data, 60) as usize;
    let first = word(&data, 64) as usize;
    let maximum = half(&data, 68) as u16;
    if setup.checked_add(setup_size) != Some(first)
        || setup.checked_add(audio_size) != Some(size)
        || first >= size
    {
        return Err("Vorbis 头部、首包或数据长度不符".into());
    }
    let (paths, kept) = packet_paths(&data, pos, first, maximum, required)?;
    if paths != 1 {
        *count = Some(paths);
        return Err(format!("符合分包边界的还原方案有 {paths} 个"));
    }
    restore(&mut data, &kept);
    if setup_size < 2 || half(&data, pos + setup) + 2 != setup_size {
        return Err("Vorbis 配置包与首包位置不符".into());
    }
    if let Some(&final_cr) = kept.last() {
        // 最后一包没有下一包的包头作证，不能靠补一个 CR 解释末尾截断。
        let mut cursor = pos + first;
        while cursor < length {
            let next = cursor + 2 + half(&data, cursor);
            if next == length && final_cr + kept.len() > cursor {
                return Err("末包中的 CR 无后续包头佐证，无法排除截断".into());
            }
            cursor = next;
        }
    }
    Ok(kept)
}
