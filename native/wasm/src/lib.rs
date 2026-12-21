//! 无 JS 运行时依赖。每次导出调用同步完成或交回明确的读取/解压请求。
#![cfg_attr(
    all(
        target_arch = "wasm32",
        not(target_feature = "atomics"),
        not(feature = "archives")
    ),
    no_std
)]

extern crate alloc;

// 纯 BIN / WEM 的输入错误从正常结果通道返回。内部 panic 与其余 Web 入口一样中止调用。
#[cfg(all(
    target_arch = "wasm32",
    not(target_feature = "atomics"),
    not(feature = "archives")
))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    core::arch::wasm32::unreachable()
}

mod abi;
#[cfg(feature = "bin")]
mod bin;
#[cfg(feature = "graph")]
mod events;
#[cfg(any(feature = "wpk", feature = "bnk"))]
mod media;
#[cfg(feature = "wad")]
mod wad;
#[cfg(feature = "wem")]
mod wem;
