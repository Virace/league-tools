"""GitHub 等不到 Apple Silicon 时，取回同一发布提交的 Codemagic M2 产物。"""

from __future__ import annotations

import hashlib
import json
import os
import re
import time
from io import BytesIO
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener, urlopen
from zipfile import ZipFile

WORKFLOW = "macos-arm-release"
MAX_BYTES = 32 * 1024 * 1024


class NoRedirect(HTTPRedirectHandler):
    """带个人令牌的 API 请求只发往指定服务。"""

    def redirect_request(self, *args, **kwargs):
        return None


def api(path: str, body: dict | None = None) -> dict:
    request = Request(
        f"https://codemagic.io/api/v3/{path}",
        headers={
            "x-auth-token": os.environ["CODEMAGIC_API_TOKEN"],
            "Content-Type": "application/json",
        },
        data=json.dumps(body).encode() if body is not None else None,
    )
    # 只重试读取，避免网络中断时重复创建或取消构建。
    attempt = 0
    while True:
        try:
            with build_opener(NoRedirect).open(request, timeout=30) as response:
                if response.status == 204:
                    return {}
                return json.load(response)["data"]
        except OSError as exc:
            if body is not None or attempt == 2:
                raise
            if isinstance(exc, HTTPError) and exc.code not in {429, 500, 502, 503, 504}:
                raise
            attempt += 1
            time.sleep(5 * attempt)


def start(app: str) -> str | None:
    env = os.environ
    payload = {
        "workflow_id": WORKFLOW,
        env["GITHUB_REF_TYPE"]: env["GITHUB_REF_NAME"],
        "instance_type": "mac_mini_m2",
        "environment": {
            "variables": {
                "RELEASE_TAG": env["RELEASE_TAG"],
                "RELEASE_SHA": env["RELEASE_SHA"],
                "WORKFLOW_SHA": env["GITHUB_SHA"],
            }
        },
    }
    try:
        build_id = api(f"apps/{app}/builds", payload)["id"]
    except HTTPError as exc:
        if exc.code != 402:
            raise
        print(
            "::warning::No Codemagic build minutes available. Keeping GitHub retries."
        )
        return None
    if not re.fullmatch("[a-f0-9]{24}", build_id):
        raise RuntimeError("Unexpected Codemagic build ID")
    print(f"Codemagic: https://codemagic.io/app/{app}/build/{build_id}", flush=True)
    return build_id


def wait(app: str, build_id: str) -> dict | None:
    path = f"builds/{build_id}"
    started = time.monotonic()
    last_status = None
    queue_overdue = False
    while True:
        elapsed = time.monotonic() - started
        try:
            build = api(path)
        except HTTPError as exc:
            # 创建接口返回 202 后，查询端可能还看不到这次构建。
            if exc.code != 404 or elapsed > 60 or last_status is not None:
                raise
            time.sleep(5)
            continue
        if (
            build["id"] != build_id
            or build["app_id"] != app
            or build["workflow"]["id"] != WORKFLOW
            or build["workflow"]["source"] != "file"
        ):
            raise RuntimeError("Unexpected Codemagic build source")
        status = build["status"]
        if status != last_status:
            print(f"Codemagic status: {status}", flush=True)
            last_status = status
        if status == "finished":
            if (build.get("commit") or {}).get("hash") != os.environ[
                "GITHUB_SHA"
            ] or build["instance_type"] != "mac_mini_m2":
                raise RuntimeError("Unexpected Codemagic revision or machine")
            return build
        if status in {"failed", "timeout", "skipped", "canceled"}:
            raise RuntimeError(f"Codemagic build {build_id} ended with {status}")
        if elapsed >= 55 * 60:
            raise RuntimeError("Codemagic status did not settle")
        # 个人账户只有一个并发名额，排在其他仓库后面的构建也要有机会启动。
        if (
            status in {"queued", "waiting"}
            and not build.get("started_at")
            and elapsed >= 30 * 60
        ):
            if not queue_overdue:
                queue_overdue = True
                continue
            try:
                api(f"{path}/cancel", {})
            except HTTPError as exc:
                if exc.code != 409:
                    raise
                # 刚好完成时由下一轮读取最终状态。
                time.sleep(5)
                continue
            print("::warning::M2 queue timeout. Keeping GitHub retries.")
            return None
        time.sleep(12)


def download(build: dict) -> bytes:
    archives = [a for a in build["artifacts"] if a["name"] == WORKFLOW + ".zip"]
    if len(archives) != 1 or not 0 < archives[0]["size_in_bytes"] <= MAX_BYTES:
        raise RuntimeError("Expected one Codemagic release archive")
    artifact = archives[0]
    url = artifact["short_lived_download_url"]
    if urlsplit(url).scheme != "https":
        raise RuntimeError("Invalid artifact URL")
    # 临时下载地址不需要 API 令牌，也不能写入日志。
    try:
        with urlopen(url, timeout=90) as response:
            data = response.read(MAX_BYTES + 1)
    except OSError:
        raise RuntimeError("Codemagic archive download failed") from None
    if len(data) != artifact["size_in_bytes"]:
        raise RuntimeError("Incomplete Codemagic archive")
    return data


def verify(archive: bytes, commit: str, version: str) -> tuple[str, bytes]:
    with ZipFile(BytesIO(archive)) as bundle:
        names = bundle.namelist()
        wheels = [
            name
            for name in names
            if re.fullmatch(
                rf"league_tools-{re.escape(version)}-cp310-abi3-macosx_[0-9]+_[0-9]+_arm64\.whl",
                name,
            )
        ]
        if (
            len(wheels) != 1
            or len(names) != 3
            or set(names) != {*wheels, "source-commit.txt", "SHA256SUMS"}
            or sum(item.file_size for item in bundle.infolist()) > MAX_BYTES
        ):
            raise RuntimeError("Invalid Codemagic archive contents")
        if bundle.read("source-commit.txt").decode().strip() != commit:
            raise RuntimeError("Codemagic built a different source commit")
        name = wheels[0]
        data = bundle.read(name)
        digest = hashlib.sha256(data).hexdigest()
        if bundle.read("SHA256SUMS").decode().split() != [digest, name]:
            raise RuntimeError("ARM wheel checksum mismatch")
    with ZipFile(BytesIO(data)) as wheel:
        native = [
            n
            for n in wheel.namelist()
            if re.fullmatch(r"league_tools/_native[.\w]*\.so", n)
        ]
        if len(native) != 1:
            raise RuntimeError("Expected a single native extension")
        with wheel.open(native[0]) as binary:
            if binary.read(8) != bytes.fromhex("cffaedfe0c000001"):
                raise RuntimeError("Expected a Mach-O arm64 extension")
    print(f"Verified {name} sha256={digest}")
    return name, data


def main() -> None:
    if not os.environ.get("CODEMAGIC_API_TOKEN"):
        print("::warning::No Codemagic token. Keeping GitHub retries.")
        return
    app = os.environ["CODEMAGIC_APP_ID"]
    if not re.fullmatch("[a-f0-9]{24}", app):
        raise RuntimeError("Invalid Codemagic app ID")
    build_id = start(app)
    if not build_id:
        return
    build = wait(app, build_id)
    if build is None:
        return
    name, data = verify(
        download(build),
        os.environ["RELEASE_SHA"],
        os.environ["RELEASE_TAG"].removeprefix("v"),
    )
    out = Path("verified-arm")
    out.mkdir()
    (out / name).write_bytes(data)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
        print(f"run_id={os.environ['GITHUB_RUN_ID']}", file=stream)


if __name__ == "__main__":
    main()
