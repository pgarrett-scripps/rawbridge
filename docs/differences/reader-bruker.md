# reader-bruker

Bruker timsTOF TDF and TSF input (`crates/rawbridge/src/adapters/bruker`, package `rawbridge::adapters::bruker`).

pwiz reads these formats through Bruker's timsdata SDK. The clone reads them with sage-plus-tdf 0.3.0 and
reconstructs what the SDK reports from the TDF/TSF tables and from msconvert 3.0.26121 output (no vendor
binary or vendor API source was consulted). The pwiz glue (`Reader_Bruker`, `SpectrumList_Bruker`,
`ChromatogramList_Bruker`) is ported line by line.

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
  and the zstd rule only when every frame has the same positive AccumulationTime; anything else fails
  closed with the reason. RampTime is not part of the rule: on the timsTOF fleX file MassIVE iprm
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
  matches. The text of its `WindowGroup` userParams differs from the oracle in the last bits of 1/K0, as for
  `pwiz-bruker-diapasef`.
- **Truncated frames.** The pwiz copy of Hela_QC_PASEF cuts `analysis.tdf_bin` inside frame 6 (MS1, LZF,
  `NumScans` 100): the frame declares 1697220 bytes at offset 249856 of a 400000-byte file. sage-plus-tdf's
  `read_frame_allow_truncation` decodes its first 312 whole scans; the reference lists the first 100 (1391
  peaks), exactly the reader's first `NumScans` scans, so the SDK reads only the scans `NumScans` covers. A
  frame cut inside its `NumScans` scans fails closed (no reference shows what the SDK reports); a truncated
  Zstandard frame is an error in sage-plus-tdf.
- **Schema versions** seen with oracle output: TDF 1.0 (ThyroglobMRM), 2.0 (Hela_QC_PASEF), 3.1 (diaPASEF.d),
  3.7 (timsTOF SCP), 3.8 (timsTOF HT, Ultra 2); TSF 3.3 (urine, MALDI). A major version above 3, or a
  missing SchemaVersionMajor, fails closed.
- **Precursors.** ddaPASEF: selected ion = `Precursors.MonoisotopicMz` (else `LargestPeakMz`), charge,
  intensity, isolation from `PasefFrameMsMsInfo`; diaPASEF: selected ion = window centre, no charge;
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
  Unit 0 takes the unit from the description's `[unit]` suffix (urine `Pressure - [psi]` is written in psi).
- **Metadata.** startTimeStamp is the local acquisition time truncated to seconds with `Z` (the offset is not
  applied). Source from GlobalMetadata `InstrumentSourceType` (1/6/13 ESI, 3/4/9/11 nanoESI, 2/12/14 APCI,
  5 APPI, 18 MALDI; others fail closed). Scan window = GlobalMetadata `MzAcqRange*`. sourceFile ids use the Windows separator
  (`X.d\Analysis.tdf`), and the reader hashes `analysis.tdf` itself when the pwiz name differs only in case.

## Cells below tier A

| Cell | Measured difference | Cause |
| --- | --- | --- |
| `pwiz-bruker-diapasef::*` | 1 of 64 numbers in the `WindowGroup` text userParams differs by 1 ulp (`1.0971682470976498` vs `1.0971682470976496`, group 12, scan 488) | the SDK's last-bit arithmetic for 1/K0 is unknown; the closed form used matches 63/64 (sage-plus-tdf's form 48/64). Spectra, arrays and chromatograms match. |

The pasef-6frames, TSF urine and TSF MALDI cells (all six cell kinds each) are tier A or B since sage-plus-tdf
0.3.0 (parity run of 2026-12-17, `~/.cache/msconvert-rs/e2e-tdf03`).

All local timsTOF cells (HT, Ultra 2, SCP; default and `--32 --zlib --noindex` on the first 50000 spectra,
and full `--combineIonMobilitySpectra`) are tier A. Under `msdiff --strict` the combined cells still differ
in the text of the `ion mobility lower/upper limit` userParams: 1/K0 differs from the SDK by 1-4 ulp
(relative 4e-16) for about half the scans. No evaluation order tried reproduces the SDK on every file (best
82% on the HT file, 91% on diaPASEF.d, with different forms winning on each); exact rational arithmetic
is worse, so the SDK does not compute the closed form exactly.

## Modes that fail closed

- `--passEntireDiaPasefFrame` (isolation arrays of whole diaPASEF frames), and `sortAndJitter` with
  `--combineIonMobilitySpectra`: no oracle output to verify against.
- MS/MS frames without the isolation their type implies: MsMsType 8 without PasefFrameMsMsInfo rows,
  MsMsType 9 without DiaFrameMsMsInfo, MsMsType 2 (TDF or TSF) without a FrameMsMsInfo row. No oracle shows
  what the SDK reports for them, so they are refused rather than dropped or written without a precursor.
- TSF profile spectra with no nonzero sample (the SDK may return the two edge samples or nothing, and pwiz
  would then fall back to the line spectrum), and frames whose `NumScans` scans reach past the end of
  `analysis.tdf_bin`.
- TSF with MsMsType other than 0/2, or with neither HasLineSpectra nor HasProfileSpectra set.
- A diaPASEF window table with more than one TimsCalibration row (the table uses one calibration).
- Overlapping isolation windows within a frame, TDF MsMsType other than 0/2/8/9, InstrumentFamily other than 9,
  unmapped InstrumentSourceType codes, chromatography-data.sqlite traces with no chromatogram type, and
  traces whose unit mapping is unverified: any Unit other than 2-7, or Unit 0 whose description suffix is
  not `[psi]` (this also covers every unit pwiz scales: mAU, mL/min, nL/min, mW, mbar, kPa, MPa, cP, mJ, µJ).
- BAF, YEP, FID and U2 are not identified by this reader.

## Vendor peak picking

**Vendor peak picking is not supported (2026-12-19).** `peakPicking vendor` runs the local maximum picker for every format and warns once; the `register_vendor_centroiding` wiring is removed. See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking).

TDF data are always centroided, so `peakPicking vendor` gives the stored data. For TSF, pwiz's vendor
centroiding reads the line spectra; `SpectrumListBruker::spectrum_centroided` is that entry point (pwiz
`spectrum(index, detailLevel, msLevelsToCentroid)`); wiring it into the peakPicking filter belongs to the
filters crate.
