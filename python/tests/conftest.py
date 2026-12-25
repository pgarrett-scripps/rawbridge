"""Test files: committed ones, and the pwiz vendor test data where a machine has it."""

import os
from pathlib import Path

import pytest

ROOT = Path(__file__).parents[2]
TIMSTOF = ROOT / "crates/rawbridge/tests/bruker_fixtures/PXD036134_EV1106_frames_327-343.d"
MZML = ROOT / "crates/app/tests/data/mini-parity/inputs/FT-HCD-MSX.mzML"


def vendor_file(vendor: str, name: str) -> Path:
    """Return a file of the pwiz vendor-reader test data, or skip the test."""
    cache = Path.home() / ".cache/msconvert-rs"
    data = f"Reader_{vendor}_Test.data"
    for directory in (
        cache / "pwiz/pwiz/data/vendor_readers" / vendor / data,
        cache / "fixtures" / data,
    ):
        if (directory / name).exists():
            return directory / name
    if os.environ.get("RAWBRIDGE_REQUIRE_FIXTURES", "0") not in ("", "0"):
        pytest.fail(f"missing fixture: {vendor}/{name}")
    pytest.skip(f"no {vendor}/{name} under ~/.cache/msconvert-rs")


@pytest.fixture
def timstof() -> Path:
    return TIMSTOF


@pytest.fixture
def mzml() -> Path:
    return MZML
