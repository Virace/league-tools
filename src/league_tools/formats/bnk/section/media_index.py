"""独立的 DIDX 目录视图。"""

from league_tools import _native
from league_tools.core.section import SectionNoIdBNK, WemFile


class DIDXFormatError(_native.FormatError):
    """DIDX 长度或记录格式无效。"""


class DIDX(SectionNoIdBNK):
    """按原始顺序提供 DATA 中的媒体记录。"""

    __slots__ = ("files",)

    def _read(self) -> None:
        """交给与完整 BNK 相同的 Rust 目录解析器处理。"""
        data = self._data.bytes(self._data.end)
        if len(data) != self._data.end:
            raise DIDXFormatError("DIDX 区块截断")
        try:
            self.files: list[WemFile] = _native.bnk_index(data, WemFile)
        except ValueError as exc:
            raise DIDXFormatError(str(exc)) from exc

    def __repr__(self) -> str:
        return f"DIDX: 文件数量={len(self.files)}"
