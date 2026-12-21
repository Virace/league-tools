//! WAD 绑定负责投影目录、保留流异常和交付 Python bytes。

use crate::codec::NativeCodec;
use crate::source::{ready, PySource};
use league_tools_core::source::Source;
use league_tools_core::wad::{path_hash, Change, Directory, Entry, Header, StoredRange, Window};
use pyo3::exceptions::{PyEOFError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyTuple};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;

pyo3::create_exception!(
    league_tools.formats.wad.parser,
    WADFormatError,
    crate::FormatError,
    "WAD 目录、条目、校验或解压失败。"
);

pyo3::create_exception!(
    league_tools.formats.wad.parser,
    MalformedSubchunkError,
    WADFormatError,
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
        .map_err(WADFormatError::new_err)
}

fn error(chunked: bool, message: String) -> PyErr {
    if chunked {
        MalformedSubchunkError::new_err(message)
    } else {
        WADFormatError::new_err(message)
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
            .map_err(WADFormatError::new_err)?;
    }
    Ok(data)
}

/// 同一次同步调用内借用文件。嵌套目录用窗口校验每个区间，并记录相对游标。
pub(crate) struct FileSource<'a> {
    reader: RefCell<&'a mut WadFile>,
    window: Option<&'a Window>,
    position: Cell<u64>,
    error: RefCell<Option<PyErr>>,
}

impl<'a> FileSource<'a> {
    pub(crate) fn new(file: &'a mut WadFile, view: Option<&'a WadWindow>) -> Self {
        Self {
            reader: RefCell::new(file),
            window: view.map(|v| &v.window),
            position: Cell::new(0),
            error: RefCell::default(),
        }
    }

    pub(crate) fn finish<T>(&self, result: T) -> PyResult<(T, u64)> {
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok((result, self.position.get())),
        }
    }

    fn bytes(&self, offset: u64, length: usize) -> PyResult<Vec<u8>> {
        let range = match self.window {
            Some(window) => Some(
                window
                    .raw_range(offset, length)
                    .map_err(PyValueError::new_err)?
                    .ok_or_else(|| PyValueError::new_err("需要未压缩的 WAD 窗口"))?,
            ),
            None => None,
        };
        let mut bytes = vec![0; length];
        let start = range.as_ref().map_or(offset, |r| r.offset);
        self.reader
            .borrow_mut()
            .read(start, &mut bytes)
            .map_err(read_error)?;
        if let Some(range) = range {
            range.verify(&bytes).map_err(WADFormatError::new_err)?;
        }
        self.position.set(offset + length as u64);
        Ok(bytes)
    }
}

impl Source for FileSource<'_> {
    fn size(&self) -> u64 {
        self.window
            .map_or_else(|| self.reader.borrow().end, Window::size)
    }

    async fn read_at(&self, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        if self.error.borrow().is_some() {
            return Err("数据源已失效".into());
        }
        self.bytes(offset, length).map_err(|err| {
            self.error.replace(Some(err));
            format!("读取 WAD 区间失败 @ {offset}")
        })
    }
}

fn read_error(err: io::Error) -> PyErr {
    match err.kind() {
        io::ErrorKind::UnexpectedEof => PyEOFError::new_err("WAD 数据截断"),
        _ => err.into(),
    }
}

/// 文件和目录始终来自同一次打开。后续随机读取与关闭由 WAD 的读取锁串行化。
#[pyclass(module = "league_tools._native")]
pub(crate) struct WadFile {
    reader: Option<BufReader<File>>,
    position: Option<u64>,
    #[pyo3(get)]
    requested_bytes: u64,
    #[pyo3(get)]
    end: u64,
}

impl WadFile {
    fn read(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
        let reader = self
            .reader
            .as_mut()
            .ok_or_else(|| io::Error::other("WAD 已关闭"))?;
        self.requested_bytes = self.requested_bytes.saturating_add(bytes.len() as u64);
        // 目录和嵌套 WPK 都会连续读几个小字段。读失败后下一次必须重新定位。
        match self.position.take() {
            Some(pos) if offset == pos => {}
            Some(pos) if offset > pos && offset - pos <= reader.buffer().len() as u64 => {
                reader.consume((offset - pos) as usize);
            }
            _ => {
                reader.seek(SeekFrom::Start(offset))?;
            }
        }
        reader.read_exact(bytes)?;
        self.position = Some(offset + bytes.len() as u64);
        Ok(())
    }
}

#[pymethods]
impl WadFile {
    /// 仅在持有 WAD 锁时调用。Windows 的 CRT 描述符接管副本，不能交出原句柄。
    fn fstat(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let file = self
            .reader
            .as_ref()
            .ok_or_else(|| PyValueError::new_err("WAD 已关闭"))?
            .get_ref();
        let os = py.import("os")?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            Ok(os.call_method1("fstat", (file.as_raw_fd(),))?.unbind())
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::{AsRawHandle, IntoRawHandle};
            let copy = file.try_clone()?;
            let fd = py
                .import("msvcrt")?
                .call_method1("open_osfhandle", (copy.as_raw_handle() as usize, 0))?;
            let _ = copy.into_raw_handle();
            let result = os.call_method1("fstat", (&fd,));
            os.call_method1("close", (fd,))?;
            Ok(result?.unbind())
        }
    }

    fn read_at<'py>(
        &mut self,
        py: Python<'py>,
        offset: u64,
        length: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        if offset > self.end || length as u64 > self.end - offset || length > isize::MAX as usize {
            return Err(PyValueError::new_err("WAD 数据越界"));
        }
        PyBytes::new_with(py, length, |buf| {
            py.detach(|| self.read(offset, buf)).map_err(read_error)
        })
    }

    fn close(&mut self, py: Python<'_>) {
        let reader = self.reader.take();
        py.detach(|| drop(reader));
    }
}

#[pyclass(frozen, module = "league_tools._native")]
pub struct WadDirectory(pub Directory);

impl WadDirectory {
    fn chunked(&self, ordinal: usize) -> bool {
        self.0.entry(ordinal).is_some_and(|e| e.kind == 4)
    }

    fn signatures<'py>(
        &self,
        indices: Vec<usize>,
        class: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let mut items = Vec::with_capacity(indices.len());
        for i in indices {
            let row = self.0.entry(i).unwrap().signature();
            items.push(class.call1((
                row.path_hash,
                row.size,
                row.compressed_size,
                row.kind,
                row.subchunk_count,
                row.duplicate,
                row.checksum,
            ))?);
        }
        PyTuple::new(class.py(), items)
    }
}

#[pymethods]
impl WadDirectory {
    #[staticmethod]
    fn open_path(py: Python<'_>, path: PathBuf) -> PyResult<(WadFile, Self)> {
        py.detach(|| {
            let mut options = File::options();
            options.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                // 沿用 Python open 的共享方式，避免旧句柄的内容被回写到已换版的路径。
                const FILE_SHARE_READ: u32 = 1;
                const FILE_SHARE_WRITE: u32 = 2;
                options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
            }
            let mut file = options.open(path)?;
            let end = file.seek(SeekFrom::End(0))?;
            let mut reader = WadFile {
                reader: Some(BufReader::with_capacity(16 * 1024, file)),
                end,
                position: Some(end),
                requested_bytes: 0,
            };
            let source = FileSource::new(&mut reader, None);
            let (result, _) = source.finish(ready(Directory::open(&source))?)?;
            let directory = result.map_err(WADFormatError::new_err)?;
            Ok((reader, Self(directory)))
        })
    }

    #[new]
    fn new(reader: &Bound<'_, PyAny>) -> PyResult<Self> {
        let source = PySource::new(reader)?;
        source
            .run(Directory::open(&source))?
            .map(Self)
            .map_err(WADFormatError::new_err)
    }

    fn header(&self) -> Metadata {
        metadata(self.0.header)
    }

    fn snapshot(&self) -> Self {
        Self(self.0.snapshot())
    }

    fn diff<'py>(
        &self,
        other: &Self,
        focus: HashSet<u64>,
        signature: &Bound<'py, PyAny>,
        group: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let py = group.py();
        let groups = py.detach(|| {
            let mut groups = Vec::new();
            self.0.diff(&other.0, |hash, change, old, new| {
                if focus.is_empty() || focus.contains(&hash) {
                    let status = match change {
                        Change::Added => "added",
                        Change::Removed => "removed",
                        Change::Changed => "changed",
                        Change::Unchanged => "unchanged",
                    };
                    groups.push((hash, status, old.to_vec(), new.to_vec()));
                }
            });
            groups
        });
        // 只投影选中组的签名，避免为两侧的每条记录先构造完整 Python 条目。
        let mut result = Vec::with_capacity(groups.len());
        for (hash, status, old, new) in groups {
            result.push(group.call1((
                hash,
                status,
                self.signatures(old, signature)?,
                other.signatures(new, signature)?,
            ))?);
        }
        PyTuple::new(py, result)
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
            .map_err(WADFormatError::new_err)?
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
pub(crate) struct WadWindow {
    window: Window,
    size: u64,
    chunked: bool,
}

#[pymethods]
impl WadWindow {
    #[getter]
    fn is_raw(&self) -> bool {
        self.window.is_raw()
    }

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
    m.add("WADFormatError", m.py().get_type::<WADFormatError>())?;
    m.add(
        "MalformedSubchunkError",
        m.py().get_type::<MalformedSubchunkError>(),
    )?;
    m.add_class::<WadDirectory>()?;
    m.add_class::<WadFile>()?;
    m.add_class::<WadWindow>()?;
    m.add_function(wrap_pyfunction!(wad_hash, m)?)?;
    m.add_function(wrap_pyfunction!(wad_type, m)?)?;
    m.add_function(wrap_pyfunction!(wad_header, m)?)?;
    m.add_function(wrap_pyfunction!(wad_decode, m)?)
}
