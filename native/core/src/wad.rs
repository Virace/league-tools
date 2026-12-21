//! WAD 目录只保留原始行，查询和遍历均用文件中的序号标识条目。

mod diff;
mod window;

use crate::source::Source;
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
use std::cell::OnceCell as TocCell;
#[cfg(any(not(target_arch = "wasm32"), target_feature = "atomics"))]
use std::sync::OnceLock as TocCell;
use xxhash_rust::xxh64::xxh64;

pub use diff::{Change, Signature};
pub use window::{Codec, StoredRange, Window};

/// 路径使用小写 UTF-8 的 XXH64，区别于存储字节的 XXH3 校验和。
pub fn path_hash(path: &str) -> u64 {
    if path
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        xxh64(path.as_bytes(), 0)
    } else {
        xxh64(path.to_lowercase().as_bytes(), 0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Header {
    pub major: u8,
    pub minor: u8,
    pub count: u32,
    /// 包含整个目录的头部长度，亦为有效数据区的下界。
    pub header_size: u64,
}

// 调用前已取到定长头、目录行或子块行。偏移均为格式常量。
fn field<const N: usize>(data: &[u8], offset: usize) -> [u8; N] {
    *data[offset..].first_chunk().unwrap()
}

impl Header {
    /// 只读版本头。允许仅提供头部字节的调用方先得知目录总长。
    pub async fn read(source: &impl Source) -> Result<Self, String> {
        let prefix = source.read(0, 4).await?;
        if &prefix[..2] != b"RW" {
            return Err("错误的 WAD 文件头".into());
        }
        let (major, minor) = (prefix[2], prefix[3]);
        let mut header = Self::new(major, minor)?;
        let size = header.header_size as usize;
        let tail = source.read(4, size - 4).await?;
        if major == 2 && tail[0] > 83 {
            return Err("WAD 签名长度无效".into());
        }
        header.count = u32::from_le_bytes(field(&tail, size - 8));
        header.header_size += u64::from(header.count) * header.stride() as u64;
        Ok(header)
    }

    fn new(major: u8, minor: u8) -> Result<Self, String> {
        let header_size = match major {
            1 => 12,
            2 => 104,
            3 => 272,
            _ => return Err(format!("不支持的 WAD 文件版本 {major}.{minor}")),
        };
        Ok(Self {
            major,
            minor,
            count: 0,
            header_size,
        })
    }

    fn v34(self) -> bool {
        self.major == 3 && self.minor >= 4
    }

    fn stride(self) -> usize {
        if self.major == 1 {
            24
        } else {
            32
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub path_hash: u64,
    pub offset: u64,
    pub compressed_size: u32,
    pub size: u32,
    pub kind: u8,
    pub duplicate: bool,
    pub subchunk_count: u8,
    pub first_subchunk_index: Option<u32>,
    pub checksum: Option<u64>,
}

impl Entry {
    pub fn split_type(raw: u8) -> (u8, u8) {
        (raw & 15, raw >> 4)
    }

    /// 仅在实际访问时检查数据边界。旧版和重复记录仍允许指向同一段存储。
    pub fn validate(&self, directory_end: u64, size: u64) -> Result<(), String> {
        if self.offset < directory_end
            || self.offset > size
            || u64::from(self.compressed_size) > size - self.offset
        {
            return Err("WAD 条目越界".into());
        }
        if self.kind == 0 && self.compressed_size != self.size {
            return Err("原始条目长度不一致".into());
        }
        Ok(())
    }
}

pub struct Directory {
    pub header: Header,
    data: Vec<u8>,
    // 客户端一般已按哈希排序。仅乱序时维护一个间接索引，不能改变遍历顺序。
    order: Vec<usize>,
    // 压缩块表需要整条解压，同一份目录多次打开子窗口时只保留一张表。
    toc: TocCell<(usize, Vec<u8>)>,
}

fn key(row: &[u8]) -> u64 {
    u64::from_le_bytes(field(row, 0))
}

impl Directory {
    pub async fn open(source: &impl Source) -> Result<Self, String> {
        let header = Header::read(source).await?;
        let stride = header.stride();
        let length = u64::from(header.count) * stride as u64;
        if header.header_size > source.size() || length > isize::MAX as u64 {
            return Err("WAD 目录越界".into());
        }
        let data = source
            .read(header.header_size - length, length as usize)
            .await?;
        Ok(Self::from_rows(header, data))
    }

    fn from_rows(header: Header, data: Vec<u8>) -> Self {
        let stride = header.stride();
        let mut order = Vec::new();
        if !data.chunks_exact(stride).map(key).is_sorted() {
            order.extend(0..header.count as usize);
            order.sort_unstable_by_key(|&i| (key(&data[i * stride..]), i));
        }
        Self {
            header,
            data,
            order,
            toc: TocCell::new(),
        }
    }

    pub(crate) fn ordinal(&self, index: usize) -> usize {
        self.order.get(index).copied().unwrap_or(index)
    }

    /// 在有序目录或间接索引中二分。重复哈希按目录原序全部返回。
    pub fn indices(&self, hash: u64) -> impl ExactSizeIterator<Item = usize> + '_ {
        let stride = self.header.stride();
        let at = |i| key(&self.data[self.ordinal(i) * stride..]);
        let count = self.header.count as usize;
        let (mut lo, mut hi) = (0, count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if at(mid) < hash {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let first = lo;
        while lo < count && at(lo) == hash {
            lo += 1;
        }
        (first..lo).map(|i| self.ordinal(i))
    }

    pub fn find(&self, hash: u64) -> Vec<usize> {
        self.indices(hash).collect()
    }

    pub fn entry(&self, ordinal: usize) -> Option<Entry> {
        if ordinal >= self.header.count as usize {
            return None;
        }
        let row = &self.data[ordinal * self.header.stride()..];
        let (kind, subchunk_count) = Entry::split_type(row[20]);
        let (duplicate, first_subchunk_index, checksum) = if self.header.major == 1 {
            (false, None, None)
        } else {
            // v3.4 起原重复标志的位置改作 24 位子块索引的高字节。
            let lo = u32::from(u16::from_le_bytes(field(row, 22)));
            let modern = self.header.v34();
            let hi = if modern { u32::from(row[21]) << 16 } else { 0 };
            (
                !modern && row[21] != 0,
                Some(hi | lo),
                Some(u64::from_le_bytes(field(row, 24))),
            )
        };
        Some(Entry {
            path_hash: key(row),
            offset: u64::from(u32::from_le_bytes(field(row, 8))),
            compressed_size: u32::from_le_bytes(field(row, 12)),
            size: u32::from_le_bytes(field(row, 16)),
            kind,
            duplicate,
            subchunk_count,
            first_subchunk_index,
            checksum,
        })
    }
}
