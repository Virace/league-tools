use crate::model::{Bank, Node};
use league_tools_media::{is_prefetch_sound, Comparison};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};

#[pyfunction]
#[pyo3(signature=(data, version, bank_id=None, bank_type=None))]
fn decode(
    py: Python<'_>,
    data: &[u8],
    version: u32,
    bank_id: Option<u32>,
    bank_type: Option<u32>,
) -> PyResult<Bank> {
    let mut out = py
        .detach(|| crate::parse::parse(data, version))
        .map_err(PyValueError::new_err)?;
    out.bank_id = bank_id;
    out.bank_type = bank_type;
    Ok(out)
}

/// 只投影已完整解码的区块。类与字典按 HIRC 类型编号对应，未支持的类型写入 unknown_types。
#[pyfunction]
fn project(
    py: Python<'_>,
    bank: &Bank,
    dest: &Bound<'_, PyAny>,
    classes: Vec<Py<PyAny>>,
) -> PyResult<()> {
    const FIELDS: [&str; 14] = [
        "unknown_types",
        "unknown_types",
        "sounds",
        "event_actions",
        "events",
        "random_containers",
        "switch_containers",
        "unknown_types",
        "unknown_types",
        "layer_containers",
        "music_segments",
        "music_tracks",
        "music_switch_containers",
        "music_playlist_containers",
    ];
    if classes.len() != FIELDS.len() {
        return Err(PyValueError::new_err("缺少映射类"));
    }
    let mut tables = Vec::with_capacity(FIELDS.len());
    for field in FIELDS {
        tables.push(dest.getattr(field)?.cast_into::<PyDict>()?);
    }
    for &id in &bank.order {
        match &bank.nodes[&id] {
            Node::Sound { source, stream } => {
                tables[2].set_item(id, classes[2].bind(py).call1((id, *source, *stream))?)?
            }
            Node::Event(list) => tables[4].set_item(id, classes[4].bind(py).call1((id, list))?)?,
            Node::Track(ids) => tables[11].set_item(id, classes[11].bind(py).call1((id, ids))?)?,
            Node::Action(a) => tables[3].set_item(
                id,
                classes[3].bind(py).call1((
                    id,
                    a.kind,
                    a.target,
                    a.switch_group,
                    a.switch_state,
                    a.state_group,
                    a.state,
                    a.bank_id,
                    a.bank_type,
                ))?,
            )?,
            Node::Unknown(t) => tables[0].set_item(id, *t)?,
            Node::Container {
                kind,
                parent,
                children,
                playback,
                transitions,
            } => {
                let i = *kind as usize;
                let class = classes[i].bind(py);
                let obj = if i == 12 || i == 13 {
                    class.call1((
                        id,
                        *parent,
                        children,
                        playback.as_ref(),
                        PyTuple::new(py, transitions)?,
                    ))?
                } else {
                    class.call1((id, *parent, children))?
                };
                tables[i].set_item(id, obj)?;
            }
        }
    }
    Ok(())
}

#[pymethods]
impl Bank {
    fn ids(&self) -> &[u32] {
        &self.order
    }

    /// 只为主动查询声明的调用投影命中的 Sound，保留库内原序和同媒体的不同对象。
    fn prefetch_sounds(&self, version: u32) -> Vec<(u32, u32, u8)> {
        self.order
            .iter()
            .filter_map(|&id| match self.nodes[&id] {
                Node::Sound { source, stream } if is_prefetch_sound(version, stream, source) => {
                    Some((id, source, stream))
                }
                _ => None,
            })
            .collect()
    }
}

#[pyfunction]
fn wem_size(header: &[u8]) -> Option<u64> {
    league_tools_media::declared_size(header)
}

#[pyfunction]
fn compare_wem(fragment: &[u8], candidate: &[u8], size: u64) -> &'static str {
    match league_tools_media::compare_wem(fragment, candidate, size) {
        Comparison::Unknown => "unknown",
        Comparison::LengthMismatch => "length_mismatch",
        Comparison::Different => "different",
        Comparison::HashOnly => "hash_only",
        Comparison::Exact => "exact",
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Bank>()?;
    m.add_function(wrap_pyfunction!(wem_size, m)?)?;
    m.add_function(wrap_pyfunction!(compare_wem, m)?)?;
    m.add_function(wrap_pyfunction!(decode, m)?)?;
    m.add_function(wrap_pyfunction!(project, m)?)
}
