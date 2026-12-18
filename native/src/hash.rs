//! BIN 的普通 ASCII 事件名。Unicode 与格式错误由 Python 按原规则处理。
use pyo3::prelude::*;

fn hash(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c9dc5, |value, b| {
        value.wrapping_mul(0x01000193) ^ u32::from(b.to_ascii_lowercase())
    })
}

#[pyfunction]
fn fnv_ascii(name: &str) -> u32 {
    hash(name.as_bytes())
}

#[pyfunction]
fn event_names(data: &[u8], start: usize, end: usize) -> Option<Vec<(&str, u32)>> {
    let (count, mut rest) = data.get(start..end)?.split_first_chunk::<4>()?;
    let count = u32::from_le_bytes(*count) as usize;
    if count > rest.len() / 2 {
        return None;
    }
    let mut names = Vec::new();
    for _ in 0..count {
        let (size, body) = rest.split_first_chunk::<2>()?;
        let (raw, next) = body.split_at_checked(u16::from_le_bytes(*size) as usize)?;
        if !raw.is_ascii() {
            return None;
        }
        names.push((std::str::from_utf8(raw).ok()?, hash(raw)));
        rest = next;
    }
    rest.is_empty().then_some(names)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(fnv_ascii, m)?)?;
    m.add_function(wrap_pyfunction!(event_names, m)?)
}
