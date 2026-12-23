from __future__ import annotations

import struct
from io import BytesIO
from pathlib import Path

import pytest

from league_tools.formats.bnk.native_hirc import NativeHIRC
from league_tools.tools.audio_mapper import AudioEventMapper
from league_tools.utils.hash import str_fnv_32


def _pack_section(section_id: bytes, payload: bytes) -> bytes:
    return section_id + struct.pack("<I", len(payload)) + payload


def _pack_hirc_object(object_type: int, payload: bytes) -> bytes:
    return struct.pack("<BI", object_type, len(payload)) + payload


def _build_base_params(version: int, parent_id: int = 0, bus_id: int = 0) -> bytes:
    payload = bytearray()
    payload.extend(b"\x00")
    payload.extend(b"\x00")

    if version > 136:
        payload.extend(b"\x00")
        payload.extend(b"\x00")

    if 89 < version <= 145:
        payload.extend(b"\x00")

    payload.extend(struct.pack("<II", bus_id, parent_id))
    payload.extend(b"\x00" if version > 89 else b"\x00\x00")
    payload.extend(b"\x00")
    payload.extend(b"\x00")
    payload.extend(b"\x00")
    payload.extend(b"\x00")

    if version > 135:
        payload.extend(b"\x00" * 4)

    payload.extend(b"\x00" * 6)
    payload.extend(b"\x00")
    payload.extend(b"\x00")
    payload.extend(struct.pack("<H", 0))
    return bytes(payload)


def _build_event_payload(object_id: int, action_ids: list[int]) -> bytes:
    return struct.pack("<IB", object_id, len(action_ids)) + struct.pack(
        f"<{len(action_ids)}I", *action_ids
    )


def _build_action_payload(object_id: int, target_id: int) -> bytes:
    return struct.pack("<IBBI", object_id, 0, 0, target_id)


def _build_sound_payload(object_id: int, wem_id: int) -> bytes:
    return (
        struct.pack("<I", object_id)
        + b"\x00" * 4
        + b"\x00"
        + struct.pack("<I", wem_id)
        + b"\x00" * 8
    )


def test_silence_source_needs_no_media_even_in_a_mixed_event() -> None:
    """取国服 16.24 DJ 娑娜的静音源字段，另组合一次普通播放。"""
    nodes = [
        _pack_hirc_object(2, struct.pack("<IIBII", 1, 0x00650002, 0, 78785573, 0)),
        _pack_hirc_object(2, struct.pack("<IIBII", 2, 0x00040001, 2, 3432423, 0)),
        _pack_hirc_object(3, struct.pack("<IHI4xII", 3, 0x0403, 1, 77, 0)),
        _pack_hirc_object(3, struct.pack("<IHI4xII", 4, 0x0403, 2, 77, 0)),
        _pack_hirc_object(4, _build_event_payload(5, [3])),
        _pack_hirc_object(4, _build_event_payload(6, [3, 4])),
    ]
    data = _pack_section(b"BKHD", struct.pack("<6I", 145, 77, 0, 0, 250, 0))
    data += _pack_section(b"HIRC", struct.pack("<I", len(nodes)) + b"".join(nodes))
    graph = NativeHIRC.from_stream(data, name="voice")
    sound = graph.banks["voice"].sounds[1]
    assert sound.is_silence and sound.source_id == 78785573
    silent = graph.resolve_playback(5).play
    assert silent.status == "empty" and not silent.media_sources
    mix = graph.resolve_playback(6).play
    assert mix.status == "complete"
    assert mix.referenced_ids == mix.media_ids == (3432423,)


def test_prefetch_keeps_distinct_sounds_without_named_events() -> None:
    """缩减自国服 16.24 的 Viktor 24 双引用和 Map22 无事件名场景。"""
    media = 966553712
    rows = [
        (856959277, 1, media),
        (884861646, 1, media),
        (3, 0, 10),
        (4, 2, 11),
        (5, 1, 0),
    ]
    hirc = _pack_section(
        b"HIRC",
        struct.pack("<I", len(rows))
        + b"".join(
            _pack_hirc_object(2, struct.pack("<IIBII", obj, 0, stream, source, 2120))
            for obj, stream, source in rows
        ),
    )
    banks = {
        name: _pack_section(b"BKHD", struct.pack("<IIII", version, 77, 0, 0)) + hirc
        for name, version in (("sfx", 145), ("older", 134))
    }
    mapping, refs = AudioEventMapper.map_banks_with_prefetch([], banks)
    assert mapping.forward_mapping == {}
    assert refs["older"] == ()
    assert [
        (r.sound_id, r.media_id, r.stream_type, r.version, r.bank_id)
        for r in refs["sfx"]
    ] == [
        (856959277, media, 1, 145, 77),
        (884861646, media, 1, 145, 77),
    ]
    bank = NativeHIRC.from_stream(BytesIO(banks["sfx"]), name="sfx").banks["sfx"]
    assert bank.prefetch_refs() == refs["sfx"]
    bank.sounds[856959277].stream_type = 2
    # 已解析对象的 Python 投影只用于查看，不能篡改原始声明。
    assert bank.prefetch_refs() == refs["sfx"]


def _build_random_container_payload(
    version: int, object_id: int, child_ids: list[int], parent_id: int = 0
) -> bytes:
    return (
        struct.pack("<I", object_id)
        + _build_base_params(version=version, parent_id=parent_id)
        + b"\x00" * 24
        + struct.pack("<I", len(child_ids))
        + struct.pack(f"<{len(child_ids)}I", *child_ids)
    )


def _build_switch_container_payload(
    version: int, object_id: int, child_ids: list[int], parent_id: int = 0
) -> bytes:
    return (
        struct.pack("<I", object_id)
        + _build_base_params(version=version, parent_id=parent_id)
        + b"\x00"
        + struct.pack("<I", 0)
        + b"\x00" * 5
        + struct.pack("<I", len(child_ids))
        + struct.pack(f"<{len(child_ids)}I", *child_ids)
    )


def _build_music_segment_payload(
    version: int, object_id: int, child_ids: list[int], parent_id: int = 0
) -> bytes:
    return (
        struct.pack("<I", object_id)
        + b"\x00"
        + _build_base_params(version=version, parent_id=parent_id)
        + struct.pack("<I", len(child_ids))
        + struct.pack(f"<{len(child_ids)}I", *child_ids)
    )


def _build_music_playlist_payload(
    version: int, object_id: int, child_ids: list[int], parent_id: int = 0
) -> bytes:
    return (
        struct.pack("<I", object_id)
        + b"\x00"
        + _build_base_params(version=version, parent_id=parent_id)
        + struct.pack("<I", len(child_ids))
        + struct.pack(f"<{len(child_ids)}I", *child_ids)
    )


def _build_music_switch_payload(
    version: int, object_id: int, child_ids: list[int], parent_id: int = 0
) -> bytes:
    return (
        struct.pack("<I", object_id)
        + b"\x00"
        + _build_base_params(version=version, parent_id=parent_id)
        + struct.pack("<I", len(child_ids))
        + struct.pack(f"<{len(child_ids)}I", *child_ids)
        + b"\x00" * 23
        + struct.pack("<I", 0)
        + struct.pack("<I", 0)
    )


def _build_music_track_payload(object_id: int, file_ids: list[int]) -> bytes:
    payload = bytearray()
    payload.extend(struct.pack("<I", object_id))
    payload.extend(b"\x00")
    payload.extend(struct.pack("<I", 0))
    payload.extend(struct.pack("<I", len(file_ids)))

    for index, file_id in enumerate(file_ids):
        payload.extend(struct.pack("<I", index))
        payload.extend(struct.pack("<I", file_id))
        payload.extend(b"\x00" * 36)

    return bytes(payload)


def _build_native_test_bnk() -> bytes:
    version = 145
    event_attack = str_fnv_32("Play_vo_Test_Attack")
    event_move = str_fnv_32("Play_vo_Test_Move")

    objects = [
        _pack_hirc_object(4, _build_event_payload(event_attack, [2001])),
        _pack_hirc_object(4, _build_event_payload(event_move, [2002])),
        _pack_hirc_object(3, _build_action_payload(2001, 3001)),
        _pack_hirc_object(3, _build_action_payload(2002, 3002)),
        _pack_hirc_object(
            5, _build_random_container_payload(version, 3001, [4001, 6001])
        ),
        _pack_hirc_object(
            6, _build_switch_container_payload(version, 3002, [4002, 6002])
        ),
        _pack_hirc_object(2, _build_sound_payload(4001, 90001)),
        _pack_hirc_object(2, _build_sound_payload(4002, 90002)),
        _pack_hirc_object(10, _build_music_segment_payload(version, 6001, [6003])),
        _pack_hirc_object(13, _build_music_playlist_payload(version, 6002, [6004])),
        _pack_hirc_object(12, _build_music_switch_payload(version, 6004, [6005])),
        _pack_hirc_object(11, _build_music_track_payload(6003, [91001, 91002])),
        _pack_hirc_object(11, _build_music_track_payload(6005, [92001, 0])),
    ]

    bkhd_payload = struct.pack("<IIII", version, 1, 0, 0)
    hirc_payload = struct.pack("<I", len(objects)) + b"".join(objects)
    return _pack_section(b"BKHD", bkhd_payload) + _pack_section(b"HIRC", hirc_payload)


def _write_test_bnk(tmp_path: Path) -> Path:
    path = tmp_path / "native_hirc_unit_test.bnk"
    path.write_bytes(_build_native_test_bnk())
    return path


def test_native_mapping_with_mixed_banks_and_unicode() -> None:
    """仅含 BKHD 的库和未命中的中文名不能阻止有效映射。"""
    event = "Play_vo_Test_Move"
    banks = {"events": _build_native_test_bnk()}
    expected = {event: [90002, 92001]}
    assert AudioEventMapper.map_banks([event], banks).forward_mapping == expected

    banks["empty"] = _pack_section(b"BKHD", struct.pack("<IIII", 145, 2, 0, 0))
    assert (
        AudioEventMapper.map_banks([event, "播放"], banks).forward_mapping == expected
    )


def test_native_hirc_parses_minimal_graph(tmp_path: Path) -> None:
    bnk_path = _write_test_bnk(tmp_path)
    hirc = NativeHIRC.from_bnk(bnk_path, use_cache=False)

    bank = hirc.banks[bnk_path.name]

    assert bank.version == 145
    assert sorted(bank.events) == sorted(
        [str_fnv_32("Play_vo_Test_Attack"), str_fnv_32("Play_vo_Test_Move")]
    )
    assert sorted(bank.event_actions) == [2001, 2002]
    assert sorted(bank.sounds) == [4001, 4002]
    assert bank.random_containers[3001].child_ids == [4001, 6001]
    assert bank.switch_containers[3002].child_ids == [4002, 6002]
    assert bank.music_segments[6001].child_ids == [6003]
    assert bank.music_playlist_containers[6002].child_ids == [6004]
    assert bank.music_switch_containers[6004].child_ids == [6005]
    assert bank.music_tracks[6003].file_ids == [91001, 91002]
    assert bank.music_tracks[6005].file_ids == [92001, 0]


@pytest.mark.parametrize("direct", [False, True], ids=["graph", "map_banks"])
def test_audio_event_mapper_supports_native_hirc(tmp_path: Path, direct: bool) -> None:
    bnk_path = _write_test_bnk(tmp_path)
    names = ["Play_vo_Test_Attack", "Play_vo_Test_Move", "Play_vo_Test_Unknown"]
    if direct:
        mapping = AudioEventMapper.map_banks(
            names, {bnk_path.name: bnk_path.read_bytes()}
        )
    else:
        hirc = NativeHIRC.from_bnk(bnk_path, use_cache=False)
        mapping = AudioEventMapper(names, hirc).build_mapping()

    assert mapping.find_sounds_by_event_name("Play_vo_Test_Attack") == [
        90001,
        91001,
        91002,
    ]
    assert mapping.find_sounds_by_event_name("Play_vo_Test_Move") == [90002, 92001]
    assert mapping.find_sounds_by_event_name("Play_vo_Test_Unknown") == []
