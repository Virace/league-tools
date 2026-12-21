//! 宿主与 Rust 之间只交换字节、标量和实例内句柄。不会把 Rust 指针当作对象 ID。
use alloc::{string::String, vec::Vec};

#[cfg(any(feature = "graph", feature = "wpk", feature = "bnk", feature = "wad"))]
mod task;
#[cfg(any(feature = "graph", feature = "wpk", feature = "bnk", feature = "wad"))]
pub use task::*;

pub type Result<T = Vec<u8>> = core::result::Result<T, String>;

struct Buffers {
    input: Vec<u8>,
    output: Vec<u8>,
}

const EMPTY: Buffers = Buffers {
    input: Vec::new(),
    output: Vec::new(),
};

// 同步导出仅在复制或交换字节时借用缓冲区，不在持锁期间调用宿主或轮询任务。
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
fn buffers<T>(f: impl FnOnce(&mut Buffers) -> T) -> T {
    use league_tools_core::web::Mutex;
    static BUFFERS: Mutex<Buffers> = Mutex::new(EMPTY);
    f(&mut BUFFERS.lock())
}

#[cfg(any(not(target_arch = "wasm32"), target_feature = "atomics"))]
fn buffers<T>(f: impl FnOnce(&mut Buffers) -> T) -> T {
    use std::cell::RefCell;
    thread_local! {
        static BUFFERS: RefCell<Buffers> = const { RefCell::new(EMPTY) };
    }
    BUFFERS.with_borrow_mut(f)
}

fn set_output(data: Vec<u8>) {
    buffers(|b| b.output = data);
}

#[no_mangle]
pub extern "C" fn input(length: usize) -> *mut u8 {
    buffers(|b| {
        let v = &mut b.input;
        v.clear();
        if v.try_reserve_exact(length).is_err() {
            return core::ptr::null_mut();
        }
        v.resize(length, 0);
        v.as_mut_ptr()
    })
}

pub fn bytes() -> Vec<u8> {
    buffers(|b| core::mem::take(&mut b.input))
}

#[no_mangle]
pub extern "C" fn output() -> *const u8 {
    buffers(|b| b.output.as_ptr())
}

#[no_mangle]
pub extern "C" fn length() -> usize {
    buffers(|b| b.output.len())
}

#[no_mangle]
pub extern "C" fn release_output() {
    set_output(Vec::new());
}

pub fn finish(result: Result) -> i32 {
    match result {
        Ok(bytes) => {
            set_output(bytes);
            0
        }
        Err(error) => {
            set_output(error.into_bytes());
            -1
        }
    }
}

/// 输出小端、定宽数字和长度前缀 UTF-8 字符串。可选值有单独的存在位。
#[derive(Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    pub fn num(&mut self, value: u32) {
        self.0.extend(value.to_le_bytes());
    }
    pub fn count(&mut self, value: usize) {
        self.num(value as u32);
    }
    #[cfg(any(feature = "graph", feature = "wpk", feature = "bnk", feature = "wad"))]
    pub fn opt(&mut self, value: Option<u32>) {
        self.0.push(value.is_some() as u8);
        if let Some(n) = value {
            self.num(n);
        }
    }
    #[cfg(any(
        feature = "bin",
        feature = "graph",
        feature = "wem",
        feature = "wpk",
        feature = "bnk"
    ))]
    pub fn text(&mut self, text: &str) {
        self.count(text.len());
        self.0.extend(text.as_bytes());
    }
}
