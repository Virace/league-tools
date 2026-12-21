//! WAD 绑定负责投影目录、保留流异常和交付 Python bytes。

use crate::codec::NativeCodec;
use crate::source::{ready, PySource};
use league_tools_core::wad::{path_hash, Directory, Entry, Header, StoredRange, Window};
use pyo3::exceptions::{PyEOFError, PyException, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyTuple};

pyo3::create_exception!(
    league_tools.formats.wad.parser,
    MalformedSubchunkError,
    PyException,
    "子块数据无效或解压失败。"
);

#[pyfunction]
fn wad_hash(path: &str) -> u64 {
    path_hash(path)
}

#[pyfunction]
fn wad_type(raw: u8) -> (u8, u8) {
    Entry::split_type(raw)
}

type Metadata = (u8, u8, u32, u64);

fn metadata(header: Header) -> Metadata {
    (header.major, header.minor, header.count, header.header_size)
}

#[pyfunction]
fn wad_header(reader: &Bound<'_, PyAny>) -> PyResult<Metadata> {
    let source = PySource::new(reader)?;
    source
        .run(Header::read(&source))?
        .map(metadata)
        .map_err(PyValueError::new_err)
}

fn error(chunked: bool, message: String) -> PyErr {
    if chunked {
        MalformedSubchunkError::new_err(message)
    } else {
        PyValueError::new_err(message)
    }
}

fn raw_bytes<'py>(
    read_at: &Bound<'py, PyAny>,
    range: StoredRange,
) -> PyResult<Bound<'py, PyBytes>> {
    // 未压缩的 WPK/BNK 直接返回宿主读取的 bytes，避免两次跨边界复制。
    let data = read_at
        .call1((range.offset, range.length))?
        .cast_into::<PyBytes>()?;
    let bytes = data.as_bytes();
    if bytes.len() != range.length {
        return Err(PyEOFError::new_err("WAD 数据截断"));
    }
    if range.checksum.is_some() {
        read_at
            .py()
            .detach(|| range.verify(bytes))
            .map_err(PyValueError::new_err)?;
    }
    Ok(data)
}

#[pyclass(frozen, module = "league_tools._native")]
pub struct WadDirectory(pub Directory);

impl WadDirectory {
    fn chunked(&self, ordinal: usize) -> bool {
        self.0.entry(ordinal).is_some_and(|e| e.kind == 4)
    }
}

#[pymethods]
impl WadDirectory {
    #[new]
    fn new(reader: &Bound<'_, PyAny>) -> PyResult<Self> {
        let source = PySource::new(reader)?;
        source
            .run(Directory::open(&source))?
            .map(Self)
            .map_err(PyValueError::new_err)
    }

    fn header(&self) -> Metadata {
        metadata(self.0.header)
    }

    fn entry<'py>(&self, ordinal: usize, class: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let entry = self
            .0
            .entry(ordinal)
            .ok_or_else(|| PyValueError::new_err("WAD 条目序号越界"))?;
        class.call1((
            entry.path_hash,
            entry.offset,
            entry.compressed_size,
            entry.size,
            entry.kind,
            entry.duplicate,
            entry.first_subchunk_index,
            entry.checksum,
            ordinal,
            entry.subchunk_count,
        ))
    }

    fn entries<'py>(
        &self,
        selected: &Bound<'py, PyDict>,
        class: &Bound<'py, PyAny>,
    ) -> PyResult<Vec<Bound<'py, PyAny>>> {
        let rows = 0..self.0.header.count as usize;
        if selected.is_empty() {
            return rows.map(|i| self.entry(i, class)).collect();
        }
        rows.map(|i| match selected.get_item(i)? {
            Some(item) => Ok(item),
            None => self.entry(i, class),
        })
        .collect()
    }

    /// 单次跨越绑定边界完成查询和按需投影。全量展开后则直接取原序号的记录。
    fn find_entries<'py>(
        &self,
        hash: u64,
        records: &Bound<'py, PyAny>,
        class: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let indices = self.0.indices(hash);
        let mut found = Vec::with_capacity(indices.len());
        for i in indices {
            let item = if let Ok(selected) = records.cast::<PyDict>() {
                if let Some(item) = selected.get_item(i)? {
                    item
                } else {
                    let item = self.entry(i, class)?;
                    selected.set_item(i, &item)?;
                    item
                }
            } else {
                records.get_item(i)?
            };
            found.push(item);
        }
        PyTuple::new(records.py(), found)
    }

    fn read_entry<'py>(
        &self,
        size: u64,
        read_at: &Bound<'py, PyAny>,
        ordinal: usize,
        name: &str,
        toc: Option<&[u8]>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        if let Some(range) = self
            .0
            .raw_entry(ordinal, size)
            .map_err(PyValueError::new_err)?
        {
            return raw_bytes(read_at, range);
        }
        let source = PySource::from_callback(size, read_at);
        let data = source
            .run(self.0.read_entry(&source, &NativeCodec, ordinal, name, toc))?
            .map_err(|message| error(self.chunked(ordinal), message))?;
        Ok(PyBytes::new(read_at.py(), &data))
    }

    fn open_entry(
        &self,
        size: u64,
        read_at: &Bound<'_, PyAny>,
        ordinal: usize,
        name: &str,
        toc: Option<&[u8]>,
    ) -> PyResult<WadWindow> {
        let source = PySource::from_callback(size, read_at);
        let chunked = self.chunked(ordinal);
        let window = source
            .run(self.0.open_entry(&source, &NativeCodec, ordinal, name, toc))?
            .map_err(|message| error(chunked, message))?;
        Ok(WadWindow {
            window,
            size,
            chunked,
        })
    }

    fn subchunk_toc<'py>(
        &self,
        size: u64,
        read_at: &Bound<'py, PyAny>,
        name: &str,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let source = PySource::from_callback(size, read_at);
        let data = source
            .run(self.0.subchunk_toc(&source, &NativeCodec, name))?
            .map_err(MalformedSubchunkError::new_err)?;
        Ok(PyBytes::new(read_at.py(), &data))
    }
}

#[pyclass(module = "league_tools._native")]
struct WadWindow {
    window: Window,
    size: u64,
    chunked: bool,
}

#[pymethods]
impl WadWindow {
    #[getter]
    fn size(&self) -> u64 {
        self.window.size()
    }

    fn read<'py>(
        &mut self,
        read_at: &Bound<'py, PyAny>,
        offset: u64,
        length: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        if let Some(range) = self
            .window
            .raw_range(offset, length)
            .map_err(PyValueError::new_err)?
        {
            return raw_bytes(read_at, range);
        }
        let source = PySource::from_callback(self.size, read_at);
        let data = source
            .run(self.window.read(&source, &NativeCodec, offset, length))?
            .map_err(|message| error(self.chunked, message))?;
        Ok(PyBytes::new(read_at.py(), &data))
    }
}

#[pyfunction]
fn wad_decode(row: &Bound<'_, PyAny>, stored: &[u8], toc: Option<&[u8]>) -> PyResult<Vec<u8>> {
    let entry = Entry {
        path_hash: row.getattr("path_hash")?.extract()?,
        offset: row.getattr("offset")?.extract()?,
        compressed_size: row.getattr("compressed_size")?.extract()?,
        size: row.getattr("size")?.extract()?,
        kind: row.getattr("type")?.extract()?,
        duplicate: row.getattr("duplicate")?.extract()?,
        subchunk_count: row.getattr("subchunk_count")?.extract()?,
        first_subchunk_index: row.getattr("first_subchunk_index")?.extract()?,
        checksum: row.getattr("sha256")?.extract()?,
    };
    ready(entry.decode(&NativeCodec, stored, toc))?
        .map_err(|message| error(entry.kind == 4, message))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add(
        "MalformedSubchunkError",
        m.py().get_type::<MalformedSubchunkError>(),
    )?;
    m.add_class::<WadDirectory>()?;
    m.add_class::<WadWindow>()?;
    m.add_function(wrap_pyfunction!(wad_hash, m)?)?;
    m.add_function(wrap_pyfunction!(wad_type, m)?)?;
    m.add_function(wrap_pyfunction!(wad_header, m)?)?;
    m.add_function(wrap_pyfunction!(wad_decode, m)?)
}
