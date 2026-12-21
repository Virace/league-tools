"""按原始 XML 字段独立求解媒体，逐项比较原生对象和事件候选。"""

import argparse
import json
from dataclasses import dataclass
from pathlib import Path

from export_xml import sha256
from xml_parser import MultiRootXmlParser

from league_tools import NativeHIRC

GROUPS = {
    2: "sounds",
    3: "event_actions",
    4: "events",
    5: "random_containers",
    6: "switch_containers",
    9: "layer_containers",
    10: "music_segments",
    11: "music_tracks",
    12: "music_switch_containers",
    13: "music_playlist_containers",
}


@dataclass
class Reference:
    kind: int
    fields: dict

    @property
    def links(self):
        for name in ("event_ids", "playback_ids", "child_ids", "file_ids"):
            if name in self.fields:
                return self.fields[name]
        if self.kind == 2:
            return [self.fields["source_id"]]
        if self.kind == 3 and self.fields["action_type"] not in (0x1901, 0x1204):
            return [self.fields["id_ext"]]
        return []


def project(xml, bank_name):
    roots = list(
        MultiRootXmlParser().iter_roots(
            xml,
            parser_options={
                "no_network": True,
                "resolve_entities": False,
                "recover": False,
            },
        )
    )
    if len(roots) != 1:
        roots = [root for root in roots if root.get("filename") == bank_name]
    if len(roots) != 1:
        raise ValueError(f"{xml} 未找到唯一的 Bank {bank_name}")
    root = roots[0]
    if root.find(".//error") is not None:
        raise ValueError(f"{xml} 有工具解析错误")
    graph = {}
    for node in root.findall('.//list[@name="listLoadedItem"]/object'):

        def values(name, path=".//", node=node):
            return [
                int(f.get("value"))
                for f in node.findall(f'{path}field[@name="{name}"]')
            ]

        def one(name):
            return values(name)[0]

        kind = one("eHircType")
        identity = one("ulStateID" if kind == 1 else "ulID")
        if identity in graph:
            raise ValueError(f"重复对象 {identity}")
        fields = {}
        if kind == 4:
            fields["event_ids"] = values("ulActionID")
        elif kind == 3:
            fields.update(action_type=one("ulActionType"), id_ext=one("idExt"))
            if fields["action_type"] >> 8 == 4:
                for field in ("bankID", "fileID"):
                    if values(field):
                        fields["bank_id"] = one(field)
                if values("bankType"):
                    fields["bank_type"] = one("bankType")
            if fields["action_type"] == 0x1901:
                fields.update(
                    switch_group_id=one("ulSwitchGroupID"),
                    switch_state_id=one("ulSwitchStateID"),
                )
            if fields["action_type"] == 0x1204:
                fields.update(
                    state_group_id=one("ulStateGroupID"),
                    target_state_id=one("ulTargetStateID"),
                )
        elif kind == 2:
            fields.update(source_id=one("sourceID"), stream_type=one("StreamType"))
        elif kind == 11:
            fields["file_ids"] = values("sourceID", './/list[@name="pPlaylist"]//')
        elif kind in GROUPS:
            fields.update(
                child_ids=values("ulChildID"), direct_parent_id=one("DirectParentID")
            )
            if kind in (12, 13):
                fields["playback_ids"] = [
                    v for v in values("audioNodeId" if kind == 12 else "SegmentID") if v
                ]
        graph[identity] = Reference(kind, fields)
    return int(root.get("version")), graph


def media(graph, event):
    seen, result = set(), set()
    pending = [event]
    while pending:
        key = pending.pop()
        if not key or key in seen or key not in graph:
            continue
        seen.add(key)
        item = graph[key]
        if item.kind in (2, 11):
            result.update(item.links)
        else:
            pending.extend(item.links)
    return sorted(result - {0})


def compare(path, xml, partial=False):
    manifest = xml.with_suffix(".json")
    if manifest.exists():
        info = json.loads(manifest.read_text(encoding="utf-8"))
        if info["bank_sha256"] != sha256(path) or info["xml_sha256"] != sha256(xml):
            raise ValueError(f"{xml} 与清单不匹配")
    version, graph = project(xml, path.name)
    native = NativeHIRC.from_bnk(path)
    bank = next(iter(native.banks.values()))
    differences = []

    def check(key, field, expected, actual):
        if expected != actual:
            differences.append(
                {"id": key, "field": field, "xml": expected, "native": actual}
            )

    check(None, "version", version, bank.version)
    if not partial:
        for kind, group in GROUPS.items():
            check(
                None,
                group,
                sorted(i for i, r in graph.items() if r.kind == kind),
                sorted(getattr(bank, group)),
            )
    count = 0
    for key, ref in graph.items():
        if ref.kind not in GROUPS:
            continue
        obj = getattr(bank, GROUPS[ref.kind]).get(key)
        for field, expected in ref.fields.items():
            check(key, field, expected, getattr(obj, field, None))
        if ref.kind == 4:
            count += 1
            check(
                key,
                "media",
                media(graph, key),
                list(native.resolve_event(key).referenced_ids),
            )
    return {
        "bank": path.name,
        "version": version,
        "events": count,
        "differences": differences,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--xml", type=Path, required=True, help="同名 XML 所在目录或指定文件"
    )
    parser.add_argument(
        "--partial", action="store_true", help="只核对 XML 投影中的对象"
    )
    parser.add_argument("banks", type=Path, nargs="+")
    args = parser.parse_args()
    if args.xml.is_file() and len(args.banks) > 1:
        parser.error("单一 XML 必须对应单一 BNK")
    failed = False
    for path in args.banks:
        xml = (
            args.xml / path.with_suffix(".xml").name if args.xml.is_dir() else args.xml
        )
        report = compare(path, xml, args.partial)
        print(json.dumps(report, ensure_ascii=False))
        failed |= bool(report["differences"])
    raise SystemExit(int(failed))
