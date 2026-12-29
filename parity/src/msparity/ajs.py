"""Thin wrapper around the `ajs` scheduler CLI."""

from __future__ import annotations

import json
import shutil
import subprocess


def available() -> bool:
    return shutil.which("ajs") is not None


def submit(
    cmd: list[str],
    *,
    cpu: int,
    mem: str,
    max_runtime: str,
    title: str,
    description: str,
    est: str,
    after_ok: list[int] = (),
    wait: bool = False,
    disk: str | None = None,
    cwd: str | None = None,
) -> dict:
    argv = [
        "ajs",
        "submit",
        "--cpu",
        str(cpu),
        "--mem",
        mem,
        "-t",
        max_runtime,
        "-T",
        title,
        "-d",
        description,
        "--meta",
        f"est={est}",
        "--json",
    ]
    for job in after_ok:
        argv += ["--after-ok", str(job)]
    if disk:
        argv += ["--disk", disk]
    if wait:
        argv.append("--wait")
    argv += ["--", *cmd]
    proc = subprocess.run(argv, capture_output=True, text=True, cwd=cwd)
    out = proc.stdout.strip()
    try:
        data = json.loads(out) if out else {}
    except (ValueError, IndexError):
        data = {"raw": out}
    data["returncode"] = proc.returncode
    data["stderr"] = proc.stderr[-2000:]
    return data


def job_id(data: dict) -> int | None:
    for key in ("id", "job_id", "job"):
        if key in data:
            try:
                return int(data[key])
            except (TypeError, ValueError):
                pass
    return None
