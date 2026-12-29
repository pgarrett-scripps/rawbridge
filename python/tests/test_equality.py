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
PER_SCAN = {"combine_ion_mobility_spectra": False}
PICKED = {"peak_picking": {"enabled": True}}

CASES: list[tuple[str, Path | tuple[str, str], dict[str, Any]]] = [
    ("mzML", MZML, {}),
    ("Bruker TDF", TIMSTOF, {}),
    ("Bruker TDF", TIMSTOF, PER_SCAN),
    ("Bruker TDF", TIMSTOF, {"denoise": [{"top_n_per_window": {"n": 5}}]}),
]


def vendor_cases() -> Iterator[tuple[str, tuple[str, str], dict[str, Any]]]:
    yield "Thermo RAW", ("Thermo", "FT-HCD-MSX.raw"), {}
    yield "Thermo RAW", ("Thermo", "090701-LTQVelos-unittest-01.raw"), {}
    yield "Thermo RAW", ("Thermo", "090701-LTQVelos-unittest-01.raw"), PICKED
    yield "Bruker BAF", ("Bruker", "CsI_Pos_0_G1_000003.d"), {}
    yield "Waters RAW", ("Waters", "MSe_Short.raw"), {}
    yield "Waters RAW", ("Waters", "MSe_Short.raw"), PICKED
    yield "Waters RAW", ("Waters", "SONAR_Short.raw"), PICKED
    yield "SCIEX WIFF", ("ABI", "Enolase_repeats_AQv1.4.2.wiff"), SRM
    yield "SCIEX WIFF", ("ABI", "Enolase_repeats_AQv1.4.2.wiff"), {}
    yield "Waters RAW", ("Waters", "QC_LCMS2-2_23_268-1-1.raw"), {}
    yield "Agilent MassHunter", ("Agilent", "RS080806_APCI_PIscan_CE35.d"), {}
    yield "Shimadzu LCD", ("Shimadzu", "10nmol_Negative_MS_ID_ON_055.lcd"), {}
    yield "UIMF", ("UIMF", "BSA_10ugml_CID.UIMF"), {}
    yield "Mobilion MBI", ("Mobilion", "ExampleTuneMix_binned5.mbi"), {}


CASES += vendor_cases()


def fields(s: rawbridge.Spectrum) -> dict[str, Any]:
    """Return the fields of a spectrum as serde writes the Rust one, without the arrays."""

    def mobility(value: rawbridge.IonMobility | None) -> dict[str, Any] | None:
        return value and {"value": value.value, "unit": value.unit}

    return {
        "index": s.index,
        "native_id": s.native_id,
        "ms_level": s.ms_level,
        "spectrum_type": s.spectrum_type,
        "rt": s.rt,
        "polarity": s.polarity,
        "centroided": s.centroided,
        "mz": [],
        "intensity": [],
        "ion_mobility": None,
        "quadrupole_range": None,
        "scan_ion_mobility": mobility(s.scan_ion_mobility),
        "ion_mobility_range": s.ion_mobility_range and list(s.ion_mobility_range),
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


def chromatogram_fields(c: rawbridge.Chromatogram) -> dict[str, Any]:
    """Return the fields of a chromatogram as serde writes the Rust one, without the arrays."""
    return {
        "index": c.index,
        "native_id": c.native_id,
        "kind": c.kind,
        "time": [],
        "values": [],
        "unit": c.unit,
        "polarity": c.polarity,
        "precursor_mz": c.precursor_mz,
        "product_mz": c.product_mz,
        "collision_energy": c.collision_energy,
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


def extra_runs() -> list[Path]:
    """Return the whole runs to compare too, from RAWBRIDGE_EQUALITY_RUNS (separated as PATH is)."""
    return [Path(p) for p in os.environ.get("RAWBRIDGE_EQUALITY_RUNS", "").split(os.pathsep) if p]


@pytest.mark.parametrize("path", extra_runs(), ids=lambda path: path.name)
def test_whole_run_equals_rust(path: Path, tmp_path: Path) -> None:
    compare(rawbridge.detect(path), path, {}, tmp_path)


@pytest.mark.parametrize(("fmt", "file", "settings"), CASES)
def test_every_spectrum_equals_rust(
    fmt: str, file: Path | tuple[str, str], settings: dict[str, Any], tmp_path: Path
) -> None:
    path = file if isinstance(file, Path) else vendor_file(*file)
    compare(fmt, path, settings, tmp_path)


def compare(fmt: str, path: Path, settings: dict[str, Any], tmp_path: Path) -> None:
    """Read `path` in both languages. One spectrum of each is in memory at a time."""
    dump = os.environ.get("RAWBRIDGE_DUMP")
    if not dump:
        pytest.skip("RAWBRIDGE_DUMP is not set")
    out = tmp_path / "rust"
    subprocess.run([dump, path, json.dumps(settings), out], check=True, stderr=subprocess.DEVNULL)
    spectra = peaks = 0
    report: dict[str, Any] = {}
    with (
        warnings.catch_warnings(),
        rawbridge_run(path, settings) as run,
        out.with_suffix(".json").open(encoding="utf-8") as lines,
        out.with_suffix(".bin").open("rb") as arrays,
    ):
        warnings.simplefilter("ignore", rawbridge.ReaderWarning)

        def matches(array: np.ndarray, dtype: str, n: int) -> bool:
            block = arrays.read(n * np.dtype(dtype).itemsize)
            return array.dtype == np.dtype(dtype) and array.astype(dtype).tobytes() == block

        assert run.format == fmt
        chromatograms = run.chromatograms()
        seen: list[str] = []
        for line in lines:
            rust = json.loads(line)
            if "report" in rust:
                report = rust["report"]
                break
            if "chromatogram" in rust:
                c = chromatograms[len(seen)]
                expected = rust["chromatogram"]
                for key in ("kind", "unit"):  # serde writes another kind as {"other": name}
                    if isinstance(expected[key], dict):
                        expected[key] = expected[key]["other"]
                assert finite(chromatogram_fields(c)) == expected
                assert matches(c.time, "<f8", rust["points"])
                assert matches(c.values, "<f8", rust["points"])
                seen.append(c.native_id)
                continue
            spectra += 1
            if "error" in rust:
                with pytest.raises(rawbridge.Error) as raised:
                    run[spectra - 1]
                assert str(raised.value) == rust["error"]
                continue
            s = run[spectra - 1]
            assert finite(fields(s)) == plain_activation(rust["spectrum"])
            analyzer = s.mass_analyzer
            assert (analyzer and [analyzer.accession, analyzer.name]) == rust["mass_analyzer"]
            assert len(s) == rust["peaks"]
            assert matches(s.mz, "<f8", len(s))
            assert matches(s.intensity, "<f4", len(s))
            assert (s.ion_mobility and s.ion_mobility.unit) == rust["mobility_unit"]
            if s.ion_mobility:
                assert matches(s.ion_mobility.values, "<f8", len(s))
            assert (s.quadrupole_range is not None) == rust["quadrupole_range"]
            if s.quadrupole_range:
                assert matches(s.quadrupole_range.lower, "<f8", len(s))
                assert matches(s.quadrupole_range.upper, "<f8", len(s))
            peaks += len(s)
        assert arrays.read(1) == b""
        assert len(seen) == len(chromatograms)
        assert len(run) == spectra
        assert spectra or seen
        python = run.read_report()
    assert peaks > 0 or not spectra
    assert python.by_ms_level == {int(k): n for k, n in report.pop("by_ms_level").items()}
    del report["format"]
    for name, value in report.items():
        assert getattr(python, name) == value, name
    assert python.read == spectra - python.failed - python.metadata_only
    print(f"{fmt} {path.name}: {spectra} spectra, {peaks} peaks, {python.failed} failed")


def rawbridge_run(path: Path, settings: dict[str, Any]) -> rawbridge.Run:
    """Open a run without its warnings, which are not under test here."""
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", rawbridge.ReaderWarning)
        return rawbridge.open(path, settings=settings)
