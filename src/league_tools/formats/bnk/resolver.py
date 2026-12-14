"""仅沿 Play 的显式 Bank 引用切换来源，子对象始终在其所属 Bank 内解析。"""

from dataclasses import dataclass
from .section.HIRC import Action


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


def resolve_event(banks, event_id, *, bank=None):
    """按原始 ID 求解一个事件。多个 Bank 同时声明时要求调用者消歧。"""
    matches = tuple(
        name for name, item in banks.items() if (bank is None or name == bank) and event_id in item.events
    )
    if not matches:
        return EventResult(event_id, bank, "missing_event")
    if len(matches) > 1:
        return EventResult(event_id, bank, "ambiguous", sources=matches)
    name = matches[0]
    source = banks[name]
    actions, edges, pending = [], [], []
    missing, unsupported, empty = set(), set(), set()
    media, structural = set(), set()
    edge_banks, ambiguous = [], []
    sources = {name: None}

    def link(parent, role, child, owner):
        edges.append((parent, role, child))
        edge_banks.append((owner, owner))

    action_ids = source.events[event_id].event_ids
    for key in action_ids:
        link(event_id, "action", key, name)
        action = source.event_actions.get(key)
        if action is None:
            missing.add(key)
            continue
        actions.append(action)
        if action.action_type >> 8 != 4:
            unsupported.add(key)
        if action.action_type in (0x1901, 0x1204):
            continue
        if action.id_ext:
            targets = _target_banks(banks, name, action)
            edges.append((key, "target", action.id_ext))
            edge_banks.append((name, targets[0] if len(targets) == 1 else None))
            if not targets:
                missing.add(action.id_ext)
            elif len(targets) > 1:
                ambiguous.append((key, targets))
            else:
                sources[targets[0]] = None
                pending.append((targets[0], action.id_ext, False))
        else:
            empty.add(key)

    # 记录所有边，只展开同一对象的两种上下文各一次，限制循环和共享子图的开销。
    visited = set()
    while pending:
        item = pending.pop()
        if item in visited:
            continue
        visited.add(item)
        owner, key, indirect = item
        source = banks[owner]
        sound = source.sounds.get(key)
        track = getattr(source, "music_tracks", {}).get(key)
        if sound is not None or track is not None:
            ids = (sound.source_id,) if sound is not None else track.file_ids
            for number in ids:
                if number:
                    (structural if indirect else media).add(number)
                    link(key, "media", number, owner)
            if not indirect and not any(ids):
                empty.add(key)
            continue

        containers = (getattr(source, group, {}) for group in _CONTAINERS)
        obj = next((group[key] for group in containers if key in group), None)
        if obj is None:
            if not indirect:
                (unsupported if key in getattr(source, "unknown_types", {}) else missing).add(key)
            continue
        children = obj.child_ids
        targets = getattr(obj, "playback_ids", children)
        if targets is None:
            if not indirect:
                unsupported.add(key)
            # 仅有 Children 的历史投影仍可通过旧版简表查阅。
            targets = children
        if not targets and not indirect:
            empty.add(key)
        if targets is not children:
            selected = set(targets)
            for child in children:
                link(key, "child", child, owner)
                if child not in selected:
                    pending.append((owner, child, True))
            for transition in obj.transition_ids:
                link(key, "transition", transition, owner)
        for target in targets:
            link(key, "child" if targets is children else "playback", target, owner)
            pending.append((owner, target, indirect))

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
        tuple(sorted(structural - media)),
        tuple(sorted(missing)),
        tuple(sorted(unsupported)),
        tuple(sorted(empty)),
        tuple(edges),
        tuple(sources),
        tuple(edge_banks),
        tuple(ambiguous),
    )
