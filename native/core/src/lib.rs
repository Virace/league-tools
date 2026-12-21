//! Python 与 Web 共用的资源格式和音频求解。宿主只提供选定来源的字节。
#![cfg_attr(not(feature = "archives"), no_std)]

extern crate alloc;

pub use league_tools_media as media;

// 仅 Web 绑定启用可增长的紧凑分配器，共享内存目标保留标准分配器。
#[cfg(all(
    feature = "web-allocator",
    target_arch = "wasm32",
    not(target_feature = "atomics")
))]
pub mod web {
    #[global_allocator]
    static ALLOCATOR: talc::wasm::WasmDynamicTalc = talc::wasm::new_wasm_dynamic_allocator();

    pub use spin::Mutex;
}

pub mod bin;
#[cfg(feature = "archives")]
pub mod bnk;
pub mod hash;
#[cfg(feature = "archives")]
pub mod model;
#[cfg(feature = "archives")]
pub mod parse;
#[cfg(feature = "archives")]
pub mod resolver;
#[cfg(feature = "archives")]
pub mod source;
#[cfg(feature = "archives")]
pub mod wad;
#[cfg(feature = "archives")]
pub mod wpk;
#[cfg(feature = "writer")]
pub mod writer;
