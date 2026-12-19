"""解析 WAD 目录并按条目读取、解压和重建资源。

格式参考：
https://github.com/Pupix/lol-wad-parser/tree/master/lib
https://github.com/CommunityDragon/CDTB/blob/master/cdtb/wad.py
"""

import gzip
import logging
import os
import struct
import sys
import threading
from bisect import bisect_left, bisect_right
from dataclasses import dataclass
from functools import cached_property, lru_cache
from operator import le
from pathlib import Path
from typing import AnyStr, Callable, Dict, List, Optional, Union

import xxhash

from league_tools._accelerator import RustBackendError, check_fallback, get_native
from league_tools.core.section import Archive
from league_tools.core.window import EntryWindow
from league_tools.formats.wad.builder import (
    TYPE_RAW,
    V34_ENTRY_SIZE,
    V34_HEADER_SIZE,
    WAD_MAGIC,
    WAD_VERSION,
    atomic_writer,
    compress_for_store,
    entry_checksum,
    pack_entry_v34,
)
from league_tools.utils.type_hints import StrPath

from .codec import backend

logger = logging.getLogger(__name__)


class MalformedSubchunkError(Exception):
    """子块数据无效或解压失败"""

    def __init__(self, message=""):
        super().__init__(message or "无效的子块数据")


@dataclass(frozen=True, slots=True)
class _Block:
    index: int
    offset: int
    start: int
    stored: int
    size: int
    checksum: int

    def decode(self, data: bytes) -> bytes:
        if xxhash.xxh3_64_intdigest(data) != self.checksum:
            raise MalformedSubchunkError(f"块 {self.index} 校验失败")
        if self.stored != self.size:
            data = backend().decompress(data)
        if len(data) != self.size:
            raise MalformedSubchunkError(f"块 {self.index} 解压长度不符")
        return data


@dataclass
class WADSection:
    """
    表示 WAD 文件中的单个文件条目。

    :param path_hash: 文件路径的哈希值，用于在 WAD 存档中唯一标识文件。
    :param offset: 文件数据在 WAD 存档中的字节偏移量，表示从文件头开始的位置。
    :param compressed_size: 文件数据的压缩大小，以字节为单位。
    :param size: 文件解压缩后的大小，以字节为单位。
    :param type: 文件类型，指示文件数据的存储或压缩方式。
    :param duplicate: 是否是重复的文件条目。默认为 False。
    :param first_subchunk_index: 如果文件被分割为子块，则表示第一个子块在子块表中的索引。默认为 None。
    :param sha256: 条目校验和。历史命名沿用 sha256，实际语义为 xxh3_64(条目存储字节)。
                   默认为 None。
    """

    path_hash: int
    offset: int
    compressed_size: int
    size: int
    type: int
    duplicate: bool = False
    first_subchunk_index: Optional[int] = None
    sha256: Optional[int] = None

    def __post_init__(self):
        self._ordinal = -1
        self.subchunk_count = (self.type & 0xF0) >> 4
        self.type = self.type & 0xF
        self.path = None  # 文件路径，通过哈希表解析


_V34_ROW = struct.Struct("<QIIIBBHQ")


class _V34Directory:
    """保留原始目录，按序号复用已交给调用方的条目。由 WAD 的读取锁保护。"""

    def __init__(self, data: bytes) -> None:
        self.data = data
        self.selected: dict[int, WADSection] = {}
        self.keys = memoryview(data).cast("Q")[:: V34_ENTRY_SIZE // 8]

    @cached_property
    def ordered(self) -> bool:
        """首次按键查询时验证小端哈希顺序，纯遍历无需扫描两遍。"""
        if sys.byteorder != "little":
            return False
        native = get_native()
        if native is not None and isinstance(self.data, bytes):
            return native.wad_sorted(self.data)
        check_fallback("WAD 目录排序检查需要字节数据")
        return all(map(le, self.keys, self.keys[1:]))

    def find(self, key: int) -> tuple[WADSection, ...]:
        """二分定位所有同哈希记录，保留目录顺序。"""
        native = get_native()
        if native is not None and isinstance(self.data, bytes) and type(key) is int and 0 <= key < 1 << 64:
            start, stop = native.wad_range(self.data, key)
        else:
            check_fallback("WAD 目录查询需要字节数据和 64 位无符号整数哈希")
            start = bisect_left(self.keys, key)
            stop = bisect_right(self.keys, key, start)
        result = []
        for i in range(start, stop):
            entry = self.selected.get(i)
            if entry is None:
                h, offset, stored, size, kind, hi, lo, checksum = _V34_ROW.unpack_from(
                    self.data, i * V34_ENTRY_SIZE
                )
                entry = WADSection(h, offset, stored, size, kind, False, (hi << 16) | lo, checksum)
                entry._ordinal = i
                self.selected[i] = entry
            result.append(entry)
        return tuple(result)

    def materialize(self) -> list[WADSection]:
        """显式访问 files 时仍返回普通列表。"""
        # 常规全量遍历直接批量构建，仅在已有查询时才为选中的条目保留身份。
        files = [
            WADSection(key, offset, stored, size, kind, False, (hi << 16) | lo, checksum)
            for key, offset, stored, size, kind, hi, lo, checksum in _V34_ROW.iter_unpack(self.data)
        ]
        for i, entry in enumerate(files):
            entry._ordinal = i
        for i, entry in self.selected.items():
            files[i] = entry
        return files


class WadHeaderAnalyzer(Archive):
    """
    文件头分析
    用来计算文件头大小，只需要4 + 268 + 4 字节
    """

    __slots__ = ["version", "file_count", "header_size"]

    def _read(self):
        # 4
        head, *self.version = self._data.customize("<2sBB", False)

        logger.debug(f"读取WAD文件头: 标识={head.decode('ascii', errors='backslashreplace')}, 版本={self.version}")

        if head != b"RW":
            error_msg = f"错误的文件头: {head.decode('ascii', errors='backslashreplace')}"
            logger.error(error_msg)
            raise ValueError(error_msg)

        if not 1 <= self.version[0] <= 3:
            error_msg = f"不支持的WAD文件版本: {self.version}"
            logger.error(error_msg)
            raise ValueError(error_msg)

        self.header_size = 4

        # 根据版本解析文件头
        logger.debug(f"解析WAD版本{self.version[0]}.{self.version[1]}文件头")
        self.file_count = getattr(self, f"_v{self.version[0]}")()
        logger.debug(f"WAD文件包含 {self.file_count} 个文件条目")

        # 计算头部大小
        if self.version[0] == 1:
            self.header_size += self.file_count * 24
        else:
            self.header_size += self.file_count * 32

        logger.debug(f"WAD头部总大小: {self.header_size} 字节")

    def _v1(self):
        _entry_header_offset, _entry_header_cell_size, file_count = self._data.customize("<HHL", False)
        self.header_size += 8
        logger.debug(f"解析v1头部: entry_offset={_entry_header_offset}, cell_size={_entry_header_cell_size}")
        return file_count

    def _v2(self):
        ECDSA_length = self._data.customize("<B")
        if ECDSA_length is None or ECDSA_length > 83:
            raise ValueError("WAD 签名长度无效")
        _ECDSA = self._data.bytes(ECDSA_length)
        _ECDSA_padding = self._data.bytes(83 - ECDSA_length)
        _files_checksum, _entry_header_offset, _entry_header_cell_size, file_count = self._data.customize(
            "<QHHL", False
        )
        self.header_size += 100
        logger.debug(
            f"解析v2头部: ECDSA长度={ECDSA_length}, 文件校验和={_files_checksum:x}, "
            f"entry_offset={_entry_header_offset}, cell_size={_entry_header_cell_size}"
        )
        return file_count

    def _v3(self):
        """
        256 + 12
        :return:
        """
        _ECDSA = self._data.bytes(256)
        _files_checksum, file_count = self._data.customize("<QL", False)
        self.header_size += 268
        logger.debug(f"解析v3头部: 文件校验和={_files_checksum:x}")
        return file_count


class WAD(WadHeaderAnalyzer):
    """保存 WAD 目录，允许多个线程并发提取只读条目。

    同一对象的定位和读取受独立锁保护，解压与输出在锁外进行。
    调用方不得在提取期间重建文件、关闭流或修改条目表。
    """

    thread_safe_reads = True

    def __init__(self, data):
        self._read_lock = threading.RLock()
        super().__init__(data)

    def close(self):
        with self._read_lock:
            super().close()

    def _read(self) -> None:
        """读取目录，原位重建时使旧索引失效。"""
        self._source = getattr(self._data.buffer, "name", "<WAD>")
        # rebuild 原位替换后会重新初始化对象，旧目录索引不能继续使用。
        self.__dict__.pop("_entries", None)
        self.__dict__.pop("subchunk_toc", None)
        logger.debug("开始解析WAD文件结构")
        super()._read()

        if self.header_size > self._data.end:
            raise ValueError("WAD 目录越界")

        # 一次读取目录，避免逐项定位、拆包和构造跟踪日志。
        stride = 24 if self.version[0] == 1 else 32
        directory = self._data.bytes(stride * self.file_count)
        if len(directory) != stride * self.file_count:
            raise EOFError("WAD 目录截断")
        if self.version[0] == 3 and self.version[1] > 3:
            self._directory = _V34Directory(directory)
        else:
            fmt = "<QIIII" if self.version[0] == 1 else "<QIIIB?HQ"
            self.files = [WADSection(*row) for row in struct.iter_unpack(fmt, directory)]
            for ordinal, entry in enumerate(self.files):
                entry._ordinal = ordinal

    @property
    def files(self) -> list[WADSection]:
        """完整目录。单条查询后再遍历时，已选中的条目仍是原对象。"""
        if isinstance(self._directory, _V34Directory):
            with self._read_lock:
                if isinstance(self._directory, _V34Directory):
                    self._directory = self._directory.materialize()
        return self._directory

    @files.setter
    def files(self, files: list[WADSection]) -> None:
        self._directory = files
        self.__dict__.pop("_entries", None)

    @cached_property
    def _entries(self) -> dict[int, list[WADSection]]:
        """在第一次路径提取时建立索引，后续批次复用同一目录。"""
        result = {}
        for entry in self.files:
            result.setdefault(entry.path_hash, []).append(entry)
        return result

    @staticmethod
    def get_hash(path: str) -> int:
        """
        计算给定路径的哈希值（小写路径的 xxh64，所有 WAD 版本一致）。

        :param path: 文件路径字符串。
        :return: 64位哈希值。
        """
        hash_value = xxhash.xxh64_intdigest(path.lower().encode("utf-8"))
        logger.debug(f"计算路径哈希: {path} -> {hash_value:x}")
        return hash_value

    @staticmethod
    def get_hash_v34(path: str) -> int:
        """
        同 get_hash，保留用于兼容旧调用。

        :param path: 文件路径字符串。
        :return: 64位哈希值。
        """
        return WAD.get_hash(path)

    def _get_hash_for_path(self, path: str) -> int:
        """
        计算条目路径哈希。
        """
        return self.get_hash(path)

    def find_entries(self, key: str | int) -> tuple[WADSection, ...]:
        """保留目录顺序和同哈希的所有来源。"""
        path_hash = self.get_hash(key) if isinstance(key, str) else key
        if isinstance(self._directory, _V34Directory):
            with self._read_lock:
                table = self._directory
                if isinstance(table, _V34Directory):
                    if table.ordered:
                        return table.find(path_hash)
                    check_fallback("WAD 目录未按小端哈希升序排列")
                    self._directory = table.materialize()
        check_fallback("WAD 查询需要尚未展开的 v3.4 有序目录")
        return tuple(self._entries.get(path_hash, ()))

    def get_entry(self, key: str | int) -> WADSection:
        """按包内路径或整数哈希定位，缺失时抛出 KeyError。"""
        entries = self.find_entries(key)
        if not entries:
            raise KeyError(key)
        if len(entries) > 1:
            raise ValueError(f"WAD 路径哈希不唯一 {key}")
        return entries[0]

    def _validate_entry(self, entry: WADSection) -> None:
        if self._data is None:
            raise ValueError("WAD 已关闭")
        i = entry._ordinal
        if isinstance(self._directory, _V34Directory):
            valid = self._directory.selected.get(i) is entry
        else:
            valid = 0 <= i < len(self._directory) and self._directory[i] is entry
        if not valid:
            raise ValueError("WAD 条目不属于当前目录或已失效")

    def _read_at(self, offset: int, length: int, *, entry=None) -> bytes:
        with self._read_lock:
            if entry is not None:
                self._validate_entry(entry)
            if offset < self.header_size or length < 0 or offset + length > self._data.end:
                raise ValueError("WAD 数据越界")
            self._data.seek(offset, 0)
            data = self._data.bytes(length)
        if len(data) != length:
            raise EOFError("WAD 数据截断")
        return data

    def open_entry(self, entry: WADSection):
        """独立游标。类型 0 按范围读，类型 4 按块读，类型 1、3 整条解压。"""
        with self._read_lock:
            self._validate_entry(entry)
            start = entry.offset
            if start < self.header_size or start + entry.compressed_size > self._data.end:
                raise ValueError("WAD 条目越界")
            if entry.type == 4:
                blocks = self._blocks(entry)

        if entry.type == 0:
            if entry.size != entry.compressed_size:
                raise ValueError("原始条目长度不一致")

            def read_at(pos, count):
                return self._read_at(start + pos, count, entry=entry)

        elif entry.type == 4:

            @lru_cache(maxsize=2)
            def load(block):
                data = self._read_at(start + block.offset, block.stored, entry=entry)
                return block.decode(data)

            def read_at(pos, count):
                end = pos + count
                return b"".join(
                    load(block)[max(0, pos - block.start) : end - block.start]
                    for block in blocks
                    if block.start < end and pos < block.start + block.size
                )
        else:
            data = self.read_entry(entry)

            def read_at(pos, count):
                return data[pos : pos + count]

        def validate():
            with self._read_lock:
                self._validate_entry(entry)

        window = EntryWindow(entry.size, read_at, validate=validate)
        window.source = f"{self._source}#{entry.path_hash:016x}[{entry._ordinal}]"
        return window

    def read_entry(self, entry: WADSection) -> bytes:
        """完整读取一个条目，严格报告格式和长度错误。"""
        stored = self._read_at(entry.offset, entry.compressed_size, entry=entry)
        return self._decode(entry, stored)

    def _decode(self, entry: WADSection, stored: bytes) -> bytes:
        if len(stored) != entry.compressed_size:
            raise ValueError("WAD 存储长度不一致")
        if entry.type == 0:
            data = stored
        elif entry.type == 1:
            data = gzip.decompress(stored)
        elif entry.type == 3:
            data = backend().decompress(stored)
        elif entry.type == 4:
            data = self._decompress_subchunks(entry, stored)
        else:
            raise ValueError(f"无法读取条目类型 {entry.type}")
        if len(data) != entry.size:
            raise ValueError(f"WAD 逻辑长度不一致，期望 {entry.size}，实际 {len(data)}")
        return data

    @cached_property
    def subchunk_toc(self) -> bytes:
        """按客户端相对路径查找块表。非标准路径可显式赋值解压后的表。"""
        name = str(getattr(self._data.buffer, "name", "")).lower().replace("\\", "/")
        relative = name.rsplit("/data/final/", 1)[-1]
        if relative != name:
            relative = "data/final/" + relative
        key = relative.removesuffix(".client") + ".subchunktoc"
        matches = self.find_entries(key)
        if len(matches) != 1 or matches[0].type not in (0, 3):
            raise MalformedSubchunkError(f"找不到可读取的块表 {key}")
        return self.read_entry(matches[0])

    def _blocks(self, file: WADSection):
        toc = self.subchunk_toc
        first = file.first_subchunk_index
        count = file.subchunk_count
        if first is None or first < 0 or not count or len(toc) % 16 or first + count > len(toc) // 16:
            raise MalformedSubchunkError("块表范围无效")
        blocks = []
        offset = start = 0
        for i in range(first, first + count):
            stored, size, checksum = struct.unpack_from("<IIQ", toc, i * 16)
            blocks.append(_Block(i, offset, start, stored, size, checksum))
            offset += stored
            start += size
        if offset != file.compressed_size or start != file.size:
            raise MalformedSubchunkError("块表与条目长度不符")
        return blocks

    def _decompress_subchunks(self, file: WADSection, data: bytes) -> bytes:
        if len(data) != file.compressed_size:
            raise MalformedSubchunkError("条目存储长度不符")
        if file._ordinal >= 0:
            with self._read_lock:
                self._validate_entry(file)
                blocks = self._blocks(file)
        else:
            blocks = self._blocks(file)
        return b"".join(block.decode(data[block.offset : block.offset + block.stored]) for block in blocks)

    def extract_by_section(
        self, file: WADSection, file_path: StrPath, raw: bool = False, data: bytes | None = None
    ):
        """提取一个条目，读取完成后在锁外解压与写出。

        Args:
            file: 当前目录中的目标条目。
            file_path: 输出文件路径；raw 模式下不使用。
            raw: 是否直接返回解压后的字节。
            data: 可选的已读取压缩字节，省去源文件读取。

        Returns:
            条目字节或输出路径；无法解压或遇到重定向时返回 None。
        """
        logger.debug(
            f"提取文件: hash={file.path_hash:x}, 类型={file.type}, 大小={file.size}(压缩:{file.compressed_size})"
        )

        if data is None or file._ordinal >= 0:
            with self._read_lock:
                self._validate_entry(file)
        if file.type == 2:
            return None
        try:
            data = self.read_entry(file) if data is None else self._decode(file, data)
        except RustBackendError:
            raise
        except Exception as e:
            logger.error(f"解压缩文件失败: {e}")
            return None

        if raw:
            logger.debug("返回原始数据")
            return data
        else:
            file_path = Path(file_path)
            file_path.parent.mkdir(parents=True, exist_ok=True)
            logger.debug(f"写入文件: {file_path}")
            with open(file_path, "wb") as f:
                f.write(data)
            logger.debug(f"文件写入成功: {file_path}")
            return file_path

    def extract(self, paths: List[StrPath], out_dir: Union[AnyStr, Callable] = "", raw: bool = False) -> List:
        """复用目录索引，按输入路径顺序返回提取结果。

        Args:
            paths: 待提取的逻辑路径。
            out_dir: 输出目录或生成目标路径的函数。
            raw: 是否返回字节而不写文件。

        Returns:
            与输入逐项对应的结果；未命中或提取失败的项为 None。

        Raises:
            ValueError: 未启用 raw 且没有提供输出位置。
        """
        if not out_dir and not raw:
            error_msg = "out_dir 与 raw 不能同时为空"
            logger.error(error_msg)
            raise ValueError(error_msg)

        logger.debug(f"开始提取 {len(paths)} 个文件")
        results = []
        for i, path in enumerate(paths):
            logger.debug(f"[{i + 1}/{len(paths)}] 提取文件: {path}")
            path_hash = self._get_hash_for_path(path)
            matches = self.find_entries(path_hash)
            # 旧批量接口遇到同哈希时取最后一条。
            matched_file = matches[-1] if matches else None

            if matched_file:
                logger.debug(f"找到匹配文件: hash={path_hash:x}, 偏移={matched_file.offset}")
                if callable(out_dir):
                    file_path = out_dir(path)
                    logger.debug(f"使用路径生成函数，结果: {file_path}")
                else:
                    file_path = Path(out_dir) / path
                    logger.debug(f"输出路径: {file_path}")
                result = self.extract_by_section(matched_file, file_path, raw)
                results.append(result)
            else:
                logger.warning(f"未找到路径: {path}, hash={path_hash:x}")
                results.append(None)

        logger.debug(f"提取完成: 成功{sum(1 for r in results if r is not None)}/{len(paths)}")
        return results

    def extract_hash(self, hashtable: Dict[str, str], out_dir: str = "") -> List:
        """
        提供哈希表, 解包文件.
        :param hashtable:  {'hash:10': 'path:str'}
        :param out_dir: 输出文件夹
        :return:
        """
        logger.debug(f"使用哈希表提取文件，哈希表大小: {len(hashtable)}, 输出目录: {out_dir}")

        ret = []
        match_count = 0

        for file in self.files:
            hash_str = str(file.path_hash)
            if hash_str in hashtable:
                match_count += 1
                path = hashtable[hash_str]
                logger.debug(f"匹配哈希: {hash_str} -> {path}")
                file_path = Path(out_dir) / Path(path).as_posix()
                result = self.extract_by_section(file, file_path)
                if result:
                    ret.append(file_path)

        logger.debug(f"哈希提取完成: 匹配{match_count}/{len(self.files)}, 成功提取{len(ret)}")
        return ret

    def rebuild(
        self,
        replacements: Dict[Union[str, int], Union[bytes, StrPath]],
        output: Optional[StrPath] = None,
        *,
        strict: bool = True,
    ) -> Path:
        """
        以 v3.4 全量重写 WAD 并替换指定条目。

        未替换条目按存储字节原样搬运(不解压重压)，type/subchunk/checksum 保留，
        仅重算 offset，旧文件中共享数据的条目在新文件中继续共享；
        替换条目沿用原条目的存储方式(原条目未压缩则原样存储，其余按
        .bnk/.wpk 原样、其他 zstd)，重算 size/checksum，subchunk 字段清零。
        输出版本恒为 3.4。

        :param replacements: {WAD内部路径 或 path_hash: bytes 或本地文件路径}
        :param output: 输出路径；None 表示覆盖源文件(仅当 WAD 从文件路径打开时可用)，
                       覆盖源文件后本对象会自动重新打开，可继续使用
        :param strict: True 时任一替换目标未命中抛 KeyError；False 时跳过并告警
        :return: 输出文件路径
        """
        with self._read_lock:
            if self._data is None:
                raise ValueError("WAD 已关闭")
            return self._rebuild(replacements, output, strict)

    def _replace_source(self, temporary, output):
        """Windows 替换前释放源句柄。替换失败也重新打开原包。"""
        self.close()
        try:
            os.replace(temporary, output)
        finally:
            super().__init__(output)

    def _rebuild(self, replacements, output, strict):
        resolved: Dict[int, tuple] = {}
        missing = []
        for key, data in replacements.items():
            name_hint = ""
            if isinstance(key, str):
                name_hint = key
                path_hash = self.get_hash(key)
            else:
                path_hash = key
            matches = self.find_entries(path_hash)
            if not matches:
                missing.append(key)
                continue
            if len(matches) != 1 or path_hash in resolved:
                raise ValueError(f"WAD 替换目标不唯一 {path_hash:016x}")
            if not isinstance(data, bytes):
                data = Path(data).read_bytes()
            resolved[path_hash] = (data, name_hint)

        if missing:
            message = f"替换目标不存在: {missing}"
            if strict:
                raise KeyError(message)
            logger.warning(message)

        src_path = getattr(self._data.buffer, "name", None)
        if output is None:
            if not src_path:
                raise ValueError("WAD 非文件来源, rebuild 必须指定 output")
            output = src_path
        output = Path(output)
        overwrite_source = bool(src_path) and output.exists() and os.path.samefile(src_path, output)

        entries = sorted(self.files, key=lambda f: f.path_hash)
        logger.debug(f"开始重写WAD: {len(entries)} 个条目, 替换 {len(resolved)} 个")
        with atomic_writer(output, replace=self._replace_source if overwrite_source else None) as writer:
            writer.bytes(WAD_MAGIC)
            writer.customize("<BB", *WAD_VERSION)
            writer.bytes(b"\x00" * 256)
            writer.customize("<Q", 0)
            writer.customize("<L", len(entries))
            writer.bytes(b"\x00" * (V34_ENTRY_SIZE * len(entries)))

            toc = []
            new_dedup: Dict[int, int] = {}  # 新数据 checksum -> 新 offset
            # (旧 offset, 存储大小) -> 新 offset。空条目可能与真实数据共享
            # 同一 offset,仅按 offset 去重会让真实条目指向未写入的数据
            moved: Dict[tuple, int] = {}
            for entry in entries:
                if entry.path_hash in resolved:
                    data, name_hint = resolved[entry.path_hash]
                    compression = "raw" if entry.type == TYPE_RAW else "auto"
                    stored, entry_type = compress_for_store(data, name_hint, compression)
                    checksum = entry_checksum(stored)
                    offset = new_dedup.get(checksum)
                    if offset is None:
                        offset = writer.tell()
                        writer.bytes(stored)
                        new_dedup[checksum] = offset
                    toc.append(
                        pack_entry_v34(entry.path_hash, offset, len(stored), len(data), entry_type, 0, 0, checksum)
                    )
                else:
                    moved_key = (entry.offset, entry.compressed_size)
                    offset = moved.get(moved_key)
                    if offset is None:
                        stored = self._read_at(entry.offset, entry.compressed_size)
                        offset = writer.tell()
                        writer.bytes(stored)
                        moved[moved_key] = offset
                    toc.append(
                        pack_entry_v34(
                            entry.path_hash,
                            offset,
                            entry.compressed_size,
                            entry.size,
                            entry.type,
                            entry.subchunk_count,
                            entry.first_subchunk_index or 0,
                            entry.sha256 or 0,
                        )
                    )

            writer.seek(V34_HEADER_SIZE)
            writer.bytes(b"".join(toc))

        logger.debug(f"重写完成: {output}")
        return output
