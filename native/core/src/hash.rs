//! Wwise 事件名使用 FNV-1。历史接口按小写字符的码点取值，非 UTF-8 编码字节。

const OFFSET: u32 = 0x811c9dc5;
const PRIME: u32 = 0x01000193;

/// 保留逐字符转小写的语义。小写后变为多个码点时，旧接口的 ord 也会拒绝。
pub fn fnv_32(name: &str) -> Result<u32, &'static str> {
    if name.is_ascii() {
        return Ok(name.bytes().fold(OFFSET, |h, ch| {
            h.wrapping_mul(PRIME) ^ u32::from(ch.to_ascii_lowercase())
        }));
    }
    let mut hash = OFFSET;
    for ch in name.chars() {
        let mut lower = ch.to_lowercase();
        let value = lower.next().unwrap_or(ch);
        if lower.next().is_some() {
            return Err("小写事件名中的单个字符不能展开为多个码点");
        }
        hash = hash.wrapping_mul(PRIME) ^ u32::from(value);
    }
    Ok(hash)
}
