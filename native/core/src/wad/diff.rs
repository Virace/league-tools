//! 只比较目录证据。位置可以随重打包变化，签名相等也不能证明解压后的字节相同。

use super::{key, Directory, Entry, Header, TocCell};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Signature {
    pub path_hash: u64,
    pub size: u32,
    pub compressed_size: u32,
    pub kind: u8,
    pub subchunk_count: u8,
    pub duplicate: bool,
    pub checksum: Option<u64>,
}

impl Entry {
    pub fn signature(&self) -> Signature {
        Signature {
            path_hash: self.path_hash,
            size: self.size,
            compressed_size: self.compressed_size,
            kind: self.kind,
            subchunk_count: self.subchunk_count,
            duplicate: self.duplicate,
            checksum: self.checksum,
        }
    }
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum Change {
    Added,
    Removed,
    Changed,
    Unchanged,
}

impl Directory {
    /// 只复制目录及其间接索引，不保留源、条目窗口或已解压的子块表。
    pub fn snapshot(&self) -> Self {
        Self {
            header: self.header,
            data: self.data.clone(),
            order: self.order.clone(),
            toc: TocCell::new(),
        }
    }

    /// 跨 Wasm 调用由宿主持有原始目录行，快照不占用实例句柄。
    pub fn rows(&self) -> &[u8] {
        &self.data
    }

    pub fn from_snapshot(major: u8, minor: u8, data: &[u8]) -> Result<Self, String> {
        let mut header = Header::new(major, minor)?;
        if !data.len().is_multiple_of(header.stride()) {
            return Err("WAD 快照目录无效".into());
        }
        header.count = (data.len() / header.stride())
            .try_into()
            .map_err(|_| "WAD 目录过大")?;
        header.header_size += data.len() as u64;
        Ok(Self::from_rows(header, data.to_vec()))
    }

    fn hash_at(&self, pos: usize) -> Option<u64> {
        (pos < self.header.count as usize)
            .then(|| key(&self.data[self.ordinal(pos) * self.header.stride()..]))
    }

    fn signature_at(&self, pos: usize) -> Signature {
        self.entry(self.ordinal(pos)).unwrap().signature()
    }

    fn same_group(&self, old: Range<usize>, other: &Self, new: Range<usize>) -> bool {
        if old.len() != new.len() {
            return false;
        }
        if old.len() == 1 {
            return self.signature_at(old.start) == other.signature_at(new.start);
        }
        // 仅有重复哈希时才排序临时签名，原目录及返回的记录始终保持文件顺序。
        let sorted = |dir: &Self, range: Range<usize>| {
            let mut items: Vec<_> = range.map(|i| dir.signature_at(i)).collect();
            items.sort_unstable();
            items
        };
        sorted(self, old) == sorted(other, new)
    }

    /// 归并两份有序索引。回调中的序号属于各自的原始目录，不能跨来源取条目。
    pub fn diff(&self, other: &Self, mut emit: impl FnMut(u64, Change, &[usize], &[usize])) {
        let (mut left, mut right) = (0, 0);
        let (mut old, mut new) = (Vec::new(), Vec::new());
        while let Some(hash) = self
            .hash_at(left)
            .into_iter()
            .chain(other.hash_at(right))
            .min()
        {
            let a = left;
            let b = right;
            old.clear();
            new.clear();
            while self.hash_at(left) == Some(hash) {
                old.push(self.ordinal(left));
                left += 1;
            }
            while other.hash_at(right) == Some(hash) {
                new.push(other.ordinal(right));
                right += 1;
            }
            let change = if old.is_empty() {
                Change::Added
            } else if new.is_empty() {
                Change::Removed
            } else if self.same_group(a..left, other, b..right) {
                Change::Unchanged
            } else {
                Change::Changed
            };
            emit(hash, change, &old, &new);
        }
    }
}
