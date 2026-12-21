//! WAD 读取模块。格式规则、块映射和缓存归核心；通用解压由宿主完成。
use crate::abi::*;
use league_tools_core::wad::{self, Codec, Directory, Window};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

struct Archive {
    dir: Directory,
    source: Host,
    name: String,
    toc: Option<Vec<u8>>,
}

struct View {
    source: Host,
    window: Cell<Option<Window>>,
}

thread_local! {
    static WADS: RefCell<Vec<Option<Rc<Archive>>>> = const { RefCell::new(Vec::new()) };
    static WINDOWS: RefCell<Vec<Option<Rc<View>>>> = const { RefCell::new(Vec::new()) };
}

impl Codec for Host {
    async fn decompress(&self, kind: u8, data: &[u8], size: usize) -> Result {
        let mut query = Vec::with_capacity(data.len() + 5);
        query.push(kind);
        query.extend((size as u32).to_le_bytes());
        query.extend(data);
        Ok(request(query).await)
    }
}

#[no_mangle]
pub extern "C" fn open_wad(size: u64, name_len: usize, has_toc: bool) -> i32 {
    let mut name = bytes();
    start(async move {
        if name_len > name.len() {
            return Err("WAD 名称越界".into());
        }
        let toc = has_toc.then(|| name.split_off(name_len));
        let name = String::from_utf8(name).map_err(|_| "WAD 名称必须是 UTF-8")?;
        let source = Host(size);
        let dir = Directory::open(&source).await?;
        let mut out = Out(vec![dir.header.major, dir.header.minor]);
        out.num(dir.header.count);
        out.0.extend(dir.header.header_size.to_le_bytes());
        out.num(insert(
            &WADS,
            Rc::new(Archive {
                dir,
                source,
                name,
                toc,
            }),
        ));
        Ok(out.0)
    })
}

#[no_mangle]
pub extern "C" fn wad_hash() -> u64 {
    std::str::from_utf8(&bytes())
        .map(wad::path_hash)
        .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn wad_snapshot(id: u32) -> i32 {
    finish(get(&WADS, id).map(|wad| wad.dir.rows().to_vec()))
}

#[cfg(feature = "diff")]
#[no_mangle]
pub extern "C" fn wad_diff(split: usize, a: u8, b: u8, c: u8, d: u8) -> i32 {
    let data = bytes();
    let compare = || {
        let (left, right) = data.split_at_checked(split).ok_or("WAD 快照长度无效")?;
        let old = Directory::from_snapshot(a, b, left)?;
        let new = Directory::from_snapshot(c, d, right)?;
        let mut out = Out::default();
        old.diff(&new, |hash, change, before, after| {
            out.0.extend(hash.to_le_bytes());
            out.0.push(change as u8);
            for indices in [before, after] {
                out.count(indices.len());
                for &ordinal in indices {
                    out.count(ordinal);
                }
            }
        });
        Ok(out.0)
    };
    finish(compare())
}

#[no_mangle]
pub extern "C" fn wad_entries(id: u32, hash: u64, all: bool) -> i32 {
    finish(get(&WADS, id).and_then(|wad| {
        let mut out = Out::default();
        let mut write = |index| -> Result<()> {
            let e = wad.dir.entry(index).ok_or("目录序号越界")?;
            out.count(index);
            out.0.extend(e.path_hash.to_le_bytes());
            out.0.extend(e.offset.to_le_bytes());
            out.num(e.compressed_size);
            out.num(e.size);
            out.0.extend([e.kind, e.duplicate as u8, e.subchunk_count]);
            out.opt(e.first_subchunk_index);
            out.0.push(e.checksum.is_some() as u8);
            if let Some(value) = e.checksum {
                out.0.extend(value.to_le_bytes());
            }
            Ok(())
        };
        if all {
            for index in 0..wad.dir.header.count as usize {
                write(index)?;
            }
        } else {
            for index in wad.dir.indices(hash) {
                write(index)?;
            }
        }
        Ok(out.0)
    }))
}

#[no_mangle]
pub extern "C" fn wad_entry(id: u32, ordinal: usize, whole: bool) -> i32 {
    start(async move {
        let wad = get(&WADS, id)?;
        let host = &wad.source;
        if whole {
            return wad
                .dir
                .read_entry(host, host, ordinal, &wad.name, wad.toc.as_deref())
                .await;
        }
        let window = wad
            .dir
            .open_entry(host, host, ordinal, &wad.name, wad.toc.as_deref())
            .await?;
        let mut out = Out::default();
        out.0.extend(window.size().to_le_bytes());
        out.num(insert(
            &WINDOWS,
            Rc::new(View {
                source: Host(host.0),
                window: Cell::new(Some(window)),
            }),
        ));
        Ok(out.0)
    })
}

// 异步请求取消也必须把窗口还给原来的来源。多个条目各自保有游标和两块缓存。
struct Lease<'a>(&'a View, Option<Window>);

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.0.window.set(self.1.take());
    }
}

#[no_mangle]
pub extern "C" fn wad_read(id: u32, offset: u64, length: usize) -> i32 {
    start(async move {
        let view = get(&WINDOWS, id)?;
        let window = view.window.take().ok_or("该条目已有读取请求")?;
        let mut lease = Lease(&view, Some(window));
        let host = &view.source;
        lease
            .1
            .as_mut()
            .unwrap()
            .read(host, host, offset, length)
            .await
    })
}

#[no_mangle]
pub extern "C" fn drop_window(id: u32) {
    take(&WINDOWS, id);
}

#[no_mangle]
pub extern "C" fn drop_wad(id: u32) {
    take(&WADS, id);
}
