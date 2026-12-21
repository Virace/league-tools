//! 单个不可变版本的逻辑文件。只在宿主需要取数时让出执行权。

use std::borrow::Cow;

/// 所有范围均以逻辑文件起点为基准。调用方不能用短读或补零代替缺失的字节。
#[allow(async_fn_in_trait)]
pub trait Source {
    fn size(&self) -> u64;
    async fn read_at(&self, offset: u64, length: usize) -> Result<Vec<u8>, String>;

    /// 仅适用于已在内存中的完整输入。区间源不应为了提供此视图而预读。
    fn as_bytes(&self) -> Option<&[u8]> {
        None
    }

    async fn view(&self, offset: u64, length: usize) -> Result<Cow<'_, [u8]>, String> {
        match self.as_bytes() {
            Some(bytes) => slice(bytes, offset, length).map(Cow::Borrowed),
            None => self.read(offset, length).await.map(Cow::Owned),
        }
    }

    async fn read(&self, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let size = self.size();
        if offset > size || length as u64 > size - offset {
            return Err(format!(
                "区间越界 @ {offset}，请求 {length}，文件长度 {size}"
            ));
        }
        if length == 0 {
            return Ok(Vec::new());
        }
        let data = self.read_at(offset, length).await?;
        if data.len() != length {
            return Err(format!(
                "区间长度不符 @ {offset}，请求 {length}，收到 {}",
                data.len()
            ));
        }
        Ok(data)
    }
}

impl Source for &[u8] {
    fn size(&self) -> u64 {
        self.len() as u64
    }
    fn as_bytes(&self) -> Option<&[u8]> {
        Some(self)
    }
    async fn read_at(&self, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        slice(self, offset, length).map(<[u8]>::to_vec)
    }
}

fn slice(bytes: &[u8], offset: u64, length: usize) -> Result<&[u8], String> {
    usize::try_from(offset)
        .ok()
        .and_then(|start| bytes.get(start..))
        .and_then(|tail| tail.get(..length))
        .ok_or_else(|| "内存区间越界".to_owned())
}
