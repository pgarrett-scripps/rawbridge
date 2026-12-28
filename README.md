# rawbridge

Pure-Rust readers for mass spectrometry vendor files (Thermo, Bruker, Waters, SCIEX, Agilent, Shimadzu) with one spectra API, and a native drop-in replacement for ProteoWizard `msconvert` 3.0.26121 (`ed8dc8a`).

- **Library:** the `rawbridge` crate opens any supported file and returns spectra one at a time, in batch or in parallel: `rawbridge::open(path)?.spectra()`. See [crates/rawbridge/README.md](crates/rawbridge/README.md).
- **Python:** the same spectra as numpy arrays, `rawbridge.open(path)`. Built from [python/](python/README.md); not on PyPI yet.
- **Command line:** the `rawbridge` binary runs msconvert as `rawbridge convert`, with pwiz's command line, help text, exit codes and output. A binary literally named `msconvert` (same code path, so existing scripts call it unchanged) is built with the off-by-default cargo feature `msconvert-bin`. No .NET runtime, vendor DLL, Wine or Docker is needed to convert.

Output is checked cell by cell against the pwiz oracle (`parity/`). Every known difference, and every mode that fails closed instead of writing unverified output, is listed in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).

## Install

Prebuilt binaries for Linux x86_64, Windows x86_64 and macOS (Apple silicon and Intel) are on the
[releases page](https://github.com/pgarrett-scripps/rawbridge/releases) from v0.1.0 on.

## Build

Rust 1.97 or newer.

```sh
cargo build --release --locked -p rawbridge-cli
./target/release/rawbridge convert --help
./target/release/rawbridge info sample.raw      # detected format and spectrum count

# Optional drop-in binary named msconvert (identical output to `rawbridge convert`)
cargo build --release --locked -p rawbridge-cli --features msconvert-bin
./target/release/msconvert --help
```

On Windows the binary is `.\target\release\rawbridge.exe`. Building needs crates.io access once; conversion runs offline.

### Features

The default build needs no CMake and no system library: everything is Rust except libzstd (bundled
C, built by `cc`, for zstd array writing and mzPeak's Parquet). mzMLb input and output and mz5
input are pure Rust ([hdf5-pure](https://crates.io/crates/hdf5-pure)). Two cargo features of
`rawbridge-cli` add C code; release binaries are built with both:

| feature | default | adds | without it |
|---|---|---|---|
| `hdf5-c-write` | off | mz5 output (`--mz5`), and mzMLb output that pwiz can read: both written by the HDF5 C library in the HDF5 1.8 format. Builds HDF5 from source: needs a C compiler and CMake. | `--mz5` stops with an error naming the feature; `--mzMLb` is written by hdf5-pure in the HDF5 1.10 format, which pwiz 3.0 (HDF5 1.8) cannot read (a note on stderr says so). |
| `pwiz-zlib-bytes` | off | C zlib for every zlib stream, so compressed arrays are byte-identical to pwiz's. | zlib-rs: decoded values are identical; compressed bytes and `encodedLength` can differ from pwiz. |
| `msconvert-bin` | off | a second binary named `msconvert` | |

In short: the default build gives an HDF5 1.10 mzMLb (h5py, mzdata and any HDF5 1.10+ reader
read it; pwiz cannot); the release binaries give pwiz-readable mzMLb and mz5. Reading mzMLb and
mz5 is pure Rust in every build ([docs/differences/hdf5.md](docs/differences/hdf5.md)).

```sh
# What the release binaries are (and what the parity harness uses)
cargo build --release --locked -p rawbridge-cli --features hdf5-c-write,pwiz-zlib-bytes,msconvert-bin
```

The `rawbridge` library's default features build no C at all (zstd arrays are read with ruzstd).
Its own features are listed in [crates/rawbridge/README.md](crates/rawbridge/README.md).

## Usage

The options of `rawbridge convert` are pwiz's (`rawbridge convert --help`, `--help-filter NAME`, `--show-examples`). The return value is the number of failed files.

```sh
# Thermo RAW to mzML (default format), 32-bit, zlib
rawbridge convert sample.raw --32 --zlib -o out

# Centroid (local maximum), keep MS2 only, write MGF
rawbridge convert sample.raw --filter "peakPicking true 1-" --filter "msLevel 2" --mgf -o out

# Several inputs from a file list, gzipped mzML
rawbridge convert -f files.txt --gzip -o out

# pwiz config file (optionName=value)
rawbridge convert sample.d -c options.txt
```

Writers: mzML (indexed or `--noindex`), mzXML, MGF, MS1/CMS1, MS2/CMS2, pwiz text, mz5 and mzMLb, with zlib, zstd, numpress, truncation and delta/linear prediction as in pwiz. Spectrum and chromatogram filters are ported one module per pwiz filter (`crates/filters`, rawbridge-filters).

`--filter "peakPicking vendor ..."` returns the centroids the instrument software stored in the file
(Thermo FT scans, Bruker TDF/TSF, Shimadzu Q-TOF, Agilent TOF/Q-TOF), equal to msconvert's. No vendor
algorithm is run: where the file stores none (Thermo ion-trap profiles, Waters, SCIEX, Bruker BAF),
the local maximum picker runs, with one warning on stderr and under its own name in the output.
`peakPicking true` always runs the local maximum picker. See
[docs/DIFFERENCES.md](docs/DIFFERENCES.md#vendor-peak-picking).

## Extras (not in pwiz)

These go beyond pwiz msconvert 3.0.26121. Defaults and every pwiz flag are unchanged; an extra
is only active when asked for by name.

### `--threads N`: parallel reading

Worker threads that read, decode and filter spectra ahead of the writer, which
consumes them strictly in index order, so the output is byte-identical for every `N`
(pwiz `SpectrumWorkerThreads`, with at most `4 * N` spectra buffered). Default: `$AJS_CPU` if
set, else the available cores. `--threads 1` or `--singleThreaded` runs on one thread. Runs
whose filters need neighbouring spectra or shared state (`precursorRecalculation`,
`mzRefiner`, `lockmassRefiner`, `precursorRefine`, `sortByScanTime`, `scanSumming`,
`demultiplex`, `turbocharger`, `diaUmpire`) stay on one thread. The option is removed before
pwiz's option parsing, so it is not recorded in the output's command-line parameters.

### `peakPicking gaussian`: fitted peak picker

`--filter "peakPicking gaussian [snr=<x>] [valley=<x>] [intensity=area|apex] [msLevel=<ms_levels>]"`
gives fitted m/z values, with optional area intensities and noise floor. Not the default: on held-out
runs it gained 1.25% PSMs on profile-only Q Exactive data, 0.2% on SCIEX TripleTOF 6600 at 20 ppm and
0.3% to 1.5% on Waters Synapt XS (exploratory) ([which picker to use](docs/differences/filters-peakpicking.md#which-picker-to-use-round-2-benchmark-2026-12-24)).

### `--mzPeak`: mzPeak output (experimental)

| Extra | What it does | Status |
| --- | --- | --- |
| `--mzPeak` | Writes [mzPeak](https://github.com/HUPO-PSI/mzPeak-specification), the HUPO-PSI columnar format (Parquet tables in a ZIP), extension `.mzpeak`. `rawbridge convert x.mzpeak` reads it back. | **Experimental**, mzPeak specification 0.9 Draft 6 (commit `c376de7`) |

mzPeak notes: precision follows `--32`/`--64`/`--mz32`/`--inten64` (64-bit m/z, 32-bit intensity
by default); zlib, numpress and `--gzip` do not apply. The extra option matches only its exact name,
so pwiz's option abbreviations behave as before. mzML converted to mzPeak and back is equal at
parity tier A (strict `msdiff`); what is not kept, the reader's limits and size and speed against
mzML are in [docs/differences/mzpeak.md](docs/differences/mzpeak.md).

```sh
# Thermo RAW to mzPeak (experimental)
rawbridge convert sample.raw --mzPeak -o out
```

### `--report <PATH>`: JSON run report

```sh
rawbridge convert sample.raw --filter "peakPicking true 1-" -o out --report run.json
rawbridge convert -f files.txt -o out --report - --report-hash   # report on stdout, with input SHA-256
```

Writes one JSON document per invocation to `PATH` (`-` is stdout, after msconvert's own status lines; not allowed with `-o -`, where stdout carries the converted data). Format: [docs/report.schema.json](docs/report.schema.json) (`"schema": "msconvert-report/1"`). Per input file it records:

- the input path, size, SHA-256 (only with `--report-hash`, since hashing a large file takes time), the reader that identified it and the vendor, the file format CV term, and the instrument model and serial number when the file has them;
- the output paths and their sizes;
- `status` (`ok`, `error`, or `skipped` when an earlier user error aborted the run), the error text exactly as msconvert prints it, and the file's share of the exit code;
- wall time and peak resident set size (Linux: per file, through `/proc/self/clear_refs`; macOS and other Unix: `getrusage`; Windows: `GetProcessMemoryInfo`; the last two are process peaks);
- spectrum counts by MS level, centroid and profile counts, the number of chromatograms, the retention time range in seconds, the m/z range, and whether ion mobility values are present, with their range;
- the filters applied and the warnings (every stderr line written while the file converted; on Windows only the console's own messages).

With `--merge` the file entries record how reading each input went, and the merged output is under `merged`. `totals` sums the files and gives msconvert's exit code.

The statistics come from the spectra the writer pulls (a pass-through spectrum list installed after the filters), so the data is read once. The MGF and MS2 writers read MS1 spectra and skip them, so those spectra are counted although the output file does not contain them. The report flags are removed from the command line before pwiz's parser sees it, so the output files, including the MS:1001885 command line in mzML, the console text and the exit code are the same as for the command without them; `crates/app/tests/report.rs` checks this on the mini parity cells. `--report` is not a pwiz option (pwiz 3.0.26121 has no option starting with `report`, so boost's prefix matching cannot take it either).

## Supported inputs

| Input | Reader |
| --- | --- |
| mzML, mzXML, MGF, MS1/MS2, mz5, mzMLb (and gzip) | `crates/formats` |
| mzPeak (extra, experimental: point layout without transforms) | `crates/formats` (feature `mzpeak`) |
| Thermo RAW | `crates/rawbridge-thermo` |
| Bruker TDF/TSF (timsTOF), miniTDF, BAF | `crates/rawbridge-bruker` (features `tdf`, `minitdf`, `baf`) |
| Agilent MassHunter `.d` | `crates/rawbridge-agilent` |
| Waters MassLynx `.raw` | `crates/rawbridge-waters` |
| SCIEX `.wiff` | `crates/rawbridge-sciex` |
| Shimadzu `.lcd` | `crates/rawbridge-shimadzu` |
| UIMF (PNNL ion mobility TOF) | `crates/rawbridge/src/adapters/uimf`, on the SQLite reader of `crates/rawbridge-bruker` |
| Mobilion `.mbi` | `crates/rawbridge/src/adapters/mobilion`, on `hdf5-pure` |

The vendor readers were imported from sage-plus-raw, sage-plus-tdf and the OpenReadout-derived sage-plus forks; [docs/rawbridge/IMPORT.md](docs/rawbridge/IMPORT.md) records where each came from.

Each vendor reader covers the acquisition modes verified against the oracle and fails with an error naming the mode otherwise. The per-reader lists are in [docs/DIFFERENCES.md](docs/DIFFERENCES.md#known-unsupported-fails-closed).

### Support by vendor and mode

Status: **reads and matches pwiz** (equal to the pwiz oracle at tier A or better), **fails closed** (an
error names the mode; no output), **unsupported** (no open decoder, or out of scope). Most tests skip when
their data is absent: pwiz corpus files and public datasets are fetched, not committed. The committed
exceptions are the timsTOF slices in `crates/rawbridge/tests/bruker_fixtures`. With
`RAWBRIDGE_REQUIRE_FIXTURES=1` a missing file fails its test instead, naming the path
(`tests/support/require_fixtures.rs`); the maintainers' local gate sets it, CI does not. Tests marked
`#[ignore]` need `--ignored` and already fail when their data is missing.

| Vendor | Mode | Status | Test or fixture |
| --- | --- | --- | --- |
| Thermo FT, Bruker TDF/TSF, Shimadzu Q-TOF, Agilent TOF/Q-TOF | `peakPicking vendor` | returns the stored centroids, matches pwiz | `parity/fixtures.toml` (cells `peakPicking-vendor*`), `crates/app/tests/stored_centroids.rs` |
| all others | `peakPicking vendor` | no stored centroids: runs local maximum, one warning on stderr; output differs from pwiz by design | `crates/app/tests/peak_picking_vendor.rs`, `crates/app/tests/stored_centroids.rs` |
| Thermo | Orbitrap and ion-trap DDA (HCD, CID, ETD), MSX, SPS-MS3, turbo and rapid ion trap | reads and matches pwiz | `crates/rawbridge/tests/thermo_pwiz_fixtures.rs`, `crates/rawbridge/tests/thermo_public_data.rs`, `parity/fixtures.toml` |
| Thermo | DIA (Fusion Lumos; Orbitrap Astral with FAIMS) | reads and matches pwiz | `parity/fixtures.toml` (`local-thermo-lumos-dia`, `local-thermo-astral-dia`) |
| Thermo | EThcD, ETciD | reads and matches pwiz | `crates/rawbridge/tests/thermo_public_data.rs`, `crates/rawbridge-thermo/tests/ethcd_shared_precursor.rs` |
| Thermo | SIM chromatograms (positive and negative), `--simAsSpectra`, MS3 without SPS (RAW 64, 66), FAIMS DDA (with `r` and `sa`), wideband activation (`d w`, `r d w`), source CID (`sid=`), lock mass (`lock`), msx full MS1 | reads and matches pwiz | `crates/rawbridge/tests/thermo_pwiz_fixtures.rs`, `crates/rawbridge/tests/thermo_public_data.rs` |
| Thermo | non-MS controllers: `Pump Pressure` and `CAD` chromatograms, PDA absorption spectra and `PDA` chromatogram | reads and matches pwiz | `crates/rawbridge/tests/thermo_public_data.rs`, `parity/fixtures.toml` (`local-thermo-qehf-dda`, `local-thermo-lumos-dda`) |
| Thermo | TSQ SRM chromatograms and `--srmAsSpectra` on TSQ Altis, Altis Plus and Quantiva (RAW 66), TSQ Vantage (RAW 63, 64, 66), TSQ Quantum Ultra (RAW 64) and TSQ Quantum (RAW 63), positive; UVPD, proton transfer; FAIMS with turbo ion trap | reads and matches pwiz | `crates/rawbridge/tests/thermo_public_data.rs` (`pxd072595_*`, `pxd020246_*`, `tsq_altis_plus_*`, `uvpd_*`, `msv000098360_*`, ignored) |
| Thermo | CRM/Q1/Q3 and non-SRM TSQ flat-peak data, neutral loss and parent scans, MSn without SPS on RAW 65 | fails closed | `crates/rawbridge/src/adapters/thermo/raw.rs` (`flat_peak_scans_fail_closed`); other checks in `raw.rs`, no test |
| Thermo | SRM on other instruments, writer versions or in negative polarity, RAW 57 to 63 from other models, rare filter token combinations, unknown LC devices | reads, with a warning | `crates/rawbridge/tests/thermo_public_data.rs` (`an_unknown_lc_device_does_not_refuse_the_run`, `srm_of_another_model_is_read_with_a_warning`, ignored) |
| Bruker TDF | ddaPASEF (timsTOF Pro 2, HT, Ultra, SCP), per scan and combined, empty frames | reads and matches pwiz | `crates/rawbridge/tests/bruker_reference.rs`, `crates/rawbridge/tests/bruker_public_slices.rs`, `parity/fixtures.toml` (`local-bruker-ht-ddapasef`) |
| Bruker TDF | MS/MS (MsMsType 2, ThyroglobMRM) | reads and matches pwiz | `crates/rawbridge/tests/bruker_reference.rs` |
| Bruker TDF | prm-PASEF (MsMsType 10), Synchro-PASEF (whole diaPASEF frames), per scan and combined | reads and matches pwiz | `crates/rawbridge/tests/bruker_public_slices.rs` (PXD036594, PXD037766, committed) |
| Bruker TDF | `sortAndJitter` with `--combineIonMobilitySpectra`, overlapping isolation windows, MS/MS frames without isolation rows | reads and matches pwiz | `crates/rawbridge/tests/bruker_reference.rs`, `crates/rawbridge/tests/bruker_public_slices.rs` (edited slices, local) |
| Bruker TDF | diaPASEF | reads and matches pwiz | `parity/fixtures.toml` (`pwiz-bruker-diapasef`) |
| Bruker TSF | profile and line spectra (LC, MALDI) | reads and matches pwiz | `crates/rawbridge/tests/bruker_reference.rs` |
| Bruker TDF | schema major version above 3, MsMsType other than 0/2/8/9/10 | fails closed, as the SDK does | `crates/rawbridge/tests/bruker_public_slices.rs` (`schema_4_fails_as_the_sdk_does`); `tims.rs` (`schema_versions`) |
| Bruker TDF | prm-PASEF and whole diaPASEF frames (Synchro-PASEF, `--passEntireDiaPasefFrame`, including on ordinary diaPASEF) on an instrument, writer, polarity or scan mode other than the verified run (timsTOF Pro 2.0.18.0; impacTEM-pt 3.0.21) | reads, with a warning | `crates/rawbridge/tests/bruker_public_slices.rs` (`unverified_runs_are_read_with_a_warning_and_oversized_ones_refused`) |
| Bruker BAF | apex FT-ICR profile MS1 | reads and matches pwiz | `crates/rawbridge/tests/bruker_baf_reference.rs` |
| Bruker BAF | maXis, impact, compact, micrOTOF-Q and solariX, and timsTOF Pro runs stored as BAF, with the writer versions and polarities of the table in [reader-bruker-baf](docs/differences/reader-bruker-baf.md#metadata-gate) (99% of the public runs surveyed): MS1, CID MS/MS, broad-band CID, recalibrations, traces of chromatography-data.sqlite, BAF+U2 | reads and matches pwiz | `crates/rawbridge/tests/bruker_baf_public_data.rs` |
| Bruker BAF | Q-TOF and timsTOF runs of writer versions outside that table | reads with a warning when the file confirms the decoding, else fails closed ([checks and their limits](docs/differences/reader-bruker-baf.md#writers-that-are-not-listed-2026-12-24)) | `crates/rawbridge/tests/bruker_baf_public_data.rs`, unit tests in `crates/rawbridge/src/adapters/bruker_baf/self_check.rs` |
| Bruker BAF | other FT-ICR writer and instrument pairs, amaZon, MS3, packed-profile markers and polarities outside the fixture that verified them (listed writers) | fails closed | unit tests in `crates/rawbridge/src/adapters/bruker_baf/baf.rs` (polarity, marker and empty-spectrum gates); other checks in that file, no test |
| Bruker | YEP, FID, U2 alone | unsupported | `crates/rawbridge/tests/bruker_baf_reference.rs`, `crates/rawbridge/src/adapters/bruker_baf/mod.rs` (unit tests) |
| Waters | MSe, DDA, MRM (2-byte and 4-byte values), files with lock mass scans, profile and centroid | reads and matches pwiz | `crates/rawbridge/tests/waters_reference.rs` |
| Waters | public Xevo G2-S (PXD026505) and G2-XS (PXD084819) layouts | matched pwiz once by hand (docs/differences/reader-waters.md); no full-file test | `crates/rawbridge/src/adapters/waters/raw.rs` (unit tests on the layout constants) |
| Waters | HDMSe, HDMS (public MSV000102379), HDDDA, HDMRM, SONAR, `--combineIonMobilitySpectra` | reads and matches pwiz | `crates/rawbridge/tests/waters_reference.rs` |
| Waters | `--ignoreCalibrationScans` with a lock mass function | reads and matches pwiz (public PXD026505 and PXD084819 matched once by hand; `ignore_calibration_scans_drops_the_lock_mass_function` checks only the lock mass function is dropped) | `crates/rawbridge/tests/waters_reference.rs` (`public_ignore_calibration_scans_matches_pwiz`, ignored) |
| Waters | `peakPicking` on profile drift-bin (ion mobility) and SONAR spectra | runs the open local maximum picker, as pwiz does, with one warning; on HDMSe all 115,975 peaks equal pwiz's and only zero-intensity points differ | `crates/rawbridge/tests/waters_reference.rs` |
| Waters | `--ddaProcessing` (no ion mobility) | reads and matches pwiz (Xevo G2-XS peptide DDA, PXD084819: 1899 of 1899 spectra matched once by hand, not in a test) | `crates/rawbridge/tests/waters_reference.rs` |
| Waters | `--ddaProcessing` on ion-mobility DDA (HDDDA: drift-summed scans) | reads and matches pwiz (pwiz 3.0.26121 run on HDDDA_Short_noLM) | `crates/rawbridge/tests/waters_reference.rs` (`dda_processing_on_ion_mobility_dda`, local) |
| Waters | negative-ion SIR (one channel per function) and MS2 quadrupole functions (code 11), `--srmAsSpectra` on MRM | reads and matches pwiz (public MTBLS209 QC10, Xevo TQ, negative ion; `--srmAsSpectra` also on 160109_Mix1_calcurve_070, and HDMRM_Short_noLM, which has no MRM function, is unchanged) | `crates/rawbridge/tests/waters_reference.rs` (`public_xevo_tq_sir_mrm_ms2_pda`, `srm_as_spectra`, local) |
| Waters | `--ddaProcessing` on SONAR, HDMSe or MSe (pwiz fails too: "Incorrect acquisition type"), `--reportSonarBins` | fails closed | `crates/rawbridge/tests/waters_reference.rs` |
| Waters | `--filter lockmassRefiner` with a reference m/z on centroid, SONAR or MRM data or without a lock mass function | fails closed | `crates/rawbridge/tests/waters_reference.rs` (`unverified_lockmass_corrections_are_refused`, local) |
| Waters | positive-ion SIR and MS2 (code 11) functions, SIR functions with several masses, function types not seen in a real file, missing or cut trace and ion mobility side files | reads and matches pwiz 3.0.26121 on changed copies of fixtures; no such public run was found | `crates/rawbridge/tests/waters_reference.rs` (`readable_runs`, local) |
| SCIEX | unscheduled positive MRM (QTRAP), `--srmAsSpectra` | reads and matches pwiz | `crates/rawbridge/tests/sciex_reference.rs` |
| SCIEX | scheduled MRM (sMRM, QTRAP 6500+, public MTBLS6084) | reads and matches pwiz (TIC, BPC, every SRM chromatogram) | `crates/rawbridge/tests/sciex_scheduled_mrm.rs` |
| SCIEX | positive SWATH (ZenoTOF 7600) | reads and matches pwiz (three oracle slices) | `crates/rawbridge/tests/sciex_swath.rs` |
| SCIEX | IDA/DDA TOF, positive and negative (TripleTOF 5600, 5600+ and 6600, ZenoTOF 7600; public PXD028735, PXD069939, PXD070374, MTBLS11360) | reads and matches pwiz (oracle slices); no precursor charge, as pwiz | `crates/rawbridge/tests/sciex_dda.rs` |
| SCIEX | negative MRM (QTRAP 5500, 6500), polarity switching with scheduled MRM (QTRAP 6500), scheduled MRM without stored windows (QTRAP 4500, 6500+, Triple Quad 7500), MRM-triggered EPI (QTRAP 5500, 6500+), EMS and ER surveys with EPI (4000 QTRAP, PXD001824), precursor ion and neutral loss scans in either polarity, over one or several periods (QTRAP 5500, MTBLS143), files of several methods with Q1 and product ion scans (QTRAP 5500), negative SWATH (MTBLS851), Analyst TF SWATH with rolling CE (PXD066161) | reads and matches pwiz | `crates/rawbridge/tests/sciex_round2.rs` |
| SCIEX | precursor ion and neutral loss scans, negative (QTRAP 5500, public MTBLS143, 64 runs) | reads and matches pwiz | `crates/rawbridge/tests/sciex_round2.rs` (`precursor_ion_and_neutral_loss_scans`) |
| SCIEX | `--srmAsSpectra` on negative MRM, on several MRM experiments (so polarity switching) or on MRM-triggered EPI; DynaMRM; other methods with ER or EMS scans; Q3 and SIM scans; several periods of other scan types | fails closed | `crates/rawbridge/tests/sciex_round2.rs` (`polarity_switching_srm_as_spectra_fails_closed`); other modes: checks in `crates/rawbridge/src/adapters/sciex/`, untested |
| SCIEX | TOF product ion scans of fixed precursors (TripleTOF 6600, public PXD002537), IDA/DDA on the QSTAR Elite (PXD001561), MRM with the scans in the `.wiff` itself (QTRAP 5500, MTBLS664) | reads and matches pwiz | `crates/rawbridge/tests/sciex_round2.rs` |
| SCIEX | any instrument name, unusual or missing metadata, one bad sample among several (edited copies of public files) | reads and matches pwiz, or reads with a warning | `crates/rawbridge/tests/sciex_round2.rs` (`edited_files_match_msconvert`) |
| SCIEX | `.wiff2` | unsupported (encrypted) | `crates/rawbridge/tests/sciex_reference.rs` |
| Agilent | QQQ scan, product ion, neutral loss, MRM (6410) | reads and matches pwiz | `crates/rawbridge/tests/agilent_reference.rs` |
| Agilent | TOF centroids with DAD (G6220A), TOF profile (G6230B) | reads and matches pwiz | `crates/rawbridge/tests/agilent_reference.rs`, `crates/rawbridge/tests/agilent_public_data.rs` |
| Agilent | Q-TOF DDA, profile and centroid (G6549A, 6550) | reads and matches pwiz | `crates/rawbridge/tests/agilent_qtof.rs`, `crates/rawbridge/tests/agilent_public_data.rs` |
| Agilent | Q-TOF All Ions and DDA with DAD and pump signals (6546), Targeted MS/MS (6545) | reads and matches pwiz | `crates/rawbridge/tests/agilent_public_data.rs` (`mtbls8088_*`, `mtbls1334_qtof_targeted_msms`) |
| Agilent | ion mobility (6560): drift scans and combined frames, all-ions frames | reads and matches pwiz | `crates/rawbridge/tests/agilent_ims.rs`, `crates/rawbridge/tests/agilent_public_data.rs` (`mtbls427_6560_*`) |
| Agilent | GC single quadrupole, full scans and SIM; SIM and MRM on triple quadrupoles up to the 6495D | reads and matches pwiz | `crates/rawbridge/tests/agilent_public_data.rs` |
| Agilent | SIM of both polarities or together with MRM; ion traps; directories without MSPeak.bin and MSProfile.bin data | fails closed | `crates/rawbridge/tests/agilent_reference.rs`, `crates/rawbridge/tests/agilent_public_data.rs` |
| Agilent | ion mobility frame modes other than a single trap, or demultiplexed in real time | fails closed | `crates/rawbridge/tests/agilent_ims.rs` (`ims_unverified_options_fail_closed`, `ims_frame_size_and_energy_ramp_fail_closed`) |
| Agilent | ion mobility, All Ions, Targeted MS/MS and profile-only runs of a model, writer or polarity that was not compared | reads, with a warning ([list](docs/differences/reader-agilent.md#modes-that-fail-closed)) | `crates/rawbridge/tests/agilent_public_data.rs` (`another_model_and_writer_is_read_with_a_warning`) |
| Agilent | LC module signals of an unknown kind, unit or scale | left out with a warning, spectra read | `crates/rawbridge/src/adapters/agilent/data.rs` (`unknown_detector_signal_kind_is_left_out`) |
| Shimadzu | LCMS-9030 Q-TOF MS1 | reads and matches pwiz | `crates/rawbridge/tests/shimadzu_reference.rs` |
| Shimadzu | LCMS-9030 DDA MS/MS, positive and negative, profile or centroid only (ten public runs) | reads and matches pwiz, precursor charges included, except no TIC chromatogram (warning) | `crates/rawbridge/tests/shimadzu_dda.rs` |
| Shimadzu | single quadrupole (LCMS-2020, public MTBLS1960) | reads and matches pwiz, except no TIC chromatogram (warning) | `crates/rawbridge/tests/shimadzu_round2.rs` |
| Shimadzu | triple-quadrupole SRM chromatograms (LCMS-8040/8050/8060, both polarities; pwiz fixture and 15 public files) | reads and matches pwiz, with the smoothing its SDK applies; a TIC is also written where pwiz writes none | `crates/rawbridge/tests/shimadzu_round2.rs` (`srm_*`) |
| Shimadzu | IT-TOF, GC-MS, PDA only | fails closed | none (no-`QTFL RawData`, no-`Mass Raw Data`, no-`TLM Raw Data` check in `crates/rawbridge-shimadzu/src/lcd.rs`) |
| Shimadzu | triple-quadrupole full, product ion, precursor ion and neutral loss scans, and SIM (both polarities; five public files) | reads and matches pwiz, except base peak and TIC of profiles (taken from the profile) and no TIC chromatogram (warning); vendor `peakPicking` uses the open picker | `crates/rawbridge/tests/shimadzu_scans.rs` |
| Shimadzu | SRM with `--srmAsSpectra` | fails closed | `crates/rawbridge/tests/shimadzu_reference.rs` (`srm_as_spectra_fails_closed`) |
| UIMF | ADC data: MS1, MS2, calibration and prescan frames, legacy and `Frame_Params` tables | reads and matches pwiz (public pwiz and PNNL files, and variants derived from them) | `crates/rawbridge/tests/uimf_public_data.rs` |
| UIMF | frame type 0 (pwiz fails too), no `Frame_Parameters` table, TDC or folded intensities, pressures in mTorr | fails closed | `crates/rawbridge/tests/uimf_public_data.rs` (frame type 0; the others untested) |
| Mobilion | positive polarity, MS1 and all-ions MS2 frames: drift scans, or combined frames with `--combineIonMobilitySpectra`; TIC (Agilent 6545/6546; two pwiz files, public PXD068773) | reads and matches pwiz | `crates/rawbridge/tests/mobilion_public_data.rs` |
| Mobilion | multiplexed frames | fails closed | `crates/rawbridge/src/adapters/mobilion/data.rs` |
| Mobilion | negative polarity, several collision energies per frame | reads, with a warning: no public file to compare | `crates/rawbridge/tests/mobilion_public_data.rs` (negative polarity), `crates/rawbridge/src/adapters/mobilion/data.rs` |

## Crates

Thirteen crates are published (docs/rawbridge/PUBLISH.md has the order). Use `rawbridge` or
`rawbridge-cli`; the support crates follow the pwiz code they port and may change between releases.

| Crate | Directory | What |
| --- | --- | --- |
| `rawbridge` | `crates/rawbridge` | the library: one spectra API over every reader; the msconvert vendor adapters are its internal module `adapters` |
| `rawbridge-cli` | `crates/app` | the `rawbridge` command line: msconvert command line (`cli`), conversion driver (`convert`), `--report` (`report`) |
| `rawbridge-msdata` | `crates/msdata` | the pwiz `MSData` model, reader/writer interfaces, binary array codecs |
| `rawbridge-cv` | `crates/cv` | PSI-MS, UO and UNIMOD controlled-vocabulary terms (CC BY 4.0 data) |
| `rawbridge-formats` | `crates/formats` | mzML, MGF, MS1/MS2, mzXML, text, mzMLb/mz5, mzPeak; one feature per format |
| `rawbridge-filters` | `crates/filters` | the `--filter` engine and peak pickers |
| `rawbridge-core`, `-thermo`, `-bruker`, `-waters`, `-sciex`, `-agilent`, `-shimadzu` | `crates/rawbridge-*` | standalone vendor decoders, usable without the msconvert layer |

Not published: `crates/diff` (msdiff port), `crates/cli-contract` (the msconvert command line with a
stub engine, for the oracle contract tests) and `crates/rawbridge-robustness` (mutation tests).

## Tests and parity

```sh
cargo test --workspace --locked
cargo test --locked -p rawbridge-cli --test mini_parity
```

The mini parity test converts small pwiz inputs and compares them with cached oracle output. The full matrix runs through `parity/parity` against the pwiz docker image; see [parity/README.md](parity/README.md). Fuzz targets for the filter parser, the open-format readers and the vendor readers are in `fuzz/` (`cargo fuzz run filters`, `open_formats`, `vendor_decoders`, `vendor_files`).

Project layout and work units: [docs/CLONE-PLAN.md](docs/CLONE-PLAN.md) and [docs/clone/WORKBOARD.md](docs/clone/WORKBOARD.md). The earlier `msconvert-rs` prototype CLI was retired on 2026-12-16; see [docs/clone/RETIREMENT.md](docs/clone/RETIREMENT.md) for what it did and which of its features may return.

## Trademarks

Thermo Fisher Scientific, Bruker, SCIEX, Agilent, Waters, Shimadzu and the names of their instruments and file formats are trademarks of their owners. They are used here only to say which files this software reads. rawbridge is not affiliated with or endorsed by any of these companies, or by the ProteoWizard project.

## Licensing

Apache-2.0. Ported pwiz code and third-party code are listed in [NOTICE](NOTICE). Dependencies keep their own licences.
