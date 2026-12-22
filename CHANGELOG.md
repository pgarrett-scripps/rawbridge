# Changelog

Changes to rawbridge and `rawbridge convert` that change output. Per-reader changes are also in each
`crates/rawbridge-*/CHANGELOG.md`; differences from pwiz are in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).

## [Unreleased]

## [0.1.0] - 2026-12-22

### Fixed

- **Thermo: five silent defaults that could give wrong data (branch `rb/thermo-silent-defaults`).**
  In the library, SRM (TSQ) precursor m/z and collision energies were wrong on up to 22% of a
  file's scans; `rawbridge convert` was right. A tiny first scan made a whole library read use the
  TSQ peak layout. An undecodable scan event stream, a missing trailer schema, an unknown MS level
  and profile data without calibration are now refused. See `crates/rawbridge-thermo/CHANGELOG.md`.
- **Waters: no silent defaults (branch `rb/waters-silent-defaults`).** A file is refused when a value that
  decides m/z, intensity, drift time or precursor is missing or unexpected, instead of being read with a
  default (for example, a calibration line that could not be parsed left the m/z uncalibrated). No file on
  hand is affected. See docs/differences/reader-waters.md, "Missing or unexpected values".
- **Bruker BAF: guessed values are refused (branch `rb/baf-silent-defaults`).** Files whose m/z
  calibration, spectrum index, scan mode or scan range would have come from a default no oracle
  verified now fail with a message instead of converting: for example a polarity-switching Q-TOF
  run, whose second polarity was given the first one's calibration reference, or a broad-band CID
  scan reported as MS1. Every acquisition that matched pwiz still does. See
  docs/differences/reader-bruker-baf.md.

### Added

- **`peakPicking vendor` returns the centroids stored in the file (branch `rb/vendor-centroids`).**
  Thermo FT scans, Bruker TDF/TSF, Shimadzu Q-TOF and Agilent TOF/Q-TOF, equal to msconvert's and
  recorded under the vendor's name. Everything else (Thermo ion-trap profiles, Waters, SCIEX, Bruker
  BAF, Agilent triple quadrupole) runs the local maximum picker with a warning and under its own
  name; a file with both kinds of spectra names both and marks each open-picked spectrum.
  `peakPicking true`, a bare `peakPicking` and `peak_picking.enabled` keep the local maximum picker.
  See docs/DIFFERENCES.md, "Vendor peak picking".
- **Bruker TDF/TSF: modes that failed closed now read as pwiz does (branch `rb/tdf-round2`).**
  Whole diaPASEF frames (Synchro-PASEF by the SDK's DiagonalPASEF heuristic, or
  `--passEntireDiaPasefFrame`) with per-point isolation bound arrays; prm-PASEF (MsMsType 10);
  `sortAndJitter` with `--combineIonMobilitySpectra` (MSVC `std::sort` tie order); overlapping
  isolation windows; MS/MS frames without isolation rows (TDF and TSF). TIC/BPC are built as
  TimsDataImpl builds them. Matched against the oracle on CC0 slices of PRIDE PXD037766 and
  PXD036594 (committed) and on edited slices, and accepted only for those runs' instrument,
  writer version, polarity and ScanMode (anything else fails closed); TDF schema 4 stays refused, as the SDK refuses
  it. See docs/differences/reader-bruker.md.
- **Bruker BAF: round 2 (branch `rb/baf-round2-land`).** The BAF reader reads four more
  acquisitions and matches pwiz on each: maXis negative LC-MS/MS (otofControl 4.0, MetaboLights
  MTBLS7727), maXis 4G DDA (otofControl 3.2, PXD013039, first 500 spectra; spectra without a data
  block are empty with TIC and base peak 0), micrOTOF-Q II LC-MS (micrOTOFcontrol 3.0, MTBLS2, with
  the new 0xBCA2 exponential-Golomb profile decoder) and solariX 2xR negative direct infusion
  (ftmsControl 2.3, MTBLS14041). Each new rule is limited to the writer its fixture verified:
  negative polarity only on otofControl 4.0 maXis/impact/compact and the solariX (positive solariX
  spectra fail closed), the 0xBCA2 profile only on the micrOTOF-Q and 0xEE77 only on
  maXis/impact/compact, data-less spectra only on the otofControl 3.2 maXis. A BAF+U2 `.u2` is
  now admitted when it starts with the HyStar header `#BFALCCHROM#` (pwiz writes nothing from
  it), not only when it is the empty trace file; the `sha2` dependency is gone. A 0xBCA2 profile
  whose sample count exceeds what its bit stream can hold is corrupt and is refused before any
  allocation. See docs/differences/reader-bruker-baf.md.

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

- **SCIEX: wrong isolation width at low Q1 resolution fixed (branch `rb/sciex-isolation-width`).**
  Data-dependent, EPI and product ion spectra always reported an isolation window of +-0.5 m/z. The
  method's resolution setting is now read: low resolution gives +-1.0, as pwiz (public PXD015129,
  TripleTOF 5600, also newly read), and an unverified setting is refused.
- **SCIEX: wrong m/z on some TripleTOF files fixed (branch `rb/sciex-tdc-step`).** The bin step of
  TOF data was read as a u32 where the file holds two u16 values. On a TripleTOF 6600 IDA file
  (public PXD028735) it was rejected and replaced by 1, so every m/z was compressed (1497.87 written
  as 295.12) with no warning. It now reads correctly, and a TOF file whose step is absent, 0 or
  above 256, or whose next u16 is above 1, is refused; other steps are accepted, of which 4 and 8 are
  checked against pwiz. Two similar silent defaults are refused as well: a TOF scan without its
  own calibration, and per-transition windows of scheduled MRM in an unknown layout. Zero counts stored before the first point of a TOF spectrum are also
  dropped, as pwiz does.
- **Agilent ion mobility: `rawbridge convert` no longer fails (branch `rb/agilent-ims-convert`).** Every
  6560 run stopped with "ion-mobility spectra below DetailLevel_FullData are not verified" unless
  peak picking was on, because writers first read a spectrum without its arrays.
- **Agilent: no silent defaults (branch `rb/agilent-silent-defaults`).** A calibration, record field,
  schema, number type or signal scale that is missing or not the verified one is refused instead of
  replaced by a default. No file that matched pwiz changes. See docs/differences/reader-agilent.md,
  "Modes that fail closed".
- **Shimadzu: no silent defaults (branch `rb/shimadzu-silent-defaults`).** An `.lcd` file is
  refused when a value that sets m/z, polarity or the precursor is missing or was never observed,
  instead of being read with a default: the instrument serial that picks the calibration table, the
  mass correction entries, unknown calibration table fields, unverified SRM block modes, and a
  precursor with no survey peak within 0.01 m/z. No file checked against pwiz is affected.
- **Bruker TDF/TSF: missing values no longer fall back silently (branch `rb/tdf-silent-defaults`).**
  A ddaPASEF precursor without a monoisotopic m/z takes the isolation m/z as its selected ion, as pwiz
  does, instead of the largest peak's (equal but for the last bits in every file seen). ddaPASEF rows
  without a precursor are not isolations, diaPASEF rows and windows in a ddaPASEF run are ignored, and TSF frames
  with no peaks have no spectrum, all as the oracle does. A TSF whose HasLineSpectra or
  HasProfileSpectra is missing or not 0 or 1 is refused, as are missing or non-numeric values in
  FrameMsMsInfo, PrmTargets and chromatography-data.sqlite.
- **Waters: two refusals lifted (branch `rb/waters-fixes`, merged in PR #32).**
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

  Removed (internal, unpublished; branch `rb/waters-extras`): the
  `SpectrumList::open_peak_picking_refusal` hook and `ReaderConfig::allow_unverified_open_peak_picking`
  in rawbridge-msdata, which only the Waters refusal used. The `rawbridge` library's read report still notes the Waters drift-bin
  difference. See docs/differences/reader-waters.md.
- **Waters round 2 (branch `rb/waters-round2`, merged in PR #32).** Each matches pwiz 3.0.26121
  run on the file (tests in `crates/rawbridge/tests/waters_reference.rs`, local fixtures), and
  each was refused before:
  - negative-ion SIR functions (code 1) with one channel: one `SIM SIC` chromatogram per function;
    negative-ion MS2 quadrupole functions (code 11), with the function's set mass as precursor
    (public MetaboLights MTBLS209 QC10, Xevo TQ, CC0);
  - `--srmAsSpectra` on MRM: one SRM spectrum per scan carrying scan 1's transition values, as
    pwiz does, and no MRM chromatograms (160109_Mix1_calcurve_070, QC10; HDMRM_Short_noLM, which has
    no MRM function, is unchanged);
  - `--ddaProcessing` on ion-mobility DDA (HDDDA_Short_noLM): the drift-summed scans.

  Fixed: the index base peak m/z of functions stored as 6-byte values is scaled x256 before the
  calibration, not after (`raw.rs`); the base peak m/z of QC10 function 10 was 16 m/z off pwiz's.
  Still refused: SIR functions with more than one channel (test
  `sir_function_with_several_channels_fails_closed`), positive-ion SIR and MS2 functions (QC10, the
  only oracle, is negative-ion), MRM functions with more than 32 transitions, `--ddaProcessing`
  on SONAR, HDMSe and MSe (pwiz fails these too, "Incorrect acquisition type"),
  `--reportSonarBins`. See docs/differences/reader-waters.md.
- **API: types marked `#[non_exhaustive]` before the first 0.1 publish (branch
  `rb/non-exhaustive`).** Outside the defining crate these can no longer be built with a struct
  literal (also not with `..Default::default()`) or matched without a wildcard arm, so 0.1.x can add
  fields and variants without a breaking release. Read their fields as before; build the few that
  have `Default` with `T::default()` and assign fields. The policy is in
  docs/rawbridge/PUBLISH.md ("API stability in 0.1.x"). Marked:
  - rawbridge: `Spectrum`, `Precursor`, `ReadReport`, `MassAnalyzer`, `Dissociation`,
    `IonMobilityUnit`, `PeakPickingAlgorithm`, `ThermoPrecursors` (`Error`, `ErrorKind` and
    `Format` already were).
  - rawbridge-thermo: `Error`, `ErrorContext`, `ScanEvent`, `ScanEventPreamble`, `Reaction`,
    `FractionCollector`, `SpectrumRecord`, `PrecursorInfo`, `SpectrumArrays`, `ScanIndexEntry`,
    `ScanDataPacket`, `PacketHeader`, `Profile`, `ProfileChunk`, `NoiseNode`, `FileHeader`,
    `RunHeader`, `RawFileInfo`, `RawFileInfoPreamble`, `SampleInfo`, `SeqRow`, `InjectionData`,
    `AuditTag`, `ErrorEntry`, `StatusLogRecord`, `GenericDataHeader`, `GenericDataDescriptor`,
    `ControllerInfo`, `ControllerInstrument`, `DetectedInstrument`, `PdaScanInfo`, `PdaSpectrum`.
    `ScanEvent`, `ScanEventPreamble` and `Reaction` now derive `Default`.
  - rawbridge-bruker: `Format`; `tdf`: `FrameInfo`, `TsfFrameInfo`, `PasefFrameMsMsInfo`,
    `TsfFrameMsMsInfo`, `DiaFrameMsMsWindow`, `Precursor`, `TimsCalibration`, `LineSpectrum`,
    `ProfileSpectrum`, `FrameTruncation`, `ErrorContext`; `baf`: `FileInfo`, `SpectrumRecord`,
    `LineBlock`, `SpectrumEntry`, `AcquisitionHeader`, `Pointers`, `RecordRef`, `Segment`,
    `SegmentList`, `SummaryEntry`, `VariableDef`, `Calibration`, `CalibrationIssue`,
    `TofCalibration`, `FtCalibration`, `ReferenceCalibration`.
  - rawbridge-shimadzu: `Error`, `lcd::QtofSpectrum`, `lcd::Calibration`.
  - rawbridge-core: computed outputs and reports (`InfoOutput`, `DetectOutput`, `ExtractOutput`,
    `FormatsOutput`, `PlanesOutput`, `SpectrumOutput`, `StatsOutput`, `WellStatsOutput`,
    `WellStatsRow`, `TableExportReport`, `TraceExportReport`, `TableFilterSummary`, `TableSlice`,
    `Dump`, `Listing`, `PlaneHash`, `ScanList`, `ScanPage`, `ScanHeader`, `MsPeak`,
    `HeaderSource`, `CfbEntry`, `PlacedTile`, `live::Acquisition`), the stats types
    (`ChannelStats`, `ComponentStats`, `Histogram`, `ImageStats`, `Percentiles`, `PlaneStats`,
    `SampleStats`), the flow summaries (`GateOutput`, `GateColumn`, `GateDimension`,
    `AppliedTransform`, `CompensationSummary`, `GroupSummary`, `PopulationNode`, `PopulationRow`,
    `SampleSummary`, `TableProcessing`, `TransformSummary`, `WorkspaceSummary`), the assurance
    types (`Assurance`, `Assumed`, `Calibration`, `Feature`, `Inferred`, `InferredFields`,
    `InferredValue`, `Observations`, `Undecoded`, `Validated`, `VariantFeature`, `Withheld`),
    `PlateSummary`, `Experiment`, `ExperimentInstrument`, `Method`, `Sample`,
    `experiment::Acquisition`, `AttachmentInfo`,
    `ChannelInfo`, `MosaicInfo`, `ObjectiveInfo`, `PhysicalSize`.
  - rawbridge-cli: `cli::run::ConvertError` and the `--report` JSON types (`Report`, `FileEntry`,
    `MergedEntry`, `Totals`, `InputJson`, `OutputJson`, `ErrorJson`, `FiltersJson`, `RunStats`,
    `SpectrumSummary`, `StatsJson`, `SpectraJson`, `RangeJson`, `IonMobilityJson`).
  - rawbridge-msdata: `io::Error`, `model::Error`, `numcodec::Error`, `numcodec::Compression`.
  - rawbridge-cv: `CVTermInfo`.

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

  Since branch `rb/thermo-srm-land2`: TSQ SRM, as `SRM SIC q1,q3` chromatograms and with
  `--srmAsSpectra`, on the verified files only: TSQ Altis (RAW 66, Xcalibur 3.4.3268.22;
  PXD072595, PXD064022) and TSQ Quantum (RAW 63, Xcalibur 1.4, flat peak records; PXD020246),
  positive polarity; FAIMS with turbo ion trap (`cv= t d`, MSV000098360). Filters are listed
  with numbers compared as numbers (330.681 before 1008.046).

  Still refused: FAIMS with `sid=`; wideband with `t`, `cv=` or `sa`; source CID with `r`, `w`
  or `sa`, and lock mass on any scan but full MS1 (both unobserved, refused since branch
  `rb/thermo-land`); SIM chromatograms of files with both polarities or whose filter string order
  differs from their m/z order; UV-labelled analog channels; controller type 1; SRM on any other
  instrument, format, writer version or polarity, an SRM scan without Q3 ranges, analyzer code 6
  on any scan type but SRM; CRM/Q1/Q3; any non-SRM scan of a flat-peak file (branch
  `rb/thermo-land`); format 63 outside the verified TSQ Quantum layout.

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
