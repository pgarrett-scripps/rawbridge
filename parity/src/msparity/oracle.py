"""Run ProteoWizard msconvert/msdiff 3.0.26121 in docker with fixed mount points, and cache outputs.

Layout of one cache entry:
    ~/.cache/msconvert-rs/oracle/<input-sha256>/<flags-hash>/
        meta.json     exact docker + wine argv, exit code, duration, output names and hashes
        stdout.txt    msconvert stdout
        stderr.txt    msconvert stderr
        out/          the files msconvert wrote (names chosen by msconvert, from run.id)

Mounts are fixed so that sourceFile/@location is stable: the input's directory is mounted at /in, the output
directory at /out, the container working directory is `/` and msconvert is called with relative paths
(`in/<name> -o out ...`). A vendor run is mounted writable, as a throwaway copy: a vendor library may open or
write files in the run folder, and on a read-only mount pwiz silently skips the post-acquisition calibration of
a timsTOF run (calibration.sqlite). Open formats are mounted read-only; no vendor library reads them. The
candidate is run the same way (see candidate.py),
so the MS:1001885 command-line parameters value is identical on both sides.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import signal
import subprocess
import tempfile
import threading
import time
import uuid
from dataclasses import dataclass
from pathlib import Path

from . import config
from .fixtures import Cell, ensure_local, file_sha1, file_sha256, input_sha256

_CHOWN = f"chown -R {os.getuid()}:{os.getgid()} /out"
# Side outputs written to the working directory (e.g. mzRefiner's <identfile>.mzRefinement.tsv when the input
# directory is read-only) are part of the cell's output: collect them into /out. The candidate does the same
# with files it leaves in its staging directory (candidate.py).
SIDE_OUTPUT_GLOB = "*.tsv"
# Dot files count too (mzRefiner with an identfile stem of "" writes /.mzRefinement.tsv), matching
# candidate.py's pathlib glob, which does not skip them.
_COLLECT_SIDE = f'for f in /{SIDE_OUTPUT_GLOB} /.{SIDE_OUTPUT_GLOB}; do [ -f "$f" ] && cp "$f" /out/; done; '
_RUNNING: set[str] = set()
_RUNNING_LOCK = threading.Lock()
_HANDLERS_INSTALLED = False


def _kill_running(signum=None, frame=None) -> None:
    """Containers outlive their docker CLI client: kill ours when we are cancelled or time out."""
    with _RUNNING_LOCK:
        names = list(_RUNNING)
    for name in names:
        subprocess.run(["docker", "kill", name], capture_output=True, check=False)
    if signum is not None:
        raise SystemExit(128 + signum)


def install_signal_handlers() -> None:
    global _HANDLERS_INSTALLED
    if _HANDLERS_INSTALLED or threading.current_thread() is not threading.main_thread():
        return
    signal.signal(signal.SIGTERM, _kill_running)
    signal.signal(signal.SIGINT, _kill_running)
    _HANDLERS_INSTALLED = True


def run_container(argv: list[str], timeout: float) -> subprocess.CompletedProcess:
    """Run a `docker run ...` argv under a unique --name; kill the container on timeout or SIGTERM."""
    name = f"msparity-{os.getpid()}-{uuid.uuid4().hex[:10]}"
    argv = [argv[0], argv[1], "--name", name, *argv[2:]]
    with _RUNNING_LOCK:
        _RUNNING.add(name)
    try:
        return subprocess.run(argv, capture_output=True, timeout=timeout, check=False)
    except subprocess.TimeoutExpired:
        subprocess.run(["docker", "kill", name], capture_output=True, check=False)
        raise
    finally:
        with _RUNNING_LOCK:
            _RUNNING.discard(name)


def rmtree_any(path: Path) -> None:
    """Remove a tree that may contain root-owned files left by a killed container."""

    def _writable(func, p, _exc):
        # read-only copies: make the parent (and a directory itself) writable, then retry the removal only
        if func not in (os.rmdir, os.unlink, os.remove):
            return  # e.g. os.open / os.scandir failures: nothing to retry; the parent rmdir reports it
        try:
            os.chmod(os.path.dirname(p), 0o700)
            if os.path.isdir(p) and not os.path.islink(p):
                os.chmod(p, 0o700)
            func(p)
        except OSError:
            pass

    if Path(path).is_symlink():
        Path(path).unlink()
        return
    shutil.rmtree(path, onexc=_writable) if Path(path).exists() else None
    if Path(path).exists():
        subprocess.run(
            [
                "docker",
                "run",
                "--rm",
                "-v",
                f"{Path(path).parent}:/w",
                config.ORACLE_IMAGE,
                "rm",
                "-rf",
                f"/w/{Path(path).name}",
            ],
            capture_output=True,
            check=False,
        )


class OracleInfraError(RuntimeError):
    """Docker itself failed (image missing, daemon down); never cached."""


def cell_key_hash(input_name: str, args, image: str | None = None, writable: bool = False) -> str:
    """Cache key of one conversion. New entries include the oracle image; entries written before the image was
    part of the key (image=None) are still found when their meta.json names the same image. Runs on a writable
    copy have their own key, so they never mix with older read-only ones."""
    payload = {"input": input_name, "args": list(args)}
    if image is not None:
        payload["image"] = image
    if writable:
        payload["mount"] = "rw"
    return hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()[:16]


@dataclass
class OracleResult:
    dir: Path
    meta: dict

    @property
    def out_dir(self) -> Path:
        return self.dir / "out"

    @property
    def exit_code(self) -> int:
        return self.meta["exit_code"]

    @property
    def outputs(self) -> dict:
        return self.meta["outputs"]


def cache_dir_for(input_sha: str, input_name: str, args, writable: bool = False) -> Path:
    return config.ORACLE_CACHE / input_sha / cell_key_hash(input_name, args, config.ORACLE_IMAGE, writable)


def _legacy_dir_for(input_sha: str, input_name: str, args) -> Path:
    return config.ORACLE_CACHE / input_sha / cell_key_hash(input_name, args)


def needs_writable(path: Path) -> bool:
    """Whether pwiz's output for this run depends on the folder being writable (measured, see config)."""
    return path.is_dir() and any(p.name.lower() in config.WRITABLE_ONLY_FILES for p in path.iterdir())


def cache_dirs(cell: Cell, input_sha: str) -> list[Path]:
    """Where a usable result of this cell may be, best first. An older read-only result counts unless the run holds
    one of config.WRITABLE_ONLY_FILES."""
    name, fx = cell.fixture.local_path.name, cell.fixture
    dirs = [] if fx.is_open_format else [cache_dir_for(input_sha, name, cell.args, writable=True)]
    if fx.is_open_format or not needs_writable(fx.local_path):
        dirs += [cache_dir_for(input_sha, name, cell.args), _legacy_dir_for(input_sha, name, cell.args)]
    return dirs


def lookup(cell: Cell, input_sha: str) -> OracleResult | None:
    for d in cache_dirs(cell, input_sha):
        meta = d / "meta.json"
        if meta.exists():
            m = json.loads(meta.read_text())
            if m.get("image") == config.ORACLE_IMAGE:
                return OracleResult(d, m)
    return None


def cached(cell: Cell) -> OracleResult | None:
    if not cell.fixture.sha256:
        return None
    return lookup(cell, cell.fixture.sha256)


def verify_input(cell: Cell, path: Path) -> None:
    """Inputs outside the harness caches (~/Data) can change under us: re-check their SHA-256 (stat-cached)."""
    if cell.fixture.sha256 and not str(path.resolve()).startswith(str(config.CACHE_ROOT)):
        got = input_sha256(path)
        if got != cell.fixture.sha256:
            raise OracleInfraError(f"{cell.fixture.id}: input sha256 {got} != manifest {cell.fixture.sha256}")


def wine_argv(input_name: str, args) -> list[str]:
    return [f"in/{input_name}", "-o", "out", *args]


def stage_writable(path: Path, dest: Path) -> Path:
    """A writable copy of one vendor run in `dest`: the run folder, or the file with its companions
    (x.wiff.scan next to x.wiff)."""
    dest.mkdir(parents=True)
    path = path.resolve()
    if path.is_dir():
        shutil.copytree(path, dest / path.name)
    else:
        for p in path.parent.iterdir():
            if p.is_file() and p.name.lower().startswith(path.name.lower()):
                shutil.copyfile(p, dest / p.name)
    for p in [dest, *dest.rglob("*")]:
        p.chmod(0o755 if p.is_dir() else 0o644)
    return dest


def docker_argv(
    input_parent: Path,
    out_dir: Path,
    tool: str,
    tool_args: list[str],
    cpus: float,
    extra_mounts: list[tuple[Path, str]] = (),
    writable: bool = False,
) -> list[str]:
    chown = f"{_CHOWN} {config.CONTAINER_IN}" if writable else _CHOWN
    argv = ["docker", "run", "--rm", "--cpus", str(cpus), "-e", "WINEDEBUG=-all", "-w", "/"]
    if input_parent is not None:
        argv += ["-v", f"{input_parent}:{config.CONTAINER_IN}" + ("" if writable else ":ro")]
    for host, target in extra_mounts:
        argv += ["-v", f"{host}:{target}:ro"]
    argv += [
        "-v",
        f"{out_dir}:{config.CONTAINER_OUT}",
        config.ORACLE_IMAGE,
        "sh",
        "-c",
        f'wine {tool} "$@"; rc=$?; {_COLLECT_SIDE if tool == "msconvert" else ""}{chown}; exit $rc',
        "sh",
        *tool_args,
    ]
    return argv


def run_oracle(cell: Cell, cpus: float = 1, force: bool = False, timeout: float = 3 * 3600) -> OracleResult:
    """Run (or fetch from cache) the oracle conversion for one cell."""
    fx = cell.fixture
    path = ensure_local(fx)
    sha = fx.sha256 or input_sha256(path)
    writable = not fx.is_open_format
    final = cache_dir_for(sha, path.name, cell.args, writable)
    if not force:
        hit = lookup(cell, sha)
        if hit is not None:
            return hit
    verify_input(cell, path)

    final.parent.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix=final.name + ".", dir=final.parent))
    out = work / "out"
    out.mkdir()
    inner = wine_argv(path.name, cell.args)
    install_signal_handlers()
    try:
        in_dir = stage_writable(path, work / "in") if writable else path.parent.resolve()
        argv = docker_argv(in_dir, out, "msconvert", inner, cpus, writable=writable)
        t0 = time.time()
        proc = run_container(argv, timeout)
    except FileNotFoundError as exc:
        rmtree_any(work)
        raise OracleInfraError(f"docker not available: {exc}") from exc
    except subprocess.TimeoutExpired as exc:
        rmtree_any(work)
        raise OracleInfraError(f"oracle timed out after {timeout}s for {cell.key}") from exc
    except BaseException:
        rmtree_any(work)
        raise
    duration = time.time() - t0
    stderr = proc.stderr.decode("utf-8", "replace")
    if proc.returncode in (125, 126, 127, 137) or "Unable to find image" in stderr:
        rmtree_any(work)
        raise OracleInfraError(f"docker failed (rc={proc.returncode}): {stderr[-2000:]}")
    (work / "stdout.txt").write_bytes(proc.stdout)
    (work / "stderr.txt").write_bytes(proc.stderr)
    outputs = {}
    for p in sorted(out.rglob("*")):
        if p.is_file():
            outputs[str(p.relative_to(out))] = {
                "size": p.stat().st_size,
                "sha1": file_sha1(p),
                "sha256": file_sha256(p),
            }
    meta = {
        "cell": cell.key,
        "fixture": fx.id,
        "input_name": path.name,
        "input_sha256": sha,
        "args": list(cell.args),
        "wine_argv": ["wine", "msconvert", *inner],
        "docker_argv": argv,
        "image": config.ORACLE_IMAGE,
        "mount": "rw" if writable else "ro",
        "exit_code": proc.returncode,
        "duration_s": round(duration, 3),
        "outputs": outputs,
        "created": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }
    if writable:
        rmtree_any(work / "in")
    (work / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")
    if final.exists():
        shutil.rmtree(final)
    work.rename(final)
    return OracleResult(final, meta)


def run_tool(
    tool: str, tool_args: list[str], mounts: list[tuple[Path, str]], cpus: float = 1, timeout: float = 3600
) -> subprocess.CompletedProcess:
    """Run another pwiz tool (msdiff, msaccess) with read-only mounts; output dir is a throwaway."""
    with tempfile.TemporaryDirectory(prefix="msparity-", dir=config.CACHE_ROOT) as tmp:
        argv = docker_argv(None, Path(tmp), tool, tool_args, cpus, extra_mounts=mounts)
        return run_container(argv, timeout)


def msdiff(a: Path, b: Path, precision: float = 1e-6, ignore_metadata: bool = False) -> dict:
    """Run the image's msdiff on two files. Each file's parent is mounted read-only at /a or /b."""
    args = ["-p", repr(precision)]
    if ignore_metadata:
        args.append("-i")
    args += [f"a/{a.name}", f"b/{b.name}"]
    proc = run_tool("msdiff", args, [(a.parent.resolve(), "/a"), (b.parent.resolve(), "/b")])
    stdout = proc.stdout.decode("utf-8", "replace")
    stderr = proc.stderr.decode("utf-8", "replace")
    raw_equal = proc.returncode == 0 and not stdout.strip()
    return {
        "exit_code": proc.returncode,
        "equal": raw_equal or only_reader_location_differs(stdout),
        "raw_equal": raw_equal,
        "stdout": stdout[:20000],
        "stderr": stderr[-4000:],
        "argv": ["wine", "msdiff", *args],
    }


_MSDIFF_CONTEXT_KEYS = {
    "msdata:",
    "id:",
    "version:",
    "fileDescription:",
    "fileContent:",
    "sourceFileList:",
    "sourceFile:",
    "name:",
    "location:",
}


def only_reader_location_differs(stdout: str) -> bool:
    """msdiff reads each file through pwiz's reader, which appends a sourceFile for the file itself
    (location = its directory). The two files are mounted at /a and /b, so that one location always
    differs. True when that is the ONLY difference: the '+' and '-' blocks are identical after masking
    /a and /b, and contain nothing but the msdata/sourceFile context lines."""
    text = stdout.replace("\r\n", "\n").replace("file:///Z:\\a", "<DIR>").replace("file:///Z:\\b", "<DIR>")
    lines = [ln for ln in text.split("\n") if ln.strip()]
    if not lines or lines[0].strip() != "+":
        return False
    try:
        minus = next(i for i, ln in enumerate(lines) if ln.strip() == "-")
    except StopIteration:
        return False
    plus_block, minus_block = lines[1:minus], lines[minus + 1 :]
    if plus_block != minus_block:
        return False
    return all(ln.strip().split(" ", 1)[0] in _MSDIFF_CONTEXT_KEYS for ln in plus_block)


def cache_size_bytes() -> int:
    total = 0
    for root, _dirs, files in os.walk(config.ORACLE_CACHE):
        for f in files:
            try:
                total += os.lstat(os.path.join(root, f)).st_size
            except OSError:
                pass
    return total
