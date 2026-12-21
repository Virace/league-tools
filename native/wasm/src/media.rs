//! 媒体目录和物理位置独立于事件图。DIDX 偏移、恢复及范围校验留在核心。
use crate::abi::*;
#[cfg(feature = "bnk")]
use league_tools_core::bnk;
#[cfg(feature = "wpk")]
use league_tools_core::wpk;
use std::{cell::RefCell, rc::Rc};

enum Directory {
    #[cfg(feature = "wpk")]
    Wpk(wpk::Directory),
    #[cfg(feature = "bnk")]
    Bnk(bnk::MediaBank),
}

thread_local! {
    static DIRS: RefCell<Vec<Option<Rc<Directory>>>> = const { RefCell::new(Vec::new()) };
}

#[cfg(feature = "wpk")]
#[no_mangle]
pub extern "C" fn open_wpk(size: u64, strict: bool) -> i32 {
    start(async move {
        let dir = wpk::parse(&Host(size), strict)
            .await
            .map_err(|e| e.to_string())?;
        let mut out = Out::default();
        out.opt(dir.version);
        out.opt(dir.file_count);
        out.count(dir.diagnostics.len());
        for d in &dir.diagnostics {
            out.0.extend(d.offset.to_le_bytes());
            out.text(&d.reason);
        }
        out.count(dir.files.len());
        for file in &dir.files {
            out.num(file.id);
            out.num(file.offset);
            out.num(file.length);
            out.text(dir.filename(file));
        }
        out.num(insert(&DIRS, Rc::new(Directory::Wpk(dir))));
        Ok(out.0)
    })
}

#[cfg(feature = "bnk")]
#[no_mangle]
pub extern "C" fn open_bnk(size: u64) -> i32 {
    start(async move {
        let bank = bnk::read_media(&Host(size))
            .await
            .map_err(|e| e.to_string())?;
        let mut out = Out::default();
        out.num(bank.header.version);
        out.num(bank.header.bank_id);
        out.num(bank.header.language_id);
        out.opt(bank.header.bank_type);
        out.0.push(bank.data_start.is_some() as u8);
        out.0.extend(bank.restored_crlf.to_le_bytes());
        out.count(bank.recovery_issues.len());
        for issue in &bank.recovery_issues {
            out.num(issue.media_id);
            out.num(issue.offset);
            out.0.extend(issue.source_offset.to_le_bytes());
            out.text(&issue.reason);
            out.0.push(issue.candidates.is_some() as u8);
            if let Some(count) = issue.candidates {
                out.0.extend(count.to_le_bytes());
            }
        }
        out.count(bank.files.len());
        for file in &bank.files {
            out.num(file.id);
            out.num(file.offset);
            out.num(file.length);
        }
        out.num(insert(&DIRS, Rc::new(Directory::Bnk(bank))));
        Ok(out.0)
    })
}

#[no_mangle]
pub extern "C" fn read_wem(dir: u32, size: u64, index: usize, limit: u32) -> i32 {
    start(async move {
        let dir = get(&DIRS, dir)?;
        match dir.as_ref() {
            #[cfg(feature = "wpk")]
            Directory::Wpk(wpk) => {
                wpk.files
                    .get(index)
                    .ok_or("WPK 目录序号越界")?
                    .read_wem(&Host(size), Some(u64::from(limit)))
                    .await
            }
            #[cfg(feature = "bnk")]
            Directory::Bnk(bnk) => bnk.read_wem(&Host(size), index, Some(limit as usize)).await,
        }
    })
}

#[no_mangle]
pub extern "C" fn drop_media(id: u32) {
    take(&DIRS, id);
}
