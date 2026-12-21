//! Python 与 Web 共用的资源格式和音频求解。宿主只提供选定来源的字节。
pub mod bin;
pub mod bnk;
pub mod hash;
pub mod model;
pub mod parse;
pub mod resolver;
pub mod source;
pub mod wad;
pub mod wpk;
#[cfg(feature = "writer")]
pub mod writer;
