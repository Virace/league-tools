"""核对 Wwise 145 真实字段投影中的播放列表和未解析分支。"""

from io import BytesIO
from pathlib import Path

import pytest
from league_tools.formats.bnk.section.HIRC import Action, Event, RanSeqCntr, Sound

from league_tools import NativeHIRC
from league_tools.formats.bnk.native_hirc import NativeBank


def test_play_event_reaches_nested_sounds_and_detects_cycle() -> None:
    """国服 16.24 地图 12 的 MODE_Jade_SFX，截取抑制器摧毁事件的嵌套分支。"""
    bank = NativeBank(
        filename="MODE_Jade_SFX_events.bnk",
        version=145,
        bank_id=3369528491,
        bank_type=0,
    )
    bank.events[69383396] = Event(69383396, [878514554])
    bank.event_actions[878514554] = Action(
        878514554, 0x2103, 1767093070, None, None, None, None
    )
    bank.events[1767093070] = Event(1767093070, [831148790])
    bank.event_actions[831148790] = Action(
        831148790, 0x0403, 486426309, None, None, None, None, 3369528491, 0
    )
    bank.random_containers[486426309] = RanSeqCntr(
        486426309, None, [324670492, 499958316, 1001169243]
    )
    bank.sounds[324670492] = Sound(324670492, 914826759, 0)
    bank.sounds[499958316] = Sound(499958316, 192405483, 0)
    bank.sounds[1001169243] = Sound(1001169243, 878557013, 0)
    graph = NativeHIRC()
    graph.add_bank(bank)
    result = graph.resolve_event(69383396, play_only=True)
    assert result.status == "complete"
    assert result.media_ids == (192405483, 878557013, 914826759)
    assert graph.resolve_event(69383396).media_ids == ()
    playback = graph.resolve_playback(69383396)
    assert playback.nested_events == (1767093070,)
    assert playback.play == result
    assert not playback.control_only
    # 人为增加回边，循环不能吞掉已证实的分支或被当成完整结果。
    bank.events[1767093070].event_ids.append(878514554)
    cyclic = graph.resolve_event(69383396, play_only=True)
    assert cyclic.status == "partial"
    assert cyclic.media_ids == result.media_ids
    assert graph.resolve_playback(69383396).play == cyclic


def test_mixed_event_only_plays_explicit_target() -> None:
    """国服 16.24 的 MISC_Emotes_SFX，事件 3430 同时停止和播放不同声音。"""
    bank = NativeBank(
        filename="MISC_Emotes_SFX_events.bnk", bank_id=2216916101, bank_type=0
    )
    bank.events[445976784] = Event(445976784, [1052616960, 144868539])
    bank.event_actions[1052616960] = Action(
        1052616960, 0x0102, 333397755, None, None, None, None
    )
    bank.event_actions[144868539] = Action(
        144868539, 0x0403, 916364455, None, None, None, None, 2216916101, 0
    )
    bank.sounds[333397755] = Sound(333397755, 100953720, 2)
    bank.sounds[916364455] = Sound(916364455, 762117690, 2)
    graph = NativeHIRC()
    graph.add_bank(bank)
    assert graph.resolve_event(445976784, play_only=True).media_ids == (762117690,)
    original = graph.resolve_event(445976784)
    assert original.status == "unsupported"
    assert original.media_ids == ()
    assert original.referenced_ids == (100953720, 762117690)
    playback = graph.resolve_playback(445976784, bank=bank.filename)
    assert playback.resolution == original
    assert playback.play.media_ids == (762117690,)
    assert not playback.control_only


@pytest.mark.parametrize(
    "name,event_id,status,media_count,structural,missing,empty",
    [
        ("seraphine", 2266925585, "complete", 21, (505893510, 886699463), (), ()),
        ("seraphine", 2881943060, "complete", 21, (505893510, 886699463), (), ()),
        ("zoe", 146588662, "partial", 18, (), (615736971,), ()),
        ("urgot", 2390703845, "empty", 0, (), (), (791072726,)),
        ("urgot", 3787271649, "empty", 0, (), (), (925672140,)),
        ("kaisa", 2317290283, "partial", 3, (), (), (362036219,)),
    ],
)
def test_real_event_references(
    request, name, event_id, status, media_count, structural, missing, empty
):
    directory = Path(request.config.rootpath) / request.config.getoption(
        "--fixture-output"
    )
    path = directory / "bnk" / f"{name}_skin01_sfx_events.bnk"
    if not path.exists():
        pytest.skip(f"缺少真实样本 {path.name}")
    stream = BytesIO(path.read_bytes())
    graph = NativeHIRC.from_stream(stream, name=path.name)
    assert not stream.closed
    stream.close()
    result = graph.resolve_event(event_id, bank=path.name)
    assert result.status == status
    assert len(result.media_ids) == media_count
    assert result.structural_ids == structural
    assert result.missing_ids == missing
    assert result.empty_ids == empty
    assert not set(result.media_ids).intersection(structural)
