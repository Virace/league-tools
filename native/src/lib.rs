//! CPython 绑定。格式和求解规则由 league-tools-core 和 league-tools-media 实现。
use pyo3::prelude::*;

mod bin;
mod bnk;
mod bridge;
mod codec;
mod hash;
mod mapping;
mod source;
mod wad;
mod wpk;
mod writer;

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    bin::register(m)?;
    bnk::register(m)?;
    bridge::register(m)?;
    hash::register(m)?;
    mapping::register(m)?;
    wad::register(m)?;
    wpk::register(m)?;
    writer::register(m)
}
