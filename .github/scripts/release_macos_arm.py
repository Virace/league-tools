"""只调度本次 Python 发布的 macOS ARM64 构建。等待重试由 GitHub 环境计时。"""

from __future__ import annotations

import json
import os
import subprocess
import time
from datetime import datetime

PARENT_ARTIFACTS = {
    "release-sdist",
    "native-wheel-windows-x64",
    "native-wheel-linux-x64",
    "native-wheel-linux-arm64",
    "native-wheel-macos-intel",
}
RETRY_SECONDS = 2 * 60 * 60


def api(path: str, payload: dict | None = None) -> dict:
    command = [
        "gh",
        "api",
        "-H",
        "X-GitHub-Api-Version: 2026-03-10",
        f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/{path}",
    ]
    if payload is not None:
        command.extend(["--method", "POST", "--input", "-"])
    result = subprocess.run(
        command,
        text=True,
        check=True,
        stdout=subprocess.PIPE,
        timeout=30,
        input=json.dumps(payload) if payload is not None else None,
    )
    return json.loads(result.stdout.strip() or "{}")


def timestamp(value: str) -> float:
    return datetime.fromisoformat(value.replace("Z", "+00:00")).timestamp()


def check_artifacts(run_id: str, expected: set[str]) -> None:
    result = api(f"runs/{run_id}/artifacts")
    active = {
        item["name"]
        for item in result["artifacts"]
        if not item["expired"] and timestamp(item["expires_at"]) > time.time()
    }
    if active != expected or result["total_count"] != len(expected):
        raise RuntimeError(
            f"Run {run_id}: expected {sorted(expected)}, found {sorted(active)}"
        )


def check_release_builds() -> None:
    run_id = os.environ.get("REUSE_RELEASE_RUN")
    if not run_id:
        check_artifacts(os.environ["GITHUB_RUN_ID"], PARENT_ARTIFACTS)
        return

    if not run_id.isascii() or not run_id.isdecimal():
        raise RuntimeError("Expected a numeric Release run ID")
    run = api(f"runs/{run_id}")
    if (
        run["event"] != "release"
        or run["path"] != ".github/workflows/python-publish.yml"
        or run["head_repository"]["full_name"] != os.environ["GITHUB_REPOSITORY"]
        or run["head_sha"] != os.environ["RELEASE_SHA"]
        or run["head_branch"] != os.environ["RELEASE_TAG"]
        or run["status"] != "completed"
        or run["conclusion"] not in {"failure", "cancelled"}
    ):
        raise RuntimeError(
            f"Run {run_id} is not a stopped release for this tag and commit"
        )
    check_artifacts(run_id, PARENT_ARTIFACTS)
    print(f"Reusing five verified artifacts from Release run {run_id}", flush=True)


def unassigned(job: dict) -> bool:
    # 未分到机器时 GitHub 也可能已填写 started_at。
    return (
        not job["runner_id"]
        and not job["runner_name"]
        and not any(step["status"] != "queued" for step in job["steps"])
    )


def queued(job: dict) -> bool:
    return job["status"] == "queued" and unassigned(job)


def arm_job(path: str) -> dict | None:
    jobs = api(f"{path}/jobs")["jobs"]
    active = [job for job in jobs if job["conclusion"] != "skipped"]
    if not active:
        return None
    if len(active) != 1 or active[0]["name"] != "macos-arm64":
        raise RuntimeError(f"Expected an ARM-only run at {path}")
    return active[0]


def wait_for_arm(run_id: str, queue_seconds: int) -> bool:
    """仅本次主动取消且确认全程未分配机器时返回 False。"""
    path = f"runs/{run_id}"
    waiting_since = time.monotonic()
    cancelled_job = None
    while True:
        run = api(path)
        if (
            run["head_sha"] != os.environ["GITHUB_SHA"]
            or run["run_attempt"] != 1
            or run["event"] != "workflow_dispatch"
            or run["path"] != ".github/workflows/native-wheels.yml"
        ):
            raise RuntimeError(
                f"Unexpected workflow, revision or attempt for run {run_id}"
            )
        if run["status"] == "completed":
            if run["conclusion"] == "success" and cancelled_job is None:
                check_artifacts(run_id, {"native-wheel-macos-arm64"})
                return True
            if run["conclusion"] == "cancelled" and cancelled_job is not None:
                final = api(f"jobs/{cancelled_job}")
                if final["conclusion"] == "cancelled" and unassigned(final):
                    return False
            raise RuntimeError(
                f"ARM run {run_id} ended with {run['conclusion']}, inspect before retrying"
            )

        if cancelled_job is not None:
            if time.monotonic() - waiting_since > 120:
                raise RuntimeError(f"Cancellation not confirmed for ARM run {run_id}")
        elif (job := arm_job(path)) is None:
            if time.monotonic() - waiting_since > 120:
                raise RuntimeError(f"No ARM job found in run {run_id}")
        elif (
            queued(job)
            and time.time() >= timestamp(job["created_at"]) + queue_seconds
            # 到点后单独重查，避免取消刚拿到机器的编译。
            and queued(api(f"jobs/{job['id']}"))
        ):
            print(
                f"ARM runner still unavailable after {queue_seconds}s, cancelling run {run_id}",
                flush=True,
            )
            api(f"{path}/cancel", {})
            cancelled_job = job["id"]
            waiting_since = time.monotonic()
        time.sleep(10)


def main() -> None:
    if time.time() < int(os.environ.get("RETRY_AT", "0")):
        raise RuntimeError(
            "Set the macos-arm-retry environment wait timer to 120 minutes"
        )
    check_release_builds()
    result = api(
        "workflows/native-wheels.yml/dispatches",
        {
            "ref": os.environ["GITHUB_REF_NAME"],
            "inputs": {"arm_ref": os.environ["RELEASE_SHA"]},
        },
    )
    run_id = str(result["workflow_run_id"])
    print(f"ARM build: {result['html_url']}", flush=True)
    if wait_for_arm(run_id, int(os.environ["ARM_QUEUE_MINUTES"]) * 60):
        output = f"run_id={run_id}"
    elif os.environ.get("LAST_ATTEMPT") == "true":
        raise RuntimeError("No ARM runner after the initial attempt and three retries")
    else:
        output = f"retry_at={int(time.time()) + RETRY_SECONDS}"
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
        print(output, file=stream)


if __name__ == "__main__":
    main()
