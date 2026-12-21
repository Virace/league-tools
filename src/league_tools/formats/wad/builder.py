"""WAD v3.4 打包与重建的路径、流和异常适配。"""

from __future__ import annotations

import logging
import os
from pathlib import Path
from typing import TYPE_CHECKING

from league_tools import _native
from league_tools.utils.type_hints import StrPath

if TYPE_CHECKING:
    from .parser import WAD

logger = logging.getLogger(__name__)

WAD_MAGIC = b"RW"
WAD_VERSION = (3, 4)
V34_HEADER_SIZE = 272
V34_ENTRY_SIZE = 32
TYPE_RAW = 0
TYPE_ZSTD = 3
RAW_STORE_SUFFIXES = (".bnk", ".wpk")


def pack_entry_v34(
    path_hash: int,
    offset: int,
    compressed_size: int,
    size: int,
    entry_type: int,
    subchunk_count: int,
    subchunk_index: int,
    checksum: int,
) -> bytes:
    """将条目字段编码为 v3.4 的 32 字节目录记录。"""
    return _native.wad_pack_entry(
        (
            path_hash,
            offset,
            compressed_size,
            size,
            entry_type,
            subchunk_count,
            subchunk_index,
            checksum,
        )
    )


def entry_checksum(stored: bytes) -> int:
    """计算条目存储字节的 xxh3_64 校验和。"""
    return _native.wad_checksum(stored)


def compress_for_store(
    data: bytes, path_hint: str, compression: str = "auto"
) -> tuple[bytes, int]:
    """按打包策略返回存储字节及类型，可显式选择 raw 或 zstd。"""
    return _native.wad_compress(data, path_hint, compression)


class WADBuilder:
    """按路径哈希打包 v3.4 WAD。相同路径后写覆盖，相同存储内容共享偏移。"""

    def __init__(self) -> None:
        self._builder = _native.WadBuilder()

    def add(
        self, path: str, data: bytes | StrPath, *, compression: str = "auto"
    ) -> WADBuilder:
        """按包内路径添加条目。data 为文件路径时，保存时才读取文件内容。"""
        return self.add_by_hash(
            _native.wad_hash(path), data, compression=compression, name_hint=path
        )

    def add_by_hash(
        self,
        path_hash: int,
        data: bytes | StrPath,
        *,
        compression: str = "auto",
        name_hint: str = "",
    ) -> WADBuilder:
        """按已知哈希添加条目，name_hint 仅用于自动选择压缩方式。"""
        if self._builder.add(path_hash, data, name_hint, compression):
            logger.warning("重复条目覆盖: hash=%016x", path_hash)
        return self

    def save(self, output: StrPath) -> Path:
        """逐条写到同目录临时文件，成功后原子替换目标。"""
        path = Path(output)
        self._builder.save(path)
        logger.debug("WAD 已写入 %s", path)
        return path

    def to_bytes(self) -> bytes:
        """在内存中打包，返回完整 WAD 字节。"""
        return self._builder.to_bytes()


def rebuild(
    wad: WAD,
    replacements: dict[str | int, bytes | StrPath],
    output: StrPath | None,
    strict: bool,
) -> Path:
    """在 WAD 读取锁内调用。原位替换时交给绑定在提交前后关闭并重开源。"""
    source = wad._source_path
    if output is None:
        if source is None:
            raise ValueError("WAD 非文件来源, rebuild 必须指定 output")
        output = source
    path = Path(output)
    overwrite = source is not None and path.exists() and os.path.samefile(source, path)
    missing = _native.wad_rebuild(
        wad._data.end,
        wad._read_at,
        wad._directory,
        replacements,
        path,
        strict,
        wad if overwrite else None,
    )
    if missing:
        logger.warning("替换目标不存在: %s", missing)
    logger.debug("重写完成 %s", path)
    return path
