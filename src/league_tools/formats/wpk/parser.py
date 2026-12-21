# 🐍 In the face of ambiguity, refuse the temptation to guess.
# 🐼 面对不确定性，拒绝妄加猜测
# @Author  : Virace
# @Email   : Virace@aliyun.com
# @Site    : x-item.com
# @Software: PyCharm
# @Create  : 2021/3/2 0:57
# @Update  : 2025/7/25 23:25
# @Detail  : WPK文件解析器，处理League of Legends中的WPK音频资源包


from functools import cached_property

from league_tools import _native
from league_tools.core.integrity import Integrity
from league_tools.core.section import MediaArchive, WemFile
from league_tools.formats.wad.parser import _LocalWadWindow


class WPKError(_native.FormatError):
    """WPK 文件解析错误的基类。"""


class WPKHeaderError(WPKError):
    """头部标识不符合 WPK 格式。"""


class WPKFormatError(WPKError):
    """目录结构或媒体范围无效。"""


class WPK(Integrity, MediaArchive):
    """持有输入流的 WPK 目录。通过 read_wem 按记录或唯一媒体 ID 读取。"""

    __slots__ = ("_directory", "_records", "file_count", "version")
    FILE_HEADER = b"r3d2"
    format_error = WPKFormatError

    def _read(self) -> None:
        """保存完整的原生目录，只在查询时构造所选的 Python 记录。"""
        self._records: dict[int, WemFile] | tuple[WemFile, ...] = {}
        stream = self._data.buffer
        if isinstance(stream, _LocalWadWindow):
            result = stream._parse_native(_native.wpk_from_window, self.strict)
        else:
            result = _native.wpk_directory(self._data, self.strict)
        self._directory, self.version, self.file_count, issues = result
        for offset, reason, header in issues:
            self._report(offset, reason, WPKHeaderError if header else WPKFormatError)

    @cached_property
    def offsets(self) -> tuple[int, ...]:
        """按目录声明顺序返回描述符的原始偏移。"""
        return self._directory.offsets()

    @cached_property
    def files(self) -> list[WemFile]:
        """按目录原序展开全部有效记录，复用此前已选中的对象。"""
        if isinstance(self._records, dict):
            rows = self._directory.files(self._records, WemFile)
            # 调用方会给公开列表排序，保留 Rust 原序号到具体记录的对应关系。
            self._records = tuple(rows)
            return rows
        return list(self._records)

    def find_media(self, media_id: int) -> tuple[WemFile, ...]:
        """按原序返回全部同号记录，单次查询无需展开整个目录。"""
        if not 0 <= media_id <= 0xFFFFFFFF:
            return ()
        return self._directory.find_media(media_id, self._records, WemFile)

    def _read_payload(self, item: WemFile, count: int | None = None) -> bytes:
        """按核定区间直接读取 Python 字节串，避免将媒体正文来回复制。"""
        if self._data is None:
            raise ValueError("WPK 已关闭")
        try:
            size = _native.wpk_read_length(
                self._data.end, item.offset, item.length, count
            )
        except (ValueError, OverflowError) as exc:
            raise WPKFormatError(
                f"{self.source} @ {item.offset}: {item.filename} 数据越界"
            ) from exc
        self._data.seek(item.offset, 0)
        data = self._data.bytes(size)
        if len(data) != size:
            raise WPKFormatError(
                f"{self.source} @ {item.offset}: {item.filename} 数据截断"
            )
        return data

    def extract_files(self) -> list[WemFile]:
        """显式容错时，读取失败的条目保留目录记录和诊断，data 为 None。"""
        for item in self.files:
            item.data = None
            try:
                item.data = self._read_payload(item)
            except WPKFormatError as exc:
                self._report(item.offset, str(exc))
        return self.files

    def __repr__(self) -> str:
        return f"WPK版本: {self.version}, 文件数量: {self.file_count}"
