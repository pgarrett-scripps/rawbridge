"""timsTOF frames, tables and merged precursors, against the spectra and SQLite."""

import gc
import sqlite3
from collections.abc import Iterator
from contextlib import closing
from pathlib import Path

import numpy as np
import pytest

import rawbridge

FIXTURES = Path(__file__).parents[2] / "crates/rawbridge/tests/bruker_fixtures"
DIA = FIXTURES / "PXD037766_SyS_frames_601-611.d"
PRM = FIXTURES / "PXD036594_prm_frames_3204-3224.d"


@pytest.fixture
def run(timstof: Path) -> Iterator[rawbridge.Run]:
    with rawbridge.open(timstof) as run:
        yield run


def sql(path: Path, query: str) -> list[tuple]:
    uri = f"file:{path}/analysis.tdf?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        return db.execute(query).fetchall()


def test_a_frame_has_the_points_of_its_spectrum(run: rawbridge.Run) -> None:
    for spectrum, frame in zip(run.ms_level(1), run.tdf().frames(ms_level=1), strict=True):
        assert (frame.ms_level, frame.rt) == (1, spectrum.rt)
        assert len(frame) == len(spectrum) > 0
        assert np.array_equal(frame.mz(), spectrum.mz)
        assert spectrum.ion_mobility is not None
        k0 = frame.one_over_k0()[frame.scan_indices()]
        assert np.array_equal(k0, spectrum.ion_mobility.values)
        assert frame.accumulation_time_ms is not None
        scaled = frame.intensities * 100.0 / frame.accumulation_time_ms
        assert np.abs(scaled - spectrum.intensity).max() <= 0.5


def test_frame_arrays_are_not_copied_and_outlive_the_run(timstof: Path) -> None:
    with rawbridge.open(timstof) as run:
        frame = run.tdf().frame(1)
    arrays = (frame.scan_offsets, frame.tof_indices, frame.intensities)
    assert [a.dtype for a in arrays] == [np.uintp, np.uint32, np.uint32]
    assert not any(a.flags.owndata for a in arrays)
    assert frame.tof_indices is frame.tof_indices
    before = frame.tof_indices.copy()
    del run
    gc.collect()
    assert np.array_equal(frame.tof_indices, before)
    assert frame.scan_offsets[-1] == len(frame.tof_indices) == len(frame.intensities)
    assert len(frame.mz()) == len(frame)  # the calibration came with the frame


def test_conversions_go_both_ways(run: rawbridge.Run) -> None:
    frame = run.tdf().frame(1)
    some = frame.tof_indices[:100]
    assert np.array_equal(frame.mz(some), frame.mz()[:100])
    assert np.allclose(frame.tof_index(frame.mz(some)), some, atol=1e-3)
    scans = [0, 100.5, 700]
    assert np.allclose(frame.scan_number(frame.one_over_k0(scans)), scans, atol=1e-6)
    with pytest.raises(ValueError):
        frame.mz("a")


def test_tables_are_those_of_the_file(run: rawbridge.Run, timstof: Path) -> None:
    tdf = run.tdf()
    assert tdf.acquisition_type == "dda_pasef"
    assert tdf.metadata["SchemaType"] == "TDF"
    frames = tdf.frame_table()
    rows = sql(timstof, "SELECT Id, Time, NumScans, NumPeaks, MsMsType FROM Frames ORDER BY Id")
    names = ("id", "rt", "scan_count", "peak_count", "msms_type")
    assert list(zip(*(frames[n].tolist() for n in names), strict=True)) == rows
    windows = tdf.pasef_windows()
    rows = sql(timstof, "SELECT Frame, ScanNumBegin, ScanNumEnd, Precursor FROM PasefFrameMsMsInfo")
    names = ("frame", "scan_num_begin", "scan_num_end", "precursor")
    assert sorted(zip(*(windows[n].tolist() for n in names), strict=True)) == sorted(rows)
    precursors = tdf.precursors()
    rows = sql(timstof, "SELECT Id, MonoisotopicMz, Charge FROM Precursors ORDER BY Id")
    for i, (id, mz, charge) in enumerate(rows):
        assert precursors["id"][i] == id
        for column, value in (("monoisotopic_mz", mz), ("charge", charge)):
            read = precursors[column][i]
            assert np.isnan(read) if value is None else read == value
    assert all(len(column) == 0 for column in tdf.dia_windows().values())


def test_dia_tables() -> None:
    tdf = rawbridge.open(DIA).tdf()
    assert tdf.acquisition_type == "dia_pasef"
    count = sql(DIA, "SELECT COUNT(*) FROM DiaFrameMsMsWindows")[0][0]
    assert {len(column) for column in tdf.dia_windows().values()} == {count}
    assert len(tdf.dia_frames()["frame"]) == len(list(tdf.frames(ms_level=2)))
    with pytest.raises(rawbridge.UnsupportedError, match="ddaPASEF"):
        tdf.precursor_spectra()


def test_prm_frames() -> None:
    tdf = rawbridge.open(PRM).tdf()
    assert tdf.acquisition_type == "prm_pasef"
    count = sql(PRM, "SELECT COUNT(*) FROM Frames WHERE MsMsType = 10")[0][0]
    assert len(list(tdf.frames(ms_level=2))) == count > 0


def test_merged_precursors(run: rawbridge.Run, timstof: Path) -> None:
    spectra = run.tdf().precursor_spectra()
    settings = {"bruker": {"ddapasef_ms2": "per_precursor"}}
    merged = rawbridge.open(timstof, settings=settings)
    assert merged.settings_used()["bruker"]["ddapasef_ms2"] == {
        "per_precursor": {"smoothing_window": 1, "centroiding_window": 1, "ion_mobility": True}
    }
    ms2 = {s.native_id: s for s in merged.ms_level(2)}
    assert spectra.precursor_ids.tolist() == [s.precursor_id for s in spectra]
    assert len(spectra) == len(ms2) > 0
    for s in spectra:
        same = ms2[f"precursor={s.precursor_id}"]
        assert np.array_equal(s.mz, same.mz)
        assert same.ion_mobility is not None
        assert s.one_over_k0 is not None
        assert np.array_equal(s.one_over_k0, same.ion_mobility.values)
        assert same.precursors[0].charge == s.charge
        assert (s.rt, s.polarity) == (same.rt, same.polarity)
        assert same.precursors[0].ion_mobility is not None
        assert s.precursor_one_over_k0 == same.precursors[0].ion_mobility.value
        assert spectra[spectra.find(s.precursor_id) or 0].precursor_id == s.precursor_id
        assert s.intensities.dtype == np.uint64
        assert len(s) == len(s.tof_indices) == len(s.intensities)
        assert set(s.frames) <= set(s.windows["frame"])
    without = run.tdf().precursor_spectra(ion_mobility=False)
    assert len(without) == len(spectra)
    for i in range(len(spectra)):
        assert without[i].one_over_k0 is None
        assert without[i].precursor_one_over_k0 is None
        assert np.array_equal(without[i].mz, spectra[i].mz)
        assert np.array_equal(without[i].intensities, spectra[i].intensities)
    assert spectra.find(0) is None
    with pytest.raises(IndexError, match="out of range"):
        spectra[len(spectra)]
    assert spectra[-1].precursor_id == spectra.precursor_ids[-1]


def test_refusals(mzml: Path, timstof: Path) -> None:
    with pytest.raises(rawbridge.UnsupportedError, match="TDF"):
        rawbridge.open(mzml).tdf()
    run = rawbridge.open(timstof)
    tdf, spectra = run.tdf(), run.tdf().precursor_spectra()
    with pytest.raises(KeyError, match="no frame 99999"):
        tdf.frame(99999)
    frames = tdf.frames()
    run.close()
    for read in (lambda: tdf.frame(1), lambda: spectra[0], lambda: next(frames), run.tdf):
        with pytest.raises(ValueError, match="closed"):
            read()
