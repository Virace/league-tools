"""用开发者指定的本地 wwiser 导出独立 XML 和可复核的输入摘要。"""

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def export(tool, banks, directory):
    command = [sys.executable, "-B", str(tool.resolve(strict=True))]
    help_text = subprocess.check_output([*command, "-h"], text=True)
    version = re.search(r"wwiser v(\S+)", help_text)
    if not version:
        raise ValueError("无法识别工具版本")
    tool_hash = sha256(tool)
    directory.mkdir(exist_ok=True, parents=True)
    for source in banks:
        xml = directory / source.with_suffix(".xml").name
        manifest = xml.with_suffix(".json")
        if xml.exists() or manifest.exists():
            raise FileExistsError(f"请指定空输出位置，已存在 {xml} 或 {manifest}")
        subprocess.run(
            [
                *command,
                "-d",
                "xml",
                "-dn",
                str(xml.with_suffix("").resolve()),
                str(source.resolve(strict=True)),
            ],
            cwd=directory,
            check=True,
        )
        if not xml.is_file() or not xml.stat().st_size:
            raise ValueError(
                f"wwiser 未能为 {source} 导出有效 XML，请检查区块边界与工具诊断"
            )
        info = {
            "version": version[1],
            "tool_sha256": tool_hash,
            "bank": source.name,
            "bank_sha256": sha256(source),
            "xml_sha256": sha256(xml),
        }
        manifest.write_text(json.dumps(info, indent=2), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tool", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("banks", type=Path, nargs="+")
    args = parser.parse_args()
    export(args.tool, args.banks, args.out)
