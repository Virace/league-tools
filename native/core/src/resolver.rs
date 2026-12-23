//! 在调用方明确提供的 Bank 内求解。批量简表和详细查询共用目标归属与媒体遍历。

use crate::model::{Action, Bank, Node};
use std::collections::HashSet;

/// Bank 下标对应调用者给定的顺序。edges 与 edge_banks 逐项对应，未决目标保留 None。
#[derive(Default)]
pub struct EventResult {
    pub event_id: u32,
    pub bank: Option<usize>,
    pub status: &'static str,
    pub actions: Vec<(u32, Action)>,
    pub media_ids: Vec<u32>,
    pub referenced_ids: Vec<u32>,
    pub structural_ids: Vec<u32>,
    pub missing_ids: Vec<u32>,
    pub unsupported_ids: Vec<u32>,
    pub empty_ids: Vec<u32>,
    pub edges: Vec<(u32, &'static str, u32)>,
    pub sources: Vec<usize>,
    pub edge_banks: Vec<(usize, Option<usize>)>,
    /// 未能匹配显式 Bank 身份的目标边下标、Bank ID 和类型。
    pub missing_banks: Vec<(usize, u32, Option<u32>)>,
    pub ambiguous_banks: Vec<(u32, Vec<usize>)>,
}

fn unique(ids: &mut Vec<u32>) {
    ids.sort_unstable();
    ids.dedup();
}

impl EventResult {
    fn link(&mut self, owner: usize, from: u32, role: &'static str, to: u32) {
        self.edges.push((from, role, to));
        self.edge_banks.push((owner, Some(owner)));
    }

    fn finish(&mut self) {
        unique(&mut self.missing_ids);
        unique(&mut self.unsupported_ids);
        unique(&mut self.empty_ids);
        unique(&mut self.structural_ids);
        self.structural_ids
            .retain(|id| self.referenced_ids.binary_search(id).is_err());

        if self.actions.iter().any(|(_, action)| !is_play(action)) {
            self.status = "unsupported";
            return;
        }
        self.media_ids.clone_from(&self.referenced_ids);
        let audible = !self.media_ids.is_empty();
        self.status = if !self.ambiguous_banks.is_empty() {
            "ambiguous"
        } else if !self.missing_ids.is_empty()
            || !self.unsupported_ids.is_empty()
            || (audible && !self.empty_ids.is_empty())
        {
            if audible {
                "partial"
            } else if !self.unsupported_ids.is_empty() {
                "unsupported"
            } else {
                "missing_target"
            }
        } else if audible {
            "complete"
        } else {
            "empty"
        };
    }
}

fn is_play(action: &Action) -> bool {
    action.kind >> 8 == 4
}

enum Target {
    State,
    Empty,
    Missing,
    Ambiguous(Vec<usize>),
    Bank(usize),
}

/// 仅 Play 的显式声明能跨库。当前库满足身份时直接使用，不能按对象 ID 猜测来源。
fn target(banks: &[&Bank], owner: usize, action: &Action) -> Target {
    if matches!(action.kind, 0x1901 | 0x1204) {
        return Target::State;
    }
    if action.target == 0 {
        return Target::Empty;
    }
    let matches = |bank: &Bank| {
        bank.bank_id == action.bank_id
            && (action.bank_type.is_none() || bank.bank_type == action.bank_type)
    };
    if !is_play(action) || action.bank_id.unwrap_or(0) == 0 || matches(banks[owner]) {
        return Target::Bank(owner);
    }
    let mut candidates = banks
        .iter()
        .enumerate()
        .filter_map(|(i, bank)| matches(bank).then_some(i));
    let Some(first) = candidates.next() else {
        return Target::Missing;
    };
    let Some(second) = candidates.next() else {
        return Target::Bank(first);
    };
    let mut all = vec![first, second];
    all.extend(candidates);
    Target::Ambiguous(all)
}

// 同一 ID 可出现在不同 Bank，也可能既是结构子项又是播放目标。
type Visit = (usize, u32, bool);

#[derive(Default)]
struct Traversal {
    pending: Vec<Visit>,
    // 两个阶段按顺序使用相同的「库、对象」集合，先区分进入和完成，再区分播放和结构。
    seen: [HashSet<(usize, u32)>; 2],
}

impl Traversal {
    /// 简表保留停止等动作引用的目标，不展开嵌套事件，也无需追踪边。
    fn references(&mut self, banks: &[&Bank], owner: usize, actions: &[u32]) {
        for id in actions {
            if let Some(Node::Action(action)) = banks[owner].nodes.get(id) {
                if let Target::Bank(bank) = target(banks, owner, action) {
                    self.pending.push((bank, action.target, false));
                }
            }
        }
    }

    /// 沿同库 PlayEvent 深度优先展开。保留所有边，区分递归回边和已展开的共享子图。
    fn trace_actions<'a>(
        &mut self,
        banks: &[&'a Bank],
        owner: usize,
        mut actions: &'a [u32],
        play_only: bool,
        trace: &mut EventResult,
    ) {
        let source = banks[owner];
        let mut parent = trace.event_id;
        let mut stack = Vec::new();
        let [entered, done] = &mut self.seen;
        loop {
            let Some((&id, rest)) = actions.split_first() else {
                let Some(frame) = stack.pop() else { break };
                done.insert((owner, parent));
                (parent, actions) = frame;
                continue;
            };
            actions = rest;
            let Some(Node::Action(action)) = source.nodes.get(&id) else {
                trace.link(owner, parent, "action", id);
                trace.missing_ids.push(id);
                continue;
            };
            if play_only && !is_play(action) {
                if action.kind != 0x2103 {
                    continue;
                }
                trace.link(owner, parent, "action", id);
                let event = action.target;
                if !matches!(source.version, Some(134 | 145)) || event == 0 {
                    trace.unsupported_ids.push(id);
                    continue;
                }
                trace.link(owner, id, "event", event);
                if event == trace.event_id {
                    trace.unsupported_ids.push(id);
                } else if let Some(Node::Event(nested)) = source.nodes.get(&event) {
                    if entered.insert((owner, event)) {
                        stack.push((parent, actions));
                        (parent, actions) = (event, nested);
                    } else if !done.contains(&(owner, event)) {
                        trace.unsupported_ids.push(id);
                    }
                } else {
                    trace.missing_ids.push(event);
                }
                continue;
            }

            trace.link(owner, parent, "action", id);
            trace.actions.push((id, action.clone()));
            if !is_play(action) {
                trace.unsupported_ids.push(id);
            }
            let destination = match target(banks, owner, action) {
                Target::State => continue,
                Target::Empty => {
                    trace.empty_ids.push(id);
                    continue;
                }
                Target::Missing => {
                    if let Some(bank) = action.bank_id {
                        trace
                            .missing_banks
                            .push((trace.edges.len(), bank, action.bank_type));
                    }
                    trace.missing_ids.push(action.target);
                    None
                }
                Target::Ambiguous(names) => {
                    trace.ambiguous_banks.push((id, names));
                    None
                }
                Target::Bank(bank) => {
                    if !trace.sources.contains(&bank) {
                        trace.sources.push(bank);
                    }
                    self.pending.push((bank, action.target, false));
                    Some(bank)
                }
            };
            trace.edges.push((id, "target", action.target));
            trace.edge_banks.push((owner, destination));
        }
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    fn collect(&mut self, banks: &[&Bank], trace: Option<&mut EventResult>) -> Vec<u32> {
        let mut media = Vec::new();
        self.collect_into(banks, trace, &mut media);
        unique(&mut media);
        media
    }

    // 原生包内联后简表无需检查追踪开关。Wasm 保留一份遍历代码以节省体积。
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    fn collect_into(
        &mut self,
        banks: &[&Bank],
        mut trace: Option<&mut EventResult>,
        media: &mut Vec<u32>,
    ) {
        for set in &mut self.seen {
            set.clear();
        }
        while let Some((owner, id, indirect)) = self.pending.pop() {
            let node = banks[owner].nodes.get(&id);
            // 简表最终会对媒体排序去重，单个 Sound 不展开任何子项，无需提前加入访问集。
            if (trace.is_some() || matches!(node, Some(Node::Container { .. } | Node::Track(_))))
                && !self.seen[usize::from(indirect)].insert((owner, id))
            {
                continue;
            }
            let files = match node {
                // 静音是已知的播放分支，和普通声音混用时也不构成缺失或空对象。
                Some(Node::Sound { silent: true, .. }) => continue,
                Some(Node::Sound { source, .. }) => std::slice::from_ref(source),
                Some(Node::Track(ids)) => ids.as_slice(),
                Some(Node::Container {
                    kind,
                    children,
                    playback,
                    transitions,
                    ..
                }) => {
                    let targets = playback.as_ref().unwrap_or(children);
                    if let Some(t) = trace.as_deref_mut() {
                        if !indirect && matches!(kind, 12 | 13) && playback.is_none() {
                            // 只有 Children 的旧投影仍保留简表中的引用，但缺少播放依据。
                            t.unsupported_ids.push(id);
                        }
                        if !indirect && targets.is_empty() {
                            t.empty_ids.push(id);
                        }
                        let role = if playback.is_some() {
                            let mut selected = targets.to_vec();
                            selected.sort_unstable();
                            for &child in children {
                                t.link(owner, id, "child", child);
                                if selected.binary_search(&child).is_err() {
                                    self.pending.push((owner, child, true));
                                }
                            }
                            for &transition in transitions {
                                t.link(owner, id, "transition", transition);
                            }
                            "playback"
                        } else {
                            "child"
                        };
                        for &child in targets {
                            t.link(owner, id, role, child);
                        }
                    }
                    self.pending
                        .extend(targets.iter().map(|&child| (owner, child, indirect)));
                    continue;
                }
                other => {
                    if let Some(t) = trace.as_deref_mut().filter(|_| !indirect) {
                        if matches!(other, Some(Node::Unknown(_))) {
                            t.unsupported_ids.push(id);
                        } else {
                            t.missing_ids.push(id);
                        }
                    }
                    continue;
                }
            };
            let mut empty = true;
            for &file in files {
                if file == 0 {
                    continue;
                }
                empty = false;
                if !indirect {
                    media.push(file);
                }
                if let Some(t) = trace.as_deref_mut() {
                    if indirect {
                        t.structural_ids.push(file);
                    }
                    t.link(owner, id, "media", file);
                }
            }
            if let Some(t) = trace.as_deref_mut().filter(|_| empty && !indirect) {
                t.empty_ids.push(id);
            }
        }
    }
}

/// 已知一组动作时，按所属 Bank 求出简表引用。
pub fn referenced_ids(banks: &[&Bank], bank: usize, action_ids: &[u32]) -> Vec<u32> {
    if bank >= banks.len() {
        return Vec::new();
    }
    let mut traversal = Traversal::default();
    traversal.references(banks, bank, action_ids);
    traversal.collect(banks, None)
}

/// 两张表都以声明序号代替事件名，绑定可以复用原来的字符串。
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub struct AudioMapping {
    pub forward: Vec<(usize, Vec<u32>)>,
    pub reverse: Vec<(u32, Vec<usize>)>,
}

/// 从带名字的声明直接生成双向简表。去重以名称和哈希为整体，允许同名的不同哈希。
#[cfg(not(target_arch = "wasm32"))]
pub fn map_named(banks: &[&Bank], events: &[(&str, u32)]) -> AudioMapping {
    let mut indices: Vec<_> = (0..events.len()).collect();
    indices.sort_unstable_by_key(|&i| events[i]);
    indices.dedup_by_key(|i| events[*i]);
    let hashes: Vec<_> = indices.iter().map(|&i| events[i].1).collect();
    let mut mapping = AudioMapping::default();
    for (index, row) in indices.into_iter().zip(map_events(banks, &hashes)) {
        let Some(mut ids) = row.filter(|ids| !ids.is_empty()) else {
            continue;
        };
        if let Some((last, previous)) = mapping.forward.last_mut() {
            if events[*last].0 == events[index].0 {
                previous.append(&mut ids);
                unique(previous);
                continue;
            }
        }
        mapping.forward.push((index, ids));
    }

    // 按事件名顺序回填，同时保留媒体第一次出现的次序。
    let mut positions = std::collections::HashMap::with_capacity(mapping.forward.len());
    mapping.reverse.reserve(mapping.forward.len());
    for (index, ids) in &mapping.forward {
        for &id in ids {
            let pos = positions.entry(id).or_insert_with(|| {
                let pos = mapping.reverse.len();
                mapping.reverse.push((id, Vec::new()));
                pos
            });
            mapping.reverse[*pos].1.push(*index);
        }
    }
    mapping
}

/// 按输入顺序合并各来源的同名事件。None 表示未找到事件，空列表表示没有媒体引用。
pub fn map_events(banks: &[&Bank], hashes: &[u32]) -> Vec<Option<Vec<u32>>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // 逐个查询需做 库数 × 哈希数 次查找。建索引、回填结果各需一轮哈希操作，
        // 剩余查找量大于图中对象总量时，更适合反向按库扫描。
        let probes = hashes.len().saturating_mul(banks.len().saturating_sub(2));
        if probes > 0
            && probes
                > banks
                    .iter()
                    .fold(0usize, |n, b| n.saturating_add(b.nodes.len()))
        {
            return map_by_bank(banks, hashes);
        }
    }
    let mut traversal = Traversal::default();
    let mut rows = Vec::with_capacity(hashes.len());
    for hash in hashes {
        let mut found = false;
        for (owner, bank) in banks.iter().enumerate() {
            if let Some(Node::Event(actions)) = bank.nodes.get(hash) {
                found = true;
                traversal.references(banks, owner, actions);
            }
        }
        rows.push(found.then(|| traversal.collect(banks, None)));
    }
    rows
}

/// 大批量查询只为请求过的哈希建临时索引，同一目标的不同来源在最后合并。
#[cfg(not(target_arch = "wasm32"))]
fn map_by_bank(banks: &[&Bank], hashes: &[u32]) -> Vec<Option<Vec<u32>>> {
    let positions: std::collections::HashMap<u32, usize> = hashes
        .iter()
        .copied()
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect();
    let mut rows = vec![None; hashes.len()];
    let mut traversal = Traversal::default();
    for (owner, bank) in banks.iter().enumerate() {
        for (id, node) in &bank.nodes {
            let Node::Event(actions) = node else { continue };
            let Some(&index) = positions.get(id) else {
                continue;
            };
            traversal.references(banks, owner, actions);
            let row = rows[index].get_or_insert_with(Vec::new);
            traversal.collect_into(banks, None, row);
        }
    }
    for row in rows.iter_mut().flatten() {
        unique(row);
    }
    if positions.len() < hashes.len() {
        // 同一输入哈希只求解一次，按原序补齐重复出现的行。
        for (i, hash) in hashes.iter().enumerate() {
            let last = positions[hash];
            if i != last {
                rows[i] = rows[last].clone();
            }
        }
    }
    rows
}

/// 查询单个事件。未限定来源时，同一事件在多个库出现须由调用方消歧。
pub fn resolve_event(
    banks: &[&Bank],
    event_id: u32,
    bank: Option<usize>,
    play_only: bool,
) -> EventResult {
    let mut result = EventResult {
        event_id,
        bank,
        status: "missing_event",
        ..EventResult::default()
    };
    let mut actions = &[][..];
    let mut check = |index: usize| {
        if let Some(Node::Event(ids)) = banks[index].nodes.get(&event_id) {
            result.sources.push(index);
            actions = ids;
        }
    };
    if let Some(index) = bank {
        if index < banks.len() {
            check(index);
        }
    } else {
        (0..banks.len()).for_each(check);
    }
    let owner = match result.sources.as_slice() {
        [] => return result,
        &[only] => only,
        _ => {
            result.status = "ambiguous";
            return result;
        }
    };
    result.bank = Some(owner);
    let mut traversal = Traversal::default();
    traversal.trace_actions(banks, owner, actions, play_only, &mut result);
    result.referenced_ids = traversal.collect(banks, Some(&mut result));
    result.finish();
    result
}

/// 追加播放证据，不改变旧查询的状态。仅混合动作和嵌套事件需要第二条求解轨迹。
#[derive(Default)]
pub struct PlaybackResult {
    pub resolution: EventResult,
    pub play: Option<EventResult>,
    pub control_only: bool,
    pub nested_events: Vec<u32>,
    pub unresolved_events: Vec<u32>,
    pub companions: Vec<(usize, Vec<u32>)>,
}

/// 只接受有版本依据的控制动作。未知动作即使未产生媒体也不能据此归为纯控制。
fn control_event(bank: &Bank, id: u32) -> bool {
    let Some(Node::Event(actions)) = bank.nodes.get(&id) else {
        return false;
    };
    !actions.is_empty()
        && actions.iter().all(|id| {
            let Some(Node::Action(action)) = bank.nodes.get(id) else {
                return false;
            };
            match action.kind {
                0x0100..=0x01ff | 0x1204 | 0x1901 | 0x2103 => true,
                0x0602 | 0x0603 | 0x0703 | 0x0a02 | 0x0a03 | 0x0b02 | 0x0b03 | 0x0c02 | 0x0c03
                | 0x0d02 | 0x0d03 | 0x0f02 | 0x1302 | 0x1a02 => bank.version == Some(145),
                _ => false,
            }
        })
}

/// 仅核对调用方提供的同一声明范围。媒体 ID 相同不足以合并两个物理位置。
fn companions(banks: &[&Bank], primary: &EventResult, missing: &[u32]) -> Vec<(usize, Vec<u32>)> {
    let mut evidence = Vec::new();
    if missing.is_empty() || primary.status != "complete" {
        return evidence;
    }
    for (index, bank) in banks.iter().enumerate() {
        if Some(index) == primary.bank || !bank.nodes.contains_key(&primary.event_id) {
            continue;
        }
        let peer = resolve_event(banks, primary.event_id, Some(index), false);
        if peer.status != "complete"
            || peer.edges != primary.edges
            || !peer
                .actions
                .iter()
                .map(|(_, a)| a.kind)
                .eq(primary.actions.iter().map(|(_, a)| a.kind))
        {
            continue;
        }
        let mut ids = Vec::new();
        for ((_, role, id), (owner, _)) in peer.edges.into_iter().zip(peer.edge_banks) {
            if owner == index
                && role == "media"
                && primary.media_ids.binary_search(&id).is_ok()
                && missing.contains(&id)
            {
                ids.push(id);
            }
        }
        if !ids.is_empty() {
            unique(&mut ids);
            evidence.push((index, ids));
        }
    }
    evidence
}

/// 同时提供原始动作、可播放分支、控制动作与配套库证据。图内每个库仍有独立身份。
pub fn resolve_playback(
    banks: &[&Bank],
    event_id: u32,
    bank: Option<usize>,
    missing_media: &[u32],
) -> PlaybackResult {
    let mut result = PlaybackResult {
        resolution: resolve_event(banks, event_id, bank, false),
        ..PlaybackResult::default()
    };
    let original = &result.resolution;
    let Some(owner) = original.bank.filter(|_| !original.actions.is_empty()) else {
        return result;
    };
    let source = banks[owner];
    let nested = original.actions.iter().any(|(_, a)| a.kind == 0x2103);
    let mixed = original.actions.iter().any(|(_, a)| is_play(a))
        && original.actions.iter().any(|(_, a)| !is_play(a));
    if mixed || nested {
        let play = resolve_event(banks, event_id, Some(owner), true);
        if nested {
            for &(_, role, target) in &play.edges {
                if role == "event" {
                    result.nested_events.push(target);
                    if !matches!(source.nodes.get(&target), Some(Node::Event(_))) {
                        result.unresolved_events.push(target);
                    }
                }
            }
            unique(&mut result.nested_events);
            for (_, a) in &original.actions {
                if a.kind == 0x2103 && result.nested_events.binary_search(&a.target).is_err() {
                    result.unresolved_events.push(a.target);
                }
            }
            unique(&mut result.unresolved_events);
        }
        result.play = Some(play);
    }
    result.control_only = original.status == "unsupported"
        && result.unresolved_events.is_empty()
        && result.play.as_ref().is_none_or(|p| p.status == "empty")
        && control_event(source, event_id)
        && result
            .nested_events
            .iter()
            .all(|&id| control_event(source, id));
    result.companions = companions(banks, original, missing_media);
    result
}
