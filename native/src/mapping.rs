//! 仅生成事件简表。可编辑对象与逐条诊断由 Python 解析器和求解器负责。
use crate::model::{Action, Bank, Node};
use pyo3::prelude::*;
use std::collections::HashSet;

/// 只有 Play 明确指向唯一的其他 Bank 时才切换来源。
fn target_bank(banks: &[&Bank], origin: usize, action: &Action) -> Option<usize> {
    if action.kind >> 8 != 4 || action.bank_id.unwrap_or(0) == 0 {
        return Some(origin);
    }
    let matches = |bank: &Bank| {
        bank.bank_id == action.bank_id
            && (action.bank_type.is_none() || bank.bank_type == action.bank_type)
    };
    if matches(banks[origin]) {
        return Some(origin);
    }
    let mut found = banks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| matches(b).then_some(i));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

fn collect(banks: &[&Bank], hashes: &[u32]) -> Vec<Vec<u32>> {
    let mut pending = Vec::new();
    let mut seen = HashSet::new();
    let mut rows = Vec::with_capacity(hashes.len());
    for hash in hashes {
        seen.clear();
        for (i, bank) in banks.iter().enumerate() {
            let Some(Node::Event(actions)) = bank.nodes.get(hash) else {
                continue;
            };
            for id in actions {
                let Some(Node::Action(action)) = bank.nodes.get(id) else {
                    continue;
                };
                if matches!(action.kind, 0x1901 | 0x1204) || action.target == 0 {
                    continue;
                }
                if let Some(owner) = target_bank(banks, i, action) {
                    pending.push((owner, action.target));
                }
            }
        }

        // 同一对象 ID 可能出现在多个 Bank 中。沿播放关系遍历，忽略纯结构分支。
        let mut ids = Vec::new();
        while let Some((owner, id)) = pending.pop() {
            if !seen.insert((owner, id)) {
                continue;
            }
            match banks[owner].nodes.get(&id) {
                Some(Node::Sound { source, .. }) if *source != 0 => ids.push(*source),
                Some(Node::Track(files)) => ids.extend(files.iter().copied().filter(|k| *k != 0)),
                Some(Node::Container {
                    playback, children, ..
                }) => {
                    for &child in playback.as_ref().unwrap_or(children) {
                        pending.push((owner, child));
                    }
                }
                _ => {}
            }
        }
        ids.sort_unstable();
        ids.dedup();
        rows.push(ids);
    }
    rows
}

#[pyfunction]
pub fn map_events(py: Python<'_>, banks: Vec<Py<Bank>>, hashes: Vec<u32>) -> Vec<Vec<u32>> {
    let refs: Vec<&Bank> = banks.iter().map(Py::get).collect();
    py.detach(|| collect(&refs, &hashes))
}
