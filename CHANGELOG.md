# Changelog

Changes to rawbridge and `rawbridge convert` that change output. Per-reader changes are also in each
`crates/rawbridge-*/CHANGELOG.md`; differences from pwiz are in
[docs/DIFFERENCES.md](docs/DIFFERENCES.md).

## [Unreleased]

### Added

- **Library: the instrument in PSI-MS terms.** `RunInfo` (Rust, Python and `rawbridge info --json`) has `instrument_model_term`
  (MS:1001911 "Q Exactive" for a "Q Exactive Orbitrap"), `instrument_configurations` (ion source, analyzers and detectors),
  `ion_mobility_type` and `sample_id`, from the values `rawbridge convert` writes. Values msconvert writes without the file
  stating them are `None`, and models and analyzers it gets wrong are corrected (Bruker impact and compact, Shimadzu
  quadrupoles). `rawbridge convert` is unchanged.
  The ion source of Agilent electrospray and Jet Stream runs is electrospray ionization, not msconvert's micro- and nanoelectrospray.

### Changed

- **Thermo profile m/z is msconvert's in every bit:** msconvert gives many scans the calibration of an earlier scan that is
  nearly equal, and `rawbridge convert` now does too (679 of 4,838 scans of a Q Exactive PRM run, up to 1.5e-4 ppm). The
  library keeps the scan's own calibration; the new `ThermoSettings::profile_calibration = "msconvert"` gives msconvert's.
  LTQ FT profiles, whose m/z were off in the last bit, are equal too, in the library as well.

### Fixed

- **Agilent Jet Stream sources (`IonMode` 2048, e.g. 6495C)** are written as msconvert writes them, nanoelectrospray with a
  nanospray inlet. The ion source, analyzers and detector were left out with a warning.
- **Agilent MRM: the product m/z is rounded to 10 decimals,** as msconvert's is. The last digit of a chromatogram id could
  differ (1 of 27 transitions of a 6495C run).

## [0.1.0] - 2026-12-30

### Added

- **`rawbridge info --json FILE...`** and `rawbridge::read_run_info`: instrument model, serial number, acquisition software
  and start time. Thermo files are not opened for it: only the header is read.

- **Library: chromatograms.** `Run::chromatograms` gives those msconvert writes, for every format but MGF: TIC, base peak,
  SRM transitions, SIM ions, and pump and detector traces, with times in seconds. An SRM run, which has no spectra, says so in
  its read report. The Mobilion TIC, whose seconds msconvert labels as minutes, has true seconds here. Thermo needs the
  feature `thermo-msconvert`.

- **Library: run information.** `Run::info` gives instrument model, serial number, start time, acquisition software and
  acquisition type (DDA, DIA, PRM, SRM), for every format, only as the file states them: no value msconvert writes in
  place of a missing one. Ordinary data-independent Thermo runs state no type.

- **Library: the quadrupole range of every peak** of combined Waters SONAR and Bruker Synchro-PASEF frames,
  `Spectrum::quadrupole_range`, also after centroiding (not with `cwt`). It was lost without a word.

- **Library: basic denoising,** `Settings::denoise`, off by default: rules by MS level for centroided spectra, by
  absolute or relative intensity, the most intense peaks, or the most intense of every m/z window.

- **Library: `Spectrum::spectrum_type`**, the PSI-MS spectrum type: a SIM scan has MS level 1 and could not be told from a
  survey scan. **`Spectrum::sort_by_mz`** (Python `sorted_by_mz()`) puts the peaks of a combined ion mobility frame in m/z
  order.
- **Library: a file cut short is `Error::Truncated`**, of kind `Corrupt` (Python `CorruptError`), for Thermo, timsTOF and mzML.
  The message says to copy the file again.
- **Library: the read report counts every spectrum once**, however often it is read. It also counts the spectra that
  peak picking centroided and names the algorithm; its notes are plain sentences, and Python's `str(report)` prints them.

- **Library: a setting that cannot be used is `Error::Settings`**, of kind `InvalidInput`, and names the setting. It was
  `Unsupported`, as if the file were at fault.
- **Python: easier to use.** `help()` has the texts of the type stubs. A wrong setting says which one, what it takes and
  what it was given, always as a `ValueError`; numpy numbers are accepted. `Spectrum`, `Precursor`, `Chromatogram` and
  `RunInfo` can be pickled. `run[2:5]` is a list of spectra. `get_metadata(i)` is now `header(i)`.

- **timsTOF: one MS2 spectrum per ddaPASEF precursor**, summed over its frames, with the mobility of every
  peak: `bruker.ddapasef_ms2 = per_precursor` in the library (off by default), and
  `TdfReader::precursor_spectra` in TOF indices and stored counts. `rawbridge convert` is unchanged.
  `PrecursorMerging::ion_mobility = false` reads them without 1/K0, also when the mobility calibration is not supported.
  A merged spectrum has the retention time, polarity and 1/K0 of its precursor, and `find` looks one up by precursor id.
- **timsTOF: `TdfReader::acquisition_type` knows prmPASEF,** and `FrameInfo::ms_level` gives 2 for its MS/MS frames. They were unknown.
- **Python: timsTOF frames** (`run.tdf()`): scan offsets, TOF indices and counts as numpy arrays without a
  copy, m/z and 1/K0 of each frame's calibration, the PASEF and diaPASEF tables, and the merged precursors.
- **Library: mobility of timsTOF precursors.** `Precursor::ion_mobility` has the 1/K0 of the precursor's apex for
  ddaPASEF, and the 1/K0 the method states for the target for prmPASEF; diaPASEF windows have none. New
  `Spectrum::ion_mobility_range` is the 1/K0 range a combined spectrum covers, for PASEF MS2 the range of the
  isolation; msconvert's mzML gives it too. Also in Python. `rawbridge convert` writes the same bytes as before.
- **Bruker BAF: two more kinds of run are read.** timsTOF Pro runs without mobility written by `AIDA6.4.0.1`
  (PXD044484), and micrOTOF-Q runs of micrOTOFcontrol 3.4 whose line data are 8-byte values (MSV000091217). All 15,344
  spectra of the two runs equal pwiz's. See docs/differences/reader-bruker-baf.md.
- **Bruker BAF: runs whose lock mass was lost before the end are read.** The last spectra keep the last lock-mass
  calibration, corrected for the detector temperature, as in pwiz (MSV000102129).
- **Bruker BAF: Q-TOF and timsTOF runs of writer versions nobody has compared with pwiz are read,** with a warning, when
  the file confirms the decoding: its stored scan ranges, base peaks and TICs, and its lines against its profiles. They
  were refused before; a run that fails a check still is, with the reason. Not proven by the checks: an m/z error of a few
  ppm in the middle of the range could go unseen. The same holds for a polarity or coding not
  yet compared for a known writer. FT-ICR runs are read for verified versions only, as before.
- **Bruker BAF: three writer versions are verified:** compact `AIDA5.5.0.7` (negative), timsTOF `AIDA5.6.2.11` and
  `AIDA6.4.0.2`. All 26,656 spectra of one run of each equal pwiz's.
- **Bruker BAF: runs whose segments start at different delays are read.** They were refused. m/z and intensities of all
  1,565 spectra of maXis MSV000095122 equal pwiz's. The scan windows do not where the delay differs: pwiz converts them
  with the first segment's delay (48-817), rawbridge writes the acquired range (100-1000).
- **Bruker BAF: spectra without data are read whatever wrote them.** The file marks them, so the writer no longer
  decides, and they no longer make a run of a verified writer one that must confirm its decoding: that check refused
  maXis II PXD010741 for a stored TIC that is off by 1.2e-5. All 27,974 spectra of it equal pwiz's, 1,921 of them
  empty. A spectrum whose data block is missing while the summary table describes its data is refused; it could be
  written as an empty one before.
- **Bruker BAF: retention times have pwiz's last bit,** ms * 0.001 instead of ms / 1000. One in eight changes, by one
  unit in the last place.
- **Python package** in `python/`: the library over numpy arrays, for Python 3.12 and later. Not published yet.
- **Library helpers:** `Run::ms_level`, `Run::get_at_level`, `Run::headers`, `Run::find`, `Spectrum::drop_zero_intensity`,
  `Precursor::mz` and `Precursor::isolation_window`. Nothing existing changes. See crates/rawbridge/README.md.
- **Opt-in Gaussian fit peak picker (not in pwiz).** `peakPicking gaussian
  [snr=] [valley=] [intensity=area|apex] [msLevel=]`, or `peak_picking.algorithm = "gaussian"` in the
  library: fitted m/z, optional area intensities and noise floor. Every other `peakPicking` form is
  unchanged. See docs/differences/filters-peakpicking.md.

- **Library: reader warnings are in the read report.** `ReadReport::notes` holds every warning a reader prints to
  stderr while the run is opened or read, once each, as `warning: ...` (at most 100). A program that does not
  show stderr missed them. What is printed is unchanged.
- **Waters: `--filter "lockmassRefiner mz=..."` corrects profile data.** The lock mass correction MassLynx
  applies in msconvert is reconstructed for runs whose data and lock mass function are both profile; the
  corrected m/z differ from msconvert's by at most 0.21 ppm (median 0) in the windows compared of two public SYNAPT XS runs. Other runs are still
  refused. See docs/differences/filters-lockmass.md.
- **Thermo: more instruments and scan types.** SRM on TSQ Altis (any Xcalibur version), TSQ Altis Plus and
  TSQ Quantiva, on TSQ Vantage (RAW 63, 64 and 66) and on TSQ Quantum Ultra (RAW 64); UVPD and proton transfer
  scans; UV channels ("UV n") and files whose pump channels have no label; enhanced scans (filter token "E")
  on plain full MS1 scans.
- **Thermo: older RAW formats 57, 60, 62 and 63** from LTQ, LTQ XL, LTQ Velos, LTQ FT, LTQ FT Ultra, LTQ
  Orbitrap, LTQ Orbitrap Discovery and LTQ Orbitrap XL; ETD in format 63 only.
- **`--chromatogramFilter lockmassRefiner`.** Was ignored with a warning;
  now does what pwiz does, on every input. pwiz's filter changes no chromatogram data: it sets each
  chromatogram's `dataProcessingRef` and, for Waters raw input, records a lockmass processing method.
  Invalid values now stop the conversion, as in pwiz. The spectrum filter is unchanged. See
  docs/differences/filters-lockmass.md.
- **Agilent: Q-TOF runs acquired as profiles only** (G6520B, no MSPeak.bin, deflate-compressed
  profiles) are read. Agilent profile and ion-mobility m/z now equal pwiz's float64 values, but for
  the last bit of a few.
- **Bruker BAF: most public runs now convert.** 16 more pairs of writer version and instrument are read, negative polarity
  for most of them, more solariX calibrations, broad-band CID and timsTOF Pro runs stored as BAF. In a survey of 415 public
  datasets the check on writer and instrument admitted 74% of the runs before and admits 99% now. The traces of
  `chromatography-data.sqlite` are written after TIC and BPC, as pwiz does; such runs were refused. All m/z of the runs
  compared equal pwiz's to 2e-15 (relative). See docs/differences/reader-bruker-baf.md.
- **UIMF reader (feature `uimf`).** The SQLite-based ion mobility TOF format of Pacific Northwest
  National Laboratory reads as msconvert reads it: one spectrum per drift scan and the TIC, for MS1, MS2,
  calibration and prescan frames with ADC intensities. Matched against pwiz on three public files and six
  variants derived from one of them. Frame type 0 is refused, as pwiz refuses it. msconvert's drift times are
  wrong by a constant factor when a file stores mTorr; ours match them, with a warning on stderr. See docs/differences/reader-uimf.md.
- **Drift time to CCS conversion for Agilent and Waters.** The readers'
  `SpectrumListIonMobility` interface converts with the file's own calibration (`OverrideImsCal.xml`,
  `mob_cal.csv`) and gives the values of pwiz's SpectrumList_IonMobility_Test: six for Agilent, only one
  for Waters, so the Waters formula is checked on one value. Limited to the two verified instruments and
  charge 1. Converted files do not change. Ported with it: SpectrumList_SorterTest and the
  parts of SpectrumListCacheTest that apply.
- **Mobilion `.mbi` reader (feature `mobilion`, on in `rawbridge-cli`).** SLIM ion mobility
  TOF data reads as msconvert reads it: one spectrum per drift scan, or per frame with
  `--combineIonMobilitySpectra`, and the TIC, for MS1 and all-ions MS2 frames, with or without
  `--ignoreMissingZeroSamples`. Matched against pwiz on three public files. Negative polarity and several
  collision energies in one frame are read with a warning, and multiplexed frames are refused: no public file
  verifies them. The library gives one spectrum per frame
  (`Settings::combine_ion_mobility_spectra`). Older files whose stored residual m/z correction msconvert does not apply are read the same way, with a
  warning. See docs/differences/reader-mobilion.md.
- **SCIEX: scheduled MRM without stored windows.** Files whose samples
  store no acquisition windows are read, on the QTRAP 6500+, QTRAP 4500 and Triple Quad 7500 (new
  instruments), with polarity switching and `--srmAsSpectra` as before. Every chromatogram of
  ZEN7845394, PXD005017 and MTBLS14273 equals pwiz. All MRM: Q1, Q3 and expected retention times
  are now rounded exactly as pwiz does; they could be one unit off in the 4th or 5th decimal. See
  docs/differences/reader-sciex.md.
- **SCIEX: enhanced MS and enhanced resolution scans, and several periods.** Methods of EMS, ER and
  EPI scans on the 4000 QTRAP (PXD001824), and positive precursor ion / neutral loss methods over
  several periods on the QTRAP 5500 (MTBLS143 SGP) are read; every spectrum and chromatogram equals
  pwiz. EPI m/z, up to 0.001 off before on some files, is now exact. See docs/differences/reader-sciex.md.
- **SCIEX: TripleTOF 5600 without the plus.** Files whose log names the instrument `TripleTOF 5600`
  are read (PXD028735). The base peak m/z of TOF spectra with their largest count at the first point
  now equals pwiz's on every one; on some it was the only value that differed.
- **`peakPicking vendor` returns the centroids stored in the file.**
  Thermo FT scans, Bruker TDF/TSF, Shimadzu Q-TOF and Agilent TOF/Q-TOF, equal to msconvert's and
  recorded under the vendor's name. Everything else (Thermo ion-trap profiles, Waters, SCIEX, Bruker
  BAF, Agilent triple quadrupole) runs the local maximum picker with a warning and under its own
  name; a file with both kinds of spectra names both and marks each open-picked spectrum.
  `peakPicking true`, a bare `peakPicking` and `peak_picking.enabled` keep the local maximum picker.
  See docs/DIFFERENCES.md, "Vendor peak picking".
- **Bruker TDF/TSF: modes that failed closed now read as pwiz does.** Whole diaPASEF frames
  (Synchro-PASEF by the SDK's DiagonalPASEF heuristic, or `--passEntireDiaPasefFrame`) with
  per-point isolation bound arrays; prm-PASEF (MsMsType 10); `sortAndJitter` with
  `--combineIonMobilitySpectra` (MSVC `std::sort` tie order); overlapping isolation windows; MS/MS
  frames without isolation rows (TDF and TSF). TIC/BPC are built as TimsDataImpl builds them.
  Matched against the oracle on CC0 slices of PRIDE PXD037766 and PXD036594 (committed) and on
  edited slices; prm-PASEF and whole diaPASEF frames of another instrument, writer version, polarity or
  ScanMode are read with a warning. TDF schema 4 stays refused, as the SDK refuses it. See
  docs/differences/reader-bruker.md.
- **Bruker BAF: round 2.** The BAF reader reads four more
  acquisitions and matches pwiz on each: maXis negative LC-MS/MS (otofControl 4.0, MetaboLights
  MTBLS7727), maXis 4G DDA (otofControl 3.2, PXD013039, first 500 spectra; spectra without a data
  block are empty with TIC and base peak 0), micrOTOF-Q II LC-MS (micrOTOFcontrol 3.0, MTBLS2, with
  the new 0xBCA2 exponential-Golomb profile decoder) and solariX 2xR negative direct infusion
  (ftmsControl 2.3, MTBLS14041). The writers, polarities and profile codings read since are in the
  entries above. A BAF+U2 `.u2` no longer stops a run (pwiz writes nothing from it); the `sha2`
  dependency is gone. A 0xBCA2 profile
  whose sample count exceeds what its bit stream can hold is corrupt and is refused before any
  allocation. See docs/differences/reader-bruker-baf.md.

- **Shimadzu: single-quadrupole `.lcd` (LCMS-2020).**
  rawbridge-shimadzu reads `Mass Raw Data` centroid scans (new `QuadFile`, chosen by
  `rawbridge_shimadzu::kind`); every spectrum of MetaboLights MTBLS1960 `st.lcd` equals pwiz.
  The vendor TIC (a smoothed per-cycle sum) is not reproduced: no TIC chromatogram, warning on
  stderr, as for DDA files. See docs/differences/reader-shimadzu.md.

- **SCIEX: IDA/DDA TOF and scheduled MRM.** `rawbridge convert`
  reads data-dependent TOF `.wiff` files (TripleTOF 5600+ and 6600 under Analyst TF, ZenoTOF 7600
  under SCIEX OS) in either polarity, and scheduled MRM (sMRM, QTRAP 6500+), matching pwiz on
  public CC0 files (PXD069939, PXD070374, MTBLS11360, MTBLS6084). IDA MS2 spectra carry the
  precursor m/z, the isolation window of the method's Q1 resolution and no charge state, as pwiz
  writes them.
  Still refused, among others: `.wiff2` and DynaMRM. See docs/differences/reader-sciex.md.

### Changed

- **Thermo SRM in both polarities is written as msconvert writes it:** the negative chromatograms come first, and a positive
  chromatogram also has the negative scans of its transition. The library keeps the polarities apart; `Run::chromatograms`
  says how to get msconvert's. The warning that negative SRM was not compared is gone.
- **Thermo SRM: a transition no scan was recorded for,** in a run stopped early, has an empty chromatogram, as in msconvert.
  It was left out.
- **Library: pump pressure and flow of SCIEX runs have the unit the file states:** `psi`, `bar`, nanoliters per minute. They had
  msconvert's pascal and microliters per minute beside numbers in psi and nL/min. `rawbridge convert` still writes those.
- **Library: SCIEX ion trap and quadrupole scans have the m/z the file states.** Where the m/z range starts at a value stored
  just below a multiple of 0.001, every point and the base peak were 0.001 low, as msconvert writes them. `rawbridge convert`
  still does.
- **SCIEX: a precursor charge table that is cut short keeps its whole records,** with a warning that says how many scans lack
  their charge. Every charge of the run was missing without a word, also in the output of `rawbridge convert`.
- **Library: `SciexSettings::sim_as_spectra` and `ignore_zero_intensity_points` are gone.** The first did nothing on any SCIEX
  file, the second failed or did nothing. The options of `rawbridge convert` stay; `--ignoreMissingZeroSamples` now warns
  where it has no effect on SCIEX scans.
- **The conversion report and mzPeak files name rawbridge as the program that wrote them,** no longer msconvert-rs:
  the value of `msconvert_version` in the report, and the writer and column descriptions in mzPeak. The
  mzPeak key `opt_msconvert_rs_writer` is now `opt_rawbridge_writer`; files with the old key still read the same. The
  keys and the schema id of the report are unchanged.
- **Library: one spectrum per scan or frame for every vendor.** `Settings::combine_ion_mobility_spectra`, on by
  default, replaces the setting of the same name in the Bruker, Waters, Agilent and Mobilion sections; Waters, Agilent,
  Mobilion and UIMF gave one spectrum per mobility scan before. The `mobilion` section, now empty, is gone. A config file with a
  former key is refused. `rawbridge convert` is unchanged.
- **Library: `decode_ms1` is a setting of every format,** `Settings::decode_ms1`, no longer of the Thermo section only. `false`
  returns MS1 spectra as metadata and all others with peaks, reading each once. A config file with `thermo.decode_ms1` is refused.
- **Library: a combined frame has no `scan_ion_mobility`.** It held msconvert's middle of the mobility range, which is no
  measured value.
- **Library: the settings structs are `#[non_exhaustive]`.** Assign to the fields of `Settings::default()`.
- **More public types are `#[non_exhaustive]`,** so fields and variants can be added: of the timsTOF reader `PrecursorMerging`,
  `PrecursorSpectrum`, `Limits`, `MetadataLimits`, `MzCalibration`, `Frame`, `DecodeBuffers`, `DiaFrameMsMsInfo`,
  `DiaFrameMsMsWindowGroup` and the miniTDF types, and others in the Shimadzu, Thermo, Waters and BAF readers. Those a caller
  builds have a `Default`: assign to its fields.
- **timsTOF: `convert` uses its worker threads** for one spectrum per TIMS scan. Spectra are handed over in batches,
  worker threads write their XML, and each thread keeps one zlib encoder. The output is the same bytes.
- **Bruker: the library opens a run without hashing its files.** It read all of `analysis.tdf_bin` for a SHA-1 only
  `convert` writes.

- **Library: the `shimadzu` settings section is gone,** with `ShimadzuSettings`. Its one setting, `srm_as_spectra`, could only
  fail: Shimadzu SRM data are read as chromatograms. A config file with the section is refused. `rawbridge convert` is unchanged.
- **Agilent Q-TOF profiles are read faster**, with the same output: the mass calibration runs only on
  the flight-time bins that are written, not on the empty ones between peaks.
- **Licences.** rawbridge-cv ships Unimod's notice and the Design Science License for its UNIMOD rows
  (accession, name and relations) in `LICENSE-unimod.txt`; release archives carry it in
  `THIRD-PARTY-LICENSES.txt`.
- **SCIEX: wrong isolation width at low Q1 resolution fixed.**
  Data-dependent, EPI and product ion spectra always reported an isolation window of +-0.5 m/z. The
  method's resolution setting is now read: low resolution gives +-1.0, as pwiz (public PXD015129,
  TripleTOF 5600, also newly read), and with an unknown setting the width is left out, with a warning.
- **SCIEX: wrong m/z on some TripleTOF files fixed.** The bin step of TOF data was read as a u32
  where the file holds two u16 values. On a TripleTOF 6600 IDA file (public PXD028735) it was
  rejected and replaced by 1, so every m/z was compressed (1497.87 written as 295.12) with no
  warning. It now reads correctly, and a TOF file whose step is absent, 0 or above 256, or whose
  next u16 is above 1, is refused; other steps are accepted, of which 4 and 8 are checked against
  pwiz. Two similar silent defaults are refused as well: a TOF scan without its own calibration, and
  per-transition windows of scheduled MRM in an unknown layout. Zero counts stored before the first
  point of a TOF spectrum are also dropped, as pwiz does.
- **Agilent ion mobility: `rawbridge convert` no longer fails.** Every
  6560 run stopped with "ion-mobility spectra below DetailLevel_FullData are not verified" unless
  peak picking was on, because writers first read a spectrum without its arrays.
- **Agilent: no silent defaults.** A calibration, record field,
  schema, number type or signal scale that is missing or not the verified one is refused instead of
  replaced by a default. No file that matched pwiz changes. See docs/differences/reader-agilent.md,
  "Modes that fail closed".
- **Shimadzu: no silent defaults.** An `.lcd` file is
  refused when a value that sets m/z, polarity or the precursor is missing or was never observed,
  instead of being read with a default: the number of the calibration table, the mass correction
  entries, unknown calibration table fields, and unverified SRM block modes. No file checked against pwiz is affected.
- **Bruker TDF/TSF: missing values no longer fall back silently.** A ddaPASEF precursor without a
  monoisotopic m/z takes the isolation m/z as its selected ion, as pwiz does, instead of the largest
  peak's (equal but for the last bits in every file seen). ddaPASEF rows without a precursor are not
  isolations, diaPASEF rows and windows in a ddaPASEF run are ignored, and TSF frames with no peaks
  have no spectrum, all as the oracle does. A TSF whose HasLineSpectra or HasProfileSpectra is
  missing or not 0 or 1 is refused, as are missing or non-numeric values in FrameMsMsInfo,
  PrmTargets and chromatography-data.sqlite.
- **Waters: two refusals lifted.**
  - `peakPicking` (any form) on profile drift-bin (ion mobility) and SONAR-block spectra no
    longer fails closed: it runs the open local maximum picker, as for every other vendor
    (decision of 2026-12-20: one open picker, no vendor picking). Drift-bin m/z differ from
    MassLynx by up to 3e-7 relative, so picked peaks differ from pwiz on some spectra
    (HDDDA_Short_noLM 99 of 400, HDMSe 150 of 400).
  - `--ignoreCalibrationScans` on a file with a lock mass function drops that function's spectra
    and changes nothing else, chromatograms included, equal to pwiz 3.0.26121 on public
    PXD026505 (Xevo G2-S MSe) and PXD084819 (Xevo G2-XS DDA, also with `--ddaProcessing`),
    0 differences.

  The `rawbridge` library's read report notes the Waters drift-bin difference. See
  docs/differences/reader-waters.md.
- **Waters round 2.** Each matches pwiz 3.0.26121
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
  Left out with a warning: MRM functions with more than 32 transitions. Still refused:
  `--ddaProcessing` on SONAR, HDMSe and MSe (pwiz fails these too, "Incorrect acquisition type"),
  `--reportSonarBins`. See docs/differences/reader-waters.md.
- **API: types marked `#[non_exhaustive]` before the first 0.1 publish.** Outside the defining crate
  these can no longer be built with a struct literal (also not with `..Default::default()`) or
  matched without a wildcard arm, so 0.1.x can add fields and variants without a breaking release.
  Read their fields as before; build the few that have `Default` with `T::default()` and assign
  fields. The policy is in docs/rawbridge/PUBLISH.md ("API stability in 0.1.x"). Marked:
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

- **Shimadzu: scan header flag 0x25.** Scan header byte 0x25 = 1 (57 scans of MTBLS14820)
  is accepted; the value width is now the byte at 0x24. MTBLS14820 (negative DDA, 7463 scans)
  matches pwiz except the TIC.

- **Thermo: wideband activation scans read.** Scans with wideband
  activation (preamble byte 32 = 1) no longer fail closed: the filter string carries `w` after
  `d`, as pwiz writes it on PXD022452 (LTQ Orbitrap Velos, 25754 `d w` CID MS2, parity tier A).
  `w` together with `t`, `cv=` or `sa` gives a warning (order unobserved); `r d w` and PDA
  controllers are read since Thermo round 2 (below). See docs/differences/reader-thermo.md.
- **Thermo round 2.** Each mode matches pwiz 3.0.26121 on a public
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

  TSQ SRM, as `SRM SIC q1,q3` chromatograms and with
  `--srmAsSpectra`, checked on TSQ Altis (RAW 66, Xcalibur 3.4.3268.22;
  PXD072595, PXD064022) and TSQ Quantum (RAW 63, Xcalibur 1.4, flat peak records; PXD020246),
  positive polarity; FAIMS with turbo ion trap (`cv= t d`, MSV000098360). Filters are listed
  with numbers compared as numbers (330.681 before 1008.046).

  Read with a warning, because msconvert's output for them was not seen: filter strings with `sid=` beside
  `cv=`, `r`, `w` or `sa`, and lock mass on other scans than full MS1; SRM on other instruments or in
  negative polarity. Left out with a warning: SIM chromatograms of files with both polarities, and
  unknown analog channels. Still refused: an SRM scan without Q3 ranges, analyzer code 6 on any scan
  type but SRM, CRM/Q1/Q3, any non-SRM scan of a flat-peak file, and format 63 SRM outside the
  verified layout.

  rawbridge-thermo public API: `ScanEvent` gains the public field `source_fragmentations:
  Vec<f64>` (breaks struct literals outside the crate),
  `RawFileReader` gains the public field `scan_event_templates` and the method `scan_event_at`,
  and the new module `controller_data` (`ControllerInstrument`, `AnalogPoint`, `PdaScanInfo`,
  `PdaSpectrum`; `RawFileReader::controller_instrument`, `analog_points`, `pda_index`,
  `pda_spectrum`). See docs/differences/reader-thermo.md.
- **mzMLb and mz5 in the default build, through pure-Rust HDF5.**
  mzMLb and mz5 are read with `hdf5-pure` 0.48.0 (pinned; no C, no CMake) in
  every build. How they are written depends on `rawbridge-cli`'s feature `hdf5-c-write` (off by
  default, on in release binaries):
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

- **C dependencies are optional.** `rawbridge-cli` has two cargo features, off by default and on in
  release binaries: `hdf5-c-write` (above) and `pwiz-zlib-bytes`, C zlib for every zlib stream, so that
  compressed arrays are byte-identical to pwiz's. Without it, zlib-rs writes them: decoded values are
  identical, compressed bytes and `encodedLength` can differ. A default `cargo install rawbridge-cli`
  therefore builds neither HDF5 nor C zlib; libzstd remains (zstd writing, mzPeak/miniTDF Parquet).
  zstd arrays are read with ruzstd (pure Rust, values equal to libzstd's on every fixture), and the
  `rawbridge` library's default features build no C.

- **Local maximum peak picking is faster on spectra with many gaps.** Filling in missing zero samples now
  takes time linear in the number of samples, not quadratic. The output is the same bit for bit.

- **Thermo EThcD scans report EThcD, not ETD.** Scans flagged EThcD now carry ETD plus a
  supplemental beam-type CID activation, the supplemental collision energy from the HCD reaction and
  `sa` in the filter string, as pwiz does. ETciD scans are read the same way with CID as the
  supplemental step. Before, rawbridge-thermo named these scans ETD and `rawbridge convert` refused
  them. Code that reads activation from rawbridge-thermo's `qualified_activation` sees EThcD for
  these scans. See [docs/DIFFERENCES.md](docs/DIFFERENCES.md#behaviour-changes).

### Fixed

- **`precursorRefine` writes the stored centroids of Agilent Q-TOF spectra,** as msconvert does. It wrote their
  profiles.
- **Library: Agilent values that were not what their name says.** `rawbridge convert` is unchanged.
  - `Precursor::intensity` is `None`. It was the total ion current of the MS/MS scan, which msconvert writes there.
  - Pump and detector traces have the values and unit of the file: a flow of 0.4 mL/min was 4e-7 microliters per
    minute, a pressure in bar was given in pascal, and mAU was called absorbance units.
  - The collision energy of an MRM scan or transition is `None` when the file does not say it. It was 0.
  - A read without peaks has the base peak of an ion mobility spectrum.
  - `tic` and `base_peak_intensity` of a Q-TOF spectrum are on the scale of its peaks. They were times a factor of the
    scan, up to 9 for MS/MS, which msconvert applies.
- **timsTOF: large imaging runs open.** A `Frames` table of more than about 1.05 million frames (TSF) or 710,000 (TDF) was
  refused; the limit on metadata now grows with the size of the file.
- **timsTOF: in-source and broad-band CID (`ScanMode` 3 to 5 of a TDF) are written as in-source CID,** as msconvert writes
  them, by `rawbridge convert` too. They were CID. Not for TSF.
- **Library: no `tic` and base peak for a part of a timsTOF frame,** a PASEF isolation window or a single mobility scan. They
  were those of the whole frame. `rawbridge convert` still writes them, as msconvert does.
- **Library: no `tic` for a single drift or SONAR bin of a Waters scan.** It was that of the whole scan.
  `rawbridge convert` still writes it, as msconvert does.
- **Library: Waters precursor m/z and collision energies are the stored values.** They had six digits, as in msconvert's
  mzML: up to 5 ppm off at m/z 1000. `rawbridge convert` still writes those.
- **Library: the `tic` of a Waters scan is the stored value.** It was rounded to an integer, as msconvert writes it and
  `rawbridge convert` still does.
- **Library: timsTOF frames with data that are no spectra are counted** in `ReadReport::excluded`: TSF frames with a profile but
  no line peak, and diaPASEF frames without a window. msconvert leaves them out too.
- **timsTOF: the mobility of merged ddaPASEF peaks is weighted by the intensities returned,** no longer by the counts before
  they are scaled to the accumulation time.
- **Library: mzML and mzMLb arrays stored as integers are read,** of spectra and chromatograms. The spectra had no intensities,
  the chromatograms no points, and peak picking failed.
- **Library: a normalized collision energy an mzML file states (MS:1000138) is read,** and marked as normalized.
- **Library: `scan_window` of an mzML scan with several windows is their whole range,** as for Thermo files, no longer the first.
- **`rawbridge convert` never replaces a file it was given or has just written.** `run.mgf run.mzML`,
  a `--merge` named like one of its inputs, and two inputs with one run id lost data without a word,
  as in msconvert. They are errors now, and `--outfile` with several inputs needs `--merge`.

- **`rawbridge convert` takes a file whose name has `[ ]`.** The name was a pattern, and no file was
  found.

- **`--merge --mzXML` is refused.** It wrote a file without spectra, as msconvert does.

- **`--report` counts the spectra and chromatograms in the output file.** It counted those the
  writer read, also the ones the format leaves out (MS1 spectra in MGF).

- **mzML and mzXML files in ISO-8859-1 or windows-1252 are read.** One such letter was an error.

- **A damaged mzML index can no longer shorten a run.** The library reads all spectra when the index
  lists fewer than the file states; where the gap shows only while reading, it is an error.

- **mzPeak: a member that does not match its CRC-32 is an error.** It was read as it was.

- **Library: chromatogram arrays described in a parameter group (mzML, mzMLb), and an MGF precursor
  intensity after a tab.** The first was an error, the second was missing.

- **Library: SCIEX scans of an incomplete last cycle are counted in `ReadReport::excluded`.** An acquisition stopped within
  a cycle leaves scans that msconvert leaves out; so does the library, and it now says how many. Spectra are unchanged.
- **Library: `Run::info` gives the acquisition type of the SCIEX sample's own method,** not of the file's first.
- **SCIEX: TOF samples after one with an incomplete last cycle are read.** The spectra of every later sample of the file
  were refused.
- **mzMLb and mzPeak input could give a spectrum the peaks of another one, or fail,** when several threads read it, which
  `rawbridge convert` does by default on a machine with several cores. All threads moved one shared position in the file; now each read has its own.
- **`--report PATH` no longer overwrites other files.** With the path of an input, also through a link, it emptied that input.
  An existing file is replaced only if it is an earlier report or empty, and a path inside an input folder is refused.
- **mzMLb: damaged Blosc arrays with a Fletcher32 checksum are an error.** The checksum was not checked, so the damaged
  values were returned.
- **`--mzMLb -o -` writes plain mzML,** as msconvert does. It always failed.
- **A small damaged file can no longer ask for gigabytes** with the array length it states: compressed mzML and mzXML arrays
  first get only the memory their compressed bytes can fill.
- **mzPeak: a polarity of 0 is unknown,** not positive.
- **Library: a `count` or `count-after-ties` threshold of NaN is an error,** not a panic or an empty spectrum.
- **Library: the precursor of a Thermo MS3 scan** is the ion isolated for the MS3, not the MS2 precursor: isolation target
  and window, and the selected m/z where the file states no monoisotopic m/z. It was wrong on every MS3 scan with the
  default `thermo.precursors = "reader"`, SPS-MS3 included, where it is the first of the ions isolated together.
  `rawbridge convert` and `"msconvert"` had it right.
- **Library: Thermo activation and collision energy** are there for every scan msconvert has them for: CID, UVPD, SRM, MS3 and
  higher, HCD of older instruments, and proton transfer. They were missing without a word.
- **Library: `Spectrum::filter_string` of Thermo files is the filter string msconvert writes,** with activations and energies
  (`@cid35.00`), `cv=`, `msx` and the file's m/z precision. It was a string of rawbridge's own.
- **Library: which Thermo collision energies are normalized.** Stepped energies are marked, also with
  `precursors = "msconvert"`, and energies set in electronvolts no longer are. The collision energy of EThcD and ETciD is
  the supplemental step's, not the ETD reaction time.
- **Library: Thermo scans with several ions isolated together** (MSX, SPS): the isolation window is the listed ion's, no longer the
  span of all windows, and there is no charge, since the file has one for all.
- **Library: the precursor scan of LCQ MS2 scans** is the survey scan, no longer the zoom scan between them.
- **Thermo: IRMPD scans are read** by `rawbridge convert` as by msconvert (`@modeC`, CID); the library calls them IRMPD.
- **Library: spectra of a Thermo photodiode array detector** are counted in `ReadReport::excluded`.
- **Thermo: SIM and SRM chromatograms of ion-trap profile scans** are summed from the profile, with a warning; they were zero. This
  changes `rawbridge convert` for such files only.
- **Library: `Spectrum::mass_analyzer` of Thermo TSQ and LCQ files** is the quadrupole and the ion trap. It was `None`.
- **Library: a normalized collision energy is marked as one** with `thermo.precursors = "msconvert"` too
  (`collision_energy_is_normalized`). It read as electronvolts.
- **Library: drift and injection times of an mzML file are converted to milliseconds.** A time stated in seconds was passed on
  as milliseconds. A time whose unit is no unit of time is left out.
- **Library: ion mobility arrays and dissociation methods named in a `referenceableParamGroup`** of an mzML file are read. The
  array and the method were missing without a word.
- **timsTOF: a diaPASEF file without any frame opens as an empty run.** It panicked.
- **Library: Shimadzu triple-quadrupole MS1 and SIM scans have no precursor.** They had the one msconvert writes, the start of
  the m/z range or the first ion. `rawbridge convert` still writes it.
- **Library: Shimadzu quadrupole scans say what they are.** Precursor ion and neutral loss scans have their own `spectrum_type`,
  no `selected_mz` and no isolation target; they looked like product ion scans of the fixed product ion or the loss. SIM scans are
  `Sim`, with no `scan_window` (it ended at 0). Single-quadrupole scans are `Ms1`, not `Msn`. `mass_analyzer` is the
  quadrupole, not time-of-flight. `rawbridge convert` still writes msconvert's terms, so mzML made by either has them.
- **Shimadzu: `convert` no longer refuses a run whose instrument model is unknown.** It writes `Shimadzu instrument model`, with
  a warning. The name in such a file can be a computer's. msconvert refuses these files without
  `--ignoreUnknownInstrumentError`; the output is the one it writes with that flag.
- **Library: no `base_peak_mz` for a scan that recorded nothing,** where msconvert writes 0, outside the scan window. With its
  peaks read, all of intensity 0, it was the first m/z.
- **Thermo: long runs no longer need gigabytes of memory.** The trailer record of every scan was kept for the whole
  conversion; now a scan's record is read from the file when the scan is converted. Native IDs are made when asked for, and not kept
  twice for every scan. The output is the same.
- **Shimadzu: triple-quadrupole scans are read:** full, product ion, precursor ion and neutral loss scans, and SIM. Such
  runs were refused. All 28,363 spectra of five public files have msconvert's m/z, intensities, precursors and times. Base
  peak and TIC of profiles are taken from the profile, not from Shimadzu's peak picking as msconvert's, with a warning.
- **Waters: MRM runs of newer triple quadrupoles give their chromatograms.** Values stored in 4 bytes were not read, and
  every SRM chromatogram was left out with a warning (212 of 212 in PXD045304, Xevo TQ-XS). They equal msconvert's,
  as do the spectra of `--srmAsSpectra`.
- **Waters: a run that gives no spectra and none of its MRM or SIR chromatograms is refused** with the cause. It was
  written with the TIC alone and exit code 0.
- **Waters: ion mobility runs with drift points of intensity 0, or summed intensities above 2^21, are read.** Such a run
  was refused at the first scan that had one: "the bins do not sum to the drift-summed spectrum" (62 of 459 scans of
  MSV000102379).
- **Shimadzu SRM: saturated points were read 100 times too high, and intensities are now smoothed as msconvert's.** A
  stored intensity with its top bit set was read as 2,167,483,648 and not 20,000,000 (three points of MTBLS16604), and the TIC
  with it. msconvert returns SRM chromatograms smoothed by settings in the file; rawbridge wrote the stored counts. With
  the default settings that changed 0 to 19% of the points a little; with stronger ones nearly all
  (MTBLS16604: peak intensities up to 3.0 times msconvert's). All 1,139,186 points of 16 files are equal now, and so is
  every TIC msconvert writes. The TIC of Q-TOF runs follows the same settings; other than the default ones were ignored
  without a warning. The library's `SrmFile::chromatogram` still gives the stored counts.
- **Shimadzu SRM: segment numbers, and with them ids and order, are msconvert's.**
- **Shimadzu Q-TOF: the calibration table is the one the file names.** It was guessed from the instrument serial number,
  which gives m/z about 1.5 ppm off in some files (MSV000084197, refused until now for another reason). m/z ties round as
  msconvert's, and `fileContent` lists MSn spectra when msconvert does.
- **Shimadzu DDA: precursor charges are written,** the same as msconvert's in 42,374 MS2 scans of ten public runs. They were
  left out, without a warning.
- **Shimadzu: more runs are read.** SRM in negative polarity, of older LabSolutions versions and of the LCMS-8040; Q-TOF
  runs that were never mass corrected, that hold centroids only, of LabSolutions 5.120, or with a peak at the edge of the
  m/z window. Of 25 public runs drawn at random msconvert reads 18; rawbridge read 3 and reads all 18 now, equal in every
  spectrum and SRM point (msconvert's TIC for DDA runs is still left out). See docs/differences/reader-shimadzu.md.
- **Agilent: more runs are read.** Triple quadrupole MRM of newer software (B.07 to 12.3; 12 and 16 bytes per point),
  with retention time windows, both polarities, and collision energies that only the acquisition method holds; single
  quadrupoles (GC-MS, electron ionization); SIM, alone or with full scans; ion mobility demultiplexed after the run, and
  all-ions frames at a fixed energy; Q-TOF scans whose points are not stored. Eleven of 25 public Agilent runs
  drawn at random were refused for these. msconvert reads 24 of the 25; no spectrum compared differs in m/z or intensity.
- **Agilent ion mobility:** the zero that closes each drift scan in a combined frame has msconvert's m/z. It was off by
  up to 1e-9 relative, and by 2e-5 after two points that are not neighbours. `fileContent` lists centroid spectra too when the
  method stores both.
- **SCIEX: three kinds of run are read that were refused:** TOF product ion scans of fixed precursors (PXD002537,
  TripleTOF 6600), methods whose first device is not the mass spectrometer (PXD001561, QSTAR Elite), and `.wiff` files
  that hold their scans themselves, without a `.wiff.scan` (MTBLS664, QTRAP 5500).
- **SCIEX: the base peak chromatogram of data-dependent TOF runs** is 1, as in msconvert, and not 0 at empty scans of an
  experiment whose first scan has data: 9184 of 182249 points of MSV000079132. Spectra were not affected.
- **Waters: Q-TOF DDA runs of 2001 are read.** Their scan statistics are named `SetMass` and `CollisionEnergy`, without
  a space, and the run was refused for want of a Set Mass (MSV000069968). Precursors and collision energies are
  msconvert's.
- **Waters: ion mobility scans with ions at the start of the mass range keep their zero-intensity points.** They were left
  out of the whole scan, with a warning, because it was not known how msconvert writes such a scan. `peakPicking` then
  missed peaks: 33% of them in 390 of 11,836 frames of PXD023738, 23% in 4 of the first 14 scans of MSV000094672.
- **Waters: a few profile m/z were one single-precision step too high** (at most 0.12 ppm, 1 to 3 points in about 5% of the
  spectra of PXD045994). A flag stored below the mass was read as part of it.
- **Thermo: the isolation window center includes the scan's isolation offset** where msconvert adds it: MSn scans whose
  monoisotopic m/z is further from the reported m/z than the isolation width plus the offset. It was too low by the
  offset, 0.3 m/z in 218 of 31697 MS2 scans of PRIDE PXD003558, and so was the selected ion m/z that falls back to it.
- **A run is not refused for something its spectra do not need.** An unknown pump, detector, trace unit, ion source,
  serial number, date or frame count stopped the whole run, in the library too, except Thermo's default path. Such a
  part is left out now, with one warning that names it (stderr, `ReadReport.notes`). Thermo, Bruker, Agilent,
  Shimadzu, UIMF and Mobilion; each reader's page in `docs/differences` lists its cases.
- **The instrument's name alone does not refuse a run:** Thermo SRM and RAW 57 to 63 on other models,
  prm-PASEF and Synchro-PASEF on other instruments, and Shimadzu quadrupoles of models that were
  not compared are read with a warning. So are Agilent All Ions, Targeted MS/MS and 6560 ion mobility runs of any Q-TOF model and
  writer, and all three and profile-only runs in either polarity. Mobilion runs in negative polarity are read.
- **`rawbridge convert` converts the other samples** of a file when one cannot be read, and reports that one, as
  msconvert does.
- **Waters: `peakPicking` on ion mobility spectra gives a warning.** Their m/z differ from msconvert's by up to 3e-7
  relative, so a few peaks can be picked differently. The peaks are the same as before. The library had this note
  for every Waters run; now only runs with ion mobility get it.
- **Waters: no second point at the same m/z.** Where a scan stores two neighbouring points of equal m/z, msconvert
  returns the first only (except at the start of a scan); both were returned. Seen in quadrupole centroid scans: 36
  of 279 scans of one fixture.
- **Waters: runs whose spectra can be read are read.** Refused before: positive-ion SIR and quadrupole MS2 functions,
  SIR functions with several masses, unknown storage layouts and function types, missing or cut trace files,
  incomplete ion mobility side files, other values of `ADC Pushes Per IMS Increment`, paths with non-ASCII
  characters. They are read as msconvert reads them; what is left out gives a warning. Runs whose m/z calibration or
  precursors are missing are still refused. See docs/differences/reader-waters.md.
- **Agilent: ordinary Q-TOF DDA runs are no longer refused** because two MS/MS precursors lie close to 10 ppm
  apart (PXD031402, PXD028577). The limit up to which pwiz averages neighbouring precursors is now known
  exactly.
- **Agilent: more DDA runs are read:** 6520 runs with a capillary and a nano pump, scans without points in
  centroid-only runs, runs without a `ChromScaleFactor` (6530), and profile-only runs of any Q-TOF model (6538). Which signals of an LC
  module are written follows msconvert for 57 module types.
- **SCIEX: runs are no longer refused for what the spectra do not need.** Any instrument is read (TripleTOF
  4600, 5600+, 6600+, X500, QTRAP and Triple Quad of any number), with the model msconvert writes; negative MRM, EPI and
  Q1 or product ion scans no longer depend on it. One sample without data, of another instrument or cut short fails
  or warns by itself; the other samples are read. LC traces in other units or rates, unnamed transitions, a missing log,
  start time, collision energy or scheduled window, and diode array data no longer stop a run: they are
  written as msconvert does, or left out with a warning. `--ignoreUnknownInstrumentError` works for SCIEX.
  See "Odd files" in docs/differences/reader-sciex.md.
- **Library: `Spectrum::mz` is ascending in every format,** as documented. Orbitrap Astral files store a few MS2
  centroids out of order (1932 scans of 31 PRIDE PXD066701 files, by up to 0.057 m/z), and they were returned so;
  they are sorted now, with their intensities. A spectrum with a per-peak ion mobility array keeps msconvert's
  order, which is by mobility for some vendors. `rawbridge convert` keeps msconvert's order everywhere.
- **Thermo: damaged centroids are refused.** A centroid list whose m/z falls by more than 1 from one peak to the next
  is an error; msconvert writes it, with intensities up to 1e34 in one damaged download. Profile spectra of
  such a scan are still read.
- **Library: Thermo scans stored as a profile only are no longer empty without a word.** Ion-trap zoom scans, and full
  scans acquired in profile mode, have no stored centroids and came back without peaks (3,325 scans in 5 of 815 local
  files; no Orbitrap scan). `peak_picking.enabled` now centroids them, equal to msconvert's `peakPicking false 1-`. With
  it off they stay empty, with one warning per run and the count in the new `ReadReport::empty_profile_only`. Scans with
  stored centroids are unchanged either way. A build with the `thermo` feature alone refuses `peak_picking.enabled`.
- **Library: Thermo runs whose master scan numbers cannot be right give one warning** with the count: a number outside
  the run, not earlier than the scan, or of a higher MS level. Precursors are unchanged: where the number is not an
  earlier scan, the master scan was and is derived from the scan events. No ordinary local run has such a number.
- **Waters: scans that are lost give one warning per run,** which names the functions: `_FUNCnnn.DAT` or `_FUNCnnn.IDX`
  missing, and neutral loss and gain functions. They were left out without a word, as msconvert does except for
  a missing `.IDX`, where it fails. Output and exit code are unchanged.
- **Library: Waters scans that are not spectra of the run are counted in `ReadReport::excluded`,** with the reason:
  lock mass scans under `waters.ignore_calibration_scans = true`, SRM/MRM and SIM scans (chromatograms), and the scans
  of functions that give no spectra (neutral loss and gain, unknown types, no `.DAT` file, a lock mass function
  without a known calibration). Spectra and defaults are unchanged.
- **Library: ultraviolet spectra are no longer MS1.** Spectra of a diode array detector (Waters, Agilent, and mzML,
  mzMLb and mz5 written from such runs) came back with `ms_level` 1 and wavelengths in `mz`, so a search or a feature
  finder would have read nanometres as m/z. They have `ms_level` 0 now: `Run::ms_level(1)` leaves them out,
  `Run::ms_level(0)` gives them, `Run::spectra` and `Run::get` still return them, and the read report says how many were
  read. msconvert writes them without an MS level; `rawbridge convert` is unchanged. A mass spectrum without a stated
  level is still 1.
- **Library: picked ion mobility frames keep their ion mobility.** With `combine_ion_mobility_spectra` and
  `peak_picking`, `Spectrum::ion_mobility` was dropped without a word (Agilent, Waters, Mobilion), as msconvert does.
  Every picked peak has it now; m/z, intensities and their order are the same. The `cwt` picker adds up all scans
  before it picks, so its peaks have none: one warning, also in `ReadReport.notes`. `rawbridge convert` is unchanged.
- **Library: Shimadzu single quadrupole scans are MS1.** They came back with `ms_level` 0, which msconvert writes for
  them; they are full scans without a precursor. Level 0 now means only "not a mass spectrum". `rawbridge convert`
  still writes 0.
- **Library: no base peak at m/z 0.** For SCIEX TOF spectra whose largest count is that of the first record,
  msconvert writes the m/z of time bin 0 (7e-8), and `Spectrum::base_peak_mz` passed it on (MTBLS851, PXD066161). It is
  the m/z of the most intense peak now, or `None` when the peaks were not read. `rawbridge convert` writes what
  msconvert does.
- **Library: no invented precursor m/z for all-ion spectra.** `Precursor::selected_mz` held the placeholder
  msconvert writes, the middle of the scan window, as if an ion had been selected: Waters MSe, HDMSe and SONAR, Agilent
  All Ions, Bruker bbCID, Thermo AIF, Mobilion and UIMF; and the loss for constant neutral loss scans. It is `None` there now, also
  when such an mzML is read. The isolation window, activation and collision energy stay, and `rawbridge convert`
  writes the same mzML as before. Thermo AIF spectra also name their activation, HCD, which was empty.
- **Thermo: LCQ, ECD and all-ion fragmentation.** `rawbridge convert` reads LCQ Deca XP files (RAW 57), ECD on LTQ
  FT (RAW 62), and HCD scans whose window is not around an ion: Q Exactive AIF and wide windows. All were refused.
  The library also reads files of the model "LCQ", which msconvert does not know, and names ECD. An ion
  injection time or monoisotopic m/z that a file does not store is written as 0, as msconvert does.
- **Thermo: ETD scans with supplemental activation and one stored reaction** (LTQ Orbitrap Velos,
  Orbitrap Velos Pro and other ion traps) get "sa" in the filter string and the supplemental CID step. Both
  were left out.
- **Bruker timsTOF: recalibrated runs are read with their recalibration.** A run recalibrated in
  DataAnalysis, MetaboScape or TASQ, or with an online lock mass, holds the result in
  `calibration.sqlite`, which was ignored without a warning: TSF m/z, and TDF m/z and 1/K0 for
  users of the reader crate (`rawbridge convert` refused the eight TDF runs tested for another
  reason, next entry). On one public run that is a median of 17 ppm, at most 733 ppm, and 4% in 1/K0.
  m/z and 1/K0 now equal pwiz's. A calibration state that cannot be applied is refused.
- **Bruker TDF: runs whose accumulation time varies from frame to frame convert.** They were
  refused; each frame's intensities are scaled by its own time, as pwiz does.
- **Bruker TDF: 1/K0 equals pwiz's in every bit**, the diaPASEF `WindowGroup` userParams included,
  and is right for runs with negative TIMS voltages (timsTOF HT, negative mode), where it was
  negative or missing.
- **Bruker TDF: ion source code 18 is ESI, not MALDI,** as pwiz writes it (seen on a timsTOF HT and
  a timsTOF fleX MALDI 2 run with LC).
- **Bruker BAF: micrOTOF-Q profiles with steep peaks had wrong intensities.** From the first step of about 2000 counts or
  more between two samples, the rest of the spectrum was wrong, without a warning. All 601 profiles of a public run now
  equal pwiz's.
- **Bruker BAF: `Calibrator.ami` is read as pwiz reads it.** After a lock-mass calibration it holds one calibration per
  spectrum, but the first was used for all: up to 1.1 ppm off in one public run, without a warning. A calibration of
  another form than the spectra's was ignored (110 ppm in one run that `rawbridge convert` refuses for its writer). m/z
  now equal pwiz's to rounding; a file that cannot be used is refused.
- **Bruker BAF: recalibrated runs are read with `calibration.sqlite`,** as pwiz reads them. The reader crate ignored it
  (median 4.4 ppm, at most 59 ppm off on one public run). `rawbridge convert` refused the affected public runs tested,
  or found the same recalibration in `Calibrator.ami`. See docs/differences/reader-bruker-baf.md.
- **Waters: ion-mobility scans with few points are read.** A drift-resolved scan with no non-zero
  points, one, or a few close together stopped the conversion with "off the square-root index grid"
  or "fewer than two non-zero points" (SYNAPT XS DDA, PXD028735). Its zero-intensity points are now
  placed with the index grid of another scan of the same function.
- **Thermo: five silent defaults that could give wrong data.**
  In the library, SRM (TSQ) precursor m/z and collision energies were wrong on up to 22% of a
  file's scans; `rawbridge convert` was right. A tiny first scan made a whole library read use the
  TSQ peak layout. An undecodable scan event stream, a missing trailer schema, an unknown MS level
  and profile data without calibration are now refused. See `crates/rawbridge-thermo/CHANGELOG.md`.
- **Agilent: a calibration saved after the acquisition is applied.** `MSUserCal.bin` (MassHunter
  Qualitative Analysis, "save new calibration to whole datafile") was ignored without a message, so
  m/z came from the original calibration (30 ppm away in a public run). Now as in pwiz. See
  docs/differences/reader-agilent.md, "User calibrations".
- **Agilent 6560: runs recalibrated with IM-MS Reprocessor** are read with the calibration pwiz uses,
  the mean over the frames, or refused; each frame's own calibration gave m/z up to 11 ppm away.
  The rule rests on one public run (MSV000090864, 29 frames), so only its kind of recalibration is
  accepted.
- **Waters: no silent defaults.** A file is refused when a value that decides m/z, intensity, drift
  time or precursor is missing or unexpected, instead of being read with a default (for example, a
  calibration line that could not be parsed left the m/z uncalibrated). No file on hand is affected.
  See docs/differences/reader-waters.md, "Missing or unexpected values".
- **Bruker BAF: guessed values are refused.** Files whose m/z
  calibration, spectrum index, scan mode or scan range would have come from a default no oracle
  verified now fail with a message instead of converting: for example a polarity-switching Q-TOF
  run, whose second polarity was given the first one's calibration reference, or a broad-band CID
  scan reported as MS1. Every acquisition that matched pwiz still does. See
  docs/differences/reader-bruker-baf.md.
- **SCIEX TOF: a file-level calibration is honoured.** A file whose calibration table is flagged to use
  its file-level calibration, as pwiz does, was read with each scan's original one, without a
  warning. No public file on hand has the flag. See docs/differences/reader-sciex.md.

- **SCIEX library: wrong m/z in EPI scans with overlapping segments fixed.** `rawbridge-sciex` counted each
  segment of an ion-trap scan to its own end instead of the next segment's start, so points after
  the first segment were up to about 5 m/z too low (PXD009850, PXD001824); after an ER scan, EPI
  precursors and charge states came from the wrong slot. `rawbridge convert` had the right m/z.
