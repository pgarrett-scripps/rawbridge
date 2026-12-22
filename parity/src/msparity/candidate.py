"""Run a candidate msconvert binary exactly the way the oracle is run.

The candidate is executed with cwd = a staging directory that contains `in` (a symlink to the input's
parent directory) and an empty `out`, and argv `in/<name> -o out <args>`. That mirrors the oracle's
`-w / -v parent:/in -v ...:/out` layout, so the MS:1001885 command line is identical; only
sourceFile/@location differs (masked by the comparators, see compare.common.normalise_location).

The special candidate `docker-oracle` runs the oracle image itself (uncached) into the staging
directory. It is the harness self-test: oracle vs oracle must reach tiers A, B and C.
"""

from __future__ import annotations

import fcntl
import hashlib
import os
import shutil
import subprocess
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path

from . import config
from .fixtures import Cell, ensure_local, input_sha256
from .oracle import (
    SIDE_OUTPUT_GLOB,
    cell_key_hash,
    docker_argv,
    rmtree_any,
    run_container,
    stage_writable,
    wine_argv,
)

ORACLE_CANDIDATE = "docker-oracle"


@dataclass
class CandidateResult:
    staging: Path
    argv: list[str]
    exit_code: int
    duration_s: float
    stdout: str
    stderr: str
    outputs: list[str] = field(default_factory=list)

    @property
    def out_dir(self) -> Path:
        return self.staging / "out"

    @property
    def in_dir(self) -> Path:
        return self.staging / "in"


def candidate_id(binary: str) -> str:
    if binary == ORACLE_CANDIDATE:
        return ORACLE_CANDIDATE
    p = Path(binary).resolve()
    st = p.stat()
    return hashlib.sha256(f"{p}:{st.st_size}:{st.st_mtime_ns}".encode()).hexdigest()[:12]


def staging_dir(binary: str, cell: Cell) -> Path:
    return (
        config.CANDIDATE_SCRATCH
        / candidate_id(binary)
        / cell.fixture.id
        / cell_key_hash(cell.fixture.local_path.name, cell.args)
    )


def _protected(path: Path) -> bool:
    """Inputs outside the harness caches (the ~/Data drive) must never be reachable through a writable path."""
    real = str(path.resolve())
    return not real.startswith(str(config.CACHE_ROOT.resolve()) + os.sep)


def readonly_input_dir(cell: Cell, path: Path) -> Path:
    """Directory the candidate sees as `in/`. For inputs under the harness caches (pwiz corpus, extracted
    tarballs) that is the input's own parent. For anything else (~/Data) it is a verified copy of just the
    input under ~/.cache/msconvert-rs/parity/inputs/<sha256>/, with write permission removed, so the candidate
    never gets a path into ~/Data."""
    if not _protected(path):
        return path.parent.resolve()
    sha = cell.fixture.sha256 or input_sha256(path)
    dest = config.CACHE_ROOT / "parity" / "inputs" / sha
    if (dest / ".complete").exists():
        return dest
    dest.parent.mkdir(parents=True, exist_ok=True)
    # one process copies, the others wait on the lock and then see .complete (race-free across processes)
    with open(dest.parent / f"{sha}.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if (dest / ".complete").exists():
            return dest
        got = input_sha256(path)
        if cell.fixture.sha256 and got != cell.fixture.sha256:
            raise RuntimeError(f"{cell.fixture.id}: input sha256 {got} != manifest {cell.fixture.sha256}")
        tmp = Path(tempfile.mkdtemp(prefix=f"{sha}.partial.", dir=dest.parent))
        if path.is_dir():
            shutil.copytree(path, tmp / path.name)
        else:
            shutil.copy2(path, tmp / path.name)
        if input_sha256(tmp / path.name) != got:
            rmtree_any(tmp)
            raise RuntimeError(f"{cell.fixture.id}: copy of {path} does not match its sha256")
        (tmp / ".complete").write_text(str(path) + "\n")
        for p in [*tmp.rglob("*"), tmp]:
            p.chmod(p.stat().st_mode & ~0o222)
        if dest.exists():  # an incomplete leftover from a killed run
            rmtree_any(dest)
        os.rename(tmp, dest)
    return dest


def run_candidate(binary: str, cell: Cell, timeout: float = 3 * 3600, cpus: float = 1) -> CandidateResult:
    path = ensure_local(cell.fixture)
    # unique per run, so concurrent runs of the same cell (other agents, ajs chunks) never share a staging dir
    base = staging_dir(binary, cell)
    base.mkdir(parents=True, exist_ok=True)
    staging = Path(tempfile.mkdtemp(prefix=f"{os.getpid()}-", dir=base))
    (staging / "out").mkdir()
    in_dir = readonly_input_dir(cell, path)
    (staging / "in").symlink_to(in_dir, target_is_directory=True)
    inner = wine_argv(path.name, cell.args)
    if binary == ORACLE_CANDIDATE:
        writable = not cell.fixture.is_open_format  # as run_oracle does
        if writable:
            in_dir = stage_writable(path, staging / "in-rw")
        argv = docker_argv(in_dir, staging / "out", "msconvert", inner, cpus, writable=writable)
        cwd = None
    else:
        argv = [str(Path(binary).resolve()), *inner]
        cwd = staging
    env = dict(os.environ)
    t0 = time.time()
    try:
        if binary == ORACLE_CANDIDATE:
            proc = run_container(argv, timeout)
        else:
            proc = subprocess.run(argv, cwd=cwd, capture_output=True, timeout=timeout, env=env, check=False)
        rc, out, err = proc.returncode, proc.stdout, proc.stderr
    except subprocess.TimeoutExpired as exc:
        rc, out, err = -9, exc.stdout or b"", (exc.stderr or b"") + b"\n[parity] candidate timed out"
    duration = time.time() - t0
    for side in staging.glob(SIDE_OUTPUT_GLOB):  # side outputs left in the working directory (see oracle.py)
        if side.is_file():
            shutil.move(str(side), staging / "out" / side.name)
    outputs = sorted(str(p.relative_to(staging / "out")) for p in (staging / "out").rglob("*") if p.is_file())
    return CandidateResult(
        staging=staging,
        argv=argv,
        exit_code=rc,
        duration_s=round(duration, 3),
        stdout=out.decode("utf-8", "replace")[-20000:],
        stderr=err.decode("utf-8", "replace"),
        outputs=outputs,
    )


def cleanup(result: CandidateResult) -> None:
    rmtree_any(result.staging)
