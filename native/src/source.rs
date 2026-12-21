//! 把 Python 可定位流或带锁的区间回调接到共享核心。流仍由 Python 管理。
use league_tools_core::source::Source;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::{
    cell::{Cell, RefCell},
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

/// 同步绑定的每个宿主操作都应立即返回。不能忙等，也不能引入异步运行时。
pub fn ready<F: Future>(future: F) -> PyResult<F::Output> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Ok(value),
        Poll::Pending => Err(PyRuntimeError::new_err("同步数据源未完成区间请求")),
    }
}

enum Input<'py> {
    Stream(Bound<'py, PyAny>, Cell<Option<u64>>),
    Callback(Bound<'py, PyAny>),
}

pub struct PySource<'py> {
    input: Input<'py>,
    length: u64,
    error: RefCell<Option<PyErr>>,
}

impl<'py> PySource<'py> {
    pub fn new(reader: &Bound<'py, PyAny>) -> PyResult<Self> {
        Ok(Self {
            input: Input::Stream(reader.getattr("buffer")?, Cell::new(None)),
            length: reader.getattr("end")?.extract()?,
            error: RefCell::default(),
        })
    }

    pub fn from_callback(size: u64, read_at: &Bound<'py, PyAny>) -> Self {
        Self {
            input: Input::Callback(read_at.clone()),
            length: size,
            error: RefCell::default(),
        }
    }

    pub fn run<F: Future>(&self, future: F) -> PyResult<F::Output> {
        let result = ready(future)?;
        // 宿主的 I/O 失败（包括版本变化）保留原异常及 traceback，不能被容错解析吞掉。
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(result),
        }
    }

    fn bytes(&self, offset: u64, length: usize) -> PyResult<Vec<u8>> {
        let data = match &self.input {
            Input::Callback(read) => read.call1((offset, length))?,
            Input::Stream(stream, position) => {
                // 一次同步解析独占该流。仅在上一段恰好读到本段起点时省略 seek。
                if position.take() != Some(offset) {
                    stream.call_method1("seek", (offset, 0))?;
                }
                stream.call_method1("read", (length,))?
            }
        };
        let bytes = if let Ok(bytes) = data.cast::<PyBytes>() {
            bytes.as_bytes().to_vec()
        } else {
            data.extract()?
        };
        if let Input::Stream(_, position) = &self.input {
            if bytes.len() == length {
                position.set(offset.checked_add(length as u64));
            }
        }
        Ok(bytes)
    }
}

impl Source for PySource<'_> {
    fn size(&self) -> u64 {
        self.length
    }

    async fn read_at(&self, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        if self.error.borrow().is_some() {
            return Err("数据源已失效".into());
        }
        self.bytes(offset, length).map_err(|err| {
            self.error.replace(Some(err));
            format!("区间读取失败 @ {offset}")
        })
    }
}
