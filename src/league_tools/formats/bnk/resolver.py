"""仅沿 Play 的显式 Bank 引用切换来源，子对象始终在其所属 Bank 内解析。"""

from __future__ import annotations

from collections.abc import Iterable, Iterator, Mapping
from dataclasses import dataclass, field, replace
from typing import TYPE_CHECKING, NamedTuple

from league_tools import _native

from .section.hierarchy import Action


class MissingBankRef(NamedTuple):
    edge_index: int
    bank: str
    action_id: int
    target_id: int
    bank_id: int
    bank_type: int | None


class MediaSource(NamedTuple):
    edge_index: int
    bank: str
    object_id: int
    media_id: int


if TYPE_CHECKING:
    from .native_hirc import NativeBank


@dataclass(frozen=True, slots=True)
class EventResult:
    event_id: int
    bank: str | None
    status: str
    actions: tuple[Action, ...] = ()
    media_ids: tuple[int, ...] = ()
    referenced_ids: tuple[int, ...] = ()
    structural_ids: tuple[int, ...] = ()
    missing_ids: tuple[int, ...] = ()
    unsupported_ids: tuple[int, ...] = ()
    empty_ids: tuple[int, ...] = ()
    edges: tuple[tuple[int, str, int], ...] = ()
    sources: tuple[str, ...] = ()
    # 每条边的起点与终点 Bank，和 edges 按下标对应。未确定的终点为 None。
    edge_banks: tuple[tuple[str, str | None], ...] = ()
    ambiguous_banks: tuple[tuple[int, tuple[str, ...]], ...] = ()
    _missing_refs: tuple[tuple[int, int, int | None], ...] = field(
        default=(), repr=False
    )

    @property
    def missing_banks(self) -> tuple[MissingBankRef, ...]:
        """按目标边顺序返回缺失的显式引用，不含同身份歧义或库内缺对象。"""
        return tuple(
            MissingBankRef(
                i, self.edge_banks[i][0], self.edges[i][0], self.edges[i][2], key, kind
            )
            for i, key, kind in self._missing_refs
        )

    @property
    def media_sources(self) -> tuple[MediaSource, ...]:
        """每条媒体边的声明来源，不对同号媒体去重。"""
        return tuple(
            MediaSource(i, self.edge_banks[i][0], obj, media)
            for i, (obj, role, media) in enumerate(self.edges)
            if role == "media"
        )


@dataclass(frozen=True, slots=True)
class PlaybackResult:
    """原始查询与播放分支。配套库证据只补来源，不选择物理位置。"""

    resolution: EventResult
    play: EventResult
    control_only: bool = False
    nested_events: tuple[int, ...] = ()
    unresolved_events: tuple[int, ...] = ()
    companions: tuple[tuple[str, tuple[int, ...]], ...] = ()


def referenced_ids(
    banks: Mapping[str, NativeBank], name: str, action_ids: Iterable[int]
) -> set[int]:
    """按简表规则收集指定来源中一组动作的引用。"""
    from .native_hirc import _as_handle

    if name not in banks:
        raise KeyError(name)
    handles = [_as_handle(bank) for bank in banks.values()]
    return set(
        _native.referenced_ids(handles, tuple(banks).index(name), list(action_ids))
    )


def map_event_ids(
    banks: Mapping[str, NativeBank], hashes: Iterable[int]
) -> Iterator[set[int] | None]:
    """保持未命中和命中空事件的区别，并按输入次序返回结果。"""
    from .native_hirc import _as_handle

    rows = _native.map_events(
        [_as_handle(bank) for bank in banks.values()], list(hashes)
    )
    for row in rows:
        yield set(row) if row is not None else None


def resolve_event(
    banks: Mapping[str, NativeBank],
    event_id: int,
    *,
    bank: str | None = None,
    play_only: bool = False,
) -> EventResult:
    """按来源解析事件，结果保留动作、每条边的两端来源和未决分支。"""
    if not 0 <= event_id < 1 << 32:
        return EventResult(event_id, bank, "missing_event")
    if len(banks) == 1:
        if bank is None:
            name, source = next(iter(banks.items()))
        else:
            name = bank
            source = banks.get(name)
            if source is None:
                return EventResult(event_id, bank, "missing_event")
        handle = getattr(source, "_handle", None)
        if handle is not None:
            return _native.resolve_single(
                handle, name, event_id, bank is not None, play_only, EventResult, Action
            )

    # 手工构造的 Bank 仍按本次输入建立图。多库查询让求解器处理跨来源引用。
    from .native_hirc import _as_handle

    result = _native.resolve_event(
        [(name, _as_handle(source)) for name, source in banks.items()],
        event_id,
        bank,
        play_only,
        EventResult,
        Action,
    )
    return _restore_actions(banks, result)


def _restore_actions(
    banks: Mapping[str, NativeBank], result: EventResult
) -> EventResult:
    if result.bank is not None and result.actions:
        origin = banks[result.bank]
        if getattr(origin, "_handle", None) is None:
            # 手工输入的动作可用 None 表示没有目标，保留它和显式 0 的区别。
            actions = tuple(origin.event_actions[a.object_id] for a in result.actions)
            return replace(result, actions=actions)
    return result


def resolve_playback(
    banks: Mapping[str, NativeBank],
    event_id: int,
    *,
    bank: str | None = None,
    missing_media: Iterable[int] = (),
) -> PlaybackResult:
    """仅在调用方给定的库中检查控制链、嵌套事件及缺少位置的媒体。"""
    from .native_hirc import _as_handle

    if not 0 <= event_id < 1 << 32 or (bank is not None and bank not in banks):
        missing = EventResult(event_id, bank, "missing_event")
        return PlaybackResult(missing, missing)
    index = None if bank is None else tuple(banks).index(bank)
    result, play, control, nested, unresolved, peers = _native.resolve_playback(
        [(name, _as_handle(source)) for name, source in banks.items()],
        event_id,
        index,
        list(missing_media),
        EventResult,
        Action,
    )
    result = _restore_actions(banks, result)
    play = result if play is None else _restore_actions(banks, play)
    return PlaybackResult(result, play, control, nested, unresolved, peers)
