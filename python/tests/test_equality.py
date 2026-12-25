"""Every spectrum read from Python equals the one the Rust library reads, bit for bit.

Needs the program of `examples/dump.rs`: set RAWBRIDGE_DUMP to its path
(`cargo build --release --example dump`, then `target/release/examples/dump`).
"""

import json
import math
import os
import subprocess
import warnings
from collections.abc import Iterator
from pathlib import Path
from typing import Any

import numpy as np
import pytest

import rawbridge
from conftest import MZML, TIMSTOF, vendor_file

SRM = {"sciex": {"srm_as_spectra": True}}
COMBINED = {"mobilion": {"combine_ion_mobility_spectra": True}}
PICKED = {"peak_picking": {"enabled": True}}

CASES: list[tuple[str, Path | tuple[str, str], dict[str, Any]]] = [
    ("mzML", MZML, {}),
    ("Bruker TDF", TIMSTOF, {}),
    ("Bruker TDF", TIMSTOF, {"bruker": {"combine_ion_mobility_spectra": False}}),
]


def vendor_cases() -> Iterator[tuple[str, tuple[str, str], dict[str, Any]]]:
    yield "Thermo RAW", ("Thermo", "FT-HCD-MSX.raw"), {}
    yield "Bruker BAF", ("Bruker", "CsI_Pos_0_G1_000003.d"), {}
    yield "Waters RAW", ("Waters", "MSe_Short.raw"), {}
    yield "Waters RAW", ("Waters", "MSe_Short.raw"), PICKED
    yield "SCIEX WIFF", ("ABI", "Enolase_repeats_AQv1.4.2.wiff"), SRM
    yield "Agilent MassHunter", ("Agilent", "RS080806_APCI_PIscan_CE35.d"), {}
    yield "Shimadzu LCD", ("Shimadzu", "10nmol_Negative_MS_ID_ON_055.lcd"), {}
    yield "UIMF", ("UIMF", "BSA_10ugml_CID.UIMF"), {}
    yield "Mobilion MBI", ("Mobilion", "ExampleTuneMix_binned5.mbi"), COMBINED


CASES += vendor_cases()


def fields(s: rawbridge.Spectrum) -> dict[str, Any]:
    """Return the fields of a spectrum as serde writes the Rust one, without the arrays."""

    def mobility(value: rawbridge.IonMobility | None) -> dict[str, Any] | None:
        return value and {"value": value.value, "unit": value.unit}

    return {
        "index": s.index,
        "native_id": s.native_id,
        "ms_level": s.ms_level,
        "rt": s.rt,
        "polarity": s.polarity,
        "centroided": s.centroided,
        "mz": [],
        "intensity": [],
        "ion_mobility": None,
        "scan_ion_mobility": mobility(s.scan_ion_mobility),
        "faims_cv": s.faims_cv,
        "injection_time_ms": s.injection_time_ms,
        "tic": s.tic,
        "base_peak_mz": s.base_peak_mz,
        "base_peak_intensity": s.base_peak_intensity,
        "scan_window": s.scan_window and list(s.scan_window),
        "filter_string": s.filter_string,
        "mass_analyzer": None,
        "precursors": [
            {
                "selected_mz": p.selected_mz,
                "isolation_target_mz": p.isolation_target_mz,
                "isolation_lower_offset": p.isolation_lower_offset,
                "isolation_upper_offset": p.isolation_upper_offset,
                "charge": p.charge,
                "intensity": p.intensity,
                "ion_mobility": mobility(p.ion_mobility),
                "activation": list(p.activation),
                "collision_energy": p.collision_energy,
                "collision_energy_is_normalized": p.collision_energy_is_normalized,
                "spectrum_ref": p.spectrum_ref,
            }
            for p in s.precursors
        ],
        "metadata_only": s.metadata_only,
    }


def finite(value: Any) -> Any:
    """Return `value` with None for NaN and infinities, as JSON has them."""
    if isinstance(value, dict):
        return {k: finite(v) for k, v in value.items()}
    if isinstance(value, list):
        return [finite(v) for v in value]
    return None if isinstance(value, float) and not math.isfinite(value) else value


def plain_activation(spectrum: dict[str, Any]) -> dict[str, Any]:
    """Serde writes a method without a name of its own as {"other": name}; Python has the name."""
    for p in spectrum["precursors"]:
        p["activation"] = [a if isinstance(a, str) else a["other"] for a in p["activation"]]
    return spectrum


@pytest.mark.parametrize(("fmt", "file", "settings"), CASES)
def test_every_spectrum_equals_rust(
    fmt: str, file: Path | tuple[str, str], settings: dict[str, Any], tmp_path: Path
) -> None:
    dump = os.environ.get("RAWBRIDGE_DUMP")
    if not dump:
        pytest.skip("RAWBRIDGE_DUMP is not set")
    path = file if isinstance(file, Path) else vendor_file(*file)
    out = tmp_path / "rust"
    subprocess.run([dump, path, json.dumps(settings), out], check=True, stderr=subprocess.DEVNULL)
    *expected, last = map(json.loads, out.with_suffix(".json").read_text("utf-8").splitlines())
    arrays = memoryview(out.with_suffix(".bin").read_bytes())
    at = 0

    def matches(array: np.ndarray, dtype: str, n: int) -> bool:
        nonlocal at
        size = n * np.dtype(dtype).itemsize
        block, at = arrays[at : at + size], at + size
        return array.dtype == np.dtype(dtype) and array.astype(dtype).tobytes() == block

    peaks = 0
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", rawbridge.ReaderWarning)
        with rawbridge.open(path, settings=settings) as run:
            assert run.format == fmt
            assert len(run) == len(expected) > 0
            for i, rust in enumerate(expected):
                if "error" in rust:
                    with pytest.raises(rawbridge.Error) as raised:
                        run[i]
                    assert str(raised.value) == rust["error"]
                    continue
                s = run[i]
                assert finite(fields(s)) == plain_activation(rust["spectrum"])
                analyzer = s.mass_analyzer
                assert (analyzer and [analyzer.accession, analyzer.name]) == rust["mass_analyzer"]
                assert matches(s.mz, "<f8", rust["peaks"])
                assert matches(s.intensity, "<f4", rust["peaks"])
                assert (s.ion_mobility and s.ion_mobility.unit) == rust["mobility_unit"]
                if s.ion_mobility:
                    assert matches(s.ion_mobility.values, "<f8", rust["peaks"])
                assert len(s) == rust["peaks"]
                peaks += len(s)
            report = run.read_report()
    assert at == len(arrays)
    assert peaks > 0
    rust_report = last["report"]
    assert report.by_ms_level == {int(k): n for k, n in rust_report.pop("by_ms_level").items()}
    del rust_report["format"]
    for name, value in rust_report.items():
        assert getattr(report, name) == value, name
    assert report.read == len(expected) - report.failed - report.metadata_only
