//! WPK 目录、WEM 检查和按来源匹配。保留 Python 目录记录的身份和输入流的所有权。

use crate::source::{ready, PySource};
use crate::wad::{FileSource, WadFile, WadWindow};
use league_tools_core::wpk;
use league_tools_media as media;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};

#[pyclass(frozen, name = "WpkDirectory", module = "league_tools._native")]
struct PyDirectory(wpk::Directory);

fn project<'py>(
    dir: &wpk::Directory,
    row: &wpk::Record,
    ctor: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    ctor.call1((row.id, row.offset, row.length, dir.filename(row)))
}

#[pymethods]
impl PyDirectory {
    fn offsets<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, &self.0.offsets)
    }

    /// 已返回的对象可能还保存在调用方手里，全量展开时必须复用同一份记录。
    fn files<'py>(
        &self,
        selected: &Bound<'py, PyDict>,
        ctor: &Bound<'py, PyAny>,
    ) -> PyResult<Vec<Bound<'py, PyAny>>> {
        if selected.is_empty() {
            return self
                .0
                .files
                .iter()
                .map(|row| project(&self.0, row, ctor))
                .collect();
        }
        self.0
            .files
            .iter()
            .enumerate()
            .map(|(index, row)| match selected.get_item(index)? {
                Some(item) => Ok(item),
                None => project(&self.0, row, ctor),
            })
            .collect()
    }

    fn find_media<'py>(
        &self,
        id: u32,
        records: &Bound<'py, PyAny>,
        ctor: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let mut found = Vec::new();
        for index in self.0.media_indices(id) {
            let item = if let Ok(selected) = records.cast::<PyDict>() {
                if let Some(item) = selected.get_item(index)? {
                    item
                } else {
                    let item = project(&self.0, &self.0.files[index], ctor)?;
                    selected.set_item(index, &item)?;
                    item
                }
            } else {
                records.get_item(index)?
            };
            found.push(item);
        }
        PyTuple::new(records.py(), found)
    }
}

type PyResultSet = (
    PyDirectory,
    Option<u32>,
    Option<u32>,
    Vec<(u64, String, bool)>,
);

#[pyfunction]
fn wpk_directory(reader: &Bound<'_, PyAny>, strict: bool) -> PyResult<PyResultSet> {
    let source = PySource::new(reader)?;
    Ok(project_directory(source.run(wpk::parse(&source, strict))?))
}

/// 已持有本地 WAD 的读取锁，连续读取目录时无需逐次返回 Python。
#[pyfunction]
fn wpk_from_window(
    py: Python<'_>,
    file: &mut WadFile,
    window: &WadWindow,
    strict: bool,
) -> PyResult<(PyResultSet, u64)> {
    let (result, position) = py.detach(|| {
        let source = FileSource::new(file, Some(window));
        source.finish(ready(wpk::parse(&source, strict))?)
    })?;
    Ok((project_directory(result), position))
}

fn project_directory(result: Result<wpk::Directory, wpk::Diagnostic>) -> PyResultSet {
    let mut directory = match result {
        Ok(dir) => dir,
        Err(issue) => {
            let mut dir = wpk::Directory::default();
            dir.diagnostics.push(issue);
            dir
        }
    };
    let version = directory.version;
    let count = directory.file_count;
    let issues = directory
        .diagnostics
        .drain(..)
        .map(|d| (d.offset, d.reason, d.header))
        .collect();
    (PyDirectory(directory), version, count, issues)
}

#[pyfunction]
fn wpk_read_length(size: u64, offset: u32, length: u32, limit: Option<u64>) -> PyResult<usize> {
    wpk::read_length(size, offset, length, limit).map_err(PyValueError::new_err)
}

#[pyfunction]
fn wem_size(header: &[u8]) -> Option<u64> {
    media::declared_size(header)
}

#[pyfunction]
fn wem_status(length: u64, declared: Option<u64>) -> &'static str {
    media::status(length, declared)
}

#[pyfunction]
fn compare_wem(fragment: &[u8], candidate: &[u8], size: u64) -> &'static str {
    media::compare_wem(fragment, candidate, size).as_str()
}

/// 通过公开的媒体目录协议借用 BNK 或 WPK。保留所有同号位置，不为长度不符的候选读正文。
#[pyfunction]
fn match_wem<'py>(
    media_id: u32,
    fragment: &[u8],
    archives: &Bound<'py, PyAny>,
    candidate_class: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyTuple>> {
    let py = archives.py();
    let Some(expected) = media::match_length(media_id, fragment) else {
        return Ok(PyTuple::empty(py));
    };
    let mut candidates = Vec::new();
    let kwargs = PyDict::new(py);
    for pair in archives.call_method0("items")?.try_iter()? {
        let pair = pair?;
        let name = pair.get_item(0)?;
        let archive = pair.get_item(1)?;
        for record in archive
            .call_method1("find_media", (media_id,))?
            .try_iter()?
        {
            let record = record?;
            let length = record.getattr("length")?.extract::<u64>()?;
            let comparison =
                if let Some(count) = media::candidate_prefix(fragment.len(), expected, length) {
                    kwargs.set_item("limit", count)?;
                    let data = archive.call_method("read_wem", (&record,), Some(&kwargs))?;
                    media::compare_wem(fragment, data.extract()?, length)
                } else {
                    media::Comparison::LengthMismatch
                };
            candidates.push(candidate_class.call1((&name, record, comparison.as_str()))?);
        }
    }
    PyTuple::new(py, candidates)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyDirectory>()?;
    m.add_function(wrap_pyfunction!(wpk_directory, m)?)?;
    m.add_function(wrap_pyfunction!(wpk_from_window, m)?)?;
    m.add_function(wrap_pyfunction!(wpk_read_length, m)?)?;
    m.add_function(wrap_pyfunction!(wem_size, m)?)?;
    m.add_function(wrap_pyfunction!(wem_status, m)?)?;
    m.add_function(wrap_pyfunction!(compare_wem, m)?)?;
    m.add_function(wrap_pyfunction!(match_wem, m)?)?;
    Ok(())
}
