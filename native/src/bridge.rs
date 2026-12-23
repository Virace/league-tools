//! HIRC 图由 Rust 持有。Python 只在用户查看某一类对象时生成对应的数据类。
use crate::source::{ready, PySource};
use league_tools_core::{
    bnk,
    model::{Action, Bank, Node},
};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use std::sync::OnceLock;

#[pyclass(frozen, name = "Bank", module = "league_tools._native")]
pub struct PyBank {
    pub bank: Bank,
    index: OnceLock<[Vec<u32>; 14]>,
}

impl From<Bank> for PyBank {
    fn from(bank: Bank) -> Self {
        Self {
            bank,
            index: OnceLock::new(),
        }
    }
}

impl PyBank {
    fn tables(&self) -> &[Vec<u32>; 14] {
        self.index.get_or_init(|| {
            let mut tables: [Vec<u32>; 14] = Default::default();
            for &id in &self.bank.order {
                let index = match &self.bank.nodes[&id] {
                    Node::Sound { .. } => 2,
                    Node::Action(_) => 3,
                    Node::Event(_) => 4,
                    Node::Container { kind, .. } => *kind as usize,
                    Node::Track(_) => 11,
                    Node::Unknown(_) => 0,
                };
                tables[index].push(id);
            }
            tables
        })
    }
}

pub fn action<'py>(class: &Bound<'py, PyAny>, id: u32, a: &Action) -> PyResult<Bound<'py, PyAny>> {
    class.call1((
        id,
        a.kind,
        a.target,
        a.switch_group,
        a.switch_state,
        a.state_group,
        a.state,
        a.bank_id,
        a.bank_type,
    ))
}

#[pymethods]
impl PyBank {
    fn metadata(&self) -> (Option<u32>, Option<u32>, Option<u32>, u32) {
        (
            self.bank.version,
            self.bank.bank_id,
            self.bank.bank_type,
            self.bank.restored_crlf,
        )
    }

    fn prefetch_sounds(&self) -> Vec<(u32, u32, u8)> {
        self.bank.prefetch_sounds().collect()
    }

    fn counts(&self) -> [usize; 14] {
        self.tables().each_ref().map(Vec::len)
    }

    fn project<'py>(
        &self,
        py: Python<'py>,
        kind: usize,
        class: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let ids = self
            .tables()
            .get(kind)
            .ok_or_else(|| PyValueError::new_err("未知对象表"))?;
        let values = PyDict::new(py);
        for &id in ids {
            let row = match &self.bank.nodes[&id] {
                Node::Unknown(t) => {
                    values.set_item(id, *t)?;
                    continue;
                }
                Node::Sound {
                    source,
                    stream,
                    silent,
                } => class.call1((id, *source, *stream, *silent))?,
                Node::Event(ids) | Node::Track(ids) => class.call1((id, ids))?,
                Node::Action(a) => action(class, id, a)?,
                Node::Container {
                    parent,
                    children,
                    playback,
                    transitions,
                    ..
                } => {
                    if matches!(kind, 12 | 13) {
                        class.call1((
                            id,
                            *parent,
                            children,
                            playback.as_ref(),
                            PyTuple::new(py, transitions)?,
                        ))?
                    } else {
                        class.call1((id, *parent, children))?
                    }
                }
            };
            values.set_item(id, row)?;
        }
        Ok(values)
    }
}

fn hirc_error(py: Python<'_>, name: &str, detail: String) -> PyErr {
    crate::bnk::format_error(
        py,
        "league_tools.formats.bnk.native_hirc",
        "HIRCFormatError",
        format!("{name}: {detail}"),
    )
}

#[pyfunction]
fn read_bank(reader: &Bound<'_, PyAny>, name: &str) -> PyResult<PyBank> {
    let source = PySource::new(reader)?;
    source
        .run(bnk::read_bank(&source))?
        .map(PyBank::from)
        .map_err(|e| hirc_error(reader.py(), name, e))
}

#[pyfunction]
fn bank_from_bytes(py: Python<'_>, data: &[u8], name: &str) -> PyResult<PyBank> {
    py.detach(|| ready(bnk::read_bank(&data)))?
        .map(PyBank::from)
        .map_err(|e| hirc_error(py, name, e))
}

// 仅用于调用方手工构造的 NativeBank。读取过文件的图始终使用原始 Rust 句柄。
fn from_projection(kind: u8, obj: &Bound<'_, PyAny>) -> PyResult<Node> {
    let number = |field: &str| -> PyResult<Option<u32>> {
        if obj.hasattr(field)? {
            obj.getattr(field)?.extract()
        } else {
            Ok(None)
        }
    };
    Ok(match kind {
        0 => Node::Unknown(obj.extract()?),
        2 => Node::Sound {
            source: obj.getattr("source_id")?.extract()?,
            stream: number("stream_type")?.unwrap_or_default().try_into()?,
            silent: obj.hasattr("is_silence")? && obj.getattr("is_silence")?.extract()?,
        },
        3 => Node::Action(Action {
            kind: obj.getattr("action_type")?.extract()?,
            target: number("id_ext")?.unwrap_or_default(),
            switch_group: number("switch_group_id")?,
            switch_state: number("switch_state_id")?,
            state_group: number("state_group_id")?,
            state: number("target_state_id")?,
            bank_id: number("bank_id")?,
            bank_type: number("bank_type")?,
        }),
        4 => Node::Event(obj.getattr("event_ids")?.extract()?),
        11 => Node::Track(obj.getattr("file_ids")?.extract()?),
        5 | 6 | 9 | 10 | 12 | 13 => Node::Container {
            kind,
            parent: number("direct_parent_id")?.unwrap_or_default(),
            children: obj.getattr("child_ids")?.extract()?,
            playback: if obj.hasattr("playback_ids")? {
                obj.getattr("playback_ids")?.extract()?
            } else {
                None
            },
            transitions: if obj.hasattr("transition_ids")? {
                obj.getattr("transition_ids")?.extract()?
            } else {
                vec![]
            },
        },
        _ => return Err(PyValueError::new_err("未知对象表")),
    })
}

#[pyfunction]
fn import_bank(
    version: Option<u32>,
    bank_id: Option<u32>,
    bank_type: Option<u32>,
    tables: Vec<(u8, Bound<'_, PyDict>)>,
) -> PyResult<PyBank> {
    let mut bank = Bank {
        version,
        bank_id,
        bank_type,
        ..Bank::default()
    };
    for (kind, table) in tables {
        for (id, obj) in table.iter() {
            let id = id.extract()?;
            if bank
                .nodes
                .insert(id, from_projection(kind, &obj)?)
                .is_some()
            {
                return Err(PyValueError::new_err(format!("Bank 内对象 ID 重复 {id}")));
            }
            bank.order.push(id);
        }
    }
    Ok(bank.into())
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyBank>()?;
    m.add_function(wrap_pyfunction!(bank_from_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(read_bank, m)?)?;
    m.add_function(wrap_pyfunction!(import_bank, m)?)
}
