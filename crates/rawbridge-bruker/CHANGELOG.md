# Changelog

All notable changes to this crate. It merges two crates that kept their own changelogs; their
histories follow, unchanged, below the merge.

## [Unreleased]

- `TdfReader::precursor_spectra`: the MS2 spectra of a ddaPASEF run merged per precursor, in TOF indices and stored
  counts, with the 1/K0 of every peak.
- `FrameInfo::ms_level` gives 2 for MS/MS frames without PASEF (`MsMsType` 2). They were unknown.
- The defaults of `MetadataLimits::max_rows`, `max_materialized_bytes` and `query_timeout` grow with the size of the
  file. Imaging runs of more than about 1.05 million frames (TSF) or 710,000 (TDF) could not be opened.
- `#[non_exhaustive]` on `PrecursorMerging`, `PrecursorSpectrum`, `Limits`, `MetadataLimits`, `MzCalibration`, `Frame`,
  `DecodeBuffers`, `DiaFrameMsMsInfo`, `DiaFrameMsMsWindowGroup`, `MiniTdfPrecursor`, `MiniTdfSpectrum` and the BAF
  `DriftSettings`. `MzCalibration`, `DiaFrameMsMsInfo` and `DiaFrameMsMsWindowGroup` now have a `Default`.
- BAF: `BafDataset` gives broad-band CID spectra (scan mode 5) as MS2, with the scan range as isolation window, the
  collision energy and the activation. They were MS1 without any of these.
- BAF: a trailer index entry that leads to no record is an error when the file is opened. It was skipped, so its spectrum
  or its data were missing without a word. The `rawbridge` crate already refused such files.
- BAF: a calibration whose residual polynomial has a range that is not finite is an error. NaN for both ends stopped the
  program, and NaN for one gave wrong m/z.
- BAF: no isolation window where the file records no width (`Quadrupole_IsolationResolution_Act` 0 or missing, as on
  solariX); it was the precursor m/z ± 1. A calibration that gives a sample no finite m/z is an error, not NaN.
- BAF: `BafDataset::find_spectrum` returns `Ok(None)` for a scan number that is not there (it was an error), and all readers of
  `BafDataset` take `&self`, so threads can share one.
- BAF: `BafDataset` gives no TIC and no base peak intensity where the stored statistics are of no line. They were -1 for a
  spectrum without data, and 0 for a profile in which the instrument software found no line.
- BAF: an intensity or a precursor m/z that is not a finite number is an error, in `rawbridge convert` too: NaN was passed
  on. So is a summary statistic for `rawbridge convert`; `BafDataset` then ignores the summary table, with a warning. A
  collision energy, isolation width or scan range that is not finite is left out.

## [0.1.0] - 2026-12-28

- `Reader`, `TdfReader`, `TsfReader` and `BafDataset` have the methods every rawbridge reader has: `open`, `info` (a
  `RunInfo`: instrument, serial number, start time, software, acquisition type), `len`, `is_empty` and `warnings`.
  BAF: `BafDataset::open` takes a path (`BrukerBafReader` is gone) and `runs` lists the run.
- BAF: a spectrum whose segment has another delay than the first spectrum's is read (it was refused): its own delay, with
  the other constants of its calibration or of `Calibrator.ami`, as msconvert has it (MSV000095122). Still refused for the
  other polarity, and with a calibration per spectrum or a `calibration.sqlite`.
- `tdf::MetadataDatabase` can visit a table row by row and read one row by its rowid (hidden from the docs, for
  rawbridge's UIMF reader). Existing functions are unchanged.
- Merge `rawbridge-bruker-tdf` and `rawbridge-bruker-baf` into this crate, which until now only
  re-exported them. The TDF/TSF/miniTDF decoder is the module `rawbridge_bruker::tdf` (feature
  `tdf`, default; `minitdf` implies `tdf`) and the BAF decoder the module `rawbridge_bruker::baf`
  (feature `baf`, default); so
  `rawbridge_bruker_tdf::X` is now `rawbridge_bruker::tdf::X` and `rawbridge_bruker_baf::X` is
  `rawbridge_bruker::baf::X` (the BAF parser modules are `rawbridge_bruker::baf::baf::*`).
  Dependencies one side alone uses are optional behind its feature. The package licence is
  `Apache-2.0 AND MIT`, which covers both halves (the TDF code was `Apache-2.0 AND MIT`, the BAF
  code `MIT OR Apache-2.0`); every notice of both is kept (`NOTICE.md`, `NOTICE-OPENREADOUT`,
  `LICENSE*`).
- Add format detection: `detect(path)` names what a `.d` directory holds (`Format::Tdf`, `Tsf`,
  `Baf`) from its `analysis.tdf`, `analysis.tsf` or `analysis.baf`, and `open(path)` opens the
  matching reader (`Reader::Tdf`, `Tsf`, `Baf`). A path holding none of them, or a format whose
  feature is off, is an `Error`, not a guess.

### TDF/TSF/miniTDF (formerly rawbridge-bruker-tdf)

- Breaking (behaviour): a recalibrated acquisition is read with its recalibration. `mz_model` and
  `mobility_model` of `TdfReader`, and `mz_model` of `TsfReader`, use the calibration state of
  `calibration.sqlite` that Bruker's library applies; before, the file was ignored and the
  calibration of the acquisition used without a warning (`sage-plus-tdf` 0.3.0 and older do the
  same). A state that cannot be applied, or a `calibration.sqlite` with a journal, makes `open`
  fail. `mz_calibrations` and `tims_calibrations` still return the rows of the acquisition. New:
  `CalibrationState`, `TdfReader::calibration_state`, `TsfReader::calibration_state`.
- Add `TdfReader::recalibrated_mz` and `TsfReader::recalibrated_mz`: a m/z recorded in the metadata
  (`Precursors`, `PasefFrameMsMsInfo`, `FrameMsMsInfo`) stays in the calibration of the acquisition,
  as Bruker's library leaves it; these move it to the calibration of the frame's peaks.
- Breaking (behaviour): `linear_mz_scale` and `linear_mobility_scale` return an error when a
  calibration state applies, because they do not know it. Use `mz_model` and `mobility_model`.
- `MobilityModel::one_over_k0` equals Bruker's library bit for bit, and accepts rows with negative
  voltages (timsTOF HT, negative mode), for which it returned negative values.
- m/z ModelType 2 follows Bruker's library within 1 Th outside the calibrated range too (up to
  0.05 ppm off before). A correction above 0.8 Th is refused.

- Read `analysis.tdf` and `analysis.tsf` with the crate's own read-only SQLite file reader (`src/sqlite.rs`, `src/sql_ddl.rs`) instead of `turso_core`, which drops 173 crates from the dependency tree (185 to 12 lines of `cargo tree -e normal`). Tables, `WITHOUT ROWID` tables and views of the form `SELECT * FROM table` are read whole, as `SELECT *` returns them: rowid order, `INTEGER PRIMARY KEY` as the rowid, `DEFAULT` values for rows older than an `ALTER TABLE ADD COLUMN`, REAL columns returning stored integers as REAL. Bruker's `Properties` view is computed in code, recognised by its exact definition, with SQLite's row order. On 14 files (the test fixtures and five real timsTOF acquisitions up to 114 MB) every table returns the same 6,731,362 rows as turso did, and every table and the `Properties` view of three fixtures and three real acquisitions equal python3's sqlite3 value for value. Text that is not valid UTF-8 is now `ErrorKind::CorruptData` instead of being replaced.
- Breaking (Rust): `Error::DatabaseSource`, which held a `turso_core` error, is removed; nothing produces it any more. A `match` on `Error` drops that arm.
- Breaking (Rust): `MetadataLimits` gains `max_pages_read`, the b-tree and overflow pages one table read may load (default 16,777,216). A caller that builds `MetadataLimits` with a struct literal adds the field or ends the literal with `..Default::default()`.
- Breaking (behaviour): `MetadataLimits::max_vm_operations` is deprecated and ignored; it bounded the removed SQL engine. Use `max_pages_read`.
- Breaking (behaviour): `MetadataDatabase::table` returns `ErrorKind::Unsupported` for a view other than `SELECT * FROM table` and Bruker's `Properties`, since there is no SQL engine to evaluate it. `tables` and `has_table` still list such views.

### BAF (formerly rawbridge-bruker-baf)

- A `Calibrator.ami` whose lock mass was lost before the end of the run is read: the last spectra keep the last
  calibration, corrected for the detector temperature, as the vendor library does
  (`Recalibration::LockMassLost`).
- Retention times are ms * 0.001, not ms / 1000, as the vendor library has them: one in eight changes in the last bit.
- m/z just outside the range of the residual polynomial (kind 3) are iterated as the vendor library does; they were
  0.02 ppm off in the run where this was seen.
- FT-ICR calibrations with a quadratic term (type 5) are read (`FtCalibration::c1`), and an FT-ICR calibration in
  `Calibrator.ami` is applied (`PolarityCalibration::constants` is a `Calibration`).
- A state of `calibration.sqlite` whose reference value `C4` differs from `C2` by up to 1e-5 (relative) is read; the vendor
  library does not use `C4`.
- Packed profiles of the micrOTOF-Q (marker 0xBCA2): intensities were wrong, with no error, from the first step of about
  2000 counts or more between two samples to the end of the spectrum; such a step is stored as the value itself, not as a
  difference. A first sample other than 0 is read.
- `Calibrator.ami` is decoded instead of searched for the first calibration that looks like the spectra's. After a
  lock-mass calibration it holds one calibration per spectrum, of which only the first was used (up to 1.1 ppm off in
  MSV000083777); a calibration of another kind than the spectra's was ignored (110 ppm off in MSV000092553). Both gave no
  error. A file whose calibration cannot be used is now refused. New: `parse_calibrator`, `Recalibration`,
  `PolarityCalibration`; they replace `find_recalibration`. Payloads with one detector temperature (otofControl 3.2) are read.
- m/z of time-of-flight spectra equal the vendor library's to rounding: the quadratic is solved without cancellation (it
  was up to 4e-9, relative, off for a small Q), and K and Q of an acquisition are used as stored, not recomputed from the
  temperatures (up to 4e-8 off in a few spectra). Such an acquisition no longer needs `TOF_SwitchTempCompensation`.
- A recalibration in `calibration.sqlite` is applied, as pwiz applies it; it was ignored, which gave m/z several ppm off
  with no error. It takes precedence over `Calibrator.ami`. Without feature `tdf`, for a source that is not a local
  directory, or for an FT-ICR run, such a directory is refused.
- Breaking (behaviour): m/z are refused, not guessed, when the calibration's inputs are missing or
  unexpected: no `TOF_SwitchTempCompensation` (read as off before), a spectrum with another kind,
  time base or t0 than the first, or another delay in the cases named above (it got the first one's drift reference and recalibration),
  a recalibration without temperatures or header reference whose K is not the first spectrum's
  (scaled with the segments' gradients or a ratio of stored K before), and a `Calibrator.ami` that is there but cannot be read. A precursor
  list that does not fill its record (read as MS1) and a centroid block without a position or
  intensity array (read shifted) are corrupt data. `Mode_ScanBegin`/`Mode_ScanEnd` of a scan type
  no segment list has are given only when all lists agree.
- Forked from OpenReadout `v0.5.0` (`f529b57`): the `baf` module of `openreadout-bruker-tims` and
  the parts of `openreadout-core` it uses, with their history. `BafDataset` offers OpenReadout's `Dataset` methods as inherent methods (`read_plane` dropped;
  `visit_scan_headers` passes a `Spectrum` header), `FileInfo::format` is the format id.
- The header string table keeps every slot: a slot whose offset is 0 is an empty string, not
  the end of the table. The apex-Qe file `CsI_Pos_0_G1_000003.d` (pwiz test data) now reports
  its acquisition software (`Apex Control`), version, method and sample name, as msconvert
  does; before, only the source path and instrument were read.
- FT-ICR spectra get a scan window. When a spectrum's segment has no `Mode_ScanBegin`/
  `Mode_ScanEnd`, `scan_window_mz` comes from the `MW_low`/`MW_high` acquisition variables (the
  spectrum's own, then its segment list's), as stored. The apex-Qe file `CsI_Pos_0_G1_000003.d`
  now has 346.508-2000.0 (Bruker's BAF2SQL reports 347.0-2000.0); before, it had none.
  TOF files are unchanged.
- Decode the 0xBCA2 packed profile (`decode_golomb`, `GOLOMB_MARKER`; micrOTOFcontrol 3.0):
  exponential-Golomb deltas of order 5 after a first byte of 0. `decode_packed` hands that marker
  to it. A sample count above what the bit stream can hold (1 + (8 · bytes − 8) / 6) is corrupt
  and refused before the output is allocated.

## History of rawbridge-bruker-tdf (sage-plus-tdf), before the merge

### 0.3.0, 2026-12-16

- Add `TdfReader::read_frame_allow_truncation` and `FrameTruncation`, an opt-in read of a frame that a truncated `analysis.tdf_bin` cut off. An LZF frame whose header claims bytes past the end of the file is decoded up to the first scan whose bytes are not all there, and the call returns the scans and peaks it read against those the frame declares, plus the declared and available byte counts. Every scan it keeps is checked as in a whole frame, and `Frames.NumPeaks` becomes an upper bound. A whole frame reads exactly as `read_frame_into_buffers` reads it and reports no truncation; a truncated Zstandard frame cannot be decoded in part and is still an error. `read_frame` and every other method still reject a truncated frame as corrupt data, so a cut-off acquisition never gives partial data unless the caller asks for it. ProteoWizard's `Hela_QC_PASEF_Slot1-first-6-frames.d` test acquisition is cut 150,144 bytes into frame 6, which declares 1,697,220; the new call keeps 312 of its 985 scans and 20,486 of its 298,424 peaks, and an environment-gated test pins those counts. The fuzz harness runs the prefix decoder too.
- Add TSF profile spectra: `TsfReader::read_profile_spectrum`, `read_profile_spectrum_into_buffers` and `has_profile_spectra`, and `ProfileSpectrum`. A profile spectrum is the rest of the frame's block after the line spectrum, one Zstandard frame that decodes to `DigitizerNumSamples` four-byte intensities in four byte planes, the layout of TDF Zstandard frames. The reader returns the nonzero samples only, as TOF indices and intensities, instead of about 1.6 MB of dense samples per spectrum. A block past the end of the file, a decoded length other than `DigitizerNumSamples` times four, and a run without `HasProfileSpectra` = 1 are errors; the decode stays under `Limits::max_decompressed_bytes`. On ProteoWizard's `timsTOF_autoMSMS_Urine_50s_neg.d` (50 spectra) and MALDI `20percLaser_100fold_1_0_H6_MS.d` (1 spectrum), the counts and summed intensities equal the nonzero points of msconvert's profile mzML, 199,432 points summing to 6,517,474 and 117,464 summing to 4,215,855, and each spectrum's maximum equals `Frames.MaxIntensity`; an environment-gated test (`SAGE_PLUS_PWIZ_BRUKER`) pins them. The fuzz harness runs the profile decoder. Nothing existing changed.
- Update parquet to 60.2.0 (RUSTSEC-2026-0595), serde_json to 1.0.157 (RUSTSEC-2026-0649, -0650, -0659), and the yanked serde, serde_core, serde_derive 1.0.229 and pin-project-lite 0.2.17, in `Cargo.lock` only. Every raw frame and spectrum digest of seven acquisitions (TDF DDA and DIA, TSF, MALDI TSF, miniTDF) is byte-identical before and after. `deny.toml` ignores RUSTSEC-2026-0543, chrono unmaintained, which has no fixed release and lists no vulnerability; turso_core and parquet require chrono, and the entry says to remove it when they drop it.
- Add `scripts/local-gate.sh`, one command that runs every CI check a single Linux machine can run and reports which of the ten CI jobs it covered. It covers `fmt` (both workspaces), `clippy` (all features and default features), `test (ubuntu-latest)` (the pure-Rust run with the C compiler disabled, then all features), `msrv`, `docs`, `deny` and `package` in full, and compiles the `fuzz/` workspace, which is the part of `fuzz-smoke` that does not need cargo-fuzz. `test (macos-latest)`, `test (windows-latest)` and the libFuzzer runs have no local substitute, and the script says so instead of being silent. `CONTRIBUTING.md` and `CLAUDE.md` name it as the check to run.
- Breaking (Rust): `FrameInfo::polarity` and `TsfFrameInfo::polarity` are a `Polarity` enum (`Positive`, `Negative`, `Unknown`) instead of `Option<String>`, so reading the `Frames` table no longer allocates a one-byte `String` per frame. `+` and `-` map as Bruker writes them; a NULL, a schema without the column and any other text all read as `Polarity::Unknown`, and a non-text value is still corrupt data on the `Polarity` field, so no acquisition that reads today starts failing. A caller matching on the text calls `Polarity::from_bruker_text`, and one printing it calls `Polarity::as_bruker_text`, which gives `Some("+")`, `Some("-")` or `None`. Opening the 22,508-frame acquisition, which parses every `Frames` row, takes 16.4 ms against 18.0 ms: medians of nine opens per variant in three alternating rounds on an idle machine. Dropping each process's first open, which is a few milliseconds slower in both, leaves 16.2 ms against 17.7 ms with no overlap between the two sets. It is 1.5 ms once per acquisition, next to the seconds its frames then take to read.

### 0.2.4, 2026-11-12

- Add `DecodeBuffers` and `TdfReader::read_frame_into_buffers`, `TsfReader::read_line_spectrum_into_buffers` and `MiniTdfReader::read_spectrum_into_buffers`, which also reuse the buffer the Zstandard decoder writes into. `read_frame_into`, `read_line_spectrum_into` and `read_spectrum_into` allocated that one per call, which is why they saved no time over the allocating methods; these keep it. Every existing method is unchanged and now calls the new path with a buffer set of its own, and `examples/inspect.rs` reads an acquisition through one set. Reading every frame of a 2.0 GB acquisition (22,508 frames, 366.7 million peaks) takes 9.03 s against 9.39 s on 0.2.3's path, and 600,000 TSF line spectrum reads take 313 ms against 349 ms: medians of nine passes per variant, in three alternating rounds on an idle machine, with no overlap between the two sets of passes. miniTDF spectra, whose blobs are a few kilobytes, measure the same either way.
- `examples/inspect.rs` reads TSF and miniTDF as well as TDF, choosing by what the directory holds, and prints the same shape of JSON digest for each. All three modes read through the buffer-reusing methods, so the example also shows how to use them.
- Document the public items a caller meets first: `Result`, `Limits`'s five ceilings, `Frame`'s four fields, every `ErrorKind` variant, every `ErrorContext` field, and `Error` with its variants, named fields and four methods. `missing_docs` now warns, with a module-level allow on the modules whose items are still bare, so the rest can be documented module by module instead of in one pass.
- The miniTDF real-data test pins the peak total it decodes from Zenodo record 10908040, 1,897,058 over 2,467 spectra, instead of printing it. Its TSF counterpart already pinned 70,265, so a decoder change that halved every miniTDF spectrum would have passed.
- Test the ModelType 2 mobility model the way the m/z model is tested: `MobilityModel::scan_number` is asserted to invert `one_over_k0` inside the C8 to C9 window and across both linear continuations, `one_over_k0` to decrease strictly over 40,000 scans, and the non-finite, degenerate and unusable-coefficient paths to be reported as corrupt data. `src/mobility.rs` had no test module. No source line changed.
- Fuzz the TSF line spectrum and miniTDF spectrum blob parsers. Both moved into their own files (`src/tsf_blob.rs`, `src/minitdf_blob.rs`), so the harness compiles them without `analysis.tsf`, `parquet` or a `File`, and a `spectrum_blobs` target runs them against the same input with reused buffers, asserting that an accepted blob yields exactly `peaks` finite values. Nothing a caller sees changed.
- Add `TsfReader::read_line_spectrum_into` and `MiniTdfReader::read_spectrum_into`, which decode into a `Vec<u8>` and a spectrum the caller keeps, instead of allocating a compressed-byte buffer and two output vectors per call. `read_line_spectrum` and `read_spectrum` are unchanged and now call them, as `read_frame` calls `read_frame_into`. `LineSpectrum` and `MiniTdfSpectrum` already implement `Default`, so a caller can make the empty spectrum to fill. What they save is three allocations per call, not time: reading Zenodo record 10908040 and 600,000 TSF fixture spectra through them measured the same as through the wrappers (125 ms and 378 ms against 121 ms and 377 ms), because the Zstandard decoder still allocates its own output buffer per call.
- Decode the miniTDF spectrum blob by splitting its four byte planes once, instead of rebuilding every word through a closure that indexed the blob four times, as the Zstandard frame decoder already does. The length check at the top of the function already proved every one of those indices in range. What is decoded is unchanged, and a test pins it against the previous decoder, blob by blob and error message by error message. Reading every spectrum of Zenodo record 10908040 (2,467 spectra, 1,897,058 peaks) takes 121 ms instead of 133 ms, the median of three passes in each of two interleaved runs on an idle machine.

### 0.2.3, 2026-11-11

- Add `TdfReader::read_frame_into`, which decodes a frame into a `Vec<u8>` and a `Frame` the caller keeps, instead of allocating a compressed-byte buffer and three frame vectors per frame. `read_frame` is unchanged and now calls it. `Frame` implements `Default`, so a caller can make the empty frame to fill.
- Decode the Zstandard frame layout by splitting its four byte planes once, instead of reading every word through a closure that bounds-checked an index already covered by the length check, and decide `TdfReader::acquisition_type` in one pass over the frames instead of two. Reading every frame of a 1.0 GB acquisition (22,508 frames, 366.7 million peaks) takes 9.95 s instead of 10.24 s, 2.8% less on the median of three passes. What is read is unchanged.
- Cache the schema object list in `MetadataDatabase`, so opening an acquisition and reading its typed tables issues one `sqlite_master` query instead of two or three per typed table. The list cannot change while the database is open: the file is opened read-only and an active SQLite journal is already rejected.

### 0.2.2, 2026-11-10

- Raise `ruzstd` from the exact `=0.9.0` to `0.9.1`, which carries the fix for RUSTSEC-2026-0344, a Zstandard decompression bomb. This crate was already not exposed: it builds the decoder with `new_with_max_window_size(Limits::max_decompressed_bytes)` and reads at most that ceiling, so both the decoder's window and its output were bounded. The requirement still excludes 0.10.
- Update the C Zstandard bindings that the `minitdf` feature pulls in through `parquet`: `zstd` 0.14.3, `zstd-safe` 8.2.0 and `zstd-sys` 2.1.2, for RUSTSEC-2026-0391, RUSTSEC-2026-0398 and RUSTSEC-2026-0403.

### 0.2.1, 2026-11-09

- Reject non-finite and negative intensities in TSF line spectra and miniTDF spectra as corrupt data, as the m/z arrays already were. A corrupt blob could previously deliver NaN intensities to the caller without an error.
- Saturate the Zstandard decompression ceiling, so a `Limits` with `max_decompressed_bytes: usize::MAX` no longer panics in a debug build or rejects valid data in a release build.
- Report a malformed `HasLineSpectra` value as corrupt data instead of as an absence of line spectra, so `TsfReader::read_line_spectrum` points at the real fault. A missing key is still `Unsupported`.
- Document that `PasefFrameMsMsInfo::isolation_width` and `DiaFrameMsMsWindow::isolation_width` are full widths in m/z, as the TSF field already said, and pin the pass-through in a test.
- Print which environment variable is missing when a real-data test skips, so a green run no longer hides that `SAGE_PLUS_TSF_URINE` or `SAGE_PLUS_MINITDF_ZENODO` was unset.
- Add `UPSTREAM.md`, which records the merge base and which upstream releases have been reviewed. timsrust 0.6.7 was reviewed on 2026-11-09 and does not apply: its fixes are in the centroid spectrum reader, a layer this fork does not have.

### 0.2.0, 2026-10-10

First crates.io release.

- Rename the package to `sage-plus-tdf` (library `sage_plus_tdf`) and drop the publication-preparation documents, qualification JSON, benchmarks and corpus scripts.
- Implement the full ModelType 1 m/z model (`dC2`/`T2` drift and `C2`, `C3`, `C4`) with a closed-form inverse, checked against libtimsdata to under 0.001 ppm. Add the inverse mobility model.
- Read frames through `&self` with positional reads, so one reader can be shared across threads.
- Read `Frames`, `GlobalMetadata`, `PasefFrameMsMsInfo`, `Precursors`, the DIA window tables and both calibration tables as typed rows. Raw rows are `SqlValue`; blobs stay bytes and infinite REALs no longer fail a table.
- Decode LZF frames exactly as libtimsdata does, including the scan count from the frame header. The old decoder drifted TOF by one bin per gap.
- Require the `.d` directory in `TdfReader::open`.
- Add timsrust-compatible linear m/z and mobility scales and the MsMsType-based acquisition type.
- Add `TsfReader` for TSF line spectra, `Frames` and `FrameMsMsInfo` precursors. timsrust 0.6 returned TSF MS/MS spectra without precursors and truncated TOF indices; both are now kept.
- Add the TSF ModelType 2 m/z model and its polynomial correction, checked against Bruker SDK centroids to under 0.001 ppm.
- Add `MiniTdfReader` behind the `minitdf` feature. Unlike timsrust 0.6, it finds the `<name>.ms2spectrum.*` files ProteoScape writes and keeps m/z as `f64`.
- Move `turso_core` from `0.8.0-pre.13` to the stable `0.8.2` and `parquet` from 59 to 60. Tests pass and decoded output on Bruker TDF, TSF and miniTDF acquisitions is byte-identical.
- Prepare the crate for crates.io: publishable manifest with an explicit file list, CI on Linux, macOS and Windows with MSRV, docs, `cargo deny` and packaging checks, and a tag-driven release workflow using crates.io Trusted Publishing.

### 0.1.1-rc.2, unpublished public release candidate

- Add structured failure categories, actionable acquisition/frame/table/field locations and retained source errors.
- Distinguish configured resource ceilings from corrupt data and unsupported source models.
- Add bounded decoder, schema and calibration fuzzing and a dependency-light JSON benchmark.

### 0.1.1-rc.1, unpublished public release candidate

- Separate acquisition I/O from TDF schema and calibration-cache ownership while preserving the public API and parsing behavior.

- Prepare package discovery metadata, compiled API examples and a docs.rs-compatible documentation build.
- Retain the Sage and tdfpy MIT notices alongside the existing MannLabs MIT and Apache-2.0 texts.
- Document contribution, security reporting and a guarded public release process.
- Add a disposable crates.io publication dry run and tests of the packaged source to CI. Publication and repository visibility remain unchanged.

### 0.1.0, private release, 2026-09-26

- Introduce the focused read-only TDF reader with Rust Turso SQLite, Rust Zstandard and LZF decoding.
- Preserve source frame IDs, raw ion coordinates and metadata.
- Add bounded frame decoding, metadata execution and concurrent query isolation.
- Support explicit restricted source mass and mobility calibration models.
- Validate Linux, macOS and Windows package builds and local acquisition digests.

## History of rawbridge-bruker-baf (sage-plus-baf), before the merge

Never released; its entries are under BAF in [Unreleased] above.
