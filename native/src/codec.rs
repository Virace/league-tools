//! 本地扩展的解压器。解压期间允许其他线程读取下一条记录。
use flate2::read::MultiGzDecoder;
use league_tools_core::wad::Codec;
use pyo3::Python;
use std::cell::RefCell;
use std::io::Read;

thread_local! {
    // 同一线程连续解码许多独立条目和子块，复用解码上下文，不缓存输出内容。
    static ZSTD: RefCell<zstd::bulk::Decompressor<'static>> = RefCell::default();
}

pub struct NativeCodec;

impl Codec for NativeCodec {
    async fn decompress(&self, kind: u8, data: &[u8], size: usize) -> Result<Vec<u8>, String> {
        Python::attach(|py| {
            py.detach(|| match kind {
                1 => {
                    // 多读一字节让调用方能识别超出声明长度的数据，也让解码器验证尾部。
                    let mut output = Vec::new();
                    MultiGzDecoder::new(data)
                        .take(size as u64 + 1)
                        .read_to_end(&mut output)
                        .map_err(|e| format!("gzip 解压失败: {e}"))?;
                    Ok(output)
                }
                3 => {
                    let mut output = Vec::new();
                    output
                        .try_reserve_exact(size)
                        .map_err(|_| "zstd 解压缓冲区不足")?;
                    ZSTD.with_borrow_mut(|decoder| decoder.decompress_to_buffer(data, &mut output))
                        .map_err(|e| format!("zstd 解压失败: {e}"))?;
                    Ok(output)
                }
                _ => Err(format!("未知压缩类型 {kind}")),
            })
        })
    }
}
