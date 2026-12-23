use std::collections::HashMap;

#[derive(Clone, Default)]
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
        silent: bool,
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

/// 单个来源的所有 HIRC 对象。查找走哈希表，投影时保留文件顺序。
#[derive(Default)]
pub struct Bank {
    pub version: Option<u32>,
    pub restored_crlf: u32,
    pub bank_id: Option<u32>,
    pub bank_type: Option<u32>,
    pub nodes: HashMap<u32, Node>,
    pub order: Vec<u32>,
}

impl Bank {
    /// 只枚举已确认版本的 Sound 声明，保留指向相同媒体的不同对象。
    pub fn prefetch_sounds(&self) -> impl Iterator<Item = (u32, u32, u8)> + '_ {
        self.order.iter().filter_map(|&id| match self.nodes[&id] {
            Node::Sound {
                source,
                stream,
                silent: false,
            } if league_tools_media::is_prefetch_sound(self.version?, stream, source) => {
                Some((id, source, stream))
            }
            _ => None,
        })
    }
}
