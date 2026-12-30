# reader-waters

Waters MassLynx `.raw` input (`crates/rawbridge/src/adapters/waters`, package `rawbridge::adapters::waters`).

pwiz reads these directories through the MassLynx raw data library. The clone reads the files with
openreadout-waters 0.4.0 (crates.io, MIT OR Apache-2.0) and reconstructs what the library reports from the
directory files and from msconvert 3.0.26121 output; no vendor binary, vendor API wrapper or vendor archive
was opened. The pwiz glue (`Reader_Waters`, `SpectrumList_Waters`, `ChromatogramList_Waters`,
`Reader_Waters_Detail`) is ported line by line; the library calls are answered by `src/raw.rs`.

## Missing or unexpected values

A value that decides m/z, intensity, drift time or precursor is never replaced by a default. The file is
refused when:

- a `Cal Function n` line cannot be applied (unknown type, unreadable or constant polynomial), or a TOF
  function whose values are not stored calibrated has none. Quadrupole functions without a line are read as
  stored (160109 functions 13-24, equal to pwiz);
- `_HEADER.TXT`, `_FUNCTNS.INF` or a `.STS` file exists but cannot be read;
- the scans of a function do not step through its `.DAT` file, or their index flags differ;
- a `_FUNCnnn.IDX` file is cut short: it ends inside a record, or its scans do not account for the whole
  `.DAT` file (they do in all 7,711 functions with scans on hand). The scans it lacks would be missing without a message;
- a `_funcNNN.ind` file does not hold one whole entry per scan of its function (it does in all 116 local drift functions);
- `_FUNCTNS.INF` has no record of a function with scans;
- the `.STS` file of an MS/MS function or of function 2 does not describe its records, has fewer records than
  scans, or holds a Set Mass or Collision Energy that is not a number; a TOF MS/MS function has no Set Mass; or function 2 is an
  MS function without a `.STS` file (its collision energy decides between MS1 and MSe MS2);
- an 8- or 12-byte value sets a bit whose meaning is unknown (none does in the 1.3 billion values checked);
- a run with drift data has a `_sonar.inf` but `UseSONARMode` is neither TRUE nor FALSE or `_extern.inf` is
  missing: its bins could be drift times or quadrupole steps.

None of the 20 acquisitions on hand (13 pwiz fixtures, 6 public runs, one 1.9 GB HDMSe run) holds any of
these. msconvert 3.0.26121 reads some of them with wrong values and no message: without the
`Cal Function 1` line of MSe_Short the m/z are uncalibrated (65 ppm off), without `_FUNC002.STS` MSe function
2 is written as MS1, and a DDA function without its `.STS` loses its precursors.

## Parts the spectra do not need

These never refuse a run (2026-12-24). What is left out gives one warning, on stderr and in the library's
`ReadReport::notes`. The behaviour is msconvert 3.0.26121's on copies of fixtures with that one change, unless
marked "own rule" (tests: `waters_reference.rs` `readable_runs`, `waters_silent_defaults.rs`).

| Part | Read as |
| --- | --- |
| `_CHROMS.INF` missing or cut | no analog channels |
| `_CHROnnn.DAT` missing or cut | that channel without points |
| NaN sample in a channel | written as it is |
| function types pwiz does not translate (2, 3, 14, 25-27, 30) | the function is left out |
| neutral loss and gain functions (7, 8) | the function is left out |
| `_FUNCnnn.DAT` missing, with scans in the index | the function is left out; msconvert gives no message |
| `_FUNCnnn.IDX` missing, with data in `_FUNCnnn.DAT` | the function is left out (own rule: msconvert fails on the whole run) |
| MRM or SIR function whose values cannot be read (more than 32 channels, values that are not 2 bytes, or 4 for MRM, a changing number of channels) | its chromatograms are left out; the run is refused when it has no spectra and no such function can be read (own rule) |
| `.STS` file of an MS1 function other than function 2 cut short | the same spectra, with the statistics that are left |
| `_funcNNN.cdt` or `.ind` missing | the function's drift-summed scans, without drift times |
| `_sonar.inf` missing or of another shape | the same spectra without quadrupole bounds (msconvert writes bounds from memory it never set, 0 or 1.17549e-38) |
| `UseSONARMode` neither TRUE nor FALSE, no `_sonar.inf` | ion mobility |
| Pusher Frequency missing, or changing between scans | no drift times (own rule) |
| zero-intensity points of drift bins that cannot be placed | the non-zero points only (own rule) |
| negative stored base peak intensity | no base peak (own rule) |
| lock mass function without a known calibration, or with mixed index flags | the function is left out (own rule) |
| function without scans, or with scans without points | read past, or empty spectra (own rule: msconvert fails on the whole run) |
| `_extern.inf` that cannot be read | as if missing (own rule) |
| `--ddaProcessing`: functions without mass spectra; `_dda.inf` without both offsets | left out (own rule) |
| path with non-ASCII characters | read (own rule: pwiz refuses it when Windows has no short name for it) |

## Decoder choice

The plan named OpenWRaw (Apache-2.0) for non-IM data and OpenReadout for IM. Measured against the oracle,
openreadout-waters reproduces the MassLynx arrays and OpenWRaw does not, so only openreadout-waters is used:

- MSe_Short.raw: openreadout-waters returns 129732 / 111350 / 94233 points per function, equal in count to
  the oracle, every m/z within 6e-8 relative (the oracle's single-precision rounding) and every intensity
  equal. OpenWRaw 5.0.0 returns 105289 / 78980 / 64026 points: it drops the zero-intensity points the library
  reports.
- DDA_IsolationWindow.raw (SDK-written): OpenWRaw refuses to open it (`_extern.inf: Lteff field not found`).
- 12-, 8- and 6-byte layouts (091204_NFDM_008, ATEHLSTLSEK_*, 160109_Mix1_calcurve_070,
  QC_LCMS2-2_23_268-1-1): openreadout-waters points match the pwiz reference mzML files exactly.
- OpenWRaw has no ion-mobility decoding; openreadout-waters decodes `_funcNNN.cdt`.

`raw.rs` uses openreadout-waters' public parsers (`WatersRawDataset::functions`, the value decoders, the
drift index and LZRW3 decoder, `parse_extern`, `parse_header_txt`) and adapts two of its private routines
(point decoding from `dataset.rs`, `_CHROMS.INF` parsing from `layout.rs`) with attribution.

## Reconstructed library behaviour (evidence)

Every rule names the fixture it was verified on (pwiz `Reader_Waters_Test.data` at ed8dc8a, reference mzML
beside each `.raw`, plus the parity oracle). Anything outside these conditions fails closed.

- **Functions** (`FunctionIndexList`): functions with both `_FUNCnnn.IDX` and `_FUNCnnn.DAT`, in number
  order. HDMSe_Short_noLM.raw lists a lock-spray function 3 in `_FUNCTNS.INF` without data; the oracle has no
  spectra or TIC points for it.
- **Function type**: the low 5 bits of the `_FUNCTNS.INF` record's first word. On real files:
  0 MS1 (QC_LCMS2), 1 SIR SIM (public MTBLS209 QC10), 6 Daughters MSn (160109), 9 MRM SRM (160109,
  QC10), 11 MS2 MSn (QC10 function 10), 12 diode array EMR (QC_LCMS2, QC10), 16 TOF daughter MSn
  (DDA_IsolationWindow, 091204), 18 TOF MS MS1 (MSe_Short, HDMSe, 091204). The other codes
  come from msconvert on copies of 091204_NFDM_008 with function 3's code changed, not from real files: 5, 10, 13,
  15, 17, 19 MS1; 24 MSn; 28, 29, 31 SRM; 7, 8 neutral loss and gain (no spectra); 4, 20-23 spectra without type
  or MS level (pwiz writes the invalid term `??:0000000` there); 2, 3, 14, 25, 26, 27, 30 left out.
  MetaboLights MTBLS209 QC10.raw (Xevo TQ, CC0; input and pwiz 3.0.26121 output, default and
  `--srmAsSpectra`, under `~/Data/public/rawbridge/waters/MTBLS209/`) is equal to the oracle in both
  modes except the oracle's wine TIC ties (below).
- **Set mass of quadrupole MS/MS functions**: Daughters (6), MRM (9) and MS2 (11) report the function
  record's set mass (f32 at +0x18) where the scan statistics hold 0 (160109 function 17: 602.795, MRM
  functions 0.3; QC10 function 10: 50, MRM functions 0.5).
- **Polarity**: bit 0x20 of the same word is negative (QC_LCMS2 function 1); all other fixtures positive.
  It is a label only: with QC10's functions set to positive, msconvert's 23,370 spectra and all chromatograms
  change in nothing but the polarity term and the `- ` of the SRM ids. No public run with a positive SIR or MS2 (11)
  function was found, so these are checked on that copy only.
- **Lock-mass function** (`TryGetLockMassFunction`): the record whose first word has bit 0x8000
  (MSe_Short, HDMSe, ATEHLSTLSEK_*, 091204 function 10). Used by the MSe heuristic and
  `--ignoreCalibrationScans`, which leaves out that function's spectra and changes nothing else
  (chromatograms included): pwiz 3.0.26121 with the option on public PXD026505 (Xevo G2-S MSe, 2417
  spectra, 1 chromatogram) and PXD084819 (Xevo G2-XS DDA, 1899 spectra, 6 chromatograms, also with
  `--ddaProcessing`), all equal. HDDDA_Short_noLM has a lock mass function without spectra, so nothing is
  left out, as in pwiz's HDDDA_Short_noLM-combineIMS-centroid-cwt-ignoreCalibrationScans reference.
  Without a lock mass function the option is a no-op.
- **Profile or centroid** (`IsContinuum`): from the index flags of the function's first scan: centroid when bit
  0x20 is set and bit 0x40 is not, else profile. Shown by msconvert on copies of MSe_Short, DDA_IsolationWindow,
  ATEHLSTLSEK_LM_684 and 091204 with each of the ten bits changed and with eleven whole values. The flags of all
  real files on hand agree (0x020, 0x120, 0x130 centroid; 0x060, 0x101, 0x170 profile). `_extern.inf` "Data Format" is not
  used: ATEHLSTLSEK_LM says "Continuum" for a function msconvert reports as centroid.
- **Points** (`ReadScan`): openreadout-waters' decoding with the `Cal Function n` polynomial unless the index
  flags the values as stored calibrated, then rounded to single precision. SDK-written files (index flags
  0x101: DDA_IsolationWindow, Minimal_DDA) lose their first stored point (Minimal_DDA: (1.0, 1000) is absent
  from every scan of the reference; DDA_IsolationWindow scans become empty).
- **Equal m/z in a scan**: from the third point on, a point whose single-precision m/z equals that of the point
  before it is left out, with its intensity, as in msconvert (QC_LCMS2 function 2: one to four points in 36 of 279
  scans; copies of three fixtures with equal masses at chosen places). `--ddaProcessing` has its own merging rule.
- **Calibration changed after acquisition**: the `Cal Function n` lines now in `_HEADER.TXT` are used, as in
  pwiz. A stored lock mass correction (`lmgt.inf`) is not applied, as in pwiz, which removes it before reading
  unless `lockmassRefiner` is given (on a writable folder it deletes the file).
- **Retention time, TIC chromatogram**: the index's f32 retention time and stored TIC.
- **Index scan statistics** (`GetScanStat` TOTAL_ION_CURRENT, BASE_PEAK_MASS, BASE_PEAK_INTENSITY): bytes
  16..22 of each index record are a 6-byte value (23-bit mass base, 5-bit mass power, 4-bit intensity power,
  16-bit intensity base), the mass calibrated like the points (MSe_Short: 785.834961, 328.999817,
  341.014862). Functions stored as 6-byte values carry 8 more fraction bits (x256: 160109 function 13,
  QC_LCMS2 function 3), scaled before the calibration (QC10 function 10, calibration constant 0.0627:
  162.870789). In MRM functions bytes 16..17 are the stored word of the base-peak transition (bits 16-19
  its 1-based number), decoded like the MRM values, at m/z 0 (160109 and QC10 `--srmAsSpectra`: all 7240
  spectra equal). With 4-byte MRM values the six bytes are the usual 6-byte value, its mass the number of the
  base-peak transition, and msconvert writes that number as the base peak m/z (PXD045304). Values travel as `%.6f` text; the TIC is rounded to an integer, ties to even
  (091204: 1478.5627 -> 1479; ATEHLSTLSEK_LM_684: 163408.5 -> 163408). The docker oracle (pwiz under
  wine) rounds such ties up instead (PXD084819 function 9: 769760.5 -> 769761; PXD026505 function 3:
  97508.5 -> 97509); the clone follows the Windows-made pwiz references. The library gives the stored TIC. A negative stored base peak
  intensity gives no base peak. The stored base peak of a lock mass function leaves out the peak flagged
  as the lock mass (0x40 of a 12-byte value): in PXD026505 function 3 it is the isotope at m/z 557.34, not the lock
  mass at 556.34. All 185 scans compared, of six runs, follow this (in 183 the lock mass is the most intense peak); msconvert
  writes the stored one.
- **Drift and SONAR bins**: msconvert writes the TIC of the whole scan on each bin, and so does `rawbridge convert`; in the
  library a bin has no TIC.
- **STS scan statistics** (Collision Energy, Set Mass, Pusher Frequency): `_FUNCnnn.STS` items by name;
  Set Mass falls back to the unnamed item 77 of SDK-written files (DDA_IsolationWindow: 500). Files of 2001 (public
  MSV000069968) name items 77 and 62 `SetMass` and `CollisionEnergy`; msconvert reads both, and so does this. Their
  `PusherFrequency` and `SamplingConeVoltage` are on each other's items and are not used. Values travel
  as `%g` text (091204: set mass 1229.81). The library (`rawbridge::Spectrum`) gives the stored value.
- **Daughters set mass**: where the scan's Set Mass is 0, the f32 at +0x18 of the function record
  (160109: 602.795). A non-zero scan value that differs from it fails closed.
- **Start time**: `Acquired Date` + `Acquired Time` of `_HEADER.TXT`, local time written with "Z"
  (MSe_Short: 2018-05-16T10:47:15Z); none when either is missing (DDA_IsolationWindow).
- **Source files**: `_FUNC*.DAT` first, then every other file except `lmgt.inf`, in NTFS order (ordinal
  comparison of upper-cased names; `mob_cal.csv` sorts before `_extern.inf`, `_func001.cdt` before
  `_FUNC001.IDX`), as the oracle lists them.
- **Ion-mobility drift bins** (`GetDriftScanCount`, `ReadScan(function, block, bin)`): `_funcNNN.cdt` holds
  each bin's non-zero points as time-of-flight indices; their m/z is that of the drift-summed DAT point with
  the same index (the bins must sum to the DAT point for point, else fail closed).
  A drift point stored with intensity 0 is no point, and a sum above 2^21 is stored in the DAT rounded to its 21
  significant bits (public MSV000102379: all 30,914,941 points of 468 combined spectra as in pwiz, m/z within 0.23 ppm). The library pads every run
  of indices with a zero point on each side (one shared zero when two runs are two indices apart; none after
  a run ending at the last index) and frames a non-empty bin with the DAT's first point and the index after
  its last point; empty bins have no points (HDMSe: 353 of 400 bins, framed by 49.979782 and 2000.115967;
  HDDDA, HDMRM and SONAR references). Zero-point m/z come from the DAT; DAT points are placed on the index
  grid by a line through sqrt(stored mass) of the first and last non-zero points (within 0.05 of an index). A scan whose non-zero points are too few or too close together for that (the line would
  be extended more than 10 times their span) uses the line of another scan of the function, since all scans
  of a function share one grid: SYNAPT XS runs of PXD028735 (CC0), sqrt(stored mass) = 1.7591998e-4 x
  (index + 40195) in all 17 functions, where function 1 scan 1 holds two neighbouring points. Non-zero
  points never depend on the line: they take the m/z stored for them. A scan without non-zero points has
  only empty bins, as in pwiz. The closing frame point's m/z is computed on that line, so it matches within the 1e-5
  tolerance, not bit for bit. Known difference: on public PXD060313 pwiz closes every bin one index later (last stored
  index + 2: m/z 2000.585327, here 2000.5658, 9.8 ppm lower; no intensity is affected). There the function's end mass
  lies almost midway between two indices (172506.494). On five other public runs (MSV000102379, PXD056897, MSV000088425,
  PXD028735 A and B) the closing point is the last stored index + 1, the index nearest the end mass; with one run
  of the other kind the library's rounding is not known, so no rule was added. The DAT's first point has index 0: a run that starts there has no zero point
  before it, and one from index 1 shares that point as its zero (public MSV000094672, 4 of the first 14 scans of
  function 1). Where the zero points cannot be placed, the bins hold their non-zero points only, with a
  warning; `peakPicking` then misses peaks.
- **Long-intensity records** (`_funcNNN.ind`, second per-bin array): bytes of 8-byte (u32 point within the
  bin, i32 intensity difference) records stored between a scan's intensity and flag sections, for
  differences that do not fit the i16 of the intensity section; the record's value replaces it. Like the
  long-step records (first array), they count toward the scan's bytes in `_funcNNN.cdt`. Earlier builds
  treated the array as unknown: on 250501_ZMM_KMI_sFtsk_2.raw (HDMSe, 1,842,200 drift-bin spectra) from function
  1 scan 1086 on, the 61 scans holding records failed with "drift-index array whose meaning is unknown" and
  the other 1,679 were read at a shifted offset ("position section does not decompress"): 348,000 spectra. Now every
  scan tiles the `.cdt` exactly and all 1,842,200 drift-bin spectra read (one pass, 38 s); two oracle
  slices (`index 255000-255199`, function 1 scan 1086 with the records; `index 1842000-1842199`, the
  function's last scan) are tier A at the Waters 1e-5 tolerance, intensities exact. The fifth per-bin
  array is still unknown and fails closed when non-zero.
- **Drift-bin m/z are not bit-identical.** MassLynx computes a drift point's m/z from its time-of-flight
  index, not from the summed DAT point. On HDMSe_Short_noLM.raw the DAT-derived value differs from the
  oracle for 35% of indices (function 1: 26174 of 74626, function 2 likewise) by 1 or 2 single-precision
  ulps (2 are less than 2.4e-7 relative); each index has one oracle value in every bin. The oracle values are not a
  smooth function of the index (the best polynomial fit of sqrt(stored mass) leaves 1.66 ulp residuals),
  and none of the tested precisions reproduces them (f32/f64 square root, coefficients, accumulation,
  Horner or power sum, square; a single-precision linear index-to-mass line). Arrays stay within the 1e-5
  tolerance (tier A), but pwiz's local-maximum picker depends on the exact spacing, so `peakPicking` on
  drift-bin and combined ion-mobility spectra can differ from pwiz; on HDMSe only the zero-intensity
  points around the picked peaks do. The largest difference seen is 3 steps (0.295 ppm, public PXD016059: 1,490
  combined frames, no intensity or point count differs, all 1,515,462 picked peaks of 21 frames are there); this is an observation, not a
  bound. Every other run compared stays within 2 steps (0.23 ppm). In all 11,836 combined
  frames of public PXD023738 (229,236,757 points) 30% of the points differ by one step and 19,245 points by two, 0.195 ppm
  at most, and no intensity or point count differs; all 60,487,120 picked peaks are equal. The first 14 scans of function 1 and the first of function 2 of
  public MSV000094672: 0.194 ppm at most, all 454,444 picked peaks equal, with 865,476 zero-intensity points beside
  them against 865,494. It runs with a warning (see "Other differences"). Picked peaks are also all equal in public MSV000102379 (468 combined
  frames; 93,600 drift bins with 8,754,148 peaks) and in 483 of the 525 combined frames of public PXD056897 (55,188,842 peaks; frames
  322-346, 367-372 and 388-398, counted from 0, were not compared: msconvert's picker is too slow). Non-IMS profile m/z (calibration in f64, then single precision) are
  bit-identical to the oracle (MSe_Short: 0 of 129732 points differ). In 8-byte values the mass has 24
  bits; a bit further down (0x20000000) is a point flag and is ignored (PXD045994: with it, 98 of 1768 spectra
  had a point one step too high).
- **Drift time** (`GetDriftTime`): bin x 1000 / `Pusher Frequency` in single precision
  (HDMSe: 0.069252081215 ms per bin at 14440 Hz). `ADC Pushes Per IMS Increment` plays no part: msconvert gives
  the same times for HDMSe_Short with 1, 2, 3 or no such line.
- **SONAR quadrupole range** (`SonarBinToPrecursorMzRange`, `GetPrecursorMassRange`): `_sonar.inf` gives,
  at the start and end m/z, the bins of the window's upper edge, centre and lower edge; lower bound = line
  through the lower-edge bins, upper bound = line through the upper-edge bins, single precision
  (SONAR_Short: bin 0 379.53732-403.2869, bin 199 951.04797-975.94879). Without a `_sonar.inf` of this shape the
  bounds are left out.
- **MRM chromatograms**: Q1/Q3 from the function record (+0xA0, +0x120, one f32 per transition), times from
  the index. 2-byte intensities are a 13-bit base x 4^(3-bit power) (160109: 24 chromatograms exact); 4-byte
  ones a 22-bit base x 2^(10-bit power - 21) (public PXD045304 A_1043, Xevo TQ-XS: all 33,576 values of 212
  chromatograms equal to pwiz 3.0.26121).
- **SIR chromatograms** (`ReadMassChromatogram(function, Q1, 1.0)`): one `SIM SIC Q1=<m/z> function=N
  offset=0` chromatogram per channel, Q1 from the function record (+0xA0), the stored 2-byte values of
  every scan (QC10 functions 1-4, equal). With several masses (ascending, `offset=0..n-1`)
  each value is the sum of the channels within 0.5 of the mass, both edges included (QC10 with an MRM function
  stored as SIR and masses 300 with 300.49, 300.5, 300.51 and 301; no public run with such a function was found).
- **`--srmAsSpectra`**: every scan of an MRM function becomes an SRM spectrum (MS2, centroid) whose arrays are those of scan 1 (the second scan, counting from 0) as
  pwiz reads them: the transitions' Q3 and their decoded values. The isolation target is the first
  transition's Q1, the selected ion the set mass. Its MRM chromatograms are left out. 160109 (5097 SRM
  spectra), QC10 and PXD045304 (12,737 SRM spectra) equal to pwiz 3.0.26121 run on them; HDMRM (TOF functions, no MRM) is unchanged.
- **Analog chromatograms**: `_CHROnnn.DAT` (time, value) pairs as stored, without the `_CHROMS.INF`
  conversion factor (QC_LCMS2 ELSD factor 999.999939, values equal the reference). `_CHROMS.INF` records are
  counted by tiling the file (see upstream defects).

- **DDA processing** (`--ddaProcessing`, `GetDDAScanCount`, `GetDDAScanInfo`, `GetDDAScan`,
  `GetIsolationWindow`): reconstructed from pwiz's three `-ddaProcessing` references, which it matches at
  the Waters 1e-5 tolerance (ATEHLSTLSEK_LM_684.3469, Minimal_DDA, DDA_IsolationWindow). The lock-mass
  function is left out. Survey scans stay one spectrum each. In an MS/MS function, a run of consecutive
  scans with the same stored Set Mass becomes one spectrum with the first scan's metadata and id
  `merged=<index> function=F process=0 scans=a-b`. Runs continue across survey scans (Minimal_DDA function 3
  scans 1-3). Spectra are ordered by their first scan's retention time; at equal times the higher function
  comes first (DDA_IsolationWindow). The precursor is the stored single-precision Set Mass, not its `%g`
  text (ATEHLSTLSEK: 608.320617675781 where the default output has 608.321). Isolation offsets come from
  `_dda.inf` `[IsolationWindow]` (DDA_IsolationWindow: 1.05 / 2.3). A merged spectrum is the scans' points
  sorted by m/z, a point less than 2e-5 above the previous one added to it at its own m/z, intensities summed
  in single precision. ATEHLSTLSEK function 2 scans 1-5: 8328 points become 8306, all equal to the
  reference. Every spectrum, merged or not, then gets an intensity floor of 2. In centroid data a value
  below it is reported as 0 (ATEHLSTLSEK). In profile data a point below it is removed and its run of
  non-zero points is padded again with zeros, so a dropped edge point becomes the run's zero and the old
  zero goes, and the scan's first and last points stay (below the floor as 0). On the public PXD084819
  (Xevo G2-XS DDA, CC0) this makes all 1899 spectra and 6 chromatograms equal to the oracle (function 1
  scan 1: 10376 stored points become 10005). The merge distance is bracketed by ATEHLSTLSEK only, between
  1.5e-5 (four pairs merged) and 3.1e-5 (kept apart): PXD084819 has no merged spectra. The floor lies
  between 1.33 (reported as 0) and 2 (PXD084819 keeps every point of intensity 2). Only the function types of the references are accepted (0 and 18 survey,
  16 TOF daughter MS/MS). Ion-mobility DDA reads its drift-summed DAT scans without drift times
  (HDDDA_Short_noLM: 2 spectra, equal to pwiz 3.0.26121 run on it; oracle under
  `~/Data/public/rawbridge/waters/pwiz-fixtures/`). Other function types and other `_dda.inf` shapes fail
  closed; no public DDA file with other MS/MS function types was found (PRIDE PXD039145 FastDDA stores
  codes 18 and 16).

## Fail closed (precise errors)

- `--ddaProcessing` on SONAR data or files without a TOF MS/MS function (MSe, HDMSe), as pwiz 3.0.26121
  ("Incorrect acquisition type"); on other mass spectrum functions than types 0, 16 and 18.
- The spectrum filter `lockmassRefiner` with a reference m/z on runs without a profile lock mass function, on
  centroid or already calibrated data, SONAR and MRM functions ([filters-lockmass](filters-lockmass.md)). Profile
  runs are corrected. The chromatogram filter of the same name changes no chromatogram data, as in pwiz.
- `--reportSonarBins` (pwiz's bin-number array layout is unverified).
- Drift bins that do not sum to the DAT spectrum; multiple runs (as pwiz).

## Other differences

- **Peak picking is never refused.** The local maximum picker runs for `peakPicking true`, `false` and `vendor`,
  because no stored centroids exist and the MassLynx centroider is not reconstructed; `vendor` gives one warning
  ([DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking)). On ion mobility and SONAR drift bins, combined or not,
  pwiz uses its own local maximum picker for all three as well ("vendor centroiding requested but not available
  for this file"). There the m/z differ from MassLynx by a few single-precision steps (up to 3 seen, less than 3.6e-7 relative), so a
  peak can be picked differently, and each of the three filters gives one warning saying so. On HDMSe_Short_noLM all
  115,975 peaks equal msconvert's for all three; only zero-intensity points around peaks differ, in 179 of 400
  spectra. Tests: `open_peak_picking_runs_on_drift_bins`,
  `picked_drift_bins_against_msconvert`.
- Drift time to CCS (`SpectrumListIonMobility`; no conversion path uses it, pwiz has it for Skyline) comes from
  `mob_cal.csv`: Coefficient * (t + t0)^Exponent * sqrt(1/m + 1/28.0134), the curve that file states, without
  the published EDC delay term. It gives the one value pwiz's SpectrumList_IonMobility_Test checks
  (HDMSe_Short_noLM.raw, Synapt G2-Si: 3.1645 ms at m/z 336.18 is 177.4365 square angstrom).
  `can_convert_ion_mobility_and_ccs` is false for any other instrument model, curve text or SONAR data, and
  charges other than 1 give NaN: nothing verifies them.
- Parity cells reach tier A, not B: the zlib streams of some binary arrays differ from the oracle's while the
  decoded values are identical (rawbridge_msdata::numcodec, outside this unit).

## Parity and tests

| Fixture | default | 32-zlib-noindex |
| --- | --- | --- |
| pwiz-waters-mse-short | A | A |
| pwiz-waters-dda-isolationwindow | A | A |
| pwiz-waters-hdmse-short | A | A |

The image's msdiff agrees on all 6 cells; `msc-msdiff --strict -p 1e-5` reports only the source file
location. `tests/reference.rs` ports `Reader_Waters_Test.cpp`: default config on all 13 corpus
acquisitions (QC_LCMS2 with indexRange 0-9), `globalChromatogramsAreMs1Only`, and
`combineIonMobilitySpectra` on HDMSe, HDDDA, HDMRM and SONAR, all equal to the references at precision
1e-5; `ddaProcessing` on ATEHLSTLSEK_LM_684.3469, Minimal_DDA and DDA_IsolationWindow, equal to the
`-ddaProcessing` references; `srmAsSpectra` on 160109 and HDMRM and the public MTBLS209 QC10 (SIR,
MRM, MS2, PDA) against pwiz 3.0.26121 run on them; `ddaProcessing` on HDDDA; plus fail-closed checks for ddaProcessing on HDMSe, SONAR and MSe,
reportSonarBins and vendor centroiding.
Not ported: the CWT peak-picking, vendor peak-picking and isolation m/z + mobility filter
cases (the filter is not a `ReaderConfig` option in this build).

## Upstream defects (openreadout-waters 0.4.0)

- `layout::parse_chroms` on QC_LCMS2-2_23_268-1-1.raw `_CHROMS.INF`: returns 1 record; the file holds 4
  (85-byte records tiling bytes 128..468; the u16 at byte 2 is 1). pwiz reports 4 analog chromatograms.
  Worked around consumer-side by counting tiled records.
