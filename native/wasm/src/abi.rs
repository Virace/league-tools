//! 宿主与 Rust 之间只交换字节、标量和实例内句柄。不会把 Rust 指针当作对象 ID。
use std::cell::RefCell;

#[cfg(any(feature = "graph", feature = "wpk", feature = "bnk", feature = "wad"))]
mod task;
#[cfg(any(feature = "graph", feature = "wpk", feature = "bnk", feature = "wad"))]
pub use task::*;

pub type Result<T = Vec<u8>> = std::result::Result<T, String>;

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[no_mangle]
pub extern "C" fn input(length: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|v| {
        v.clear();
        if v.try_reserve_exact(length).is_err() {
            return std::ptr::null_mut();
        }
        v.resize(length, 0);
        v.as_mut_ptr()
    })
}

pub fn bytes() -> Vec<u8> {
    INPUT.take()
}

#[no_mangle]
pub extern "C" fn output() -> *const u8 {
    OUTPUT.with_borrow(|v| v.as_ptr())
}

#[no_mangle]
pub extern "C" fn length() -> usize {
    OUTPUT.with_borrow(Vec::len)
}

#[no_mangle]
pub extern "C" fn release_output() {
    OUTPUT.take();
}

pub fn finish(result: Result) -> i32 {
    match result {
        Ok(bytes) => {
            OUTPUT.set(bytes);
            0
        }
        Err(error) => {
            OUTPUT.set(error.into_bytes());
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
