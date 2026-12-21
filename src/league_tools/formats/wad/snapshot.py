"""脱离数据源的只读 WAD 目录。比较只使用目录证据，不读取条目正文。"""

from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass, field
from typing import Literal

from league_tools import _native


@dataclass(frozen=True, slots=True)
class WADSectionSignature:
    """比较用的目录字段，排除存储偏移及首个子块的位置。"""

    path_hash: int
    size: int
    compressed_size: int
    section_type: int
    subchunk_count: int
    duplicate: bool
    checksum: int | None


@dataclass(frozen=True, slots=True)
class WADSnapshotEntry:
    """按目录原序保留位置，仅供检查，不能用来打开活动条目。"""

    path_hash: int
    offset: int
    compressed_size: int
    size: int
    type: int
    duplicate: bool
    first_subchunk_index: int | None
    checksum: int | None
    ordinal: int
    subchunk_count: int

    @property
    def signature(self) -> WADSectionSignature:
        """返回独立签名。checksum 沿用目录原值，包括零和缺失值。"""
        return WADSectionSignature(
            self.path_hash,
            self.size,
            self.compressed_size,
            self.type,
            self.subchunk_count,
            self.duplicate,
            self.checksum,
        )


@dataclass(frozen=True, slots=True)
class WADSectionDiff:
    """一个路径哈希的比较结果，两侧签名均保留各自的目录原序。"""

    path_hash: int
    status: Literal["added", "removed", "changed", "unchanged"]
    old_sections: tuple[WADSectionSignature, ...]
    new_sections: tuple[WADSectionSignature, ...]


@dataclass(frozen=True, slots=True)
class WADDirectoryDiff:
    """按哈希升序排列的差异和两侧均未命中的指定路径。"""

    entries: tuple[WADSectionDiff, ...]
    missing_paths: tuple[str, ...]


@dataclass(frozen=True, slots=True, eq=False)
class WADSnapshot:
    """由 WAD.snapshot() 导出。只保留原生目录，不持有文件、窗口或解压缓存。"""

    _directory: _native.WadDirectory = field(repr=False)

    @property
    def version(self) -> tuple[int, int]:
        """WAD 格式的主次版本号。"""
        return self._directory.header()[:2]

    @property
    def file_count(self) -> int:
        """包括重复记录在内的条目总数。"""
        return self._directory.header()[2]

    @property
    def header_size(self) -> int:
        """包含目录行的头部字节数。"""
        return self._directory.header()[3]

    @property
    def files(self) -> tuple[WADSnapshotEntry, ...]:
        """按原序展开一次完整目录。只查少量条目时使用 find_entries。"""
        return tuple(self._directory.entries({}, WADSnapshotEntry))

    def find_entries(self, key: str | int) -> tuple[WADSnapshotEntry, ...]:
        """返回与路径或整数哈希匹配的所有记录。"""
        path_hash = _native.wad_hash(key) if isinstance(key, str) else key
        if not 0 <= path_hash < 1 << 64:
            return ()
        return self._directory.find_entries(path_hash, {}, WADSnapshotEntry)

    def diff(
        self, other: WADSnapshot, *, paths: Iterable[str] | None = None
    ) -> WADDirectoryDiff:
        """比较两份目录。None 比较全部哈希，空集合不比较，字符串表示单个路径。"""
        if isinstance(paths, str):
            paths = (paths,)
        focus = {
            path: _native.wad_hash(path) for path in (() if paths is None else paths)
        }
        if paths is not None and not focus:
            return WADDirectoryDiff((), ())
        groups = self._directory.diff(
            other._directory, set(focus.values()), WADSectionSignature, WADSectionDiff
        )
        found = {group.path_hash for group in groups} if focus else set()
        return WADDirectoryDiff(
            groups,
            tuple(path for path, key in focus.items() if key not in found),
        )
