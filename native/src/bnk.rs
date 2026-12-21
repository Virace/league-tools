//! BNK 只在边界构造 Python 记录。通常的 DATA 读取直接使用原始流返回的 bytes。

use crate::source::PySource;
use league_tools_core::bnk::{self, BnkError, Header, Media, MediaBank};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyTuple;

/// 仅转换核心返回的格式错误。PySource 保留的宿主异常先经 ? 原样返回。
pub(crate) fn format_error(py: Python<'_>, module: &str, class: &str, detail: String) -> PyErr {
    py.import(module)
        .and_then(|m| m.getattr(class))
        .and_then(|cls| cls.call1((detail,)))
        .map_or_else(|e| e, PyErr::from_value)
}

type HeaderFields = (
    u32,
    u32,
    u32,
    u32,
    Option<u32>,
    Option<u32>,
    Option<[u8; 16]>,
    u16,
    u8,
);

fn fields(header: &Header) -> HeaderFields {
    (
        header.version,
        header.bank_id,
        header.language_id,
        header.alt_values,
        header.project_id,
        header.bank_type,
        header.bank_hash,
        header.alignment(),
        u8::from(header.device_allocated()),
    )
}

fn files<'py>(
    entries: &[Media],
    record_class: &Bound<'py, PyAny>,
) -> PyResult<Vec<Bound<'py, PyAny>>> {
    entries
        .iter()
        .map(|file| record_class.call1((file.id, file.offset, file.length)))
        .collect()
}

#[pyclass(frozen, module = "league_tools._native")]
struct BnkDirectory(MediaBank);

#[pymethods]
impl BnkDirectory {
    #[getter]
    fn header(&self) -> HeaderFields {
        fields(&self.0.header)
    }

    #[getter]
    fn has_data(&self) -> bool {
        self.0.data_start.is_some()
    }

    #[getter]
    fn has_index(&self) -> bool {
        self.0.has_index
    }

    #[getter]
    fn restored_crlf(&self) -> u64 {
        self.0.restored_crlf
    }

    fn files<'py>(&self, record_class: &Bound<'py, PyAny>) -> PyResult<Vec<Bound<'py, PyAny>>> {
        files(&self.0.files, record_class)
    }

    fn issues<'py>(&self, issue_class: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
        let mut issues = Vec::with_capacity(self.0.recovery_issues.len());
        for issue in &self.0.recovery_issues {
            issues.push(issue_class.call1((
                issue.media_id,
                issue.offset,
                issue.source_offset,
                &issue.reason,
                issue.candidates,
            ))?);
        }
        PyTuple::new(issue_class.py(), issues)
    }

    fn plain_range(
        &self,
        id: u32,
        offset: u32,
        length: u32,
        limit: Option<usize>,
    ) -> PyResult<Option<(u64, usize)>> {
        self.0
            .plain_range(&Media { id, offset, length }, limit)
            .map_err(crate::FormatError::new_err)
    }

    fn recover(
        &self,
        reader: &Bound<'_, PyAny>,
        id: u32,
        offset: u32,
        length: u32,
        limit: Option<usize>,
    ) -> PyResult<Vec<u8>> {
        // 仅错位库需要按三元组反查，不给所有正常目录建立额外的 Python 下标表。
        let file = Media { id, offset, length };
        let index = self
            .0
            .files
            .iter()
            .position(|row| *row == file)
            .ok_or_else(|| PyValueError::new_err("媒体不在恢复目录中"))?;
        let source = PySource::new(reader)?;
        source
            .run(self.0.read_wem(&source, index, limit))?
            .map_err(|detail| {
                format_error(
                    reader.py(),
                    "league_tools.formats.bnk.parser",
                    "BNKFormatError",
                    detail.to_string(),
                )
            })
    }
}

#[pyfunction]
fn bnk_directory(reader: &Bound<'_, PyAny>) -> PyResult<BnkDirectory> {
    let source = PySource::new(reader)?;
    match source.run(bnk::read_media(&source))? {
        Ok(bank) => Ok(BnkDirectory(bank)),
        Err(error) => {
            // 仅在失败时查找公开的异常类，流本身的异常由 PySource 原样传出。
            let module = reader.py().import("league_tools.formats.bnk.parser")?;
            let exception = match error {
                BnkError::Section(name, reason) => {
                    module.getattr("BNKSectionError")?.call1((name, reason))?
                }
                BnkError::Header => module
                    .getattr("BNKHeaderError")?
                    .call1((error.to_string(),))?,
                BnkError::Version(_) => module
                    .getattr("BNKVersionError")?
                    .call1((error.to_string(),))?,
                BnkError::Format(message) => module.getattr("BNKFormatError")?.call1((message,))?,
            };
            Err(PyErr::from_value(exception))
        }
    }
}

#[pyfunction]
fn bnk_header(data: &[u8]) -> PyResult<HeaderFields> {
    Ok(fields(
        &bnk::parse_header(data).map_err(crate::FormatError::new_err)?,
    ))
}

#[pyfunction]
fn bnk_index<'py>(
    data: &[u8],
    record_class: &Bound<'py, PyAny>,
) -> PyResult<Vec<Bound<'py, PyAny>>> {
    files(
        &bnk::parse_index(data).map_err(PyValueError::new_err)?,
        record_class,
    )
}

#[pyfunction]
fn bnk_data(reader: &Bound<'_, PyAny>, id: u32, offset: u32, length: u32) -> PyResult<Vec<u8>> {
    let source = PySource::new(reader)?;
    source
        .run(Media { id, offset, length }.read_data(&source))?
        .map_err(|e| {
            format_error(
                reader.py(),
                "league_tools.formats.bnk.section.media_data",
                "DATAFormatError",
                e,
            )
        })
}

#[pyfunction]
fn bnk_hirc_125(reader: &Bound<'_, PyAny>, start: u64, size: u32) -> PyResult<(Vec<u8>, u32)> {
    let source = PySource::new(reader)?;
    source
        .run(bnk::read_hirc_125(&source, start, size))?
        .map_err(crate::FormatError::new_err)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("BNK_VERSIONS", bnk::VERSIONS)?;
    m.add_class::<BnkDirectory>()?;
    m.add_function(wrap_pyfunction!(bnk_directory, m)?)?;
    m.add_function(wrap_pyfunction!(bnk_header, m)?)?;
    m.add_function(wrap_pyfunction!(bnk_index, m)?)?;
    m.add_function(wrap_pyfunction!(bnk_data, m)?)?;
    m.add_function(wrap_pyfunction!(bnk_hirc_125, m)?)
}
