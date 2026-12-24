# reader-bruker

Bruker timsTOF TDF and TSF input (`crates/rawbridge/src/adapters/bruker`, package `rawbridge::adapters::bruker`).

pwiz reads these formats through Bruker's timsdata SDK. The clone reads them with sage-plus-tdf 0.3.0 and
reconstructs what the SDK reports from the TDF/TSF tables and from msconvert 3.0.26121 output (no vendor
binary, SDK header or vendor-authored source was consulted). The pwiz glue (`Reader_Bruker`, `SpectrumList_Bruker`,
`ChromatogramList_Bruker`) is ported line by line, and so are the spectrum enumeration and TIC/BPC rules of
the TimsDataImpl constructor in pwiz's own `pwiz_aux/msrc/utility/vendor_api/Bruker/TimsData.cpp` (with
TimsData.hpp) at ed8dc8a (Apache-2.0, pwiz-authored; see NOTICE).

## Reconstructed SDK behaviour (evidence)

- **Per-scan spectra.** One spectrum per frame and mobility scan, empty scans included, id `frame=F scan=S`
  with S 1-based. diaPASEF frames list only the scans inside a window (the oracle omits the gap scan between
  the two windows of each diaPASEF.d frame). `allowMsMsWithoutPrecursor=false` keeps only window scans of
  ddaPASEF frames (pwiz reference `...-ms2-noMsMsWithoutPrecursor-centroid.mzML`).
- **Combined spectra** (`--combineIonMobilitySpectra`). One spectrum per ddaPASEF precursor row or diaPASEF
  window (sorted by first scan), otherwise one per frame; frames with `NumPeaks = 0` have none (386 rows of
  28 empty frames are absent in the Ultra 2 oracle). Id `merged=I frame=F scanStart=B+1 scanEnd=E` over 0-based
  scans `[B, E)`. Arrays are the peaks of each scan in scan order, each with its scan's 1/K0 (no merging, no
  sorting). The scanList lists 0-based `frame=F scan=s` refs when fewer than 100 scans.
  `ion mobility lower/upper limit` are 1/K0 of scans `E-1` and `B`.
- **Intensities.** Zstandard frames (TimsCompressionType 2) of schema 3.x report
  `round(count * 100 / AccumulationTime)`: counts normalized to 100 ms, the scale of the file's own
  `Frames.MaxIntensity`. Every point of diaPASEF.d (100.008 ms), the timsTOF HT (100.008 ms) and SCP
  (179.96 ms, stored 1054 -> 586) cells matches. LZF frames (TimsCompressionType 1) of schema 1.x/2.x
  (Hela_QC_PASEF, 107.256 ms; ThyroglobMRM) are reported as stored. Only these combinations are accepted,
  and the zstd rule only when every frame has a positive AccumulationTime; anything else fails
  closed with the reason. Each frame is scaled by its own time: every point of eight public runs whose time
  varies from frame to frame matches (MassIVE MSV000094038, MSV000095216, MSV000096291, MSV000096293,
  MSV000098263, MSV000100513, MSV000100748, MSV000101494; slices in `recalibrated_runs_match_the_oracle`). RampTime is not part of the rule: on the timsTOF fleX file MassIVE iprm
  250321_JB182_Pen12.d (AccumulationTime 201.872 ms, RampTime 200.024 ms in every frame) the first
  5000 spectra match the oracle at tier A, which dividing by RampTime would not (0.9% on 27,836 points
  of intensity >= 200).
- **TSF profile spectra.** pwiz prefers profile data when `HasProfileSpectra=1` (all MS levels not being
  centroided). The SDK's profile is the nonzero digitizer samples, each zero sample next to one, and the first
  and last samples of the digitizer range (`DigitizerNumSamples`), in TOF order, m/z from the frame's TSF
  calibration. All 51 profile spectra of the urine (50) and MALDI (1) references match point for point
  (intensity exact, m/z within 2e-15 relative). The `getProfileDataSize` the metadata level asks for is not
  visible in any reference; the reader gives the length of the data, so both levels agree.
- **Frames without peaks** (`NumPeaks = 0`, stored as an 8-byte header with no Zstandard payload; timsTOF
  Pro 2 and HT acquisitions have them). These frames have no per-scan spectra, and the frames after them are
  listed normally. In combined mode they have no spectrum. Shown by an empty ddaPASEF frame as acquired (PRIDE
  PXD036134, frame 341), and by one MS1 frame and one diaPASEF frame blanked the same way in public slices.
  The per-scan oracles match strictly. Test: `crates/rawbridge/tests/bruker_public_slices.rs`.
- **Public timsTOF Ultra and SCP slices.** Committed CC0 slices of PRIDE PXD070049 (timsTOF Ultra
  ddaPASEF), PXD039066 (timsTOF SCP ddaPASEF) and PXD036134 (timsTOF Pro 2) match the oracle per-scan and
  combined (`tests/fixtures/README.md`). A 2 MB local slice of the timsTOF Ultra 2 diaPASEF run in PXD070049 also
  matches.
- **Recalibrated runs (`calibration.sqlite`).** DataAnalysis, MetaboScape, TASQ and timsControl (online lock
  mass) store a recalibration as a calibration state in this database, beside `analysis.tdf` or `analysis.tsf`,
  which keep the calibration of the acquisition. pwiz asks the SDK for the recalibrated data. The SDK applies the
  state with the highest `Id` (not the latest `DateTime`) that has `HasFrameCalibrators` = 1 and covers every
  frame, for m/z and, in TDF, for mobility; it supplies both. States that do not cover the run are passed over;
  without one that does, the calibration of the acquisition applies. m/z comes from the frame's
  `FrameMzCalibration` row and the state's `DigitizerConstants`, without a temperature term. Precursor and
  isolation m/z from `analysis.tdf` are not changed, as in pwiz. As pwiz does, 1/K0 is read with the first
  frame of each `Frames.TimsCalibration` value. The state chosen must be readable: another m/z ModelType than 1
  or 2, missing rows, or an SQLite journal with content (`-wal`) fails closed. The oracle must be run on a
  writable copy: the SDK ignores the database in a read-only folder, without a message. Tests:
  `recalibrated_runs_match_the_oracle`, `the_calibration_state_is_chosen_as_the_sdk_does`.
- **1/K0.** Every value equals the SDK's bit for bit: the voltage ramp is the line through (C0, C2) and
  (C0 + C1, C3), evaluated as `(C3 - C2) / C1 * (scan - C4) + (C2 * (C0 + C1) - C3 * C0) / C1`, and
  1/K0 is `1 / (C6 + C7 / V)` of its magnitude (a timsTOF HT in negative mode records negative voltages).
- **m/z ModelType 2.** The correction polynomial belongs to the corrected m/z; the SDK takes one step from the
  uncorrected one and iterates only if that leaves 1e-5 Th or more. Corrections above 0.8 Th (real ones are a
  few mTh) are refused.
- **Truncated frames.** The pwiz copy of Hela_QC_PASEF cuts `analysis.tdf_bin` inside frame 6 (MS1, LZF,
  `NumScans` 100): the frame declares 1697220 bytes at offset 249856 of a 400000-byte file. sage-plus-tdf's
  `read_frame_allow_truncation` decodes its first 312 whole scans; the reference lists the first 100 (1391
  peaks), exactly the reader's first `NumScans` scans, so the SDK reads only the scans `NumScans` covers. A
  frame cut inside its `NumScans` scans fails closed (no reference shows what the SDK reports); a truncated
  Zstandard frame is an error in sage-plus-tdf.
- **Schema versions** seen with oracle output: TDF 1.0 (ThyroglobMRM), 2.0 (Hela_QC_PASEF), 3.1 (diaPASEF.d),
  3.5 (PXD036594 prm-PASEF), 3.6 (PXD037766 Synchro-PASEF), 3.7 (timsTOF SCP), 3.8 (timsTOF HT, Ultra 2);
  TSF 3.3 (urine, MALDI). A major version above 3, or a missing SchemaVersionMajor, fails closed. So does the
  SDK of pwiz 3.0.26121: a copy of the PXD036134 slice relabelled 4.5 makes the oracle exit with "TDF schema
  version 4.5 not supported.", and the reader's error carries the same words. No public file of schema 4 or
  later is known (2026-12-20).
- **Whole diaPASEF frames (Synchro-PASEF; `--passEntireDiaPasefFrame`).** The SDK reader passes each diaPASEF
  frame whole when asked, or by itself when a window group has nearly one window per scan (`MAX(NumScans)`
  of all frames minus the largest window count of a group is below 10, Bruker's DiagonalPASEF heuristic).
  Such a frame is one window over MIN(ScanNumBegin)..MAX(ScanNumEnd) of its group: per scan, every scan
  of the range; combined, one spectrum holding the peaks of the group's active scans (the scans of each
  window row in table order) with two more arrays, `scanning quadrupole position lower/upper bound m/z
  array`, giving each point its scan's isolation bounds (pwiz writes a scan's bounds over
  ScanNumBegin..=ScanNumEnd of each row, the last row winning). The header has the group's whole m/z range
  as isolation window, no selected ion and no collision energy; the TIC has one point per frame. Matches the
  oracle per scan and combined on a CC0 Synchro-PASEF slice (PRIDE PXD037766, committed). The
  `--passEntireDiaPasefFrame` option (Reader::Config only; msconvert 3.0.26121 has no flag for it) takes
  the same code path on ordinary diaPASEF; no oracle output exists for that combination, so it fails
  closed (below). pwiz's
  array-based rewrite of the combined isolation window has no effect (it changes a copy already added to
  the spectrum), so it is not ported.
- **prm-PASEF (MsMsType 10).** Read from `PrmFrameMsMsInfo JOIN PrmTargets` when there are no ddaPASEF or
  diaPASEF rows, as ddaPASEF windows: selected ion = PrmTargets.MonoisotopicMz (IsolationMz if not
  positive), charge from PrmTargets, collision energy, no precursor intensity; combined spectra take 1/K0
  (and so CCS) at scan 0, as pwiz's `avgScanNumber = 0` does; TIC points carry the frame's summed
  intensity. Matches the oracle per scan and combined on a CC0 slice of a timsTOF Pro prm-PASEF run (PRIDE
  PXD036594, committed). Other MsMsType values fail as the SDK reader does ("Unhandled msmsType").
- **Both modes accept only the acquisition the oracle verified.** Whole diaPASEF frames need
  InstrumentName `impacTEM-pt`, AcquisitionSoftwareVersion `3.0.21`, positive polarity and ScanMode 9 on
  every frame (PXD037766); prm-PASEF needs `timsTOF Pro`, `2.0.18.0`, positive and ScanMode 10
  (PXD036594). Any other instrument, writer version, polarity or scan mode fails with "… is verified only
  on …" rather than being assumed to read the same way.
- **MS/MS frames without isolation rows, overlapping windows.** Ported from TimsDataImpl: a ddaPASEF or
  prm-PASEF frame without rows lists all its scans per scan with no precursor (or its FrameMsMsInfo row's);
  combined, it has one spectrum but no TIC point, so msconvert fails writing the run with "number of
  chromatogram times (N) does not match spectrum count (N+1)", and so does the reader. A diaPASEF frame
  without a DiaFrameMsMsInfo row has no spectrum in either mode. An MS/MS frame of a non-PASEF file
  without a FrameMsMsInfo row lists its scans without a precursor; a TSF MS/MS frame without one is an MS2
  spectrum without a precursor. Overlapping windows each list their
  scans (a scan under two ddaPASEF windows appears twice, once per precursor); a per-scan diaPASEF spectrum
  takes the window with the largest first scan at or below it. diaPASEF windows of one frame with the same
  isolation m/z and width are one window over their scan union (`GROUP BY Frame, IsolationMz,
  IsolationWidth`). Matched against the oracle on edits of the public slices (`synthetic/` in
  `tests/bruker_public_slices.rs`; local only).
- **sortAndJitter (Reader::Config, `--combineIonMobilitySpectra`).** Combined points are ordered by m/z with
  MSVC's `std::sort` over their indices (rawbridge-filters `msvc_sort`, so equal m/z values keep the order
  pwiz's build gives them), then each run of equal m/z values is spread by 1e-8 steps. Matches pwiz's
  `-combineIMS` references (Hela_QC_PASEF, ThyroglobMRM; the pwiz test writes them with sortAndJitter on)
  exactly, the text of `ion mobility lower/upper limit` included.
- **Precursors.** ddaPASEF: selected ion = `Precursors.MonoisotopicMz` (`IsolationMz` when it is NULL
  or not positive), charge, intensity, isolation from `PasefFrameMsMsInfo`. A row whose `Precursor` is NULL
  or names no `Precursors` row is not an isolation (pwiz's JOIN), and `DiaFrameMsMsInfo` rows are not used
  and the `DiaFrameMsMsWindows` table is not written in a run with ddaPASEF rows (oracle: edited copies of the Ultra slice, `missing_values_follow_the_oracle`).
  diaPASEF: selected ion = window centre, no charge;
  MS/MS frames (`FrameMsMsInfo`, TDF and TSF): selected ion = TriggerMass, no collision energy (the oracle
  reports none although the column is filled).
- **CCS.** Mason-Schamp with N2 (28.0134), 305 K, ion mass `z * (m/z + m_e)`, constant 18509.8632163405;
  reproduces the oracle to 3e-15 relative. Per-scan spectra use the scan's 1/K0, combined spectra the
  precursor apex (`Precursors.ScanNumber`).
- **TIC/BPC.** One point per combined spectrum, in per-scan mode as well (the chromatograms do not depend on
  the spectrum mode; verified per-scan against the HT, Ultra 2 and SCP first-50k cells, whose chromatograms are
  the full-run ones, and the pwiz PRM/diaPASEF/6-frame cells). ddaPASEF/diaPASEF frames spread their n points over the time
  to the next non-empty frame of the same MsMsType (`t + j*step`, j = 1..n; the last such frame divides the
  previous step by n); ddaPASEF points carry the precursor intensity, diaPASEF points the frame's summed
  intensity, others SummedIntensities / MaxIntensity. Frame groups are ordered by their last point's time.
  `globalChromatogramsAreMs1Only` keeps MS1 frames with float-rounded times. The `ms level` array copies pwiz's
  bug: levels of spectra 1..N of the spectrum list. chromatography-data.sqlite traces are read from
  TraceSources/TraceChunks; MS traces reuse TIC/BPC as pwiz does. Trace units: Unit 2/3/4/5/6/7 are
  pwiz's TraceUnit of the same number (µL/min, bar, %, °C, counts, none; urine TSF, Ultra 2, SCP oracles);
  Unit 0 takes the unit from the description's `[unit]` suffix (urine `Pressure - [psi]` is written in psi); without a suffix
  (`System Pressure`, BAF MSV000091278) and for `[V]` (BAF MSV000102663) pwiz writes detector counts.
- **Metadata.** startTimeStamp is the local acquisition time truncated to seconds with `Z` (the offset is not
  applied). Source from GlobalMetadata `InstrumentSourceType` (1/6/13/18 ESI, 3/4/9/11 nanoESI, 2/12/14 APCI,
  5 APPI; others fail closed); a TSF whose first frame has ScanMode 20 is MALDI, whatever the code.
  A TDF of a MALDI run is labelled electrospray, as pwiz labels it (TimsDataImpl looks at the code only; oracle:
  frames of a timsTOF fleX imaging run, `maldi_tdf_matches_the_oracle`). Scan window = GlobalMetadata `MzAcqRange*`. sourceFile ids use the Windows separator
  (`X.d\Analysis.tdf`), and the reader hashes `analysis.tdf` itself when the pwiz name differs only in case.

## Cells below tier A

The pasef-6frames, TSF urine and TSF MALDI cells (all six cell kinds each) are tier A or B since sage-plus-tdf
0.3.0 (parity run of 2026-12-17, `~/.cache/msconvert-rs/e2e-tdf03`).

All local timsTOF cells (HT, Ultra 2, SCP; default and `--32 --zlib --noindex` on the first 50000 spectra,
and full `--combineIonMobilitySpectra`) are tier A.

## Not detected

A TSF without line spectra (HasLineSpectra 0) and with NULL `NumPeaks` is read from its profile spectra;
pwiz skips every frame whose `NumPeaks` is 0 or NULL and would list none. No such file is available.

## Modes that fail closed

- TDF schema major version above 3 (the SDK refuses it too), and TDF MsMsType values other than 0/2/8/9/10
  (the SDK reader throws "Unhandled msmsType").
- TSF profile spectra with no nonzero sample (the SDK may return the two edge samples or nothing, and pwiz
  would then fall back to the line spectrum), and frames whose `NumScans` scans reach past the end of
  `analysis.tdf_bin`.
- TSF with MsMsType other than 0/2, with neither HasLineSpectra nor HasProfileSpectra set, or with either
  flag missing or not 0 or 1 (the SDK refuses a missing or text HasProfileSpectra too).
- A value the reader needs that is missing from its table or of the wrong type (`FrameMsMsInfo`,
  `PrmTargets`). NULL is 0, as pwiz reads it.
- BAF, YEP, FID and U2 are not identified by this reader.

## Read with a warning (2026-12-24)

What no spectrum needs does not refuse a run. It is left out, with one warning per cause that names it
(stderr, and `ReadReport.notes` in the library):

- LC traces of chromatography-data.sqlite with no chromatogram type, with a damaged chunk, or whose unit
  mapping is unverified: any Unit other than 2-7, or Unit 0 whose description suffix is other than `[psi]` or
  `[V]` (this also covers every unit pwiz scales: mAU, mL/min, nL/min, mW, mbar, kPa, MPa, cP, mJ, µJ). All of
  them when the database cannot be read. The unit of a stored TIC or BPC is not looked at: the run's own is written.
- The ion source, when InstrumentSourceType is not a mapped code. An InstrumentFamily other than 9 is written as
  timsTOF, the only family that writes TDF and TSF.
- The diaPASEF window table (a userParam of the instrument) when the file has several TimsCalibration rows; each
  spectrum uses its own frame's calibration.
- Isolations (`PasefFrameMsMsInfo`, `DiaFrameMsMsInfo`, `PrmFrameMsMsInfo`) of frames that `Frames` does not list.
- prm-PASEF and whole diaPASEF frames on an instrument, writer version, polarity or scan mode other than the run
  compared with msconvert are read by the same rules, which are pwiz's (TimsData.cpp).

## Vendor peak picking

**`peakPicking vendor` returns the stored centroids (2026-12-21).** A TSF file without line spectra gets the local maximum picker, with a warning. See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking).

TDF data are always centroided, so `peakPicking vendor` gives the stored data. For TSF, pwiz's vendor
centroiding reads the line spectra; `SpectrumListBruker::spectrum_centroided` is that entry point (pwiz
`spectrum(index, detailLevel, msLevelsToCentroid)`), and the peakPicking filter calls it.
