//! 事件模块独立于 WAD，原始对象、简表和带来源的求解共用同一批 Bank。
use crate::abi::*;
use league_tools_core::{
    bnk,
    model::{Action, Bank, Node},
    resolver,
};
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static BANKS: RefCell<Vec<Option<Rc<Bank>>>> = const { RefCell::new(Vec::new()) };
}

impl Out {
    fn ids(&mut self, ids: &[u32]) {
        self.count(ids.len());
        for &id in ids {
            self.num(id);
        }
    }

    fn action(&mut self, a: &Action) {
        self.num(u32::from(a.kind));
        self.num(a.target);
        for v in [
            a.switch_group,
            a.switch_state,
            a.state_group,
            a.state,
            a.bank_id,
            a.bank_type,
        ] {
            self.opt(v);
        }
    }
}

#[no_mangle]
pub extern "C" fn open_bank(size: u64) -> i32 {
    start(async move {
        let bank = bnk::read_bank(&Host(size)).await?;
        let mut out = Out::default();
        out.opt(bank.version);
        out.opt(bank.bank_id);
        out.opt(bank.bank_type);
        out.num(bank.restored_crlf);
        out.count(bank.order.len());
        out.num(insert(&BANKS, Rc::new(bank)));
        Ok(out.0)
    })
}

#[no_mangle]
pub extern "C" fn drop_bank(id: u32) {
    take(&BANKS, id);
}

#[no_mangle]
pub extern "C" fn bank_objects(id: u32) -> i32 {
    finish(get(&BANKS, id).map(|bank| {
        let mut out = Out::default();
        out.count(bank.order.len());
        for key in &bank.order {
            out.num(*key);
            match &bank.nodes[key] {
                Node::Unknown(kind) => out.0.extend([0, *kind]),
                Node::Sound { source, stream, .. } => {
                    out.0.push(2);
                    out.num(*source);
                    out.0.push(*stream);
                }
                Node::Action(a) => {
                    out.0.push(3);
                    out.action(a);
                }
                Node::Event(ids) => {
                    out.0.push(4);
                    out.ids(ids);
                }
                Node::Track(ids) => {
                    out.0.push(11);
                    out.ids(ids);
                }
                Node::Container {
                    kind,
                    parent,
                    children,
                    playback,
                    transitions,
                } => {
                    out.0.push(*kind);
                    out.num(*parent);
                    out.ids(children);
                    out.0.push(playback.is_some() as u8);
                    if let Some(ids) = playback {
                        out.ids(ids);
                    }
                    out.ids(transitions);
                }
            }
        }
        out.0
    }))
}

#[no_mangle]
pub extern "C" fn prefetch(id: u32) -> i32 {
    finish(get(&BANKS, id).map(|bank| {
        let mut out = Out::default();
        for (sound, media, stream) in bank.prefetch_sounds() {
            out.num(sound);
            out.num(media);
            out.0.push(stream);
        }
        out.0
    }))
}

fn with_banks(count: usize, run: impl FnOnce(&[&Bank], &[u32]) -> Vec<u8>) -> Result {
    let data = bytes();
    let (rows, tail) = data.as_chunks::<4>();
    if !tail.is_empty() || count > rows.len() {
        return Err("Bank 序号表截断".into());
    }
    let hashes: Vec<_> = rows[count..]
        .iter()
        .map(|key| u32::from_le_bytes(*key))
        .collect();
    BANKS.with_borrow(|slots| {
        let mut banks = Vec::with_capacity(count);
        for id in &rows[..count] {
            banks.push(item(slots, u32::from_le_bytes(*id))?.as_ref());
        }
        Ok(run(&banks, &hashes))
    })
}

#[no_mangle]
pub extern "C" fn map_events(count: usize) -> i32 {
    finish(with_banks(count, |banks, hashes| {
        let mut out = Out::default();
        for row in resolver::map_events(banks, hashes) {
            out.0.push(row.is_some() as u8);
            if let Some(ids) = row {
                out.ids(&ids);
            }
        }
        out.0
    }))
}

#[no_mangle]
pub extern "C" fn resolve_event(count: usize, id: u32, owner: i32, play_only: bool) -> i32 {
    finish(with_banks(count, |banks, _| {
        let r = resolver::resolve_event(banks, id, usize::try_from(owner).ok(), play_only);
        let mut out = Out::default();
        write_event(&mut out, r);
        out.0
    }))
}

fn write_event(out: &mut Out, r: resolver::EventResult) {
    out.text(r.status);
    out.opt(r.bank.map(|i| i as u32));
    out.count(r.actions.len());
    for (id, a) in r.actions {
        out.num(id);
        out.action(&a);
    }
    for ids in [
        r.media_ids,
        r.referenced_ids,
        r.structural_ids,
        r.missing_ids,
        r.unsupported_ids,
        r.empty_ids,
    ] {
        out.ids(&ids);
    }
    out.count(r.edges.len());
    for ((from, kind, to), (origin, target)) in r.edges.into_iter().zip(r.edge_banks) {
        out.num(from);
        out.text(kind);
        out.num(to);
        out.count(origin);
        out.opt(target.map(|v| v as u32));
    }
    out.count(r.sources.len());
    for i in r.sources {
        out.count(i);
    }
    out.count(r.missing_banks.len());
    for (edge, bank, kind) in r.missing_banks {
        out.count(edge);
        out.num(bank);
        out.opt(kind);
    }
    out.count(r.ambiguous_banks.len());
    for (id, choices) in r.ambiguous_banks {
        out.num(id);
        out.count(choices.len());
        for i in choices {
            out.count(i);
        }
    }
}

#[no_mangle]
pub extern "C" fn resolve_playback(count: usize, id: u32, owner: i32) -> i32 {
    finish(with_banks(count, |banks, missing| {
        let result = resolver::resolve_playback(banks, id, usize::try_from(owner).ok(), missing);
        let mut out = Out::default();
        write_event(&mut out, result.resolution);
        out.0.push(result.play.is_some() as u8);
        if let Some(play) = result.play {
            write_event(&mut out, play);
        }
        out.0.push(result.control_only as u8);
        out.ids(&result.nested_events);
        out.ids(&result.unresolved_events);
        out.count(result.companions.len());
        for (index, ids) in result.companions {
            out.count(index);
            out.ids(&ids);
        }
        out.0
    }))
}
