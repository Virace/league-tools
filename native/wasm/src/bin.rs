//! 裸 BIN 声明和 Wwise 事件名哈希。
use crate::abi::*;
use alloc::borrow::ToOwned;
use league_tools_core::{bin, hash};

#[no_mangle]
pub extern "C" fn event_hash() -> i32 {
    let name = bytes();
    let value = core::str::from_utf8(&name)
        .map_err(|_| "事件名称必须是 UTF-8")
        .and_then(hash::fnv_32);
    finish(
        value
            .map(|n| n.to_le_bytes().to_vec())
            .map_err(str::to_owned),
    )
}

#[no_mangle]
pub extern "C" fn parse_bin(strict: bool) -> i32 {
    let data = bytes();
    let result = bin::parse(&data, strict);
    let mut out = Out::default();
    out.count(result.diagnostics.len());
    for issue in result.diagnostics {
        out.count(issue.offset);
        out.text(&issue.reason);
    }
    out.0.push(result.is_skin as u8);
    out.count(result.theme_music.len());
    for name in result.theme_music {
        out.text(name);
    }
    out.count(result.groups.len());
    for group in result.groups {
        out.count(group.bank_units.len());
        for unit in group.bank_units {
            out.text(unit.category);
            out.count(unit.bank_path.len());
            for path in unit.bank_path {
                out.text(path);
            }
            out.count(unit.events.len());
            for (name, hash) in unit.events {
                out.text(name);
                out.num(hash);
            }
        }
        out.0.push(group.music.is_some() as u8);
        if let Some(music) = group.music {
            for s in music.fields {
                out.text(s);
            }
            out.count(music.unknown_fields.len());
            for (key, value) in music.unknown_fields {
                out.num(key);
                out.text(value);
            }
        }
    }
    finish(Ok(out.0))
}
