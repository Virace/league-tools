//! 裸 WEM 的头部与短段判定，不要求调用方提供媒体包或 WAD。
use crate::abi::*;
use league_tools_core::media as wem;

#[no_mangle]
pub extern "C" fn candidate_prefix(length: usize, expected: u64, candidate: u64) -> usize {
    wem::candidate_prefix(length, expected, candidate).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn inspect_wem(length: u64) -> i32 {
    let data = bytes();
    if length < data.len() as u64 {
        return finish(Err("前缀超出媒体位置".into()));
    }
    let declared = wem::declared_size(&data);
    let mut out = Out::default();
    out.text(wem::status(length, declared));
    if let Some(value) = declared {
        out.0.extend(value.to_le_bytes());
    }
    finish(Ok(out.0))
}

#[no_mangle]
pub extern "C" fn match_length(media_id: u32) -> u64 {
    wem::match_length(media_id, &bytes()).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn compare_wem(split: usize, length: u64) -> i32 {
    let input = bytes();
    let Some((fragment, prefix)) = input.split_at_checked(split) else {
        return finish(Err("前缀截断".into()));
    };
    if length < prefix.len() as u64 {
        return finish(Err("前缀超出媒体位置".into()));
    }
    finish(Ok(wem::compare_wem(fragment, prefix, length)
        .as_str()
        .as_bytes()
        .to_vec()))
}
