//! 解包一段已校验外框的 HIRC 正文。对象只能访问其声明长度内的数据。

use crate::model::{Action, Bank, Node};
use std::collections::hash_map::Entry;

type Read<T> = Result<T, &'static str>;

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, size: usize) -> Read<&'a [u8]> {
        let (part, tail) = self.0.split_at_checked(size).ok_or("读取越界")?;
        self.0 = tail;
        Ok(part)
    }

    fn skip(&mut self, bytes: usize) -> Read<()> {
        self.take(bytes).map(|_| ())
    }

    fn fixed<const N: usize>(&mut self) -> Read<[u8; N]> {
        let (value, tail) = self.0.split_first_chunk::<N>().ok_or("读取越界")?;
        self.0 = tail;
        Ok(*value)
    }

    fn u8(&mut self) -> Read<u8> {
        Ok(self.fixed::<1>()?[0])
    }

    fn u16(&mut self) -> Read<u16> {
        Ok(u16::from_le_bytes(self.fixed()?))
    }

    fn u32(&mut self) -> Read<u32> {
        Ok(u32::from_le_bytes(self.fixed()?))
    }

    fn rows(&mut self, count: u32, stride: usize) -> Read<&'a [u8]> {
        self.take((count as usize).checked_mul(stride).ok_or("记录长度溢出")?)
    }

    fn counted(&mut self, stride: usize) -> Read<&'a [u8]> {
        let count = self.u32()?;
        self.rows(count, stride)
    }

    fn ids(&mut self, count: u32) -> Read<Vec<u32>> {
        let (rows, _) = self.rows(count, 4)?.as_chunks::<4>();
        Ok(rows.iter().copied().map(u32::from_le_bytes).collect())
    }

    fn init_params(&mut self) -> Read<()> {
        for stride in [5, 9] {
            let count = self.u8()? as usize;
            self.skip(count * stride)?;
        }
        Ok(())
    }

    fn action(&mut self, version: u32) -> Read<Action> {
        let mut a = Action {
            kind: self.u16()?,
            target: self.u32()?,
            ..Action::default()
        };
        match a.kind {
            0x1901 | 0x1204 => {
                self.skip(1)?;
                self.init_params()?;
                let pair = (Some(self.u32()?), Some(self.u32()?));
                if a.kind == 0x1901 {
                    (a.switch_group, a.switch_state) = pair;
                } else {
                    (a.state_group, a.state) = pair;
                }
            }
            0x0400..=0x04ff => {
                self.skip(1)?;
                self.init_params()?;
                self.skip(1)?;
                a.bank_id = Some(self.u32()?);
                if version >= 144 {
                    a.bank_type = Some(self.u32()?);
                }
            }
            _ => {}
        }
        Ok(a)
    }

    fn position(&mut self, version: u32) -> Read<()> {
        let bits = self.u8()?;
        let mask = if version == 125 { 0x11 } else { 0x03 };
        if bits & mask != mask {
            return Ok(());
        }
        let flags = self.u8()?;
        let automated = if version == 125 {
            self.skip(4)?;
            flags & 0x10 == 0
        } else {
            bits & 0x60 != 0
        };
        if automated {
            self.skip(5)?;
            self.counted(16)?;
            self.counted(20)?;
        }
        Ok(())
    }

    /// 读取容器父 ID，跳过 FX、定位、辅助发送、状态组与 RTPC。
    fn base_params(&mut self, version: u32) -> Read<u32> {
        self.skip(1)?;
        let fx = self.u8()? as usize;
        if fx > 0 {
            self.skip(1 + 7 * fx)?;
        }
        if version > 136 {
            self.skip(1)?;
            let effects = self.u8()? as usize;
            self.skip(6 * effects)?;
        }
        self.skip(1 + 4)?;
        let parent = self.u32()?;
        self.skip(1)?;
        self.init_params()?;
        self.position(version)?;
        if self.u8()? & 8 != 0 {
            self.skip(16)?;
        }
        if version > 135 {
            self.skip(4)?;
        }
        self.skip(6)?;
        let states = self.u8()? as usize;
        self.skip(3 * states)?;
        for _ in 0..self.u8()? {
            self.skip(5)?;
            let points = self.u8()? as usize;
            self.skip(8 * points)?;
        }
        for _ in 0..self.u16()? {
            self.skip(12)?;
            let points = self.u16()? as usize;
            self.skip(12 * points)?;
        }
        Ok(parent)
    }

    fn transitions(&mut self, version: u32) -> Read<Vec<u32>> {
        self.skip(23)?;
        self.counted(24)?;
        let mut ids = Vec::new();
        for _ in 0..self.u32()? {
            self.counted(4)?;
            self.counted(4)?;
            self.skip(if version <= 132 { 45 } else { 47 })?;
            if self.u8()? != 0 {
                ids.push(self.u32()?);
                self.skip(26)?;
            }
        }
        Ok(ids)
    }

    fn playlist(&mut self) -> Read<Vec<u32>> {
        let count = self.u32()?;
        if u64::from(count) * 30 != self.0.len() as u64 {
            return Err("播放列表长度异常");
        }
        let mut pending = u64::from(count != 0);
        let mut ids = Vec::new();
        for _ in 0..count {
            if pending == 0 {
                return Err("播放列表存在孤立节点");
            }
            let segment = self.u32()?;
            self.skip(4)?;
            pending = pending - 1 + u64::from(self.u32()?);
            self.skip(18)?;
            if segment != 0 {
                ids.push(segment);
            }
        }
        if pending != 0 {
            return Err("播放列表缺少子项");
        }
        Ok(ids)
    }

    fn decision_tree(&mut self) -> Read<Vec<u32>> {
        self.skip(1)?;
        let depth = self.u32()?;
        self.rows(depth, 5)?;
        let size = self.u32()?;
        self.skip(1)?;
        if size as usize != self.0.len() || !size.is_multiple_of(12) {
            return Err("音乐决策树长度异常");
        }
        let total = size / 12;
        let mut stack = Vec::new();
        if total != 0 {
            stack.push((1u32, 0u32));
        }
        let mut ids = Vec::new();
        while let Some((count, level)) = stack.pop() {
            // 先读取本层连续的兄弟节点，再按原顺序展开各子树。
            let mark = stack.len();
            for _ in 0..count {
                self.skip(4)?;
                let value = self.u32()?;
                self.skip(4)?;
                let (start, len) = (value & 0xffff, value >> 16);
                if level == depth || start > total || len > total {
                    if value != 0 {
                        ids.push(value);
                    }
                } else if len != 0 {
                    if start + len > total {
                        return Err("音乐决策树引用越界");
                    }
                    stack.push((len, level + 1));
                }
            }
            stack[mark..].reverse();
        }
        if !self.0.is_empty() {
            return Err("音乐决策树包含孤立节点");
        }
        Ok(ids)
    }

    fn container(&mut self, kind: u8, version: u32) -> Read<Node> {
        if matches!(kind, 10 | 12 | 13) {
            self.skip(1)?;
        }
        let parent = self.base_params(version)?;
        match kind {
            5 => self.skip(24)?,
            6 => self.skip(10)?,
            _ => {}
        }
        let count = self.u32()?;
        let children = self.ids(count)?;
        let mut transitions = Vec::new();
        let mut playback = None;
        if kind == 12 || (kind == 13 && !self.0.is_empty()) {
            transitions = self.transitions(version)?;
            if kind == 13 {
                playback = Some(self.playlist()?);
            } else if !self.0.is_empty() {
                playback = Some(self.decision_tree()?);
            }
        }
        Ok(Node::Container {
            kind,
            parent,
            children,
            playback,
            transitions,
        })
    }

    fn node(&mut self, kind: u8, version: u32) -> Read<Node> {
        if version == 125 && !(2..=6).contains(&kind) {
            return Ok(Node::Unknown(kind));
        }
        Ok(match kind {
            2 => Node::Sound {
                // Wwise Silence 自行生成静音。保留源编号，但不能把它当成 WEM。
                silent: self.u32()? == 0x0065_0002,
                stream: self.u8()?,
                source: self.u32()?,
            },
            3 => Node::Action(self.action(version)?),
            4 => {
                let count = self.u8()?;
                Node::Event(self.ids(count.into())?)
            }
            5 | 6 | 9 | 10 | 12 | 13 => self.container(kind, version)?,
            11 => {
                self.skip(1)?;
                self.counted(14)?;
                let (sources, _) = self.counted(44)?.as_chunks::<44>();
                let ids = sources
                    .iter()
                    .map(|row| u32::from_le_bytes([row[4], row[5], row[6], row[7]]))
                    .collect();
                Node::Track(ids)
            }
            _ => Node::Unknown(kind),
        })
    }
}

/// 解析单段 HIRC。外层负责 BKHD、125 换行恢复和多区块间 ID 冲突。
pub fn parse(data: &[u8], version: u32) -> Result<Bank, String> {
    if !matches!(version, 125 | 132 | 134 | 145) {
        return Err(format!("未验证的 HIRC 版本 {version}"));
    }
    let mut r = Cursor(data);
    let count = r.u32()? as usize;
    if count > r.0.len() / 9 {
        return Err("HIRC 数量越界".into());
    }
    let mut bank = Bank {
        version: Some(version),
        ..Bank::default()
    };
    for index in 0..count {
        let kind = r.u8()?;
        let size = r.u32()? as usize;
        let mut obj = Cursor(r.take(size)?);
        let id = obj.u32().map_err(|_| "HIRC 对象缺少 ID")?;
        // 伪造的数量可能靠尾部填充通过长度检查。限制首次分配，后续按实读数量增长。
        let reserve = if index == 0 { count.min(4096) } else { 1 };
        bank.nodes
            .try_reserve(reserve)
            .map_err(|_| "HIRC 对象表容量过大")?;
        bank.order
            .try_reserve(reserve)
            .map_err(|_| "HIRC 序号表容量过大")?;
        let Entry::Vacant(slot) = bank.nodes.entry(id) else {
            return Err(format!("Bank 内对象 ID 重复 {id}"));
        };
        let node = obj
            .node(kind, version)
            .map_err(|err| format!("类型 {kind} 对象 {id}: {err}"))?;
        slot.insert(node);
        bank.order.push(id);
    }
    if !r.0.is_empty() {
        return Err("HIRC 对象数与区块长度不符".into());
    }
    Ok(bank)
}
