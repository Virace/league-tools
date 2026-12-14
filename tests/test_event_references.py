"""核对 Wwise 145 真实字段投影中的播放列表和未解析分支。"""

from io import BytesIO
from pathlib import Path

import pytest

from league_tools import NativeHIRC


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
def test_real_event_references(request, name, event_id, status, media_count, structural, missing, empty):
    directory = Path(request.config.rootpath) / request.config.getoption("--fixture-output")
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
