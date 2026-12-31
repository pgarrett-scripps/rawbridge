# rawbridge for Python

Read Thermo, Bruker, Waters, SCIEX, Agilent, Shimadzu, UIMF and Mobilion files, and mzML, mzMLb, mz5
and MGF, in Python. No vendor software, no .NET, no conversion step. The only dependency is numpy.

rawbridge is not affiliated with or endorsed by Thermo Fisher Scientific, Bruker, Waters, SCIEX,
Agilent or Shimadzu. Product names are trademarks of their owners and are used only to say which
files are read.

## Quick start

```python
import rawbridge

with rawbridge.open("sample.raw") as run:
    print(run.format, len(run))

    for spectrum in run.ms_level(2):
        print(spectrum.rt, spectrum.mz, spectrum.intensity)
        for precursor in spectrum.precursors:  # usually one, but there can be none
            print(precursor.mz, precursor.charge, precursor.isolation_window)

    survey = run[0]  # by index; run[-1] is the last
    index = run.find(survey.native_id)  # by native id; None when no spectrum has it
    print(run.read_report())  # what was read, what failed and why
```

The format is found from the content, not from the file name. `rawbridge.detect(path)` gives it without
opening the file.

## What you get

- **`Run`**: `run[i]`, `run[10:20]` (a list), `len(run)`, iteration, `ms_level(n)`, `headers()` and `header(i)` (no
  peaks), `find(native_id)`, `read_report()`. Iteration holds one spectrum at a time.
- **`Spectrum`**: `mz` (float64) and `intensity` (float32) as numpy arrays, `ion_mobility` per peak
  where the file has it, `rt` in **seconds**, `ms_level`, `polarity`, `centroided`, `precursors` and more.
  The arrays belong to the spectrum and stay valid after the run is closed. They are the reader's own
  memory, not a copy.
- **SIM scans have MS level 1**, so `ms_level(1)` returns them among the survey scans. `spectrum_type` tells them apart
  (`"ms1"`, `"msn"`, `"sim"`, `"srm"`, ...): `[s for s in run.ms_level(1) if s.spectrum_type != "sim"]`. For Thermo,
  `settings={"thermo": {"include_sim": False}}` leaves them out of the run.
- **Peaks with ion mobility are not in m/z order**, and combined frames are the default. Select them with a mask
  (`(s.mz > 400) & (s.mz < 500)`), or call `s.sorted_by_mz()` before `numpy.searchsorted`; it returns a copy with all
  arrays in step. Spectra without ion mobility are in m/z order.
- **`tic` and the base peak** are from before `denoise`, so the peaks can add up to less. They are `None` for a part of a
  timsTOF frame (a PASEF isolation window, a single mobility scan) and for a single drift or SONAR bin of a
  Waters scan: the file has the values of the whole only.
- **Ultraviolet spectra** of a diode array detector (Waters, Agilent, mzML) have `ms_level` 0 and wavelengths
  in nm in `mz`. `ms_level(1)` leaves them out; plain iteration returns them, and the read report says so.
- **`Run.info`**: `instrument_model`, `serial_number`, `start_time` (ISO 8601), `software` and `acquisition` (`"dda"`,
  `"dia"`, `"prm"`, `"srm"`, `"unknown"`), as the file states them; `None` where it does not. Ordinary data-independent
  Thermo runs are `"unknown"`. `instrument_model_term`, `instrument_configurations` (ion source, analyzers, detectors) and
  `ion_mobility_type` are PSI-MS terms (`CvTerm`: `accession`, `name`); `sample_id` is the sample's.
- **`Run.chromatograms()`**: a sequence of `Chromatogram`: `kind` (`"tic"`, `"srm"`, `"pressure"`, ...), `time` in
  seconds, `values` with their `unit`, and for SRM `precursor_mz` and `product_mz`. An SRM run has its data here and
  no spectra, unless `srm_as_spectra` is set (SCIEX and Agilent).
- **`Precursor`**: `mz` (the selected ion, else the isolation target), `isolation_window` as an m/z range,
  `charge`, `activation`, `collision_energy` and the stored fields.

Field names and units are those of the Rust library. `help(rawbridge.Spectrum)` describes
each one, as do the type stubs that editors show.

## timsTOF frames

`run.tdf()` gives the frames and tables of a timsTOF run as stored:

```python
import numpy as np

tdf = run.tdf()
for frame in tdf.frames(ms_level=1):
    frame.scan_offsets, frame.tof_indices, frame.intensities  # the reader's memory, not a copy
    mz = frame.mz()  # calibrated, one per point
    k0 = frame.one_over_k0()[frame.scan_indices()]  # 1/K0 per point
    xic = frame.intensities[np.abs(mz - 622.03) < 0.01].sum()

tdf.frame(17)  # by Frames.Id
tdf.precursors()  # tables as dictionaries of columns, for example for pandas.DataFrame
tdf.pasef_windows(), tdf.dia_windows(), tdf.dia_frames(), tdf.frame_table()

for spectrum in tdf.precursor_spectra():  # ddaPASEF MS2, one per precursor
    print(spectrum.precursor_id, spectrum.charge, spectrum.rt, spectrum.precursor_one_over_k0)
    spectrum.mz, spectrum.intensities, spectrum.one_over_k0  # one value per peak
```

Scans count from 0 and scan ranges leave their end out. To get the merged ddaPASEF spectra as ordinary
spectra of the run, open it with `settings={"bruker": {"ddapasef_ms2": "per_precursor"}}`. That run
normalizes every frame to 100 ms before it merges, `precursor_spectra` gives stored counts, and a few
peaks can differ.

## Settings

A dictionary with the keys of the Rust `Settings`. Name only what you change. An unknown key or a wrong
value is a `ValueError` that names the setting: `settings.peak_picking: expected a dictionary, got True`.

```python
run = rawbridge.open(
    "sample.d",
    settings={
        "peak_picking": {"enabled": True, "ms_levels": "2-"},
        "denoise": [{"ms_levels": "2-", "top_n_per_window": {"n": 10, "width": 100}}],
        "combine_ion_mobility_spectra": False,  # one spectrum per mobility scan
    },
)
run.settings_used()  # all of them, defaults included
```

The `denoise` rules are for centroided spectra. They leave profile spectra as they are, with a
warning, so switch `peak_picking` on for the same MS levels when the file has profile spectra.

[The library's README](https://github.com/pgarrett-scripps/rawbridge/blob/main/crates/rawbridge/README.md#settings)
describes every setting.

## Errors and warnings

| Exception | When |
|---|---|
| `rawbridge.Error` | the base of the others; a reader refused the file or a spectrum |
| `rawbridge.IoError`, also an `OSError` | the file system refused a read |
| `rawbridge.MissingFileError`, also a `FileNotFoundError` | the path does not exist |
| `rawbridge.CorruptError` | the file is damaged, or cut short: then copy it again |
| `rawbridge.UnsupportedError` | not a known format, or a mode that is not read |
| `rawbridge.InvalidInputError`, also a `ValueError` | a wrong setting |
| `IndexError`, `ValueError` | an index out of range; a number out of range, or a closed run |

What a reader leaves out is a `rawbridge.ReaderWarning`, once per run, and stays in
`run.read_report().notes`.

One damaged spectrum raises when it is reached, which ends a `for` loop. To go on, read by index:

```python
for i in range(len(run)):
    try:
        spectrum = run[i]
    except rawbridge.Error as error:
        print(error)
```

## Threads

Reading releases the GIL, and one `Run` can be read from several threads:

```python
from concurrent.futures import ThreadPoolExecutor

with rawbridge.open("sample.raw") as run, ThreadPoolExecutor() as pool:
    for spectrum in pool.map(run.__getitem__, range(len(run))):
        ...
```

`pool.map` can read ahead of the loop, so keep the range short when memory matters.

With processes, open the path in each one: a `Run` cannot be pickled. `Spectrum`, `Precursor`,
`Chromatogram` and `RunInfo` can, so a process can return them.

## Building

Not on PyPI yet. With Rust and [maturin](https://www.maturin.rs) installed:

```sh
cd python
python scripts/licences.py     # THIRD-PARTY-LICENSES.txt, which the wheel carries
maturin build --release        # target/wheels/rawbridge-*.whl, for Python 3.12 and later
```

Tests: `pip install target/wheels/*.whl pytest`, then `pytest`. The comparison with the Rust library also
needs `cargo build --release --example dump` and `RAWBRIDGE_DUMP=target/release/examples/dump`.

## Licence

Apache-2.0. The wheel holds `LICENSE`, `NOTICE` and `THIRD-PARTY-LICENSES.txt`.
