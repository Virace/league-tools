from __future__ import annotations

import hashlib
import json
from pathlib import Path

import pytest

from league_tools import AudioEventMapper, NativeHIRC


@pytest.fixture(scope="module")
def valorant_sample(request: pytest.FixtureRequest) -> tuple[NativeHIRC, dict]:
    root = Path(request.config.getoption("--fixture-output"))
    if not root.is_absolute():
        root = Path(request.config.rootpath) / root
    root /= "valorant"
    files = [
        root / name
        for name in ("SB_Weapons_Base.bnk", "layer-reference.json")
    ]
    missing = [str(path) for path in files if not path.is_file()]
    if missing:
        reason = "缺少本地 VALORANT 样本：" + ", ".join(missing)
        if request.config.getoption("--require-valorant-fixtures"):
            pytest.fail(reason)
        pytest.skip(reason)

    bnk, reference_path = files
    reference = json.loads(reference_path.read_text(encoding="utf-8"))
    assert hashlib.sha256(bnk.read_bytes()).hexdigest() == reference["bank_sha256"]
    return NativeHIRC.from_bnk(bnk), reference


def test_valorant_layer_children_match_wwiser(
    valorant_sample: tuple[NativeHIRC, dict]
) -> None:
    hirc, reference = valorant_sample
    bank = next(iter(hirc.banks.values()))
    actual = {
        str(identity): {
            "direct_parent_id": layer.direct_parent_id,
            "child_ids": layer.child_ids,
        }
        for identity, layer in bank.layer_containers.items()
    }
    assert actual == reference["layers"]


def test_valorant_layer_event_media_match_wwiser(
    valorant_sample: tuple[NativeHIRC, dict]
) -> None:
    hirc, reference = valorant_sample
    expected = reference["event_to_file_ids"]
    actual = (
        AudioEventMapper(list(expected), hirc).build_mapping().forward_mapping
    )
    assert actual == expected
    bank = next(iter(hirc.banks.values()))
    direct = AudioEventMapper.map_banks(list(expected), {bank.filename: bank.path})
    assert direct.forward_mapping == expected
