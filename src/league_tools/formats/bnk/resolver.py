"""仅沿 Play 的显式 Bank 引用切换来源，子对象始终在其所属 Bank 内解析。"""

from __future__ import annotations

from collections.abc import Iterable, Iterator, Mapping
from dataclasses import dataclass, field
from typing import TYPE_CHECKING

from .section.HIRC import Action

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


_CONTAINERS = (
    "random_containers",
    "switch_containers",
    "layer_containers",
    "music_segments",
    "music_switch_containers",
    "music_playlist_containers",
)
_STATE_ACTIONS = (0x1901, 0x1204)


@dataclass(slots=True)
class _Trace:
    """详细事件查询才需要记录关系、结构归属和诊断。"""

    edges: list[tuple[int, str, int]] = field(default_factory=list)
    edge_banks: list[tuple[str, str | None]] = field(default_factory=list)
    structural: set[int] = field(default_factory=set)
    missing: set[int] = field(default_factory=set)
    unsupported: set[int] = field(default_factory=set)
    empty: set[int] = field(default_factory=set)

    def link(self, parent: int, role: str, child: int, owner: str) -> None:
        self.edges.append((parent, role, child))
        self.edge_banks.append((owner, owner))


def _target_banks(banks, name, action):
    bank_id = getattr(action, "bank_id", None)
    if action.action_type >> 8 != 4 or not bank_id:
        return (name,)

    def matches(item):
        return getattr(item, "bank_id", None) == bank_id and (
            action.bank_type is None or getattr(item, "bank_type", None) == action.bank_type
        )

    if matches(banks[name]):
        return (name,)
    return tuple(key for key, item in banks.items() if matches(item))


def referenced_ids(banks: Mapping[str, NativeBank], name: str, action_ids: Iterable[int]) -> set[int]:
    """简表使用完整事件的动作目标，包括非播放动作，但不展开嵌套 PlayEvent。"""
    pending = []
    actions = banks[name].event_actions
    for key in action_ids:
        action = actions.get(key)
        if action is None or action.action_type in _STATE_ACTIONS or not action.id_ext:
            continue
        targets = _target_banks(banks, name, action)
        if len(targets) == 1:
            pending.append((targets[0], action.id_ext, False))
    return _collect_media(banks, pending)


def map_event_ids(banks: Mapping[str, NativeBank], hashes: Iterable[int]) -> Iterator[set[int] | None]:
    """逐个哈希合并各来源事件的媒体，保留没有匹配的空行。"""
    for key in hashes:
        media = None
        for name, bank in banks.items():
            event = bank.events.get(key)
            if event is not None:
                ids = referenced_ids(banks, name, event.event_ids)
                if media is None:
                    media = ids
                else:
                    media.update(ids)
        yield media


def resolve_event(
    banks: Mapping[str, NativeBank], event_id: int, *, bank: str | None = None, play_only: bool = False
) -> EventResult:
    """按原始 ID 求解一个事件。多个 Bank 同时声明时要求调用者消歧。"""
    if bank is None:
        matches = tuple(name for name, item in banks.items() if event_id in item.events)
    else:
        matches = (bank,) if bank in banks and event_id in banks[bank].events else ()
    if not matches:
        return EventResult(event_id, bank, "missing_event")
    if len(matches) > 1:
        return EventResult(event_id, bank, "ambiguous", sources=matches)
    name = matches[0]
    source = banks[name]
    actions, pending, ambiguous = [], [], []
    trace = _Trace()
    missing, unsupported, empty = trace.missing, trace.unsupported, trace.empty
    sources = {name: None}

    def playback_actions() -> Iterator[tuple[int, int]]:
        """只沿同库 PlayEvent 展开嵌套事件，保留每条引用，区分回边与已完成的共享分支。"""
        stack = [(event_id, iter(source.events[event_id].event_ids))]
        active = {event_id}
        done: set[int] = set()
        while stack:
            parent, children = stack[-1]
            key = next(children, None)
            if key is None:
                stack.pop()
                active.remove(parent)
                done.add(parent)
                continue
            action = source.event_actions.get(key)
            if action is None or action.action_type >> 8 == 4:
                yield parent, key
                continue
            if action.action_type != 0x2103:
                continue
            trace.link(parent, "action", key, name)
            target = action.id_ext
            if source.version not in (134, 145) or not target:
                unsupported.add(key)
                continue
            trace.link(key, "event", target, name)
            if target in active:
                unsupported.add(key)
            elif target not in source.events:
                missing.add(target)
            elif target not in done:
                active.add(target)
                stack.append((target, iter(source.events[target].event_ids)))

    action_ids = (
        playback_actions() if play_only else ((event_id, key) for key in source.events[event_id].event_ids)
    )
    for parent, key in action_ids:
        action = source.event_actions.get(key)
        trace.link(parent, "action", key, name)
        if action is None:
            missing.add(key)
            continue
        actions.append(action)
        if action.action_type >> 8 != 4:
            unsupported.add(key)
        if action.action_type in _STATE_ACTIONS:
            continue
        if action.id_ext:
            targets = _target_banks(banks, name, action)
            trace.edges.append((key, "target", action.id_ext))
            trace.edge_banks.append((name, targets[0] if len(targets) == 1 else None))
            if not targets:
                missing.add(action.id_ext)
            elif len(targets) > 1:
                ambiguous.append((key, targets))
            else:
                sources[targets[0]] = None
                pending.append((targets[0], action.id_ext, False))
        else:
            empty.add(key)

    media = _collect_media(banks, pending, trace)
    referenced = tuple(sorted(media))
    all_play = all(a.action_type >> 8 == 4 for a in actions)
    if not all_play:
        status = "unsupported"
    elif ambiguous:
        status = "ambiguous"
    elif missing or unsupported or (empty and media):
        status = "partial" if media else ("unsupported" if unsupported else "missing_target")
    else:
        status = "complete" if media else "empty"
    return EventResult(
        event_id,
        name,
        status,
        tuple(actions),
        referenced if all_play else (),
        referenced,
        tuple(sorted(trace.structural - media)),
        tuple(sorted(missing)),
        tuple(sorted(unsupported)),
        tuple(sorted(empty)),
        tuple(trace.edges),
        tuple(sources),
        tuple(trace.edge_banks),
        tuple(ambiguous),
    )


def _collect_media(
    banks: Mapping[str, NativeBank], pending: list[tuple[str, int, bool]], trace: _Trace | None = None
) -> set[int]:
    """共享播放分支的遍历规则。仅详细查询展开结构分支，分别去重以处理环与共享子图。"""
    media = set()
    visited = set()
    while pending:
        item = pending.pop()
        if item in visited:
            continue
        visited.add(item)
        owner, key, indirect = item
        source = banks[owner]
        sound = source.sounds.get(key)
        track = None if sound is not None else getattr(source, "music_tracks", {}).get(key)
        if sound is not None or track is not None:
            ids = (sound.source_id,) if sound is not None else track.file_ids
            for number in ids:
                if number:
                    (trace.structural if trace is not None and indirect else media).add(number)
                    if trace is not None:
                        trace.link(key, "media", number, owner)
            if trace is not None and not indirect and not any(ids):
                trace.empty.add(key)
            continue

        for group in _CONTAINERS:
            obj = getattr(source, group, {}).get(key)
            if obj is not None:
                break
        else:
            if trace is not None and not indirect:
                (trace.unsupported if key in getattr(source, "unknown_types", {}) else trace.missing).add(key)
            continue
        children = obj.child_ids
        targets = getattr(obj, "playback_ids", children)
        if targets is None:
            if trace is not None and not indirect:
                trace.unsupported.add(key)
            # 仅有 Children 的历史投影仍可通过旧版简表查阅。
            targets = children
        if trace is not None and not targets and not indirect:
            trace.empty.add(key)
        if trace is not None and targets is not children:
            selected = set(targets)
            for child in children:
                trace.link(key, "child", child, owner)
                if child not in selected:
                    pending.append((owner, child, True))
            for transition in obj.transition_ids:
                trace.link(key, "transition", transition, owner)
        for target in targets:
            if trace is not None:
                trace.link(key, "child" if targets is children else "playback", target, owner)
            pending.append((owner, target, indirect))
    return media
