"""BNK 目录与按需媒体读取。事件图由 NativeHIRC 单独打开。"""

from __future__ import annotations

import logging
from typing import ClassVar

from league_tools import _native
from league_tools.core.section import MediaArchive, WemFile

from .recovery import RecoveryIssue
from .section import BKHD

logger = logging.getLogger(__name__)


class BNKError(Exception):
    """BNK 解析错误的基类。"""


class BNKHeaderError(BNKError):
    """文件头不是 BKHD。"""


class BNKFormatError(BNKError):
    """文件头正确，区块布局或媒体范围无效。"""


class BNKVersionError(BNKError):
    """当前版本不受支持。"""


class BNKSectionError(BNKError):
    """具体区块无法解析。"""

    def __init__(self, section_name: str, message: str, *args: object) -> None:
        """保留出错的区块名。"""
        self.section_name = section_name
        super().__init__(f"区块 {section_name} 解析错误: {message}", *args)


class BNK(MediaArchive):
    """持有 BNK 输入流。通过 read_wem 读取唯一 ID 或指定的 DIDX 记录。"""

    FILE_HEADER = b"BKHD"
    SUPPORTED_VERSIONS: ClassVar[set[int]] = set(_native.BNK_VERSIONS)
    format_error = BNKFormatError

    __slots__ = (
        "_bkhd_section",
        "_directory",
        "_files",
        "is_compatible",
        "recovery_issues",
        "restored_crlf",
    )

    def _read(self) -> None:
        """目录和 125 恢复信息由 Rust 一次建立，绑定仅投影公开数据。"""
        try:
            self._directory = _native.bnk_directory(self._data)
        except BNKError as exc:
            logger.error("%s", exc)
            raise
        self._bkhd_section = BKHD._from_fields(self._directory.header)
        self._files: list[WemFile] = self._directory.files(WemFile)
        self.is_compatible = True
        self.restored_crlf: int = self._directory.restored_crlf
        self.recovery_issues: tuple[RecoveryIssue, ...] = self._directory.issues(
            RecoveryIssue
        )
        logger.debug(
            "BNK 版本 %d，资源库 ID %d，媒体记录 %d 条",
            self.get_soundbank_version(),
            self.get_soundbank_id(),
            len(self._files),
        )

    @property
    def files(self) -> list[WemFile]:
        """按 DIDX 原序列出的记录，偏移相对于 DATA 正文。"""
        return self._files

    @property
    def has_data(self) -> bool:
        """是否存在 DATA。错位库的不可读记录见 recovery_issues。"""
        return self._directory.has_data

    def _read_payload(self, item: WemFile, count: int | None = None) -> bytes:
        """正常媒体直接读原始流，错位库由 Rust 重读并核对物理记录。"""
        if self._data is None:
            raise ValueError("BNK 已关闭")
        try:
            region = self._directory.plain_range(
                item.id, item.offset, item.length, count
            )
            if region is None:
                return self._directory.recover(
                    self._data, item.id, item.offset, item.length, count
                )
        except (OverflowError, ValueError) as exc:
            raise BNKFormatError(str(exc)) from exc
        offset, size = region
        self._data.seek(offset, 0)
        data = self._data.bytes(size)
        if len(data) != size:
            raise BNKFormatError(f"媒体 {item.id} @ {offset} 数据截断")
        return data

    def get_soundbank_id(self) -> int:
        """返回 BKHD 中的资源库 ID。"""
        return self._bkhd_section.soundbank_id

    def get_soundbank_version(self) -> int:
        """返回资源库生成器版本。"""
        return self._bkhd_section.bank_version

    def get_language_id(self) -> int:
        """返回 BKHD 中的语言 ID。"""
        return self._bkhd_section.language_id

    def is_version_supported(self) -> bool:
        """返回当前资源库的兼容状态。"""
        return self.is_compatible

    def extract_files(self) -> list[WemFile]:
        """按原序填充媒体。仅有目录时返回元数据，恢复存在歧义时整批拒绝。"""
        if self.recovery_issues:
            raise BNKFormatError(
                f"有 {len(self.recovery_issues)} 项媒体无法唯一还原，"
                "请检查 recovery_issues 并用 read_wem 读取已确认的条目"
            )
        if self.has_data:
            for record in self.files:
                if record.data is None:
                    record.data = self._read_payload(record)
        return self._files

    @classmethod
    def get_supported_versions(cls) -> set[int]:
        """返回受支持的资源库生成器版本。"""
        return cls.SUPPORTED_VERSIONS

    def __repr__(self) -> str:
        sections = ["BKHD"]
        if self._directory.has_index:
            sections.append("DIDX")
        if self.has_data:
            sections.append("DATA")
        if self.recovery_issues:
            sections[-1] += f" 逐条恢复，{len(self.recovery_issues)} 项不可读"
        return (
            f"资源库ID: {self.get_soundbank_id()}, "
            f"版本: {self.get_soundbank_version()} (兼容), "
            f"语言ID: {self.get_language_id()}, "
            f"已解析区块数: {len(sections)} ({', '.join(sections)})"
        )
