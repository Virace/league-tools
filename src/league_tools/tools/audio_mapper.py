# 🐍 Simple is better than complex.
# 🐼 简单优于复杂
# @Author  : Virace
# @Email   : Virace@aliyun.com
# @Site    : x-item.com
# @Software: Cursor
# @Create  : 2025/1/20 12:00
# @Update  : 2025/8/4 13:42
# @Detail  : 音频事件映射工具


"""
音频事件映射工具

提供从BIN文件的事件字符串到BNK文件中音频ID的高级映射功能。
基于底层解析器构建的应用层工具。
"""

from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from typing import TYPE_CHECKING, Dict, List, Optional, Protocol, Set, Union

from ..formats import BIN, StringHash
from ..formats.bnk.resolver import map_event_ids
from ..utils.hash import str_fnv_32
from ..utils.type_hints import DataSource

if TYPE_CHECKING:
    from ..formats.bnk.native_hirc import PrefetchRef


class HIRCBankLike(Protocol):
    """AudioEventMapper 依赖的最小 bank 接口。"""

    events: Mapping[int, object]
    event_actions: Mapping[int, object]
    sounds: Mapping[int, object]
    random_containers: Mapping[int, object]
    switch_containers: Mapping[int, object]
    music_segments: Mapping[int, object]
    music_playlist_containers: Mapping[int, object]
    music_switch_containers: Mapping[int, object]
    music_tracks: Mapping[int, object]


class HIRCLike(Protocol):
    """AudioEventMapper 依赖的最小 HIRC 接口。"""

    banks: Mapping[str, HIRCBankLike]


@dataclass
class AudioMapping:
    """
    音频事件映射数据类

    负责存储双向映射数据并提供高效查询接口。
    将数据存储和查询逻辑分离，提供O(1)复杂度的反向查询能力。

    Attributes:
        forward_mapping: 正向映射 {事件名称: [音频文件ID列表]}
        reverse_mapping: 反向映射 {音频文件ID: [事件名称列表]}
    """

    forward_mapping: Dict[str, List[int]]  # {event_name: [sound_ids]}
    reverse_mapping: Dict[int, List[str]]  # {sound_id: [event_names]}

    def __post_init__(self):
        """
        初始化后处理：确保数据排序和构建反向映射

        对传入的正向映射数据进行排序，确保数据一致性。
        """
        # 对正向映射的值进行排序，确保数据一致性
        for event_name in self.forward_mapping:
            self.forward_mapping[event_name] = sorted(self.forward_mapping[event_name])

        # 如果反向映射为空，则自动构建
        if not self.reverse_mapping and self.forward_mapping:
            self.reverse_mapping = self._build_reverse_mapping(self.forward_mapping)

    @staticmethod
    def _build_reverse_mapping(forward: Dict[str, List[int]]) -> Dict[int, List[str]]:
        """
        从正向映射构建反向映射

        确保生成的反向映射中的事件名称列表是排序的，以保证数据一致性。

        :param forward: 正向映射字典
        :return: 反向映射字典
        """
        reverse = {}
        for event_name, sound_ids in forward.items():
            for sound_id in sound_ids:
                if sound_id not in reverse:
                    reverse[sound_id] = []
                reverse[sound_id].append(event_name)

        # 对每个音频ID对应的事件名称列表进行排序，确保数据一致性
        for sound_id in reverse:
            reverse[sound_id].sort()

        return reverse

    # ========================= 查询方法 =========================

    def find_events_by_sound_id(self, sound_id: int) -> List[str]:
        """
        根据音频文件ID查找对应的事件名称列表

        返回的事件名称列表已排序，确保结果一致性。

        :param sound_id: 音频文件ID
        :return: 包含该音频文件的事件名称列表（已排序）
        """
        return sorted(self.reverse_mapping.get(sound_id, []))

    def find_sounds_by_event_name(self, event_name: str) -> List[int]:
        """
        根据事件名称查找对应的音频文件ID列表

        返回的音频文件ID列表已排序，确保结果一致性。

        :param event_name: 事件名称
        :return: 该事件包含的音频文件ID列表（已排序）
        """
        return sorted(self.forward_mapping.get(event_name, []))

    def has_sound_id(self, sound_id: int) -> bool:
        """
        检查音频文件ID是否存在于映射中

        :param sound_id: 音频文件ID
        :return: 是否存在
        """
        return sound_id in self.reverse_mapping

    def has_event_name(self, event_name: str) -> bool:
        """
        检查事件名称是否存在于映射中

        :param event_name: 事件名称
        :return: 是否存在
        """
        return event_name in self.forward_mapping

    def get_all_sound_ids(self) -> Set[int]:
        """获取所有音频文件ID集合"""
        return set(self.reverse_mapping.keys())

    def get_all_event_names(self) -> Set[str]:
        """获取所有事件名称集合"""
        return set(self.forward_mapping.keys())

    def find_events_by_sound_ids(self, sound_ids: List[int]) -> Dict[int, List[str]]:
        """
        批量查找多个音频文件ID对应的事件

        返回的结果字典按音频文件ID排序，每个事件名称列表也已排序。

        :param sound_ids: 音频文件ID列表
        :return: {音频文件ID: [事件名称列表]}（结果已排序）
        """
        # 按音频文件ID排序处理，确保结果一致性
        return {
            sound_id: self.find_events_by_sound_id(sound_id)
            for sound_id in sorted(sound_ids)
        }

    def find_sounds_by_event_names(
        self, event_names: List[str]
    ) -> Dict[str, List[int]]:
        """
        批量查找多个事件名称对应的音频文件

        返回的结果字典按事件名称排序，每个音频文件ID列表也已排序。

        :param event_names: 事件名称列表
        :return: {事件名称: [音频文件ID列表]}（结果已排序）
        """
        # 按事件名称排序处理，确保结果一致性
        return {
            event_name: self.find_sounds_by_event_name(event_name)
            for event_name in sorted(event_names)
        }

    # ========================= 统计方法 =========================

    @property
    def stats(self) -> Dict[str, any]:
        """
        获取映射统计信息

        :return: 统计信息字典
        """
        total_sounds = len(self.reverse_mapping)
        total_events = len(self.forward_mapping)
        total_mappings = sum(len(sounds) for sounds in self.forward_mapping.values())

        return {
            "total_events": total_events,
            "total_sounds": total_sounds,
            "total_mappings": total_mappings,
            "avg_sounds_per_event": round(total_mappings / max(total_events, 1), 2),
            "avg_events_per_sound": round(total_mappings / max(total_sounds, 1), 2),
        }

    def get_sound_usage_stats(self) -> Dict[str, any]:
        """
        获取音频文件使用情况统计

        :return: 使用情况统计字典
        """
        usage_counts = [len(events) for events in self.reverse_mapping.values()]
        if not usage_counts:
            return {
                "max_usage": 0,
                "min_usage": 0,
                "avg_usage": 0,
                "single_use_count": 0,
            }

        return {
            "max_usage": max(usage_counts),
            "min_usage": min(usage_counts),
            "avg_usage": round(sum(usage_counts) / len(usage_counts), 2),
            "single_use_count": sum(1 for count in usage_counts if count == 1),
        }

    def to_dict(self) -> Dict[str, any]:
        """
        转换为字典格式，便于序列化或传输

        输出的字典键按顺序排列，确保结果一致性。

        :return: 完整的映射数据字典（键已排序）
        """
        # 确保正向映射的键按字母顺序排列
        sorted_forward_mapping = {
            k: sorted(v) for k, v in sorted(self.forward_mapping.items())
        }

        # 确保反向映射的键按数字顺序排列
        sorted_reverse_mapping = {
            str(k): sorted(v) for k, v in sorted(self.reverse_mapping.items())
        }

        return {
            "forward_mapping": sorted_forward_mapping,
            "reverse_mapping": sorted_reverse_mapping,
            "stats": self.stats,
            "sound_usage_stats": self.get_sound_usage_stats(),
        }

    def merge_with(self, other: "AudioMapping") -> "AudioMapping":
        """
        与另一个AudioMapping合并

        合并后的数据会保持排序状态，确保结果一致性。

        :param other: 另一个AudioMapping实例
        :return: 合并后的新AudioMapping实例
        """
        # 合并正向映射
        merged_forward = self.forward_mapping.copy()
        for event_name, sound_ids in other.forward_mapping.items():
            if event_name in merged_forward:
                # 如果事件名称已存在，合并音频ID列表并去重、排序
                existing_ids = set(merged_forward[event_name])
                new_ids = set(sound_ids)
                merged_forward[event_name] = sorted(list(existing_ids | new_ids))
            else:
                # 确保新添加的音频ID列表也是排序的
                merged_forward[event_name] = sorted(sound_ids.copy())

        return AudioMapping(forward_mapping=merged_forward, reverse_mapping={})


class AudioEventMapper:
    """
    音频事件映射器

    职责：从事件输入源和 HIRC 兼容对象构建 AudioMapping 实例。
    支持两种灵活的输入方式：BIN文件或事件名称字符串列表。

    Example:
        >>> from league_tools import BIN, NativeHIRC
        >>> from league_tools.tools import AudioEventMapper, MappingAnalyzer
        >>>
        >>> hirc = NativeHIRC.from_bnk('events.bnk')
        >>>
        >>> # 方式1：使用BIN文件（向后兼容）
        >>> bin_file = BIN('skin0.bin')
        >>> mapper1 = AudioEventMapper(bin_file, hirc)
        >>> mapping1 = mapper1.build_mapping()
        >>>
        >>> # 方式2：使用字符串列表（更灵活）
        >>> event_names = ["Play_vo_Annie_Move1", "Play_vo_Annie_Attack1"]
        >>> mapper2 = AudioEventMapper(event_names, hirc)
        >>> mapping2 = mapper2.build_mapping()
        >>>
        >>> # 合并多个映射（处理多个category）
        >>> combined_mapping = mapping1.merge_with(mapping2)
        >>>
        >>> # 使用映射进行查询
        >>> events = combined_mapping.find_events_by_sound_id(123456)
        >>> sounds = combined_mapping.find_sounds_by_event_name("Play_vo_Annie_Move1")
        >>>
        >>> # 使用分析器进行分析
        >>> analyzer = MappingAnalyzer(combined_mapping)
        >>> coverage = analyzer.analyze_file_coverage(['123456', '789012'])
    """

    def __init__(self, events_input: Union[BIN, List[str]], hirc: HIRCLike):
        """
        初始化音频事件映射器

        :param events_input: 事件输入源，支持两种类型：
                            - BIN文件对象：从中提取StringHash
                            - 字符串列表：事件名称列表，会自动计算hash
        :param hirc: 已解析的 HIRC 对象，按声明来源分开查询
        """
        self.events_input = events_input
        self.hirc = hirc

    def build_mapping(self) -> AudioMapping:
        """
        构建音频事件映射

        生成的映射数据会按键排序，确保每次执行结果一致。

        :return: AudioMapping实例，包含完整的双向映射数据
        """
        events = self._event_strings(self.events_input)
        rows = map_event_ids(self.hirc.banks, (event.hash for event in events))
        return self._mapping(events, rows)

    @classmethod
    def map_banks(
        cls, events_input: BIN | list[str], banks: Mapping[str, DataSource]
    ) -> AudioMapping:
        """按来源名称传入完整 BNK 的路径、字节或可定位流，直接生成双向映射。

        调用方的流保持打开，读取从头开始。需要编辑或查询对象时请用 NativeHIRC。
        """
        return cls._map_banks(events_input, banks, None)

    @classmethod
    def map_banks_with_prefetch(
        cls, events_input: BIN | list[str], banks: Mapping[str, DataSource]
    ) -> tuple[AudioMapping, dict[str, tuple["PrefetchRef", ...]]]:
        """一次解析返回双向映射和按输入库名分组的声明。事件名为空时也保留声明。"""
        refs: dict[str, tuple[PrefetchRef, ...]] = {}
        mapping = cls._map_banks(events_input, banks, refs)
        return mapping, refs

    @classmethod
    def _map_banks(
        cls,
        events_input: BIN | list[str],
        banks: Mapping[str, DataSource],
        prefetch: dict[str, tuple["PrefetchRef", ...]] | None,
    ) -> AudioMapping:
        """直接映射和声明查询共享同一份临时图。"""
        from ..formats.bnk.native_hirc import NativeHIRC

        events = cls._event_strings(events_input)
        rows = NativeHIRC._map_sources(
            banks, [event.hash for event in events], prefetch=prefetch
        )
        return cls._mapping(events, rows)

    @staticmethod
    def _event_strings(source: BIN | list[str]) -> list[StringHash]:
        if isinstance(source, BIN):
            return [
                event
                for group in source.data
                for unit in group.bank_units
                for event in unit.events
            ]
        return [StringHash(name, str_fnv_32(name)) for name in source]

    @staticmethod
    def _mapping(
        events: list[StringHash], rows: Iterable[list[int] | set[int] | None]
    ) -> AudioMapping:
        # 每行已按哈希去重。同名的 BIN 声明仍可能具有不同的用户指定哈希。
        collected: dict[str, list[int] | set[int]] = {}
        for event, ids in zip(events, rows, strict=True):
            if ids:
                name = event.string
                if name in collected:
                    collected[name] = set(collected[name]).union(ids)
                else:
                    collected[name] = ids
        return AudioMapping(
            {key: list(collected[key]) for key in sorted(collected)}, {}
        )


class MappingAnalyzer:
    """
    映射分析器

    职责：对AudioMapping实例进行各种分析，返回分析结果字典。
    专注于数据分析功能，不涉及数据构建和IO操作。
    """

    def __init__(self, mapping: AudioMapping):
        """
        初始化映射分析器

        :param mapping: AudioMapping实例
        """
        self.mapping = mapping

    def analyze_file_coverage(self, actual_files: List[str]) -> Dict[str, any]:
        """
        分析映射覆盖率

        :param actual_files: 实际存在的音频文件ID列表(字符串格式)
        :return: 覆盖率分析结果字典
        """
        # 转换文件ID为整数集合
        actual_file_ids = set(int(file_id) for file_id in actual_files)

        # 获取映射中的音频文件ID
        categorized_file_ids = self.mapping.get_all_sound_ids()

        # 计算各种集合
        uncategorized = actual_file_ids - categorized_file_ids  # 存在但未分类
        categorized = actual_file_ids & categorized_file_ids  # 存在且已分类
        mapping_not_exist = (
            categorized_file_ids - actual_file_ids
        )  # 映射中存在但实际不存在

        total_files = len(actual_file_ids)
        coverage_rate = len(categorized) / total_files * 100 if total_files > 0 else 0

        return {
            "total_files": total_files,
            "categorized_count": len(categorized),
            "uncategorized_count": len(uncategorized),
            "coverage_rate": round(coverage_rate, 2),
            "uncategorized_files": sorted(list(uncategorized)),
            "mapping_not_exist": sorted(list(mapping_not_exist)),
            "categorized_files": sorted(list(categorized)),
        }

    def analyze_event_complexity(self) -> Dict[str, any]:
        """
        分析事件复杂度（每个事件包含的音频文件数量）

        :return: 事件复杂度分析结果字典
        """
        sound_counts = [len(sounds) for sounds in self.mapping.forward_mapping.values()]

        if not sound_counts:
            return {
                "total_events": 0,
                "simple_events": 0,
                "complex_events": 0,
                "avg_sounds_per_event": 0,
                "max_sounds_per_event": 0,
                "min_sounds_per_event": 0,
            }

        simple_events = sum(1 for count in sound_counts if count == 1)
        complex_events = sum(1 for count in sound_counts if count > 1)

        return {
            "total_events": len(sound_counts),
            "simple_events": simple_events,  # 只包含1个音频文件的事件
            "complex_events": complex_events,  # 包含多个音频文件的事件
            "avg_sounds_per_event": round(sum(sound_counts) / len(sound_counts), 2),
            "max_sounds_per_event": max(sound_counts),
            "min_sounds_per_event": min(sound_counts),
        }

    def analyze_sound_reuse(self) -> Dict[str, any]:
        """
        分析音频文件重用情况（同一个音频文件被多少个事件使用）

        :return: 音频重用分析结果字典
        """
        event_counts = [len(events) for events in self.mapping.reverse_mapping.values()]

        if not event_counts:
            return {
                "total_sounds": 0,
                "unique_sounds": 0,
                "reused_sounds": 0,
                "avg_events_per_sound": 0,
                "max_events_per_sound": 0,
                "min_events_per_sound": 0,
            }

        unique_sounds = sum(1 for count in event_counts if count == 1)
        reused_sounds = sum(1 for count in event_counts if count > 1)

        return {
            "total_sounds": len(event_counts),
            "unique_sounds": unique_sounds,  # 只被1个事件使用的音频文件
            "reused_sounds": reused_sounds,  # 被多个事件使用的音频文件
            "avg_events_per_sound": round(sum(event_counts) / len(event_counts), 2),
            "max_events_per_sound": max(event_counts),
            "min_events_per_sound": min(event_counts),
        }

    def get_comprehensive_analysis(
        self, actual_files: Optional[List[str]] = None
    ) -> Dict[str, any]:
        """
        获取综合分析报告

        :param actual_files: 实际存在的音频文件ID列表，可选
        :return: 综合分析结果字典
        """
        analysis = {
            "mapping_stats": self.mapping.stats,
            "sound_usage_stats": self.mapping.get_sound_usage_stats(),
            "event_complexity": self.analyze_event_complexity(),
            "sound_reuse": self.analyze_sound_reuse(),
        }

        if actual_files:
            analysis["file_coverage"] = self.analyze_file_coverage(actual_files)

        return analysis
