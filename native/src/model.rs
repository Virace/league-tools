use pyo3::prelude::*;
use std::collections::HashMap;

#[derive(Default)]
pub struct Action {
    pub kind: u16,
    pub target: u32,
    pub switch_group: Option<u32>,
    pub switch_state: Option<u32>,
    pub state_group: Option<u32>,
    pub state: Option<u32>,
    pub bank_id: Option<u32>,
    pub bank_type: Option<u32>,
}

pub enum Node {
    Sound {
        source: u32,
        stream: u8,
    },
    Event(Vec<u32>),
    Action(Action),
    Container {
        kind: u8,
        parent: u32,
        children: Vec<u32>,
        playback: Option<Vec<u32>>,
        transitions: Vec<u32>,
    },
    Track(Vec<u32>),
    Unknown(u8),
}

/// 单段 HIRC 的只读数据。查找走哈希表，投影成 Python 字典时保留文件顺序。
#[pyclass(frozen, module = "league_tools._native")]
#[derive(Default)]
pub struct Bank {
    pub bank_id: Option<u32>,
    pub bank_type: Option<u32>,
    pub nodes: HashMap<u32, Node>,
    pub order: Vec<u32>,
}
