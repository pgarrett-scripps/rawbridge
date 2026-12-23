"""Fixed locations and constants shared by the harness."""

from __future__ import annotations

import os
from pathlib import Path

PARITY_DIR = Path(__file__).resolve().parents[2]
REPO_DIR = PARITY_DIR.parent
MANIFEST = PARITY_DIR / "fixtures.toml"
FILTERS_JSON = REPO_DIR / "docs" / "clone" / "research" / "filters.json"

CACHE_ROOT = Path(os.environ.get("MSPARITY_CACHE", Path.home() / ".cache" / "msconvert-rs")).expanduser()
ORACLE_CACHE = CACHE_ROOT / "oracle"
FIXTURE_ROOT = CACHE_ROOT / "fixtures"
PWIZ_ROOT = CACHE_ROOT / "pwiz"
CANDIDATE_SCRATCH = CACHE_ROOT / "parity" / "candidate"
HASH_CACHE = CACHE_ROOT / "parity" / "sha256-cache.json"
JOBS_DIR = CACHE_ROOT / "parity" / "jobs"
# Results never go inside a source tree: one directory per checkout (worktree) name, outside the repo.
RESULTS_DIR = Path(os.environ.get("MSPARITY_RESULTS", CACHE_ROOT / "parity" / "results" / REPO_DIR.name)).expanduser()

ORACLE_IMAGE = "proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a"
ORACLE_VERSION = "3.0.26121"

# Inputs above this size are run through ajs (see docs/clone/CONVENTIONS.md).
HEAVY_INPUT_BYTES = 50 * 1024 * 1024

# pwiz vendor test harness precision (diffPrecision in Reader_*_Test.cpp).
VENDOR_PRECISION = {"thermo": 1e-2, "waters": 1e-5}
DEFAULT_PRECISION = 1e-6

# Mount points inside the oracle container. Never change these: sourceFile/@location embeds them.
# Files that vendor software adds to a run after acquisition, and that a vendor library opens or removes in the run
# folder: Bruker's recalibration and the Waters lock mass correction. pwiz treats such a run differently on a
# read-only mount, so an older read-only oracle result of it is not used (docs/differences/oracle-read-only.md).
WRITABLE_ONLY_FILES = frozenset({"calibration.sqlite", "lmgt.inf"})
CONTAINER_IN = "/in"
CONTAINER_OUT = "/out"


def in_ajs_job() -> bool:
    return "AJS_CPU" in os.environ


def ajs_cpu(default: int = 2) -> int:
    try:
        return max(1, int(os.environ.get("AJS_CPU", default)))
    except ValueError:
        return default


def expand(value: str) -> Path:
    """Expand ${PWIZ}, ${FIXTURES}, ${CACHE} and ~ in manifest paths."""
    value = (
        value.replace("${PWIZ}", str(PWIZ_ROOT))
        .replace("${FIXTURES}", str(FIXTURE_ROOT))
        .replace("${CACHE}", str(CACHE_ROOT))
    )
    return Path(os.path.expanduser(value))
