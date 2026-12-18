//! 只处理已读入的目录字节。流、条目对象和容错诊断由 Python 管理。
use pyo3::prelude::*;

fn key(row: &[u8; 32]) -> u64 {
    u64::from_le_bytes(*row.first_chunk::<8>().unwrap())
}

#[pyfunction]
fn wad_sorted(data: &[u8]) -> bool {
    let (rows, tail) = data.as_chunks::<32>();
    tail.is_empty() && rows.windows(2).all(|pair| key(&pair[0]) <= key(&pair[1]))
}

#[pyfunction]
fn wad_range(data: &[u8], hash: u64) -> (usize, usize) {
    // 只对已确认有序的目录二分，保留所有重复哈希。
    let (rows, _) = data.as_chunks::<32>();
    let lo = rows.partition_point(|row| key(row) < hash);
    let hi = lo + rows[lo..].partition_point(|row| key(row) == hash);
    (lo, hi)
}

type Media = (u32, u32, u32, String);

/// 末项已由 Python 读取。仅处理物理升序、数值型 WEM 目录，其余交回原解析器。
#[pyfunction]
fn wpk_prefix(table: &[u8], prefix: &[u8], directory_end: u64, size: u64) -> Option<Vec<Media>> {
    let (offsets, tail) = table.as_chunks::<4>();
    let (last, rows) = offsets.split_last()?;
    let base = 12 + table.len();
    if !tail.is_empty()
        || rows.is_empty()
        || rows.len() > prefix.len() / 12
        || u32::from_le_bytes(*last) as usize != base + prefix.len()
        || directory_end > size
    {
        return None;
    }
    let mut files = Vec::with_capacity(rows.len());
    let mut previous_end = 0;
    for row in rows {
        let pos = (u32::from_le_bytes(*row) as usize).checked_sub(base)?;
        if pos < previous_end
            || (files.is_empty() && (pos > 7 || prefix.get(..pos)?.iter().any(|&b| b != 0)))
        {
            return None;
        }
        let desc = prefix.get(pos..)?;
        let fields = desc.first_chunk::<12>()?.as_chunks::<4>().0;
        let start = u32::from_le_bytes(fields[0]);
        let length = u32::from_le_bytes(fields[1]);
        let count = u32::from_le_bytes(fields[2]) as usize;
        if !(5..=14).contains(&count)
            || u64::from(start) < directory_end
            || u64::from(start) + u64::from(length) > size
        {
            return None;
        }
        let name_end = 12 + 2 * count;
        let digits = desc
            .get(12..name_end)?
            .strip_suffix(b".\x00w\x00e\x00m\x00")?;
        let mut id = 0u32;
        let mut name = String::with_capacity(count);
        for [digit, high] in digits.as_chunks::<2>().0 {
            if *high != 0 || !digit.is_ascii_digit() {
                return None;
            }
            id = id.checked_mul(10)?.checked_add(u32::from(digit - b'0'))?;
            name.push(char::from(*digit));
        }
        name.push_str(".wem");
        files.push((id, start, length, name));
        previous_end = pos + name_end;
    }
    Some(files)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(wad_sorted, m)?)?;
    m.add_function(wrap_pyfunction!(wad_range, m)?)?;
    m.add_function(wrap_pyfunction!(wpk_prefix, m)?)?;
    Ok(())
}
