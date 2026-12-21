"""BNK 头部的 Python 数据视图。"""

from __future__ import annotations

from league_tools import _native
from league_tools.core.section import SectionNoId

_HeaderFields = tuple[
    int, int, int, int, int | None, int | None, bytes | None, int, int
]


class BKHD(SectionNoId):
    """不含标识和区块长度的 BKHD 正文。"""

    __slots__ = (
        "alignment",
        "alt_values",
        "bank_hash",
        "bank_version",
        "device_allocated",
        "language_id",
        "project_id",
        "soundbank_id",
        "soundbank_type",
    )

    @classmethod
    def _from_fields(cls, fields: _HeaderFields) -> BKHD:
        """打开整个 BNK 时复用 Rust 已解析的字段，不二次读取 BKHD。"""
        header = cls.__new__(cls)
        header._data = None
        header._assign(fields)
        return header

    def _assign(self, fields: _HeaderFields) -> None:
        """投影读自同一份 BKHD 的必需字段与可选字段。"""
        (
            self.bank_version,
            self.soundbank_id,
            self.language_id,
            self.alt_values,
            self.project_id,
            self.soundbank_type,
            self.bank_hash,
            self.alignment,
            self.device_allocated,
        ) = fields

    def _read(self) -> None:
        """独立打开区块时直接把正文交给共享解析器。"""
        self._data.seek(0, 0)
        self._assign(_native.bnk_header(self._data.bytes()))

    def __repr__(self) -> str:
        base = (
            f"版本: {self.bank_version}, 资源库ID: {self.soundbank_id}, "
            f"语言ID: {self.language_id}, 对齐值: {self.alignment}"
        )
        if self.project_id is not None:
            base += f", 项目ID: {self.project_id}"
        if self.soundbank_type is not None:
            base += f", 资源库类型: {self.soundbank_type}"
        if self.bank_hash is not None:
            base += f", 哈希值: {self.bank_hash.hex()[:16]}..."
        return base
