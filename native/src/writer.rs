//! WAD 写入绑定。内存载荷保留 bytes 的引用，保存时直接借出，不逐项复制。

use crate::source::PySource;
use crate::wad::WadDirectory;
use league_tools_core::wad::Entry;
use league_tools_core::writer::{self, Builder, Error, Key, Payload};
use pyo3::exceptions::{PyKeyError, PyOverflowError, PyValueError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyBytes, PyDict, PyString};
use std::path::PathBuf;

fn exception(error: Error) -> PyErr {
    match error {
        Error::Io(err) => err.into(),
        Error::Invalid(detail) => PyValueError::new_err(detail),
        Error::Missing(missing) => PyKeyError::new_err(format!("替换目标不存在: {missing:?}")),
    }
}

fn payload(data: &Bound<'_, PyAny>) -> PyResult<Payload<PyBackedBytes>> {
    if data.is_instance_of::<PyBytes>() {
        Ok(Payload::Bytes(data.extract()?))
    } else {
        Ok(Payload::File(data.extract()?))
    }
}

#[pyclass(module = "league_tools._native")]
struct WadBuilder(Builder<PyBackedBytes>);

#[pymethods]
impl WadBuilder {
    #[new]
    fn new() -> Self {
        Self(Builder::default())
    }

    fn add(
        &mut self,
        hash: u64,
        data: &Bound<'_, PyAny>,
        hint: &str,
        compression: &str,
    ) -> PyResult<bool> {
        Ok(self.0.add(hash, payload(data)?, hint, compression))
    }

    fn save(&self, py: Python<'_>, output: PathBuf) -> PyResult<()> {
        py.detach(|| self.0.save(&output)).map_err(exception)
    }

    fn to_bytes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let data = py.detach(|| self.0.to_bytes()).map_err(exception)?;
        Ok(PyBytes::new(py, &data))
    }
}

#[pyfunction]
fn wad_rebuild(
    size: u64,
    read_at: &Bound<'_, PyAny>,
    directory: &WadDirectory,
    replacements: &Bound<'_, PyDict>,
    output: PathBuf,
    strict: bool,
    overwrite: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<String>> {
    let mut items = Vec::with_capacity(replacements.len());
    for (key, data) in replacements.iter() {
        let target = if key.is_instance_of::<PyString>() {
            Key::Path(key.extract()?)
        } else {
            match key.extract() {
                Ok(hash) => Key::Hash(hash),
                Err(error) if error.is_instance_of::<PyOverflowError>(key.py()) => {
                    Key::OutOfRange(key.str()?.extract()?)
                }
                Err(error) => return Err(error),
            }
        };
        items.push((target, payload(&data)?));
    }
    let source = PySource::from_callback(size, read_at);
    let (pending, missing) = source
        .run(writer::rebuild(
            &source,
            &directory.0,
            items,
            &output,
            strict,
        ))?
        .map_err(exception)?;
    if let Some(wad) = overwrite {
        // Windows 不允许替换仍在读取的源。提交失败也要让调用方继续读取原包。
        wad.call_method0("close")?;
    }
    // 写入大文件时，磁盘同步不应阻塞其他 Python 线程。
    let result = read_at.py().detach(|| pending.commit());
    if let Some(wad) = overwrite {
        wad.call_method1("_reopen", (output,))?;
    }
    result?;
    Ok(missing)
}

type Row = (u64, u64, u32, u32, u8, u8, u32, u64);

#[pyfunction]
fn wad_pack_entry<'py>(py: Python<'py>, row: Row) -> PyResult<Bound<'py, PyBytes>> {
    let (path_hash, offset, compressed_size, size, kind, subchunk_count, index, checksum) = row;
    let bytes = writer::pack_entry(&Entry {
        path_hash,
        offset,
        compressed_size,
        size,
        kind,
        duplicate: false,
        subchunk_count,
        first_subchunk_index: Some(index),
        checksum: Some(checksum),
    })
    .map_err(exception)?;
    Ok(PyBytes::new(py, &bytes))
}

#[pyfunction]
fn wad_checksum(py: Python<'_>, stored: &[u8]) -> u64 {
    py.detach(|| writer::entry_checksum(stored))
}

#[pyfunction]
fn wad_compress<'py>(
    py: Python<'py>,
    data: &[u8],
    hint: &str,
    compression: &str,
) -> PyResult<(Bound<'py, PyBytes>, u8)> {
    let (stored, kind) = py
        .detach(|| writer::compress_for_store(data, hint, compression))
        .map_err(exception)?;
    Ok((PyBytes::new(py, &stored), kind))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<WadBuilder>()?;
    m.add_function(wrap_pyfunction!(wad_rebuild, m)?)?;
    m.add_function(wrap_pyfunction!(wad_pack_entry, m)?)?;
    m.add_function(wrap_pyfunction!(wad_checksum, m)?)?;
    m.add_function(wrap_pyfunction!(wad_compress, m)?)
}
