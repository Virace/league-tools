"""对已安装的 wheel 运行英文客户端默认皮肤链路，校验和计时分开执行。"""

from __future__ import annotations

import argparse
import hashlib
import json
import platform
import sys
from collections import Counter
from dataclasses import asdict
from importlib.metadata import version
from io import BytesIO
from pathlib import Path
from time import perf_counter_ns
from types import ModuleType


def _champion(
    api: ModuleType, path: Path, times: Counter[str], verify: bool, direct: bool = False
) -> str | None:
    """按包内已知路径加载一对 Bank，构建双向映射，再按 ID 读取第一条 WEM。"""
    name = path.name.removesuffix(".wad.client")
    locale = path.with_name(f"{name}.en_US.wad.client")
    key = name.lower()
    skin = f"characters/{key}/skins/base/{key}_base"
    sfx = f"assets/sounds/wwise2016/sfx/{skin}_sfx_events.bnk"
    vo = f"assets/sounds/wwise2016/vo/en_us/{skin}_vo"
    start = perf_counter_ns()
    with api.WAD(path) as base, api.WAD(locale) as local:
        bin_entry = base.get_entry(f"data/characters/{key}/skins/skin0.bin")
        sfx_entry = base.get_entry(sfx)
        vo_entry = local.get_entry(f"{vo}_events.bnk")
        wpk_entry = local.get_entry(f"{vo}_audio.wpk")
        indexed = perf_counter_ns()
        data = base.read_entry(bin_entry)
        sounds = base.read_entry(sfx_entry)
        voices = local.read_entry(vo_entry)
        loaded = perf_counter_ns()
        obj = api.BIN(data)
        parsed = perf_counter_ns()
        if not direct or verify:
            graph = api.NativeHIRC.from_stream(BytesIO(sounds), name="sfx")
            graph.add_bank(
                api.NativeHIRC.from_stream(BytesIO(voices), name="vo").banks["vo"]
            )
        if direct:
            mapping = api.AudioEventMapper.map_banks(obj, {"sfx": sounds, "vo": voices})
        else:
            linked = perf_counter_ns()
            mapping = api.AudioEventMapper(obj, graph).build_mapping()
        mapped = perf_counter_ns()
        with api.WPK(local.open_entry(wpk_entry)) as wpk:
            directory = perf_counter_ns()
            audio = wpk.read_wem(wpk.files[0].id)
            read = perf_counter_ns()
            if verify:
                # 摘要包含整张对象图和目录的原始顺序，不把序列化计入基准。
                result = (
                    name,
                    [group.to_dict() for group in obj.data],
                    obj.theme_music,
                    obj.is_skin,
                    {k: asdict(bank) for k, bank in graph.banks.items()},
                    mapping.forward_mapping,
                    mapping.reverse_mapping,
                    wpk.offsets,
                    [asdict(item) for item in wpk.files],
                    hashlib.sha256(audio).hexdigest(),
                )
                return hashlib.sha256(
                    json.dumps(result, sort_keys=True).encode()
                ).hexdigest()
    times["wad"] += indexed - start
    times["load"] += loaded - indexed
    times["bin"] += parsed - loaded
    if direct:
        times["map_banks"] += mapped - parsed
    else:
        times["hirc"] += linked - parsed
        times["mapping"] += mapped - linked
    times["wpk"] += directory - mapped
    times["wem"] += read - directory
    return None


def main() -> None:
    """只从指定安装目录导入待测包，缺少样本或解析失败时直接退出。"""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--game-root", type=Path, required=True, help="en_US 客户端的 Champions 目录"
    )
    parser.add_argument(
        "--site", type=Path, required=True, help="uv pip install --target 的目标目录"
    )
    parser.add_argument(
        "--verify", action="store_true", help="输出校验摘要，跳过计时报告"
    )
    parser.add_argument(
        "--direct",
        action="store_true",
        help="直接从两份 BNK 生成映射，校验时另读对象图",
    )
    args = parser.parse_args()
    site = args.site.resolve()
    sys.path.insert(0, str(site))
    import league_tools as api

    if not Path(api.__file__).resolve().is_relative_to(site):
        parser.error("导入的 league_tools 不在指定安装目录")
    paths = sorted(
        p
        for p in args.game_root.glob("*.wad.client")
        if p.name.count(".") == 2 and p.name != "TFTChampion.wad.client"
    )
    if not paths:
        parser.error("找不到英雄 WAD")
    # 预先加载公开模块，避免把首次导入归到某个解析阶段。
    for attr in ("WAD", "WPK", "BIN", "NativeHIRC", "AudioEventMapper"):
        getattr(api, attr)
    report = {
        "python": platform.python_version(),
        "version": version("league-tools"),
        "module": api.__file__,
        "champions": len(paths),
        "direct": args.direct,
    }
    times: Counter[str] = Counter()
    start = perf_counter_ns()
    results = [_champion(api, path, times, args.verify, args.direct) for path in paths]
    times["total"] = perf_counter_ns() - start
    # 记录实际导入位置，便于与 2.3.0 的独立安装对照。
    report["native"] = getattr(
        sys.modules.get("league_tools._native"), "__file__", None
    )
    if args.verify:
        report["sha256"] = hashlib.sha256(json.dumps(results).encode()).hexdigest()
    else:
        report["ms"] = {key: round(ns / 1e6, 3) for key, ns in times.items()}
    print(json.dumps(report))


if __name__ == "__main__":
    main()
