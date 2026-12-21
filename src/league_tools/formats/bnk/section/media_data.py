"""独立的 DATA 正文视图。"""

from league_tools import _native
from league_tools.core.section import SectionNoIdBNK, WemFile


class DATAFormatError(_native.FormatError):
    """媒体超出独立 DATA 区块或读取失败。"""


class DATA(SectionNoIdBNK):
    """只接收 DATA 正文，记录偏移均从正文起点计算。"""

    def get_files(self, files: list[WemFile]) -> list[WemFile]:
        """按 DIDX 记录逐一填充 data，保留输入列表与记录身份。"""
        for item in files:
            if not all(0 <= n < 1 << 32 for n in (item.id, item.offset, item.length)):
                raise DATAFormatError("DIDX 记录字段超出 u32 范围")
            item.data = _native.bnk_data(self._data, item.id, item.offset, item.length)
        return files

    def __repr__(self) -> str:
        return f"DATA: 区块大小={self._data.end}字节"
