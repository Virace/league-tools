"""将 Rust 解析的 PROP 音频声明转换为兼容的分组模型。"""

from __future__ import annotations

import logging

from league_tools import _native
from league_tools.core.integrity import Integrity
from league_tools.core.section import SectionNoId

from .models import AudioGroup, EventData, MusicData, StringHash

logger = logging.getLogger(__name__)

_Unit = tuple[str, list[tuple[str, int]], list[str]]
_Music = tuple[list[str], list[tuple[int, str]]]
_Group = tuple[list[_Unit], _Music | None]


class BINFormatError(_native.FormatError):
    """PROP 或音频声明损坏。"""


class BIN(Integrity, SectionNoId):
    """解析 PROP 中的音频声明，保留原始分组、顺序及重复项。"""

    format_error = BINFormatError
    _rows: list[_Group] | None

    def _read(self) -> None:
        """立即检查全部声明和诊断。读完即可关闭来源，事件名与哈希已独立持有。"""
        try:
            content = self._data.bytes()
            if len(content) != self._data.end:
                self._report(len(content), "BIN 数据截断")
            self.is_skin, self.theme_music, self._rows, issues = _native.parse_bin(
                bytes(content), self.strict
            )
            for offset, reason in issues:
                logger.error("%s @ %s: %s", self.source, offset, reason)
                self._report(offset, reason)
        finally:
            self._cleanup()

    @property
    def data(self) -> list[AudioGroup]:
        """首次访问时建立可编辑的数据类，之后查询继续使用该视图。"""
        rows = self._rows
        if rows is not None:
            self.data = [
                AudioGroup(
                    [
                        EventData(
                            category, [StringHash(*pair) for pair in events], paths
                        )
                        for category, events, paths in units
                    ],
                    MusicData(*music[0], unknown_fields=dict(music[1]))
                    if music
                    else None,
                )
                for units, music in rows
            ]
        return self._groups

    @data.setter
    def data(self, groups: list[AudioGroup]) -> None:
        """替换分组时一并释放原始结果。"""
        self._groups = groups
        self._rows = None

    def _event_pairs(self) -> list[tuple[str, int]]:
        """直接映射无需逐条构造 StringHash。已访问 data 时保留调用者的修改。"""
        rows = self._rows
        if rows is not None:
            pairs: list[tuple[str, int]] = []
            for units, _ in rows:
                for _, events, _ in units:
                    pairs.extend(events)
            return pairs
        return [
            (event.string, event.hash)
            for group in self._groups
            for unit in group.bank_units
            for event in unit.events
        ]

    def __repr__(self) -> str:
        total_events = sum(
            len(unit.events) for group in self.data for unit in group.bank_units
        )
        groups_with_music = sum(group.music is not None for group in self.data)
        base_info = (
            f"Skin_File: {self.is_skin}, "
            f"Audio_Groups: {len(self.data)}, "
            f"Total_Events: {total_events}, "
            f"Groups_With_Music: {groups_with_music}"
        )
        if self.theme_music:
            base_info += f", Theme_Music: {len(self.theme_music)}"
        return base_info
