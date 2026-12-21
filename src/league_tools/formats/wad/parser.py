"""WAD 路径、目录对象与独立游标适配。格式与区间计算由共享核心处理。"""

from __future__ import annotations

import logging
import os
import threading
from collections.abc import Callable, Iterable, Mapping
from dataclasses import InitVar, dataclass
from functools import partial
from pathlib import Path
from typing import NamedTuple

from league_tools import _native
from league_tools.core.binary import BinaryReader
from league_tools.core.section import Archive
from league_tools.core.window import EntryWindow, RangeSource
from league_tools.utils.type_hints import DataSource, StrPath

from .snapshot import WADSnapshot

logger = logging.getLogger(__name__)
WADFormatError = _native.WADFormatError
MalformedSubchunkError = _native.MalformedSubchunkError


@dataclass
class WADSection:
    """目录记录的 Python 投影。sha256 沿用历史字段名，实际为存储字节的 XXH3。"""

    path_hash: int
    offset: int
    compressed_size: int
    size: int
    type: int
    duplicate: bool = False
    first_subchunk_index: int | None = None
    sha256: int | None = None
    _ordinal: InitVar[int] = -1
    _count: InitVar[int | None] = None

    def __post_init__(self, _ordinal: int, _count: int | None) -> None:
        self._ordinal = _ordinal
        self.path: str | None = None
        if _count is None:
            # 手工创建条目仍可传入未拆分的类型字节。
            self.type, self.subchunk_count = _native.wad_type(self.type)
        else:
            self.subchunk_count = _count


class WadHeaderAnalyzer(Archive):
    """只读取版本头，计算包含完整目录的头部大小。"""

    __slots__ = ["file_count", "header_size", "version"]

    def _set_header(self, metadata: tuple[int, int, int, int]) -> None:
        major, minor, self.file_count, self.header_size = metadata
        self.version = [major, minor]
        logger.debug("WAD v%s.%s，共 %s 个条目", major, minor, self.file_count)

    def _read(self) -> None:
        self._set_header(_native.wad_header(self._data))


class _LocalWadWindow(EntryWindow):
    """直接借用本地 WAD 文件解析未压缩条目，游标仍属于此窗口。"""

    def __init__(
        self,
        owner: WAD,
        view: _native.WadWindow,
        read: Callable[[int, int], bytes],
        validate: Callable[[], None],
    ) -> None:
        super().__init__(view.size, partial(view.read, read), validate=validate)
        self._local: tuple[WAD, _native.WadWindow] | None = owner, view

    def _parse_native(self, parser, *args):
        """在同一个读取锁内验证窗口归属并解析，原位重建不能在中途换掉文件。"""
        local = self._local
        if local is None:
            raise ValueError("条目已关闭")
        owner, view = local
        with owner._read_lock:
            self.tell()
            result, position = parser(owner._data, view, *args)
            self.seek(position)
            return result

    def close(self) -> None:
        super().close()
        self._local = None


class FileIdentity(NamedTuple):
    dev: int
    ino: int
    size: int
    mtime_ns: int


class WAD(WadHeaderAnalyzer):
    """持有输入流，支持并发读取不同条目。原位重建后需重新选取条目。"""

    thread_safe_reads = True

    def __init__(
        self,
        data: DataSource | BinaryReader,
        *,
        name: str | None = None,
        subchunktoc: bytes | None = None,
    ) -> None:
        self._read_lock = threading.RLock()
        self._concurrent_read: Callable[[int, int], bytes] | None = None
        self._logical_name = name
        if isinstance(data, (str, os.PathLike)):
            self._open_path(data)
        else:
            self._source_path = None
            super().__init__(data)
        self._toc = subchunktoc

    def _open_path(self, path: StrPath) -> None:
        filename = os.fspath(path)
        self._source_path = (
            path if isinstance(path, Path) else Path(filename)
        ).absolute()
        try:
            self._data, self._directory = _native.WadDirectory.open_path(filename)
        except OSError as exc:
            exc.filename = filename
            if isinstance(exc, FileNotFoundError):
                logger.error("文件未找到: %s", exc)
            raise
        self._source = str(self._logical_name or filename)
        self._init_directory()

    @classmethod
    def from_source(
        cls,
        source: RangeSource,
        *,
        name: str | None = None,
        subchunktoc: bytes | None = None,
    ) -> WAD:
        """借用提供 size 和 read_at 的区间源，不要求本地文件或完整下载。

        name 可为客户端逻辑路径，如 data/final/champions/aatrox.wad.client。
        仅当来源显式声明 concurrent_reads=True 时并发调用 read_at。
        也可直接传入已解压的 subchunktoc。源提供 version 时会检查版本一致性。
        """
        wad = cls(
            EntryWindow.from_source(source),
            name=name or getattr(source, "name", None),
            subchunktoc=subchunktoc,
        )
        if getattr(source, "concurrent_reads", False) is True:
            wad._concurrent_read = source.read_at
        return wad

    @property
    def file_identity(self) -> FileIdentity | None:
        """查询当前打开的本地句柄。借用的来源返回 None。"""
        with self._read_lock:
            self._validate_source()
            if self._source_path is None:
                return None
            stat = self._data.fstat()
            return FileIdentity(
                stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns
            )

    @property
    def requested_bytes(self) -> int | None:
        """当前本地句柄累计请求字节数，含目录和重复读取。"""
        with self._read_lock:
            self._validate_source()
            return self._data.requested_bytes if self._source_path is not None else None

    def close(self) -> None:
        """关闭持有的文件流或借用区间源的窗口，所有条目窗口随之失效。"""
        with self._read_lock:
            self._concurrent_read = None
            super().close()

    def _read(self) -> None:
        self._source = str(
            self._logical_name or getattr(self._data.buffer, "name", "<WAD>")
        )
        self._stream_version = getattr(self._data.buffer, "version", None)
        self._directory = _native.WadDirectory(self._data)
        self._validate_source()
        self._init_directory()

    def _init_directory(self) -> None:
        self._set_header(self._directory.header())
        self._files: list[WADSection] | None = None
        self._selected: dict[int, WADSection] | tuple[WADSection, ...] = {}
        self._toc: bytes | None = None

    def _validate_source(self) -> None:
        if self._data is None:
            raise ValueError("WAD 已关闭")
        if self._source_path is not None:
            return
        stream = self._data.buffer
        if isinstance(stream, EntryWindow):
            # 即使命中目录、解压块或整条缓存，仍须检查区间源的固定版本。
            stream.tell()
        elif getattr(stream, "version", None) != self._stream_version:
            raise OSError("WAD 输入流的版本已改变")
        elif stream is None or getattr(stream, "closed", False):
            raise ValueError("WAD 输入流已关闭")

    def snapshot(self) -> WADSnapshot:
        """导出只读目录。直接使用原始行，不受可变 files 列表和条目对象影响。"""
        with self._read_lock:
            self._validate_source()
            return WADSnapshot(self._directory.snapshot())

    @property
    def files(self) -> list[WADSection]:
        """显式遍历才投影整个目录，已交付的单条记录仍保留对象身份。"""
        if not hasattr(self, "_directory"):
            return self._files
        with self._read_lock:
            self._validate_source()
            if isinstance(self._selected, dict):
                files = self._directory.entries(self._selected, WADSection)
                # 公开列表可被重排或替换元素，归属检查始终依据当初交付的记录。
                self._selected = tuple(files)
                self._files = files
            return self._files

    @files.setter
    def files(self, files: list[WADSection]) -> None:
        """允许无源目录的调用方自行提供记录。已打开的目录只能从原始来源取得。"""
        if hasattr(self, "_directory"):
            raise AttributeError("不能替换已打开的 WAD 目录")
        self._files = files

    @staticmethod
    def get_hash(path: str) -> int:
        """计算所有 WAD 版本使用的小写路径 XXH64。"""
        return _native.wad_hash(path)

    @staticmethod
    def get_hash_v34(path: str) -> int:
        """兼容早期单独命名的 v3.4 路径哈希入口。"""
        return WAD.get_hash(path)

    def _get_hash_for_path(self, path: StrPath) -> int:
        return self.get_hash(os.fspath(path))

    def find_entries(self, key: str | int) -> tuple[WADSection, ...]:
        """按包内路径或整数哈希查找，所有同哈希记录按目录原序返回。"""
        path_hash = self.get_hash(key) if isinstance(key, str) else key
        if not hasattr(self, "_directory"):
            return tuple(row for row in self.files if row.path_hash == path_hash)
        with self._read_lock:
            self._validate_source()
            if not 0 <= path_hash < 1 << 64:
                return ()
            return self._directory.find_entries(path_hash, self._selected, WADSection)

    def get_entry(self, key: str | int) -> WADSection:
        """取得唯一条目。缺失时抛出 KeyError，存在歧义时抛出 ValueError。"""
        entries = self.find_entries(key)
        if not entries:
            raise KeyError(key)
        if len(entries) > 1:
            raise ValueError(f"WAD 路径哈希不唯一 {key}")
        return entries[0]

    def _validate_entry(self, entry: WADSection) -> None:
        self._validate_source()
        i = getattr(entry, "_ordinal", -1)
        if isinstance(self._selected, dict):
            valid = self._selected.get(i) is entry
        else:
            valid = 0 <= i < len(self._selected) and self._selected[i] is entry
        if not valid:
            raise ValueError("WAD 条目不属于当前目录或已失效")

    def _read_at(
        self, offset: int, length: int, *, entry: WADSection | None = None
    ) -> bytes:
        """共享游标串行访问。无游标来源在锁外读取，返回后复核归属。"""
        with self._read_lock:
            if entry is not None:
                self._validate_entry(entry)
            else:
                self._validate_source()
            if (
                offset < self.header_size
                or length < 0
                or offset + length > self._data.end
            ):
                raise ValueError("WAD 数据越界")
            if self._source_path is not None:
                return self._data.read_at(offset, length)
            read = self._concurrent_read
            if read is None:
                self._data.seek(offset, 0)
                data = self._data.bytes(length)
                if not isinstance(self._data.buffer, EntryWindow):
                    self._validate_source()
        if read is not None:
            # 保留本次回调的强引用。关闭或换版可以先完成，但旧结果不能交付。
            data = read(offset, length) if length else b""
            with self._read_lock:
                if entry is None:
                    self._validate_source()
                else:
                    self._validate_entry(entry)
            if len(data) != length:
                raise OSError(
                    f"区间长度不符 @ {offset}，请求 {length}，收到 {len(data)}"
                )
        if len(data) != length:
            raise EOFError("WAD 数据截断")
        return data if isinstance(data, bytes) else bytes(data)

    def _access(
        self, entry: WADSection
    ) -> tuple[
        _native.WadDirectory, int, Callable[[int, int], bytes], str, bytes | None
    ]:
        """在一次加锁中取得当前目录和读取回调，后续每次回调再次确认条目归属。"""
        with self._read_lock:
            self._validate_entry(entry)
            return (
                self._directory,
                self._data.end,
                partial(self._read_at, entry=entry),
                self._source,
                self._toc,
            )

    def open_entry(self, entry: WADSection) -> EntryWindow:
        """打开独立游标。原始条目按范围读，子块按需读取，其余压缩条目整条解压。"""
        directory, size, read, name, toc = self._access(entry)
        view = directory.open_entry(size, read, entry._ordinal, name, toc)

        def validate() -> None:
            with self._read_lock:
                self._validate_entry(entry)

        if self._source_path is not None and view.is_raw:
            window = _LocalWadWindow(self, view, read, validate)
        else:
            window = EntryWindow(view.size, partial(view.read, read), validate=validate)
        window.source = f"{name}#{entry.path_hash:016x}[{entry._ordinal}]"
        return window

    def read_entry(self, entry: WADSection) -> bytes:
        """完整读取并校验条目，格式、校验和或数据源错误直接抛出。"""
        directory, size, read, name, toc = self._access(entry)
        return directory.read_entry(size, read, entry._ordinal, name, toc)

    @property
    def subchunk_toc(self) -> bytes:
        """显式请求完整块表。正常按需读取由 Rust 直接定位所需索引。"""
        if not hasattr(self, "_directory"):
            return self._toc
        with self._read_lock:
            self._validate_source()
            if self._toc is None:
                self._toc = self._directory.subchunk_toc(
                    self._data.end, self._read_at, self._source
                )
            return self._toc

    @subchunk_toc.setter
    def subchunk_toc(self, data: bytes) -> None:
        """为已复制、重命名或来自内存的 WAD 提供解压后的块表。"""
        self._toc = data

    def _decompress_subchunks(self, file: WADSection, data: bytes) -> bytes:
        return _native.wad_decode(file, data, self.subchunk_toc)

    def _decode(self, entry: WADSection, stored: bytes) -> bytes:
        if entry.type == 4:
            return self._decompress_subchunks(entry, stored)
        return _native.wad_decode(entry, stored, None)

    def extract_by_section(
        self,
        file: WADSection,
        file_path: StrPath,
        raw: bool = False,
        data: bytes | None = None,
    ) -> bytes | Path | None:
        """提取一个条目。可传已读存储字节，遇到重定向或解压失败时返回 None。"""
        if data is None or file._ordinal >= 0:
            with self._read_lock:
                self._validate_entry(file)
        if file.type == 2:
            return None
        try:
            data = self.read_entry(file) if data is None else self._decode(file, data)
        except WADFormatError as exc:
            logger.error("解压缩文件失败: %s", exc)
            return None
        if raw:
            return data
        path = Path(file_path)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def extract(
        self,
        paths: Iterable[StrPath],
        out_dir: StrPath | Callable[[StrPath], StrPath] = "",
        raw: bool = False,
    ) -> list[bytes | Path | None]:
        """按输入顺序批量提取。旧批量接口遇到重复哈希时取目录中最后一条。"""
        if not out_dir and not raw:
            raise ValueError("out_dir 与 raw 不能同时为空")
        results = []
        for path in paths:
            matches = self.find_entries(self._get_hash_for_path(path))
            if not matches:
                logger.warning("未找到路径: %s", path)
                results.append(None)
                continue
            target = out_dir(path) if callable(out_dir) else Path(out_dir) / path
            results.append(self.extract_by_section(matches[-1], target, raw))
        return results

    def extract_hash(
        self, hashtable: Mapping[str, str], out_dir: StrPath = ""
    ) -> list[Path]:
        """按十进制哈希字符串到输出相对路径的映射提取文件。"""
        result = []
        for file in self.files:
            path = hashtable.get(str(file.path_hash))
            if path is not None:
                target = Path(out_dir) / path
                if self.extract_by_section(file, target):
                    result.append(target)
        return result

    def rebuild(
        self,
        replacements: dict[str | int, bytes | StrPath],
        output: StrPath | None = None,
        *,
        strict: bool = True,
    ) -> Path:
        """重写为 v3.4 并替换指定条目。省略输出时须为文件来源，原位重开后旧窗口失效。"""
        from .builder import rebuild

        with self._read_lock:
            self._validate_source()
            return rebuild(self, replacements, output, strict)

    def _reopen(self, output: Path) -> None:
        """原位替换完成或失败后重开路径，并重新加载目录。"""
        self._open_path(output)
