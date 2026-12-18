"""直接解析 Wwise 音频事件需要的对象，字段对照依据见 docs/formats_bnk.md。"""

from __future__ import annotations

import struct
from dataclasses import dataclass, field
from pathlib import Path

from league_tools.core.binary import BinaryReader
from league_tools.formats.bnk.section.HIRC import (
    Action,
    Event,
    HIRCType,
    LayerCntr,
    MusicRandomCntr,
    MusicSegmentCntr,
    MusicSwitchCntr,
    MusicTrack,
    RanSeqCntr,
    Sound,
    SwitchCntr,
)

from .framing import read_hirc_125
from .resolver import EventResult, resolve_event


class NativeHIRCError(Exception):
    """Native HIRC 解析错误。"""


class _Cursor:
    """HIRC 共享一份只读字节，子对象各自限制边界。"""

    __slots__ = ("data", "end", "pos")

    def __init__(self, data, start=0, end=None):
        self.data = data
        self.pos = start
        self.end = len(data) if end is None else end

    @property
    def remaining(self):
        return self.end - self.pos

    def advance(self, length):
        start = self.pos
        if length < 0 or start + length > self.end:
            raise NativeHIRCError(f"偏移 {start} 读取 {length} 字节越界")
        self.pos += length
        return start

    skip = advance

    def take(self, length):
        start = self.advance(length)
        return _Cursor(self.data, start, self.pos)

    def u8(self):
        return self.data[self.advance(1)]

    def u16(self):
        return struct.unpack_from("<H", self.data, self.advance(2))[0]

    def u32(self):
        return struct.unpack_from("<I", self.data, self.advance(4))[0]


@dataclass
class NativeBank:
    """单个 BNK 的最小 HIRC 对象集合。"""

    filename: str
    path: str | None = None
    version: int | None = None
    events: dict[int, Event] = field(default_factory=dict)
    event_actions: dict[int, Action] = field(default_factory=dict)
    sounds: dict[int, Sound] = field(default_factory=dict)
    random_containers: dict[int, RanSeqCntr] = field(default_factory=dict)
    switch_containers: dict[int, SwitchCntr] = field(default_factory=dict)
    music_segments: dict[int, MusicSegmentCntr] = field(default_factory=dict)
    music_playlist_containers: dict[int, MusicRandomCntr] = field(default_factory=dict)
    music_switch_containers: dict[int, MusicSwitchCntr] = field(default_factory=dict)
    music_tracks: dict[int, MusicTrack] = field(default_factory=dict)
    layer_containers: dict[int, LayerCntr] = field(default_factory=dict)

    unknown_types: dict[int, int] = field(default_factory=dict)
    bank_id: int | None = None
    bank_type: int | None = None
    restored_crlf: int = 0

    def stats(self) -> dict[str, int]:
        """返回当前 bank 的对象统计。"""

        return {
            "events": len(self.events),
            "actions": len(self.event_actions),
            "sounds": len(self.sounds),
            "random_containers": len(self.random_containers),
            "switch_containers": len(self.switch_containers),
            "music_segments": len(self.music_segments),
            "music_playlist_containers": len(self.music_playlist_containers),
            "music_switch_containers": len(self.music_switch_containers),
            "music_tracks": len(self.music_tracks),
            "layer_containers": len(self.layer_containers),
        }


@dataclass
class _BaseParams:
    """容器类对象共享的最小基础参数。"""

    bus_id: int
    parent_id: int


class NativeHIRC:
    """直接从 BNK HIRC 区块构建的兼容对象图。"""

    __slots__ = ["banks"]

    def __init__(
        self,
        file_path: str | Path | None = None,
        cache_dir: str | Path | None = None,
        use_cache: bool = True,
    ) -> None:
        self.banks: dict[str, NativeBank] = {}
        # 旧参数仅为调用兼容，不创建磁盘缓存。

        if file_path is not None:
            self.load_file(file_path)

    @classmethod
    def from_bnk(
        cls,
        bnk_file: str | Path,
        cache_dir: str | Path | None = None,
        use_cache: bool = True,
    ) -> NativeHIRC:
        """从 BNK 文件创建 NativeHIRC 实例。"""

        return cls(bnk_file, cache_dir=cache_dir, use_cache=use_cache)

    @classmethod
    def from_stream(cls, stream, *, name: str) -> NativeHIRC:
        """借用可定位的完整 BNK 流。读取后不关闭流，图不再依赖来源。"""
        graph = cls()
        bank = NativeBank(filename=name)
        with BinaryReader(stream, close_source=False) as reader:
            graph._parse_sections(reader, bank)
        graph.add_bank(bank)
        return graph

    def resolve_event(
        self, event_id: int, *, bank: str | None = None, play_only: bool = False
    ) -> EventResult:
        """默认解析完整事件。play_only 求值明确的 Play 及已验证版本的同库 PlayEvent。"""
        return resolve_event(self.banks, event_id, bank=bank, play_only=play_only)

    def add_bank(self, bank: NativeBank) -> None:
        """添加已解析的 bank。"""

        if bank.filename in self.banks:
            raise NativeHIRCError(f"重复 Bank 名称 {bank.filename}")
        self.banks[bank.filename] = bank

    def load_file(self, file_path: str | Path) -> None:
        """加载并解析单个 BNK 文件。"""

        path = Path(file_path)
        if not path.exists():
            raise NativeHIRCError(f"文件不存在: {path}")

        bank = NativeBank(filename=path.name, path=str(path))
        reader = BinaryReader(path)
        try:
            self._parse_sections(reader, bank)
        finally:
            reader.close()

        self.add_bank(bank)

    def _parse_sections(self, reader: BinaryReader, bank: NativeBank) -> None:
        """读取 BKHD/HIRC 区块。"""

        seen = set()
        while not reader.is_end():
            header = reader.customize("<4sI", False)
            if not header:
                raise NativeHIRCError("BNK 区块头截断")
            section_id, size = header
            if size > reader.end - reader.buffer.tell():
                raise NativeHIRCError(
                    f"BNK {bank.version} @ {reader.buffer.tell() - 8} {section_id!r} 区块越界"
                )
            if section_id == b"BKHD":
                if bank.version is not None or size < 8:
                    raise NativeHIRCError("BKHD 重复或截断")
                bank.version = reader.customize("<I")
                if bank.version is None:
                    raise NativeHIRCError("BKHD 截断")
                bank.bank_id = reader.customize("<I")
                if bank.version >= 144 and size >= 24:
                    reader.skip(12)
                    bank.bank_type = reader.customize("<I")
                    reader.skip(size - 24)
                else:
                    reader.skip(size - 8)
            elif section_id == b"HIRC":
                if bank.version not in (125, 132, 134, 145):
                    raise NativeHIRCError(f"缺少 BKHD 或未验证的 HIRC 版本 {bank.version}")
                if bank.version == 125:
                    data, bank.restored_crlf = read_hirc_125(reader, size, NativeHIRCError)
                else:
                    data = reader.bytes(size)
                    if len(data) != size:
                        raise NativeHIRCError("HIRC 截断")
                self._parse_hirc_section(_Cursor(data), bank, seen)
            else:
                reader.skip(size)
        if bank.version is None:
            raise NativeHIRCError("缺少 BKHD")

    def _parse_hirc_section(self, reader, bank, seen):
        count = reader.u32()
        for _ in range(count):
            kind = reader.u8()
            size = reader.u32()
            obj = reader.take(size)
            if size < 4:
                raise NativeHIRCError("HIRC 对象缺少 ID")
            identity = struct.unpack_from("<I", obj.data, obj.pos)[0]
            if identity in seen:
                raise NativeHIRCError(f"Bank 内对象 ID 重复 {identity}")
            seen.add(identity)
            try:
                self._parse_hirc_object(kind, obj, bank, bank.version)
            except NativeHIRCError as exc:
                raise NativeHIRCError(f"{bank.filename} 类型 {kind} 对象 {identity}: {exc}") from exc
        if reader.remaining:
            raise NativeHIRCError("HIRC 对象数与区块长度不符")

    def _parse_hirc_object(
        self,
        object_type: int,
        reader: _Cursor,
        bank: NativeBank,
        version: int,
    ) -> None:
        """按对象类型分发解析。"""

        if version == 125 and object_type not in (2, 3, 4, 5, 6):
            # 125 仅核实了普通事件、动作、声音、随机与切换容器。
            bank.unknown_types[reader.u32()] = object_type
            return
        try:
            hirc_type = HIRCType(object_type)
        except ValueError:
            bank.unknown_types[reader.u32()] = object_type
            return

        if hirc_type == HIRCType.EVENT:
            event = self._parse_event(reader)
            bank.events[event.object_id] = event
            return

        if hirc_type == HIRCType.ACTION:
            action = self._parse_action(reader, version)
            bank.event_actions[action.object_id] = action
            return

        if hirc_type == HIRCType.SOUND:
            sound = self._parse_sound(reader)
            bank.sounds[sound.object_id] = sound
            return

        if hirc_type == HIRCType.RANDOM_CONTAINER:
            container = self._parse_random_container(reader, version)
            bank.random_containers[container.object_id] = container
            return

        if hirc_type == HIRCType.SWITCH_CONTAINER:
            container = self._parse_switch_container(reader, version)
            bank.switch_containers[container.object_id] = container
            return

        if hirc_type == HIRCType.LAYER_CONTAINER:
            container = self._parse_layer_container(reader, version)
            bank.layer_containers[container.object_id] = container
            return

        if hirc_type == HIRCType.MUSIC_SEGMENT_CONTAINER:
            container = self._parse_music_segment(reader, version)
            bank.music_segments[container.object_id] = container
            return

        if hirc_type == HIRCType.MUSIC_RANDOM_CONTAINER:
            container = self._parse_music_playlist_container(reader, version)
            bank.music_playlist_containers[container.object_id] = container
            return

        if hirc_type == HIRCType.MUSIC_SWITCH_CONTAINER:
            container = self._parse_music_switch_container(reader, version)
            bank.music_switch_containers[container.object_id] = container
            return

        if hirc_type == HIRCType.MUSIC_TRACK:
            track = self._parse_music_track(reader)
            bank.music_tracks[track.object_id] = track

    def _parse_event(self, reader: _Cursor) -> Event:
        """解析 Event 对象。"""

        object_id = reader.u32()
        action_count = reader.u8()
        action_ids = [reader.u32() for _ in range(action_count)]
        return Event(object_id=object_id, event_ids=action_ids)

    def _parse_action(self, reader: _Cursor, version: int) -> Action:
        """解析 Action 对象。"""

        object_id = reader.u32()
        scope = reader.u8()
        action_type_code = reader.u8()
        action_type = scope | (action_type_code << 8)

        if action_type in (0x1901, 0x1204):
            target_id = reader.u32()
            reader.skip(1)
            count_a = reader.u8()
            reader.skip(5 * count_a)
            count_b = reader.u8()
            reader.skip(9 * count_b)
            first_id = reader.u32()
            second_id = reader.u32()

            if action_type == 0x1901:
                return Action(
                    object_id=object_id,
                    action_type=action_type,
                    id_ext=target_id,
                    switch_group_id=first_id,
                    switch_state_id=second_id,
                    state_group_id=None,
                    target_state_id=None,
                )

            return Action(
                object_id=object_id,
                action_type=action_type,
                id_ext=target_id,
                switch_group_id=None,
                switch_state_id=None,
                state_group_id=first_id,
                target_state_id=second_id,
            )

        target_id = reader.u32()
        bank_id = bank_type = None
        if action_type_code == 4:
            reader.skip(1)
            self._skip_init_params(reader)
            reader.skip(1)
            bank_id = reader.u32()
            if version >= 144:
                bank_type = reader.u32()
        return Action(
            object_id=object_id,
            action_type=action_type,
            id_ext=target_id,
            switch_group_id=None,
            switch_state_id=None,
            state_group_id=None,
            target_state_id=None,
            bank_id=bank_id,
            bank_type=bank_type,
        )

    def _parse_sound(self, reader: _Cursor) -> Sound:
        """解析 Sound 对象。"""

        object_id = reader.u32()
        reader.skip(4)
        stream_type = reader.u8()
        source_id = reader.u32()
        return Sound(object_id=object_id, source_id=source_id, stream_type=stream_type)

    def _parse_random_container(self, reader: _Cursor, version: int) -> RanSeqCntr:
        """解析 Random/Sequence Container。"""

        object_id = reader.u32()
        base_params = self._parse_base_params(reader, version)
        reader.skip(24)
        child_ids = self._read_u32_list(reader, "RandomContainer.child_ids")
        return RanSeqCntr(
            object_id=object_id,
            direct_parent_id=base_params.parent_id,
            child_ids=child_ids,
        )

    def _parse_switch_container(self, reader: _Cursor, version: int) -> SwitchCntr:
        """解析 Switch Container。"""

        object_id = reader.u32()
        base_params = self._parse_base_params(reader, version)
        reader.skip(1)
        if version <= 0x59:
            reader.skip(3)
        reader.skip(4)
        reader.skip(5)
        child_ids = self._read_u32_list(reader, "SwitchContainer.child_ids")
        return SwitchCntr(
            object_id=object_id,
            direct_parent_id=base_params.parent_id,
            child_ids=child_ids,
        )

    def _parse_layer_container(self, reader: _Cursor, version: int) -> LayerCntr:
        object_id = reader.u32()
        base_params = self._parse_base_params(reader, version)
        child_ids = self._read_u32_list(reader, "LayerContainer.child_ids")
        return LayerCntr(
            object_id=object_id,
            direct_parent_id=base_params.parent_id,
            child_ids=child_ids,
        )

    def _parse_music_segment(self, reader: _Cursor, version: int) -> MusicSegmentCntr:
        """解析 Music Segment。"""

        object_id = reader.u32()
        reader.skip(1)
        base_params = self._parse_base_params(reader, version)
        child_ids = self._read_u32_list(reader, "MusicSegment.child_ids")
        return MusicSegmentCntr(
            object_id=object_id,
            direct_parent_id=base_params.parent_id,
            child_ids=child_ids,
        )

    def _parse_music_playlist_container(self, reader: _Cursor, version: int) -> MusicRandomCntr:
        """解析 Music Playlist Container。"""

        object_id = reader.u32()
        reader.skip(1)
        base_params = self._parse_base_params(reader, version)
        child_ids = self._read_u32_list(reader, "MusicPlaylist.child_ids")
        # 旧调用方可提供仅含 Children 的投影，此时不能确认播放列表。
        if not reader.remaining:
            return MusicRandomCntr(object_id, base_params.parent_id, child_ids)
        transitions = self._transitions(reader, version)
        count = reader.u32()
        if count * 30 != reader.remaining:
            raise NativeHIRCError("播放列表长度异常")
        pending = 1 if count else 0
        playable = []
        for _ in range(count):
            if not pending:
                raise NativeHIRCError("播放列表存在孤立节点")
            segment = reader.u32()
            reader.skip(4)
            pending += reader.u32() - 1
            reader.skip(18)
            if segment:
                playable.append(segment)
        if pending:
            raise NativeHIRCError("播放列表缺少子项")
        return MusicRandomCntr(object_id, base_params.parent_id, child_ids, playable, transitions)

    def _transitions(self, reader, version):
        """读取公共节拍、Stinger 与过渡规则，过渡段单独记录。"""
        reader.skip(23)
        reader.skip(24 * reader.u32())
        segments = []
        for _ in range(reader.u32()):
            reader.skip(4 * reader.u32())
            reader.skip(4 * reader.u32())
            reader.skip(45 if version <= 132 else 47)
            if reader.u8():
                segments.append(reader.u32())
                reader.skip(26)
        return tuple(segments)

    def _parse_music_switch_container(self, reader, version):
        object_id = reader.u32()
        reader.skip(1)
        base = self._parse_base_params(reader, version)
        children = self._read_u32_list(reader, "MusicSwitch.child_ids")
        transitions = self._transitions(reader, version)
        if not reader.remaining:
            return MusicSwitchCntr(object_id, base.parent_id, children, None, transitions)
        reader.skip(1)
        depth = reader.u32()
        reader.skip(5 * depth)
        size = reader.u32()
        reader.skip(1)
        if size != reader.remaining or size % 12:
            raise NativeHIRCError("音乐决策树长度异常")
        # 兄弟节点连续存储，其后按父节点顺序展开各自的子树。
        total = size // 12
        stack = [(1, 0)] if total else []
        playable = []
        while stack:
            count, level = stack.pop()
            branches = []
            for _ in range(count):
                reader.skip(4)
                value = reader.u32()
                reader.skip(4)
                start, length = value & 0xFFFF, value >> 16
                if level == depth or start > total or length > total:
                    if value:
                        playable.append(value)
                elif length:
                    if start + length > total:
                        raise NativeHIRCError("音乐决策树引用越界")
                    branches.append((length, level + 1))
            stack.extend(reversed(branches))
        if reader.remaining:
            raise NativeHIRCError("音乐决策树包含孤立节点")
        return MusicSwitchCntr(object_id, base.parent_id, children, playable, transitions)

    def _parse_music_track(self, reader: _Cursor) -> MusicTrack:
        """解析 Music Track。"""

        object_id = reader.u32()
        reader.skip(1)
        playlist_item_count = reader.u32()
        reader.skip(14 * playlist_item_count)
        source_count = reader.u32()
        file_ids = []

        for _ in range(source_count):
            reader.skip(4)
            file_ids.append(reader.u32())
            reader.skip(36)

        return MusicTrack(object_id=object_id, file_ids=file_ids)

    def _parse_base_params(self, reader: _Cursor, version: int) -> _BaseParams:
        """消费容器类对象共同的 BaseParams。"""

        self._skip_fx(reader, version)
        bus_id = reader.u32()
        parent_id = reader.u32()
        reader.skip(2 if version <= 89 else 1)
        self._skip_init_params(reader)
        self._skip_pos_params(reader, version)
        self._skip_aux(reader, version)
        self._skip_state_groups(reader)
        self._skip_rtpc(reader, version)
        return _BaseParams(bus_id=bus_id, parent_id=parent_id)

    def _skip_fx(self, reader: _Cursor, version: int) -> None:
        """跳过 BaseParams 的 Fx 配置。"""

        reader.skip(1)
        fx_count = reader.u8()
        if fx_count > 0:
            reader.skip(1 + fx_count * (7 if version <= 145 else 6))

        if version > 136:
            reader.skip(1)
            fx_count = reader.u8()
            if fx_count > 0:
                reader.skip(6 * fx_count)

        if 89 < version <= 145:
            reader.skip(1)

    def _skip_init_params(self, reader: _Cursor) -> None:
        """跳过 InitParams。"""

        count_a = reader.u8()
        reader.skip(5 * count_a)
        count_b = reader.u8()
        reader.skip(9 * count_b)

    def _skip_pos_params(self, reader: _Cursor, version: int) -> None:
        """跳过 PosParams。"""

        pos_bits = reader.u8()
        has_pos = bool(pos_bits & 0x01)
        has_3d = bool(pos_bits & (0x10 if version == 125 else 0x02))
        if not (has_pos and has_3d):
            return
        flags = reader.u8()
        if version == 125:
            reader.skip(4)  # uAttenuationID
            has_automation = not (flags & 0x10)
        else:
            has_automation = bool((pos_bits >> 5) & 0x03)

        if has_automation:
            reader.skip(5)
            count_a = reader.u32()
            reader.skip(16 * count_a)
            count_b = reader.u32()
            reader.skip((16 if version <= 0x59 else 20) * count_b)

    def _skip_aux(self, reader: _Cursor, version: int) -> None:
        """跳过 Aux 配置。"""

        flags = reader.u8()
        if (flags >> 3) & 0x01:
            reader.skip(16)
        if version > 135:
            reader.skip(4)

    def _skip_state_groups(self, reader: _Cursor) -> None:
        """跳过 StateGroups。"""

        reader.skip(6)
        count_a = reader.u8()
        reader.skip(3 * count_a)
        count_b = reader.u8()

        for _ in range(count_b):
            reader.skip(5)
            inner_count = reader.u8()
            reader.skip(8 * inner_count)

    def _skip_rtpc(self, reader: _Cursor, version: int) -> None:
        """跳过 RTPC。"""

        rtpc_count = reader.u16()
        header_skip = 13 if version <= 89 else 12

        for _ in range(rtpc_count):
            reader.skip(header_skip)
            point_count = reader.u16()
            reader.skip(12 * point_count)

    def _read_u32_list(self, reader: _Cursor, field_name: str) -> list[int]:
        """读取以 count 开头的 u32 列表。"""

        count = reader.u32()
        if count > reader.remaining // 4:
            raise NativeHIRCError(f"{field_name} 数量越界")
        offset = reader.advance(count * 4)
        return list(struct.unpack_from(f"<{count}I", reader.data, offset))
