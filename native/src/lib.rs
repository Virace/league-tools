//! 只处理调用方提供的内存数据，文件所有权与格式诊断留在 Python。
use pyo3::prelude::*;

mod archive;
mod bridge;
mod hash;
mod mapping;
mod model;
mod parse;

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    archive::register(m)?;
    bridge::register(m)?;
    hash::register(m)?;
    m.add_function(wrap_pyfunction!(mapping::map_events, m)?)?;
    Ok(())
}
