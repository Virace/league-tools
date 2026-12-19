"""按 PROP 记录和音频容器的声明边界提取事件与音乐。"""

import logging
import struct

from league_tools._accelerator import check_fallback, get_native
from league_tools.core.integrity import Integrity
from league_tools.core.section import SectionNoId
from league_tools.utils.hash import str_fnv_32

from . import constants as c
from .models import AudioGroup, EventData, MusicData, StringHash

logger = logging.getLogger(__name__)


class BINFormatError(ValueError):
    """PROP 或音频声明损坏。"""


class _Invalid(Exception):
    """附带文件绝对位置，在已知的父区间边界恢复。"""


class _Cursor:
    __slots__ = ("data", "pos", "end")

    def __init__(self, data, pos, end):
        self.data, self.pos, self.end = data, pos, end

    def advance(self, n):
        start = self.pos
        if start + n > self.end:
            raise _Invalid(start, f"读取 {n} 字节超出区间末尾 {self.end}")
        self.pos += n
        return start

    def u8(self):
        return self.data[self.advance(1)]

    def u16(self):
        return struct.unpack_from("<H", self.data, self.advance(2))[0]

    def u32(self):
        return struct.unpack_from("<I", self.data, self.advance(4))[0]

    def expect(self, value, field):
        start = self.advance(len(value))
        if self.data[start : self.pos] != value:
            raise _Invalid(start, f"{field} 标记或类型不符")

    def string(self):
        size = self.u16()
        start = self.advance(size)
        try:
            return self.data[start : self.pos].decode("utf-8")
        except UnicodeDecodeError as exc:
            raise _Invalid(start + exc.start, "无效 UTF-8") from exc

    def section(self, label, report=None):
        size = self.u32()
        end = self.pos + size
        if end > self.end:
            reason = f"{label} 声明末尾 {end} 超出父区间 {self.end}"
            if report is None:
                raise _Invalid(self.pos - 4, reason)
            report(self.pos - 4, reason)
            end = self.end
        child = _Cursor(self.data, self.pos, end)
        self.pos = end
        return child

    def finish(self, label):
        if self.pos != self.end:
            raise _Invalid(self.pos, f"{label} 计数与长度不符，剩余 {self.end - self.pos} 字节")


_MUSIC_FIELDS = {
    c.THEME_MUSIC_ID: "theme_music_id",
    c.THEME_MUSIC_TRANSITION_ID: "theme_music_transition_id",
    c.LEGACY_THEME_MUSIC_ID: "legacy_theme_music_id",
    c.LEGACY_THEME_MUSIC_TRANSITION_ID: "legacy_theme_music_transition_id",
    c.VICTORY_MUSIC_ID: "victory_music_id",
    c.DEFEAT_MUSIC_ID: "defeat_music_id",
    c.VICTORY_BANNER_SOUND: "victory_banner_sound",
    c.DEFEAT_BANNER_SOUND: "defeat_banner_sound",
    c.AMBIENT_EVENT: "ambient_event",
}
_BANKS = bytes(c.BANK_UNITS_SIGNATURE)
_SKIN = struct.pack("<I", c.SKIN_AUDIO_PROPERTIES)
_THEME = struct.pack("<I", c.THEME_MUSIC)
_MUSIC = struct.pack("<I", c.MUSIC)


def _string_section(reader, label):
    reader.expect(b"\x80\x10", label)
    return reader.section(label)


def _read_strings(values, label):
    result = [values.string() for _ in range(values.u32())]
    values.finish(label)
    return result


def _strings(reader, label):
    return _read_strings(_string_section(reader, label), label)


def _events(reader):
    values = _string_section(reader, "EVENTS")
    native = get_native()
    if native is not None and isinstance(values.data, bytes):
        names = native.event_names(values.data, values.pos, values.end)
        if names is not None:
            return [StringHash(name, key) for name, key in names]
    check_fallback("BIN 的 EVENTS 需要完整的 ASCII 事件名记录")
    # 原始游标未移动，非 ASCII 名称与损坏记录沿用原解码和偏移诊断。
    return [StringHash(name, str_fnv_32(name)) for name in _read_strings(values, "EVENTS")]


def _unit(reader):
    category = None
    paths, events = [], []
    for _ in range(reader.u16()):
        mark = reader.u32()
        if mark == c.NAME_SIGNATURE:
            reader.expect(bytes([c.TYPE_STRING]), "NAME")
            category = reader.string()
        elif mark == c.BANK_PATH_SIGNATURE:
            paths.extend(_strings(reader, "BANK_PATH"))
        elif mark == c.EVENTS_SIGNATURE:
            events.extend(_events(reader))
        elif mark in (c.VOICE_OVER_SIGNATURE, c.ASYNCHRONE_SIGNATURE):
            reader.expect(bytes([c.TYPE_BOOL]), "BOOL")
            if reader.u8() > 1:
                raise _Invalid(reader.pos - 1, "布尔值无效")
        else:
            raise _Invalid(reader.pos - 4, f"未知 BANK_UNIT 字段 0x{mark:08x}")
    reader.finish("BANK_UNIT")
    if not category:
        raise _Invalid(reader.pos, "BANK_UNIT 缺少名称")
    return EventData(category=category, bank_path=paths, events=events)


def _music(reader):
    reader.expect(b"\x83" + struct.pack("<I", c.MUSIC_AUDIO_DATA_PROPERTIES), "MUSIC")
    fields = reader.section("MUSIC")
    result = MusicData()
    for _ in range(fields.u16()):
        key = fields.u32()
        fields.expect(bytes([c.TYPE_STRING]), "MUSIC 字段")
        value = fields.string()
        if key in _MUSIC_FIELDS:
            setattr(result, _MUSIC_FIELDS[key], value)
        else:
            result.unknown_fields[key] = value
    fields.finish("MUSIC")
    return result


class BIN(Integrity, SectionNoId):
    """解析 PROP 中的音频声明，保留原始分组、顺序及重复项。"""

    format_error = BINFormatError

    def _read(self):
        self.data: list[AudioGroup] = []
        self.is_skin = False
        self.theme_music = []
        try:
            content = self._data.bytes()
            if len(content) != self._data.end:
                self._report(len(content), "BIN 数据截断")
            self._parse(_Cursor(content, 0, len(content)))
        except _Invalid as exc:
            logger.error("%s @ %s: %s", self.source, *exc.args)
            self._report(*exc.args)
        finally:
            self._cleanup()

    def _parse(self, reader):
        reader.expect(c.HEADER_SIGNATURE, "PROP")
        version = reader.u32()
        if version not in (1, 2, 3):
            raise _Invalid(4, f"不支持的 PROP 版本 {version}")
        if version >= 2:
            for _ in range(reader.u32()):
                reader.string()
        count = reader.u32()
        reader.advance(count * 4)
        for _ in range(count):
            item = reader.section("PROP 条目", self._report)
            try:
                item.advance(4)
                fields = item.u16()
                if fields * 5 > item.end - item.pos or (not fields and item.pos != item.end):
                    raise _Invalid(item.pos - 2, "PROP 字段数越界")
                self._audio(item, fields)
            except _Invalid as exc:
                self._report(*exc.args)
        reader.finish("PROP")

    def _audio(self, reader, fields):
        data = reader.data
        skin = data.find(_SKIN, reader.pos, reader.end)
        if skin >= 0:
            self.is_skin = True
            reader.pos = skin + 4
            reader.expect(b"\x83" + _SKIN, "SkinAudioProperties")
            audio = reader.section("SkinAudioProperties", self._report)
            for _ in range(audio.u16()):
                key = audio.u32()
                if key == c.TAG_EVENT_LIST:
                    _strings(audio, "TAG_EVENT_LIST")
                elif key == c.THEME_MUSIC:
                    self.theme_music.extend(_strings(audio, "THEME_MUSIC"))
                elif key == int.from_bytes(_BANKS, "little"):
                    self._banks(audio)
                else:
                    raise _Invalid(audio.pos - 4, f"未知皮肤音频字段 0x{key:08x}")
            audio.finish("SkinAudioProperties")
            # 交互音乐也可作为皮肤记录中的独立字段出现。
            pos = data.find(_THEME, reader.pos, reader.end)
            if pos >= 0:
                reader.pos = pos + 4
                self.theme_music.extend(_strings(reader, "THEME_MUSIC"))
            return

        start = reader.pos
        while (pos := data.find(_BANKS, reader.pos, reader.end)) >= 0:
            reader.pos = pos + 4
            group = self._banks(reader)
            if data.startswith(_MUSIC, reader.pos, reader.end):
                reader.advance(4)
                group.music = _music(reader)
            if pos == start and reader.pos == reader.end and fields != 1 + bool(group.music):
                raise _Invalid(start - 2, "音频条目字段数与长度不符")

    def _banks(self, reader):
        if reader.u8() not in (0x80, 0x81) or reader.u8() != 0x83:
            raise _Invalid(reader.pos - 1, "BANK_UNITS 容器类型不符")
        units = reader.section("BANK_UNITS", self._report)
        group = AudioGroup()
        self.data.append(group)
        for _ in range(units.u32()):
            units.expect(struct.pack("<I", c.BANK_UNIT_SIGNATURE), "BANK_UNIT")
            unit = units.section("BANK_UNIT")
            try:
                group.bank_units.append(_unit(unit))
            except _Invalid as exc:
                self._report(*exc.args)
        units.finish("BANK_UNITS")
        return group

    def __repr__(self):
        total_units = len(self.data)
        total_events = sum(len(unit.events) for group in self.data for unit in group.bank_units)
        groups_with_music = sum(1 for group in self.data if group.music is not None)
        theme_music_count = len(self.theme_music)

        base_info = (
            f"Skin_File: {self.is_skin}, "
            f"Audio_Groups: {total_units}, "
            f"Total_Events: {total_events}, "
            f"Groups_With_Music: {groups_with_music}"
        )

        if theme_music_count > 0:
            base_info += f", Theme_Music: {theme_music_count}"

        return base_info
