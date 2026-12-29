import ast
import gc
import shutil
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
import pytest

import rawbridge
from conftest import vendor_file


def test_quick_start(timstof: Path) -> None:
    with rawbridge.open(timstof) as run:
        assert run.format == "Bruker TDF" == rawbridge.detect(timstof)
        assert run.path == timstof
        spectra = list(run)
        assert len(spectra) == len(run) > 10
        assert [s.index for s in spectra] == list(range(len(run)))
        ms2 = list(run.ms_level(2))
        assert [s.index for s in ms2] == [s.index for s in spectra if s.ms_level == 2]
        window = ms2[0].precursors[0].isolation_window
        target = ms2[0].precursors[0].isolation_target_mz
        assert window is not None and target is not None
        assert window[0] < target < window[1]
        assert ms2[0].precursors[0].mz == ms2[0].precursors[0].selected_mz
        assert run.settings_used()["combine_ion_mobility_spectra"] is True


def test_arrays_are_numpys_own_and_not_copied(timstof: Path) -> None:
    s = rawbridge.open(timstof)[0]
    assert (s.mz.dtype, s.intensity.dtype) == (np.float64, np.float32)
    assert s.ion_mobility is not None
    assert s.ion_mobility.values.dtype == np.float64
    assert len(s) == len(s.mz) == len(s.intensity) == len(s.ion_mobility.values) > 0
    for array in (s.mz, s.intensity, s.ion_mobility.values):
        # the memory is the Rust vector's: numpy does not own it, its base object does
        assert not array.flags.owndata
        assert array.base is not None
        assert array.flags.c_contiguous and array.flags.writeable
    assert s.mz is s.mz


def test_arrays_outlive_the_run(timstof: Path) -> None:
    with rawbridge.open(timstof) as run:
        s = run[0]
        mz, before = s.mz, s.mz.copy()
    del s, run
    gc.collect()
    _ = [np.full(len(mz), 7.0) for _ in range(20)]  # reuse freed memory, if any was freed
    assert np.array_equal(mz, before)


def test_index(timstof: Path) -> None:
    run = rawbridge.open(timstof)
    n = len(run)
    assert run[-1].index == run[n - 1].index == n - 1
    assert run[np.int64(2)].index == 2
    for index in (n, -n - 1, 2**62):
        with pytest.raises(IndexError, match="out of range"):
            run[index]
        with pytest.raises(IndexError):
            run.get_metadata(index)
    with pytest.raises(TypeError):
        run["0"]  # ty: ignore[invalid-argument-type]
    with pytest.raises(TypeError):
        run[0:2]  # ty: ignore[invalid-argument-type]


def test_headers_and_find(timstof: Path) -> None:
    run = rawbridge.open(timstof)
    headers = list(run.headers())
    assert len(headers) == len(run)
    assert all(h.metadata_only and len(h) == 0 and h for h in headers)
    assert [run.find(h.native_id) for h in headers] == list(range(len(run)))
    assert run.find("no such id") is None
    report = run.read_report()
    assert (report.read, report.metadata_only) == (0, len(run))
    header, full = headers[3], run[3]
    assert (header.native_id, header.rt, header.tic) == (full.native_id, full.rt, full.tic)


def test_drop_zero_intensity(tmp_path: Path) -> None:
    path = tmp_path / "a.mgf"
    path.write_text("BEGIN IONS\nTITLE=a\nPEPMASS=500.5\n100 1\n200 0\n300 2\nEND IONS\n")
    s = rawbridge.open(path)[0]
    t = s.drop_zero_intensity()
    assert (t.mz.tolist(), t.intensity.tolist()) == ([100.0, 300.0], [1.0, 2.0])
    assert (t.native_id, t.precursors) == (s.native_id, s.precursors)
    assert len(s) == 3
    assert t.precursors[0].isolation_window is None


def test_closed(timstof: Path) -> None:
    run = rawbridge.open(timstof)
    spectra = iter(run)
    next(spectra)
    assert not run.closed
    run.close()
    run.close()
    assert run.closed
    for read in (
        lambda: run[0],
        lambda: next(spectra),
        lambda: len(run),
        run.headers,
        run.read_report,
        run.__enter__,
        lambda: run.find("x"),
    ):
        with pytest.raises(ValueError, match="the run is closed"):
            read()
    assert run.path == timstof
    assert "closed" in repr(run)


def test_unknown_settings(timstof: Path) -> None:
    for settings, key in (
        ({"thermos": {}}, "thermos"),
        ({"thermo": {"centroids": True}}, "centroids"),
        ({"peak_picking": {"algorithm": "best"}}, "best"),
        ({"peak_picking": {"enabled": "yes"}}, "yes"),
    ):
        with pytest.raises(ValueError, match=key) as raised:
            rawbridge.open(timstof, settings=settings)
        assert "line" not in str(raised.value)
    with pytest.raises(TypeError):
        rawbridge.open(timstof, settings={"thermo": object()})


def test_missing_file(tmp_path: Path) -> None:
    for call in (rawbridge.open, rawbridge.detect):
        with pytest.raises(FileNotFoundError) as raised:
            call(tmp_path / "none.raw")
        assert isinstance(raised.value, rawbridge.IoError)
        assert raised.value.errno is not None
        assert "none.raw" in str(raised.value)


def test_unknown_content(tmp_path: Path) -> None:
    path = tmp_path / "a.raw"
    path.write_bytes(b"not a mass spectrometry file" * 100)
    with pytest.raises(rawbridge.UnsupportedError, match="not a recognised"):
        rawbridge.open(path)


def test_damaged_file(tmp_path: Path) -> None:
    path = tmp_path / "a.raw"
    header = b"\x01\xa1" + "Finnigan\0".encode("utf-16-le")
    path.write_bytes(header.ljust(36, b"\0") + (66).to_bytes(4, "little"))
    with pytest.raises(rawbridge.CorruptError):
        rawbridge.open(path)


def test_a_damaged_spectrum_does_not_end_the_iteration(timstof: Path, tmp_path: Path) -> None:
    whole = rawbridge.open(timstof)
    path = tmp_path / "damaged.d"
    shutil.copytree(timstof, path)
    data = path / "analysis.tdf_bin"
    content = bytearray(data.read_bytes())
    content[440469 + 16 : 440469 + 40] = b"\xff" * 24  # inside the compressed frame 9
    data.write_bytes(content)
    run = rawbridge.open(path)
    good, bad = [], []
    spectra = iter(run)
    while True:
        try:
            s = next(spectra)
        except StopIteration:
            break
        except rawbridge.Error as error:
            bad.append(str(error))
        else:
            good.append(s.index)
            assert np.array_equal(s.mz, whole[s.index].mz)
    assert good == [i for i in range(len(run)) if i != 8]
    assert len(bad) == 1 and "spectrum 8" in bad[0]
    report = run.read_report()
    assert (report.read, report.failed) == (len(good), 1)
    assert sum(report.failures.values()) == 1


def test_threads_share_a_run(timstof: Path) -> None:
    run = rawbridge.open(timstof)
    expected = [(s.native_id, s.mz.tobytes(), s.intensity.tobytes()) for s in run]
    indices = list(range(len(run))) * 4
    with ThreadPoolExecutor(8) as pool:
        read = list(pool.map(lambda i: run[i], indices))
    for i, s in zip(indices, read, strict=True):
        assert (s.native_id, s.mz.tobytes(), s.intensity.tobytes()) == expected[i]


def test_threads_share_an_iterator(timstof: Path) -> None:
    run = rawbridge.open(timstof)
    spectra = iter(run)
    with ThreadPoolExecutor(8) as pool:
        parts = pool.map(lambda _: [s.index for s in spectra], range(8))
        indices = sorted(i for part in parts for i in part)
    assert indices == list(range(len(run)))


def test_reading_releases_the_gil(timstof: Path) -> None:
    """Another thread runs Python while this one is inside a read."""
    stop = threading.Event()
    ticks = 0

    def tick() -> None:
        nonlocal ticks
        while not stop.is_set():
            ticks += 1

    run = rawbridge.open(timstof)
    thread = threading.Thread(target=tick)
    thread.start()
    try:
        # no read holds the GIL for the 5 ms after which Python asks a thread to give it up,
        # so ticks alone prove little; closing in one thread while others read must not hang
        with ThreadPoolExecutor(4) as pool:
            reads = [pool.submit(run.get_metadata, i % len(run)) for i in range(400)]
            run.close()
            done = [r.exception() for r in reads]
    finally:
        stop.set()
        thread.join()
    assert ticks > 0
    assert all(e is None or isinstance(e, ValueError) for e in done)


def test_readme_names() -> None:
    assert set(rawbridge.__all__) <= set(dir(rawbridge))
    for name in rawbridge.__all__:
        value = getattr(rawbridge, name)
        if isinstance(value, type):
            assert value.__module__ == "rawbridge", name
    assert issubclass(rawbridge.MissingFileError, rawbridge.Error)


def test_stubs_name_what_is_there() -> None:
    package = Path(rawbridge.__file__).parent
    stub = ast.parse((package / "_rawbridge.pyi").read_text("utf-8"))
    classes = [node for node in stub.body if isinstance(node, ast.ClassDef)]
    assert len(classes) == 19
    for node in classes:
        described = {m.name for m in node.body if isinstance(m, ast.FunctionDef)}
        members = vars(getattr(rawbridge, node.name))
        public = {name for name in members if not name.startswith("_")}
        assert {name for name in described if not name.startswith("_")} == public, node.name
        assert described <= set(members), node.name


def test_info(timstof: Path) -> None:
    info = rawbridge.open(timstof).info
    assert info.instrument_model == "timsTOF Pro 2"
    assert info.serial_number == "1875087.10476"
    assert info.start_time == "2021-09-04T08:49:37.336+02:00"
    assert [(s.name, s.version) for s in info.software] == [("timsTOF", "2.0.53.0")]
    assert info.acquisition == "dda"
    assert "timsTOF Pro 2" in repr(info)


def test_chromatograms(timstof: Path) -> None:
    run = rawbridge.open(timstof)
    chromatograms = run.chromatograms()
    assert len(chromatograms) == len(list(chromatograms)) > 0
    tic = chromatograms[0]
    assert (tic.kind, tic.unit, tic.native_id) == ("tic", "counts", "TIC")
    assert tic.time.dtype == tic.values.dtype == np.float64
    assert len(tic) == len(tic.time) == len(tic.values) > 0
    assert tic.precursor_mz is None
    assert "tic" in repr(tic)
    assert chromatograms[-1].index == len(chromatograms) - 1
    with pytest.raises(IndexError, match="chromatogram index"):
        chromatograms[len(chromatograms)]


def test_srm_run_has_chromatograms() -> None:
    run = rawbridge.open(vendor_file("ABI", "Enolase_repeats_AQv1.4.2.wiff"))
    assert len(run) == 0
    srm = [c for c in run.chromatograms() if c.kind == "srm"]
    assert len(srm) == 6
    assert (srm[0].precursor_mz, srm[0].product_mz) == (580.31, 674.41)


def test_quadrupole_range_stays_with_its_peaks() -> None:
    run = rawbridge.open(vendor_file("Waters", "SONAR_Short.raw"))
    s = next(s for s in run if len(s))
    assert s.quadrupole_range is not None
    assert len(s.quadrupole_range.lower) == len(s.quadrupole_range.upper) == len(s)
    dropped = s.drop_zero_intensity()
    assert dropped.quadrupole_range is not None
    assert len(dropped.quadrupole_range.lower) == len(dropped) < len(s)


def test_sorted_by_mz_keeps_the_arrays_in_step(timstof: Path) -> None:
    s = rawbridge.open(timstof)[0]
    assert s.ion_mobility is not None
    assert np.any(np.diff(s.mz) < 0)
    by_mz = s.sorted_by_mz()
    order = np.argsort(s.mz, kind="stable")
    assert by_mz.ion_mobility is not None
    assert np.array_equal(by_mz.mz, s.mz[order])
    assert np.array_equal(by_mz.intensity, s.intensity[order])
    assert np.array_equal(by_mz.ion_mobility.values, s.ion_mobility.values[order])
    assert by_mz.tic == s.tic


def test_spectrum_type(timstof: Path) -> None:
    run = rawbridge.open(timstof)
    assert {(s.ms_level, s.spectrum_type) for s in run} == {(1, "ms1"), (2, "msn")}


@pytest.mark.parametrize("keep", [0.5, 0.98])
def test_a_cut_file_is_corrupt(timstof: Path, mzml: Path, tmp_path: Path, keep: float) -> None:
    folder = tmp_path / "cut.d"
    shutil.copytree(timstof, folder)
    shutil.copy(mzml, tmp_path / "cut.mzML")
    for path, data in (
        (folder, folder / "analysis.tdf_bin"),
        (tmp_path / "cut.mzML", tmp_path / "cut.mzML"),
    ):
        content = data.read_bytes()
        data.write_bytes(content[: int(len(content) * keep)])
        with pytest.raises(rawbridge.CorruptError, match="copy it again"):
            list(rawbridge.open(path))


def test_denoise(timstof: Path) -> None:
    run = rawbridge.open(timstof, settings={"denoise": [{"ms_levels": "1", "top_n": 5}]})
    assert len(run[0]) == 5
    assert run.read_report().denoised_peaks > 0


def test_repr(timstof: Path) -> None:
    run = rawbridge.open(timstof)
    s = next(run.ms_level(2))
    assert repr(run).startswith("<rawbridge.Run ")
    assert "ms_level=2" in repr(s)
    assert "charge=" in repr(s.precursors[0])
    assert "values" in repr(s.ion_mobility)
    report = run.read_report()
    assert "read=1," in repr(report)
    run[s.index]
    assert run.read_report().read == 1
    assert all(note in str(report) for note in report.notes)


def test_reader_warnings_are_python_warnings_once(capfd: pytest.CaptureFixture[str]) -> None:
    path = vendor_file("Mobilion", "ExampleTuneMix_binned5.mbi")
    with pytest.warns(rawbridge.ReaderWarning) as given:
        run = rawbridge.open(path)
        run[0]
        run[1]
    messages = [str(w.message) for w in given]
    assert len(messages) == len(set(messages)) == 1
    assert given[0].filename == __file__
    assert f"warning: {messages[0]}" in run.read_report().notes
    assert capfd.readouterr().err == ""
    # the suite turns warnings into errors, so without pytest.warns opening raises
    with pytest.raises(rawbridge.ReaderWarning):
        rawbridge.open(path)


def test_profile_only_scans_are_reported_or_picked() -> None:
    path = vendor_file("Thermo", "090701-LTQVelos-unittest-01.raw")
    with pytest.warns(rawbridge.ReaderWarning, match="stored as a profile only") as given:
        run = rawbridge.open(path)
        empty = [s.index for s in run if len(s) == 0]
    assert len(given) == 1
    assert len(empty) == run.read_report().empty_profile_only == 43
    picked = rawbridge.open(path, settings={"peak_picking": {"enabled": True}})
    assert all(len(picked[i]) > 0 for i in empty)
    assert picked.read_report().empty_profile_only == 0


def test_diode_array_spectra_are_level_0() -> None:
    run = rawbridge.open(vendor_file("Waters", "QC_LCMS2-2_23_268-1-1.raw"))
    light = list(run.ms_level(0))
    assert (len(light), len(run)) == (1801, 2360)
    assert run.read_report().by_ms_level == {0: 1801}
    assert any("wavelengths in nm" in note for note in run.read_report().notes)
    assert all(s.index not in {t.index for t in light} for s in run.ms_level(1))


def test_licence_copies_are_current() -> None:
    root = Path(__file__).parents[2]
    for name in ("LICENSE", "NOTICE"):
        assert (root / "python" / name).read_bytes() == (root / name).read_bytes(), name
