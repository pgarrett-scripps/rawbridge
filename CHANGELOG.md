# Changelog

Changes to rawbridge and `rawbridge convert` that change output. Per-reader changes are also in each
`crates/rawbridge-*/CHANGELOG.md`; differences from pwiz are in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).

## [Unreleased]

### Added

- **Shimadzu: single-quadrupole `.lcd` (LCMS-2020; branch `rb/shimadzu-round2`).**
  rawbridge-shimadzu reads `Mass Raw Data` centroid scans (new `QuadFile`, chosen by
  `rawbridge_shimadzu::kind`); every spectrum of MetaboLights MTBLS1960 `st.lcd` equals pwiz.
  The vendor TIC (a smoothed per-cycle sum) is not reproduced: no TIC chromatogram, warning on
  stderr, as for DDA files. See docs/differences/reader-shimadzu.md.

- **SCIEX: IDA/DDA TOF and scheduled MRM (branch `rb/sciex-gaps`).** rawbridge-msc-reader-sciex
  reads data-dependent TOF `.wiff` files (TripleTOF 5600+ and 6600 under Analyst TF, ZenoTOF 7600
  under SCIEX OS) in either polarity, and scheduled MRM (sMRM, QTRAP 6500+), matching pwiz on
  public CC0 files (PXD069939, PXD070374, MTBLS11360, MTBLS6084). IDA MS2 spectra carry the
  precursor m/z with an isolation window of +-0.5 m/z and no charge state, as pwiz writes them.
  Still refused: `.wiff2`, `--srmAsSpectra` on scheduled MRM, DynaMRM, negative MRM or SWATH,
  polarity switching, and SWATH not written by SCIEX OS. See docs/differences/reader-sciex.md.

### Changed

- **Waters: two refusals lifted (branch `rb/waters-fixes`).**
  - `peakPicking` (any form) on profile drift-bin (ion mobility) and SONAR-block spectra no
    longer fails closed: it runs the open local maximum picker, as for every other vendor
    (decision of 2026-12-20: one open picker, no vendor picking). Drift-bin m/z differ from
    MassLynx by up to 2e-7 relative, so picked peaks differ from pwiz on some spectra
    (HDDDA_Short_noLM 99 of 400, HDMSe 150 of 400). This reverses the readiness pass's
    fail-closed refusal (READINESS F2).
  - `--ignoreCalibrationScans` on a file with a lock mass function drops that function's spectra
    and changes nothing else, chromatograms included, equal to pwiz 3.0.26121 on public
    PXD026505 (Xevo G2-S MSe) and PXD084819 (Xevo G2-XS DDA, also with `--ddaProcessing`),
    0 differences (READINESS F3).

  Removed (internal, unpublished): the `SpectrumList::open_peak_picking_refusal` hook and
  `ReaderConfig::allow_unverified_open_peak_picking` in rawbridge-msdata, which only the Waters
  refusal used. The `rawbridge` library's read report still notes the Waters drift-bin
  difference. See docs/differences/reader-waters.md.
- **Waters round 2 (branch `rb/waters-round2`).** Each matches pwiz 3.0.26121 run on the file
  (tests in `crates/rawbridge/tests/waters_reference.rs`, local fixtures), and each was refused
  before:
  - SIR functions (code 1) with one channel: one `SIM SIC` chromatogram per function; MS2
    quadrupole functions (code 11), with the function's set mass as precursor (public
    MetaboLights MTBLS209 QC10, Xevo TQ, CC0);
  - `--srmAsSpectra` on MRM: one SRM spectrum per scan carrying scan 1's transition values, as
    pwiz does, and no MRM chromatograms (160109_Mix1_calcurve_070, HDMRM_Short_noLM, QC10);
  - `--ddaProcessing` on ion-mobility DDA (HDDDA_Short_noLM): the drift-summed scans.

  Fixed: the index base peak m/z of functions stored as 6-byte values is scaled x256 before the
  calibration, not after (`raw.rs`); the base peak m/z of QC10 function 10 was 16 m/z off pwiz's.
  Still refused: SIR functions with more than one channel (test
  `sir_function_with_several_channels_fails_closed`), `--ddaProcessing` on SONAR, HDMSe and MSe
  (pwiz fails these too, "Incorrect acquisition type"), `--reportSonarBins`. See
  docs/differences/reader-waters.md.
- **Shimadzu: calibration table by instrument serial; scan header flag 0x25 (branch
  `rb/shimadzu-round2`).** The LCMS-9030 TOF calibration is now the first table of the polarity,
  or the third when `Tuning Results` names the serial `NotDecided` (only the pwiz fixture, a
  DEBUG build). The old rule (third unless a mass correction is present) put MTBLS14820
  (no mass correction) 2-3 ppm off pwiz; files already matched (the pwiz fixture, MTBLS13204)
  are unchanged. Scan header byte 0x25 = 1 (57 scans of MTBLS14820) is accepted; the value
  width is now the byte at 0x24. MTBLS14820 (negative DDA, 7463 scans) matches pwiz except the
  TIC and 194 of 3645 precursor charges.

- **Thermo: wideband activation scans read (branch `rb/raw-fixes`).** Scans with wideband
  activation (preamble byte 32 = 1) no longer fail closed: the filter string carries `w` after
  `d`, as pwiz writes it on PXD022452 (LTQ Orbitrap Velos, 25754 `d w` CID MS2, parity tier A).
  `w` together with `t`, `cv=` or `sa` still fails closed (order unobserved); `r d w` and PDA
  controllers are read since Thermo round 2 (below). See docs/differences/reader-thermo.md.
- **Thermo round 2 (branch `rb/thermo-round2`).** Each mode matches pwiz 3.0.26121 on a public
  RAW file (tier A, ignored tests in `crates/rawbridge/tests/thermo_public_data.rs` and
  `thermo_pwiz_fixtures.rs`), and each was refused or written differently before:
  - source CID: `sid=` and the source offset voltage from the scan event's first source
    fragmentation value (PXD055586, pwiz source_cid fixture);
  - non-MS controllers: `Pump Pressure n` and `CAD n` chromatograms from analog controllers
    (table types 2 and 4), PDA absorption spectra (`controllerType=4`) after the MS spectra, a
    PDA instrument configuration, EMR spectrum file content and a `PDA n` chromatogram (table
    type 3; MSV000096510, PXD015669). The "non-MS controller(s) not read" warning is gone, and
    the local qehf-dda and lumos-dda fixtures reach tier A;
  - lock mass: `Full lock ms` (preamble byte 42 = 0, MSV000096510);
  - msx full MS1 (`Full msx ms`, PXD015669); FAIMS with `sa` (`cv= d sa`, PXD067389) and with
    rapid ion trap (`cv= r d`: `cv=` is now written before the scan rate, PXD081612); wideband
    with rapid ion trap (`r d w`, PXD029089);
  - negative SIM chromatograms (`- SIM SIC`, MSV000100659); SIM chromatograms now follow
    RawFileReader's sorted filter list instead of first use.

  Still refused: FAIMS with `t` or `sid=`; wideband with `t`, `cv=` or `sa`; source CID with
  `r`, `w` or `sa`, and lock mass on any scan but full MS1 (both unobserved, refused since branch
  `rb/thermo-land`); SIM chromatograms of files with both polarities or whose filter string order
  differs from their m/z order; UV-labelled analog channels; controller type 1. TSQ flat-peak
  files now open (their scan event templates are decoded) but every scan in them is refused:
  SRM/CRM/Q1/Q3 by the spectrum and chromatogram lists, any other scan type because flat-peak
  data is not the packet layout read (branch `rb/thermo-land`).

  rawbridge-thermo public API: `ScanEvent` gains the public field `source_fragmentations:
  Vec<f64>` (breaks struct literals outside the crate; `ScanEvent` is not `#[non_exhaustive]`),
  `RawFileReader` gains the public field `scan_event_templates` and the method `scan_event_at`,
  and the new module `controller_data` (`ControllerInstrument`, `AnalogPoint`, `PdaScanInfo`,
  `PdaSpectrum`; `RawFileReader::controller_instrument`, `analog_points`, `pda_index`,
  `pda_spectrum`). See docs/differences/reader-thermo.md.
- **Breaking: crate names (branch `rb/rename`, option 1 of docs/rawbridge/NAMING.md on
  `rb/naming-proposal`).** The 33 published crates become 13; no `rawbridge-msc-*` crate is
  published. Nothing had been published under the old names.
  - `rawbridge`: unchanged name and public API (`rawbridge::open`, `rawbridge::bruker::tdf::*`,
    the vendor features). The 7 `rawbridge-msc-reader-*` adapters are now its module `adapters`
    (`msc_reader_thermo::` -> `rawbridge::adapters::thermo::`, ..., `msc_reader_bruker_baf::` ->
    `rawbridge::adapters::bruker_baf::`), public but `#[doc(hidden)]` and outside semver.
    `spectrum_from_msconvert` now takes `&rawbridge_msdata::model::Spectrum`.
  - `rawbridge-cli`: also holds `rawbridge-msc-cli`, `-convert`, `-report` as modules `cli`,
    `convert`, `report` (`msc_cli::` -> `rawbridge_cli::cli::`).
  - `rawbridge-msdata`: `rawbridge-msc-model`, `-io`, `-numcodec` as modules `model`, `io`,
    `numcodec` (`msc_model::` -> `rawbridge_msdata::model::`). Its feature `zstd-encode` is off by
    default (rawbridge-msc-numcodec had it on; rawbridge-cli turns it on).
  - `rawbridge-formats`: `rawbridge-msc-mzml`, `-mgf`, `-ms12`, `-mzxml`, `-text`, `-hdf5fmt`,
    `-mzpeak` as modules, one cargo feature per format (all on by default; `hdf5-c-write` off).
    `msc_mzml::` -> `rawbridge_formats::mzml::`.
  - `rawbridge-cv` (was `rawbridge-msc-cv`) and `rawbridge-filters` (was `rawbridge-msc-filters`):
    renamed only; `msc_cv::` -> `rawbridge_cv::`, `msc_filters::` -> `rawbridge_filters::`.
  - The decoders `rawbridge-core`, `-thermo`, `-bruker`, `-waters`, `-sciex`, `-agilent`,
    `-shimadzu` are unchanged.
  - Unpublished: `rawbridge-msc-diff` (unchanged), `rawbridge-robustness`, and the new
    `rawbridge-cli-contract`, which holds the `msc-cli-contract` stub binary and its oracle
    contract tests so `cargo install rawbridge-cli` installs only `rawbridge`.

- **mzMLb and mz5 in the default build, through pure-Rust HDF5 (branch `rb/hdf5-pure`).**
  rawbridge-msc-hdf5fmt reads mzMLb and mz5 with `hdf5-pure` 0.48.0 (pinned; no C, no CMake) in
  every build. `rawbridge-cli`'s feature `mzmlb` is replaced by `hdf5-c-write` (off by default;
  release binaries build with `--features hdf5-c-write,pwiz-zlib-bytes`):
  - **Release binaries** (`hdf5-c-write`): mz5 and mzMLb are written by the HDF5 C library in
    the HDF5 1.8 format, as before: pwiz reads them (36 of 36 oracle candidates).
  - **Default build** (`cargo install rawbridge-cli`): mzMLb is written by hdf5-pure in the HDF5
    1.10 format, which pwiz 3.0.26121 (HDF5 1.8.7) cannot read ("don't know how to read");
    HDF5 1.10+ readers (h5py, mzdata) read it. One note per run on stderr says so. `--mz5` stops
    with an error naming the feature.
  - The `rawbridge` library's feature `mzmlb` (mzMLb and mz5 reading) no longer builds C.
  - Values are unchanged: every pwiz oracle cell stays strict-diff equal, and a round-trip
    guard reads every file the writers produce with hdf5-pure and, with `hdf5-c-write`, with
    libhdf5, comparing every dataset value, attribute and variable-length member.
  - Default-build mzMLb bytes differ from pwiz's (version 3 superblock, extensible-array chunk
    indexes, another deflate backend; up to about half the size), and writing spools the
    arrays to `$TMPDIR` first. See docs/differences/hdf5.md.
  - New: Blosc-compressed mzMLb arrays (HDF5 filter 32001, as mzdata can write) are read, with
    `blosc-decode` 0.3.0.

- **C dependencies are optional (branch `rb/c-features`).** `rawbridge-cli` has two new cargo
  features, both off by default and both on in release binaries
  (`--features mzmlb,pwiz-zlib-bytes`, docs/rawbridge/PUBLISH.md):
  - `mzmlb`: mzMLb and mz5 input and output, through the HDF5 C library (built from source with
    CMake). Without it, `--mzMLb`, `--mz5` or an HDF5 input stops with an error that says to
    rebuild with `--features mzmlb`. (Replaced by `hdf5-c-write` on `rb/hdf5-pure`, above.)
  - `pwiz-zlib-bytes`: C zlib for every zlib stream, so compressed arrays are byte-identical to
    pwiz's. Without it, zlib-rs writes them: decoded values are identical, compressed bytes and
    `encodedLength` can differ (tier A instead of B/C for zlib cells).

  A default `cargo install rawbridge-cli` therefore builds neither HDF5 nor C zlib; libzstd
  remains (zstd writing, mzPeak/miniTDF Parquet). rawbridge-msc-numcodec decodes zstd arrays with
  ruzstd (pure Rust, values equal to libzstd's on every fixture) and writes them with libzstd
  behind its new feature `zstd-encode` (default on; off in the crates the `rawbridge` library
  uses), so the `rawbridge` library's default features build no C. See docs/rawbridge/C-DEPS.md.

- **Thermo EThcD scans report EThcD, not ETD.** Scans flagged EThcD now carry ETD plus a supplemental
  beam-type CID activation, the supplemental collision energy from the HCD reaction and `sa` in the filter
  string, as pwiz does (commit a42034f, "reader-thermo: read EThcD/ETciD supplemental activation as pwiz
  does"). ETciD scans are read the same way with CID as the supplemental step. Before, rawbridge-thermo
  named these scans ETD and `rawbridge convert` refused them. Code that reads activation from rawbridge-thermo's
  `qualified_activation` sees EThcD for these scans. See
  [docs/DIFFERENCES.md](docs/DIFFERENCES.md#behaviour-changes).
