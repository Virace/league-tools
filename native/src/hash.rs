//! 单条和批量事件名共用 BIN 解码时的哈希规则。
use league_tools_core::hash;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;

#[pyfunction]
pub fn fnv_32(name: &str) -> PyResult<u32> {
    hash::fnv_32(name).map_err(PyTypeError::new_err)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(fnv_32, m)?)
}
