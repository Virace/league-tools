//! 批量映射和详细查询共用 Rust 图。这里仅把 Bank 序号与 Python 来源名互换。
use crate::bridge::{action, PyBank};
use league_tools_core::{model::Bank, resolver};
use pyo3::exceptions::PyOverflowError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};
use pyo3::{intern, IntoPyObjectExt};

fn refs(banks: &[Py<PyBank>]) -> Vec<&Bank> {
    banks.iter().map(|bank| &bank.get().bank).collect()
}

/// 一次跨越绑定完成两张表。命名事件直接借用 Python 字符串，仅访问过 BIN.data 时使用编辑后的哈希。
#[pyfunction]
fn map_named<'py>(
    py: Python<'py>,
    banks: Vec<Py<PyBank>>,
    events: &Bound<'py, PyAny>,
    paired: bool,
) -> PyResult<(Bound<'py, PyDict>, Bound<'py, PyDict>)> {
    let mut names = Vec::new();
    let mut hashes = Vec::new();
    for item in events.try_iter()? {
        let item = item?;
        let (name, hash) = if paired {
            let pair = item.cast::<PyTuple>()?;
            match pair.get_item(1)?.extract::<u32>() {
                Ok(key) => (pair.get_item(0)?, key),
                Err(err) if err.is_instance_of::<PyOverflowError>(py) => continue,
                Err(err) => return Err(err),
            }
        } else {
            let key = crate::hash::fnv_32(item.extract::<&str>()?)?;
            (item, key)
        };
        names.push(name);
        hashes.push(hash);
    }
    let pairs = names
        .iter()
        .zip(hashes)
        .map(|(name, id)| Ok((name.extract::<&str>()?, id)))
        .collect::<PyResult<Vec<_>>>()?;
    let banks = refs(&banks);
    let result = py.detach(|| resolver::map_named(&banks, &pairs));
    let forward = PyDict::new(py);
    let reverse = PyDict::new(py);
    for (index, ids) in result.forward {
        forward.set_item(&names[index], ids)?;
    }
    for (id, indices) in result.reverse {
        reverse.set_item(id, PyList::new(py, indices.into_iter().map(|i| &names[i]))?)?;
    }
    Ok((forward, reverse))
}

#[pyfunction]
fn map_events(
    py: Python<'_>,
    banks: Vec<Py<PyBank>>,
    hashes: &Bound<'_, PyAny>,
) -> PyResult<Vec<Option<Vec<u32>>>> {
    let banks = refs(&banks);
    match hashes.extract::<Vec<u32>>() {
        Ok(keys) => return Ok(py.detach(|| resolver::map_events(&banks, &keys))),
        Err(err) if err.is_instance_of::<PyOverflowError>(py) => {}
        Err(err) => return Err(err),
    }

    // 仅调用方改过的 StringHash 可能超出 u32。保留原行，不截断成另一个真实事件。
    let mut rows = Vec::new();
    let mut keys = Vec::new();
    let mut indices = Vec::new();
    for (index, value) in hashes.try_iter()?.enumerate() {
        rows.push(None);
        match value?.extract::<u32>() {
            Ok(key) => {
                keys.push(key);
                indices.push(index);
            }
            Err(err) if err.is_instance_of::<PyOverflowError>(py) => {}
            Err(err) => return Err(err),
        }
    }
    let mapped = py.detach(|| resolver::map_events(&banks, &keys));
    for (index, row) in indices.into_iter().zip(mapped) {
        rows[index] = row;
    }
    Ok(rows)
}

#[pyfunction]
fn referenced_ids(py: Python<'_>, banks: Vec<Py<PyBank>>, owner: usize, ids: Vec<u32>) -> Vec<u32> {
    let banks = refs(&banks);
    py.detach(|| resolver::referenced_ids(&banks, owner, &ids))
}

#[pyfunction]
fn resolve_single<'py>(
    bank: &PyBank,
    name: &Bound<'py, PyAny>,
    event_id: u32,
    explicit: bool,
    play_only: bool,
    result_type: &Bound<'py, PyAny>,
    action_type: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let result = name.py().detach(|| {
        resolver::resolve_event(&[&bank.bank], event_id, explicit.then_some(0), play_only)
    });
    project(result, &[name], result_type, action_type)
}

#[pyfunction]
fn resolve_event<'py>(
    py: Python<'py>,
    sources: Vec<(Bound<'py, PyAny>, Py<PyBank>)>,
    event_id: u32,
    bank: Option<Bound<'py, PyAny>>,
    play_only: bool,
    result_type: &Bound<'py, PyAny>,
    action_type: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut names = Vec::with_capacity(sources.len());
    let mut banks = Vec::with_capacity(sources.len());
    let mut selected = None;
    for (name, handle) in &sources {
        if let Some(key) = &bank {
            if name.eq(key)? {
                selected = Some(names.len());
            }
        }
        names.push(name);
        banks.push(&handle.get().bank);
    }
    if bank.is_some() && selected.is_none() {
        return result_type.call1((event_id, bank, "missing_event"));
    }
    let result = py.detach(|| resolver::resolve_event(&banks, event_id, selected, play_only));
    project(result, &names, result_type, action_type)
}

#[pyfunction]
fn resolve_playback<'py>(
    py: Python<'py>,
    sources: Vec<(Bound<'py, PyAny>, Py<PyBank>)>,
    event_id: u32,
    bank: Option<usize>,
    missing_media: Vec<u32>,
    result_type: &Bound<'py, PyAny>,
    action_type: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let (names, banks): (Vec<_>, Vec<_>) = sources
        .iter()
        .map(|(name, handle)| (name, &handle.get().bank))
        .unzip();
    if bank.is_some_and(|index| index >= banks.len()) {
        return Err(pyo3::exceptions::PyIndexError::new_err("Bank 序号越界"));
    }
    let result = py.detach(|| resolver::resolve_playback(&banks, event_id, bank, &missing_media));
    let mut companions = Vec::with_capacity(result.companions.len());
    for (index, ids) in result.companions {
        companions.push((names[index], PyTuple::new(py, ids)?));
    }
    let convert = |event| project(event, &names, result_type, action_type);
    (
        convert(result.resolution)?,
        result.play.map(convert).transpose()?,
        result.control_only,
        PyTuple::new(py, result.nested_events)?,
        PyTuple::new(py, result.unresolved_events)?,
        PyTuple::new(py, companions)?,
    )
        .into_bound_py_any(py)
}

/// 将求解结果直接投影为 EventResult。只共享不可变元组，动作仍按次创建。
fn project<'py>(
    result: resolver::EventResult,
    names: &[&Bound<'py, PyAny>],
    result_type: &Bound<'py, PyAny>,
    action_type: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = result_type.py();
    let selected = result.bank.map(|i| names[i]);
    if result.status == "missing_event" {
        return result_type.call1((result.event_id, selected, result.status));
    }
    let actions = match result.actions.as_slice() {
        [] => PyTuple::empty(py),
        [(id, obj)] => PyTuple::new(py, [action(action_type, *id, obj)?])?,
        values => {
            let items = values
                .iter()
                .map(|(id, obj)| action(action_type, *id, obj))
                .collect::<PyResult<Vec<_>>>()?;
            PyTuple::new(py, items)?
        }
    };
    let same = result.media_ids == result.referenced_ids;
    let media = PyTuple::new(py, result.media_ids)?;
    let referenced = if same {
        media.clone()
    } else {
        PyTuple::new(py, result.referenced_ids)?
    };
    let as_names = |indices: Vec<usize>| PyTuple::new(py, indices.into_iter().map(|i| names[i]));
    let owners = if names.len() == 1 && result.edge_banks.iter().all(|(_, end)| end.is_some()) {
        let pair = (names[0], names[0]).into_bound_py_any(py)?;
        PyTuple::new(py, std::iter::repeat_n(&pair, result.edge_banks.len()))?
    } else {
        let pairs = result
            .edge_banks
            .into_iter()
            .map(|(i, end)| (names[i], end.map(|j| names[j])));
        PyTuple::new(py, pairs)?
    };
    let mut ambiguous = Vec::new();
    for (id, choices) in result.ambiguous_banks {
        ambiguous.push((id, as_names(choices)?));
    }
    // 常见的边反复使用少数角色名，直接复用 Python 字符串。其他角色按核心原值输出。
    let edges = result.edges.into_iter().map(|(from, role, to)| {
        let name = match role {
            "action" => intern!(py, "action").clone(),
            "target" => intern!(py, "target").clone(),
            "child" => intern!(py, "child").clone(),
            "media" => intern!(py, "media").clone(),
            _ => PyString::new(py, role),
        };
        (from, name, to)
    });
    // 字段顺序与 Python 的 EventResult 构造函数相同，避免逐次建立关键字字典。
    result_type.call1(PyTuple::new(
        py,
        [
            result.event_id.into_bound_py_any(py)?,
            selected.into_bound_py_any(py)?,
            result.status.into_bound_py_any(py)?,
            actions.into_any(),
            media.into_any(),
            referenced.into_any(),
            PyTuple::new(py, result.structural_ids)?.into_any(),
            PyTuple::new(py, result.missing_ids)?.into_any(),
            PyTuple::new(py, result.unsupported_ids)?.into_any(),
            PyTuple::new(py, result.empty_ids)?.into_any(),
            PyTuple::new(py, edges)?.into_any(),
            as_names(result.sources)?.into_any(),
            owners.into_any(),
            PyTuple::new(py, ambiguous)?.into_any(),
            PyTuple::new(py, result.missing_banks)?.into_any(),
        ],
    )?)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(map_named, m)?)?;
    m.add_function(wrap_pyfunction!(map_events, m)?)?;
    m.add_function(wrap_pyfunction!(referenced_ids, m)?)?;
    m.add_function(wrap_pyfunction!(resolve_single, m)?)?;
    m.add_function(wrap_pyfunction!(resolve_playback, m)?)?;
    m.add_function(wrap_pyfunction!(resolve_event, m)?)
}
