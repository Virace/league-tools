from __future__ import annotations

import json
from pathlib import Path

import pytest



def _load_manifest(fixture_root: Path) -> dict:
    manifest_path = fixture_root / "manifest.json"
    if not manifest_path.exists():
        pytest.skip(f"未找到样本清单：{manifest_path}")
    with open(manifest_path, "r", encoding="utf-8") as f:
        return json.load(f)


def _iter_file_paths(files: dict, fixture_root: Path) -> list[Path]:
    paths: list[Path] = []
    for value in files.values():
        if isinstance(value, list):
            paths.extend(fixture_root / item for item in value)
        else:
            paths.append(fixture_root / value)
    return paths


def test_manifest_only_contains_extracted_champions(fixture_root: Path) -> None:
    manifest = _load_manifest(fixture_root)
    assert "skipped_incomplete" not in manifest
    assert manifest.get("champions"), "清单中应至少包含一个已提取英雄"


def test_manifest_files_exist(fixture_root: Path) -> None:
    manifest = _load_manifest(fixture_root)
    champions = manifest.get("champions", [])
    assert champions, "清单中无已提取英雄"

    for champion_entry in champions:
        champion_name = champion_entry.get("champion", "<unknown>")
        files = champion_entry.get("files", {})
        assert files, f"{champion_name} 缺少文件映射"
        for file_path in _iter_file_paths(files, fixture_root):
            assert file_path.exists(), f"{champion_name} 缺失文件: {file_path}"
