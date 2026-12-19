# 🐍 In the face of ambiguity, refuse the temptation to guess.
# 🐼 面对不确定性，拒绝妄加猜测
# @Author  : Virace
# @Email   : Virace@aliyun.com
# @Site    : x-item.com
# @Software: PyCharm
# @Create  : 2021/3/2 0:57
# @Update  : 2025/7/25 23:25
# @Detail  : WPK文件解析器，处理League of Legends中的WPK音频资源包


import struct
from typing import List

from league_tools._accelerator import check_fallback, get_native
from league_tools.core.integrity import Integrity
from league_tools.core.section import MediaArchive, WemFile

# 偏移由文件提供，不能让一条离群记录引发整包预读。
_MAX_DIRECTORY_BUFFER = 1024 * 1024


class WPKError(Exception):
    """WPK文件解析错误的基类"""

    pass


class WPKHeaderError(WPKError):
    """WPK文件头错误，表示不是一个有效的WPK文件"""

    pass


class WPKFormatError(WPKError):
    """WPK文件格式错误，在正确的文件头下解析失败"""

    pass


class WPK(Integrity, MediaArchive):
    """
    WPK文件解析器

    WPK是League of Legends使用的音频资源封装格式，包含多个WEM音频文件。
    文件结构:
    - 文件头: 'r3d2' 标识
    - 版本号: uint32
    - 文件数量: uint32
    - 文件偏移表: 每个文件的偏移量 (uint32 * 文件数量)
    - 文件数据: 包含偏移量、长度、文件名大小和UTF-16编码的文件名
    """

    __slots__ = [
        "version",  # WPK文件版本
        "file_count",  # 包含的文件数量
        "offsets",  # 文件偏移表
        "files",  # 解析出的文件列表
    ]

    # 文件头标识
    FILE_HEADER = b"r3d2"

    format_error = WPKFormatError

    def _read(self) -> None:
        self.files = []
        self.offsets = ()
        self.version = self.file_count = None
        header = self._data.bytes(12)
        if header[:4] != self.FILE_HEADER:
            self._report(0, "无效的 WPK 文件头", WPKHeaderError)
            return
        if len(header) != 12:
            self._report(len(header), "WPK 文件头截断")
            return
        self.version, self.file_count = struct.unpack_from("<II", header, 4)
        table_end = 12 + 4 * self.file_count
        if table_end > self._data.end:
            self._report(8, f"{self.file_count} 项偏移表越界")
            return
        offsets = self._data.bytes(table_end - 12)
        if len(offsets) != table_end - 12:
            self._report(12 + len(offsets), "WPK 偏移表截断")
            return
        self.offsets = struct.unpack(f"<{self.file_count}I", offsets)
        if not self.offsets:
            if self._data.end != table_end:
                self._report(8, "空目录后仍有数据")
            return

        # 只预读到最后一个描述符的起点，其余按需读，避免把 WEM 正文也读进来。
        order = sorted(range(self.file_count), key=self.offsets.__getitem__, reverse=True)
        last = self.offsets[order[0]]
        prefix = b""
        if table_end < last <= self._data.end - 12 and last - table_end <= _MAX_DIRECTORY_BUFFER:
            prefix = self._data.bytes(last - table_end)

        # 按物理顺序限制各描述符，最终按目录声明顺序返回，允许重复媒体 ID。
        native = get_native()
        records = {}
        limit = self._data.end
        for index in order:
            pos = self.offsets[index]
            if not table_end <= pos <= limit - 12:
                self._report(12 + 4 * index, f"记录 #{index} 描述符偏移 {pos} 越界或重叠")
                check_fallback("WPK 描述符偏移无效")
                continue
            try:
                item, end = self._descriptor(pos, limit, prefix, table_end)
            except (ValueError, WPKFormatError) as exc:
                self._report(pos, f"记录 #{index} {exc}")
                check_fallback("WPK 描述符损坏")
            else:
                # 末项确定目录终点后，批量处理已缓存的前缀。回退时复用本次读取。
                if native is not None and pos == last:
                    if self._read_prefix(offsets, prefix, item, end):
                        return
                    check_fallback("WPK 需要可缓存的升序目录前缀和数值型 WEM 名称")
                records[index] = item, end
            limit = pos
        if records and not self.diagnostics:
            # 允许偏移表后补零对齐。少报一项时多出的偏移不能当成填充。
            gap = limit - table_end
            if gap:
                self._data.seek(table_end, 0)
            if gap > 7 or (gap and self._data.bytes(gap) != bytes(gap)):
                self._report(table_end, "偏移表长度与首项位置不符")
        directory_end = max((end for _, end in records.values()), default=table_end)
        for i in range(self.file_count):
            if i not in records:
                continue
            item, _ = records[i]
            if item.offset < directory_end or item.offset + item.length > self._data.end:
                self._report(self.offsets[i], f"记录 #{i} {item.filename} 媒体越界或与目录重叠")
                continue
            self.files.append(item)

    def _read_prefix(self, table: bytes, prefix: bytes, last: WemFile, directory_end: int) -> bool:
        """仅在目录和所有媒体边界均通过校验后写入 files。"""
        if not prefix or not isinstance(prefix, bytes) or not isinstance(table, bytes):
            return False
        if last.offset < directory_end or last.offset + last.length > self._data.end:
            return False
        rows = get_native().wpk_prefix(table, prefix, directory_end, self._data.end)
        if rows is None:
            return False
        if self.offsets[0] != 12 + len(table):
            # 有对齐填充时，保持与逐条解析并检查填充后相同的流位置。
            self._data.seek(self.offsets[0], 0)
        self.files = [WemFile(*row) for row in rows]
        self.files.append(last)
        return True

    def _descriptor(self, pos: int, limit: int, prefix: bytes, base: int) -> tuple[WemFile, int]:
        """只在本记录的完整区间都已缓存时使用内存，仍以文件绝对偏移校验。"""
        buffered = limit - base <= len(prefix)
        if buffered:
            offset, length, units = struct.unpack_from("<III", prefix, pos - base)
        else:
            self._data.seek(pos, 0)
            fields = self._data.customize("<III", False)
            if not fields:
                raise WPKFormatError("描述符截断")
            offset, length, units = fields
        end = pos + 12 + 2 * units
        if not units or end > limit:
            raise WPKFormatError("文件名为空或越界")
        raw = prefix[pos - base + 12 : end - base] if buffered else self._data.bytes(2 * units)
        if len(raw) != 2 * units:
            raise WPKFormatError("文件名截断")
        name = raw.decode("utf-16le")
        media_id = int(name[:-4]) if name.endswith(".wem") else 0
        return WemFile(id=media_id, filename=name, offset=offset, length=length), end

    def _read_payload(self, item: WemFile, count: int | None = None) -> bytes:
        """前缀读取也校验完整的目录范围。"""
        if self._data is None:
            raise ValueError("WPK 已关闭")
        if min(item.offset, item.length) < 0 or item.offset + item.length > self._data.end:
            raise WPKFormatError(f"{self.source} @ {item.offset}: {item.filename} 数据越界")
        self._data.seek(item.offset, 0)
        size = item.length if count is None else count
        data = self._data.bytes(size)
        if len(data) != size:
            raise WPKFormatError(f"{self.source} @ {item.offset}: {item.filename} 数据截断")
        return data

    def extract_files(self) -> List[WemFile]:
        """显式容错时，读取失败的条目保留目录记录和诊断，data 为 None。"""
        for item in self.files:
            item.data = None
            try:
                item.data = self._read_payload(item)
            except WPKFormatError as exc:
                self._report(item.offset, str(exc))
        return self.files

    def __repr__(self):
        return f"WPK版本: {self.version}, 文件数量: {self.file_count}"
