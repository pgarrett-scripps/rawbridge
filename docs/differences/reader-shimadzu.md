# reader-shimadzu

Shimadzu LabSolutions `.lcd` input (`crates/rawbridge/src/adapters/shimadzu`, package `rawbridge::adapters::shimadzu`).

pwiz reads `.lcd` files through Shimadzu's Windows SDK. The pwiz glue (`Reader_Shimadzu`,
`SpectrumList_Shimadzu`, `ChromatogramList_Shimadzu`, `Reader_Shimadzu_Detail`) is ported line by line.
The SDK is replaced by `crate::lcd`, a clean-room decoder written from the fixture's data streams next to the
oracle's output. No vendor binary, SDK, DLL or vendor API source was opened, and no code was taken from
another reader. The OLE2 container is read with `rawbridge-core` (MS-CFB specification).

## Decoder choice

| Decoder | Result on `pwiz-shimadzu-qtof-neg` | Verdict |
| --- | --- | --- |
| OpenSZRaw 0.4.0 (`openszraw`, Apache-2.0) | Decodes `QTFL RawData/Centroid Data` only, no profile. Reads the stored TOF flight time as m/z and the raw intensity unscaled. Scan 1, peak 3: m/z 529.496444447541, intensity 103848. The oracle (`peakPicking vendor`) gives 126.9055 and 6577. | Not usable. Upstream defect, see below. |
| OpenReadout 0.4.0 (`openreadout-chrom`, MIT OR Apache-2.0) | Refuses LCMS-9030 Q-TOF spectra by design: "full-scan or product-ion-scan records are listed ... but their spectra are not read (exit 6)". | Not usable. |
| `crate::lcd` (this crate) | Profile and centroid arrays, TIC and metadata match the oracle bit for bit (below). | Used, gated to the verified conditions. |

## Parity

| Fixture | Cell | Tier | msdiff |
| --- | --- | --- | --- |
| pwiz-shimadzu-qtof-neg | default | A | agrees |
| pwiz-shimadzu-qtof-neg | 32-zlib-noindex | A | agrees |

Tier B differs only in `encodedLength`: the writer's zlib output, not this reader. The decoded m/z and
intensity arrays are bit-identical to the oracle (127,530 points). Measured 2026-12-16.

Extra checks in `crates/rawbridge/tests/shimadzu_reference.rs`:

- pwiz `Reader_Shimadzu_Test.data` references: `10nmol_Negative_MS_ID_ON_055.mzML` (profile spectra and TIC)
  and `-centroid.mzML` (vendor centroiding). Both match.
- Data-dependent MS/MS and multiple scan events (`crates/rawbridge/tests/shimadzu_dda.rs`): MetaboLights
  MTBLS13204 (CC0) `QC_2_1_DDA_pos_P2_pos_047.lcd` (13,073 scans, 330 MS2) and `QC_2_1_DDA_P2_neg_095.lcd`
  (13,104 scans, 484 MS2), LCMS-9030, one MS1 and one MS2 event, up to three dependent scans per survey. Every
  spectrum is diffed against pwiz 3.0.26121 output, default and `peakPicking vendor msLevel=1-`, with the
  differences below removed. The files are not committed (52 MB each); the test reads them, and the oracle
  mzML beside them, from `$RAWBRIDGE_SHIMADZU_DATA` or `~/Data/public/rawbridge/shimadzu/MTBLS13204` and skips
  when they are missing. A third run, MetaboLights MTBLS14820 (CC0) `Sibisi_Tugela_0hpi_S3.lcd` (LCMS-9030,
  negative DDA, 7463 scans, 3645 MS2; deposited as "DIA", but it has a `DDA` stream), is diffed the same way
  (default conversion only) from `$RAWBRIDGE_SHIMADZU_MTBLS14820` or `~/Data/public/rawbridge/shimadzu/MTBLS14820`.
  Its oracle needed `--ignoreUnknownInstrumentError`: the system name `DESKTOP-5FQBARN-Instrument1` names no
  model, so both write `Shimadzu instrument model` and a `system name` userParam. The decoder rules for DDA (scan events, mass correction, precursor m/z) are in
  `crates/rawbridge-shimadzu/docs/differences.md`.
- MS2 precursor, as pwiz writes it: the precursor m/z as both `isolation window target m/z` and `selected ion
  m/z`, activation `beam-type collision-induced dissociation`, no isolation offsets and no collision energy.
- fileContent: the oracle writes `MSn spectrum` for a DDA run only when its last scan is MS2 (4 of 9 runs, all of which
  hold MS2 scans); the clone does the same.
- An extra oracle cell, `--filter "peakPicking vendor msLevel=1-"`, kept out of the committed manifest. It was
  produced with `parity oracle --manifest <copy with a shimadzu-extra cellset>`, and the test reads it from the
  oracle cache when present. All 150 centroided spectra are bit-identical, 64-bit m/z included.

## Reconstructed vendor behaviour (all observed on `10nmol_Negative_MS_ID_ON_055.lcd`)

Every rule below was observed on the fixture against the oracle's output. Streams live in the OLE2 storage
`QTFL RawData` unless another path is given. All integers are little-endian.

- **Scan index.** `Profile Index` and `Centroid Index` hold one 24-byte record per scan: u64 offset, u32 scan
  index, u32, u32 scan index, u32 event (always 1). `Retention Time` holds 12-byte records: rt in ms, scan
  number, scan number. Native ids are `scan=N`, one per record. Scan start time is rt/1000 s. All 150 match.
- **Scan header.** 64 bytes in front of each scan in `Profile Data` and `Centroid Data` (72 in files of LabSolutions 5.120,
  the last 8 not interpreted; the payload size and the next scan's offset tell):
  - 0x00: scan number.
  - 0x08: base peak x. In centroid records this is the raw time; in profile records it is the bin.
  - 0x10: base peak raw intensity. 0x14: scan index.
  - 0x18: payload size.
  - 0x1C: four u16 codes, (1, 1, 2, 1) for profile and (1, 1, 2, 0) for centroid.
  - 0x24: value width (profile 3, centroid 4), one byte.
  - 0x25: a flag byte, 0 or 1. MTBLS14820 has 1 on 57 scans (MS1 and MS2, profile and centroid record
    alike); their data decode and match pwiz like the rest. Meaning unknown; other values fail closed.
    0x26..0x28 are zero.
  - 0x28 and 0x2C: window bins.
  - 0x30 and 0x34: profile stream start and end, in blocks of 512 bins.
- **m/z calibration.** sqrt(m/z) = a + b·t is the inverse of the unweighted least-squares line of t on sqrt(m/z) through the calibrant points
  (field 20: {10: m/z·1e9, 20: t·1e12}) of the **third** negative-mode table: field 20 of
  `LCMSQTOF Tuning/TOF Calibration Table`, which has 3 tables per polarity. Centroid t = raw u64 / 1e12. Profile
  bin k has t = k·2^32 / 1e12. The vendor reports m/z as `round(m/z·1e4)·1e-4`, which is bit-identical to the
  oracle. Which of the three tables applies is the u16 at 22 of `QTFL RawData/Status`: 2 (the third) here and in
  MSV000084197, 0 (the first) in the other files. Copies of two files with that value set to 0, 1 and 2 moved every m/z of
  msconvert's output to the table named (2026-12-27). The rule before, by the instrument serial number, held for the files
  known then but gives MSV000084197 the wrong table, 1.5 ppm off.
- **Mass correction.** `Mass Data Load Format/Mass Correction Cache` holds the correction of each polarity; an empty entry
  means none, a missing constant term means 0 (MSV000100201). Files that were never corrected have no such stream
  (MTBLS5861, MSV000093343, MSV000093475, MSV000093477): they are read when `Mass Data Processing/Mass Correction Parameter`
  names no reference ions, and refused otherwise.
- **Ties in the last digit.** m/z is rounded to 1e-9 first, then to 1e-4, so a value up to 5e-10 below a tie goes up. The
  calibration line is the fit of t on sqrt(m/z), inverted; the fit of sqrt(m/z) on t differs by a few 1e-10 in m/z and
  rounds two values of MSV000084197 and MSV000100201 the wrong way. With both, every m/z compared is msconvert's. An
  offset fitted to those two files, used before 2026-12-27, gave 4 of 1,614,964 values of MSV000091160 0.0001 off.
- **Precursor charge** (found 2026-12-27). Field 10 of `QTFL RawData/DDA` has one record per precursor, with the charge
  the instrument found in field 40 and its MS2 scans in field 60. msconvert does not report each of them: precursors at most
  0.5 m/z and 50 cycles apart belong together, also through others between them, and a group has a charge only when all its
  records name the same one (no charge counts as another). This gives every charge and every missing one of 42,374 MS2 scans in
  ten runs, 5,208 of them with a charge; 49 or 51 cycles, or 0.3 or 0.7 m/z, do not. In the negative run it leaves 13 of 48.
- **Intensity.** Reported intensity = round(raw · 100 / D), where D = field 140 of the single scan event in
  `Mass Parameters` (1579 here; the stream is a 64-byte `CQTFLParameters` header, then the same
  wire format). Ties (possible when 8 divides D, as in MSV000084197 with 376) round up. Every centroid and profile value
  matches.
- **Profile data.** After a 1360-byte prefix (not interpreted), 24-bit tokens run from bin `start·512` to
  `end·512`:
  - A token with bit 23 set skips (value & 0x7FFFFF) + 1 bins.
  - Any other token v is followed by v + 1 intensities for consecutive bins.
  - The stream ends exactly at the end bin. 0 to 3 zero bytes of padding follow.
  - The raw sum equals `Profile TIC` in all 150 scans, and the reader checks this on every scan.

  The reported profile is:
  - the window start (m/z from `Mass Parameters` field 80 / 1e9, intensity 0);
  - each run with one zero point before and after it (no zero between runs that touch: 189 cases);
  - the window end (field 90).
  - The m/z window cuts through runs at its edges: points outside it are left out and the two end points hold the
    profile there, interpolated and rounded. Centroids outside it are left out (a copy of MTBLS5861 with another window).
- **Centroid data.** N u64 raw times, then N u32 raw intensities. Runs that stored centroids only have empty profile
  streams (MSV000084197, MSV000100201); their spectra are centroid spectra.
- **Base peak and TIC.**
  - Base peak m/z and intensity come from the centroid header base peak (0x08, 0x10), calibrated and scaled.
  - TIC = the sum of the scaled centroid intensities.
  - These values are the same in profile and centroid mode.
  - The reader checks that the header base peak is the most intense centroid.
- **TIC chromatogram** (with the fixture's settings; see "Chromatogram smoothing"). `Centroid SumTIC` (u64 100, then 16-byte records: rt ms, scan, u64 TIC) is smoothed
  with weights (1 2 3 2 1)/9. The ends are repeated, the sum is accumulated in f64 from the earliest point, and
  the result is floored. The f64 rounding matters: 8 of the 9 sums that are exact multiples of 9 floor to one
  less, as the oracle's do. Times are in seconds. All 150 points match.
- **Metadata.**
  - The system name is the first `<IN>` element of `GUMM_Information/GUMMSubStg/SystemInformation` (UTF-16LE
    XML). Here it is `LCMS`, which maps to `Shimadzu Scientific Instruments instrument model`, as in the oracle.
  - Run startTimeStamp is the `dwLowDateTime`/`dwHighDateTime` FILETIME of `File Property`, written as its
    wall-clock value truncated to seconds with `Z`: 2017-11-20T10:21:42Z.
  - Polarity is negative and the MS level is 1 (codes above, `DDA` stream empty).

## Post-acquisition mass correction (2026-12-22)

LabSolutions can recalibrate a Q-TOF run after acquisition, from calibrants in the run or in another run. It writes
the result into the same `.lcd`: the settings to `Mass Data Processing/Mass Correction Parameter`, and the
coefficients, next to a copy of the settings, to `Mass Data Load Format/Mass Correction Cache`. pwiz applies the
cached coefficients and nothing else, and so does this reader. Checked with pwiz 3.0.26121 on edited copies of the
MTBLS13204 positive run (first 4 spectra, m/z equal to pwiz on each):

- `c1` changed in the cache: m/z moves by up to 40.9 ppm, in both.
- Mode changed or switched off in the settings, in the cached copy, or in both: m/z does not move, in either.
- pwiz gives the same m/z from a read-only mount and from a writable folder, and does not change the file.

Quadrupole files: pwiz ignores a correction, and so does this reader. No public quadrupole file has one, so the
MTBLS13204 streams were written into copies of MTBLS1960 `st.lcd` (LCMS-2020) and PXD080393 `PRT_G495F-1F22.lcd`
(triple quadrupole): the settings alone, the cache alone, and a cache with `c1` = 1.05 with and without the settings. All
arrays and precursor/product m/z of pwiz's output equal the unedited file's. The same cache with `c1` = 1.05 moves the
Q-TOF run's m/z by 10%.

## Differences from pwiz

- **startTimeStamp time zone.** pwiz passes `adjustUnknownTimeZonesToHostTimeZone` to the SDK. The oracle ran on
  a UTC host, where the stored wall-clock time is written unchanged. The clone always writes it unchanged, so
  on a non-UTC host pwiz may write a different instant.
- **Missing TIC.** pwiz silently omits the TIC when the SDK cannot give one. The clone fails instead when it
  cannot verify the TIC (see below), so a missing TIC never looks like the vendor case. Exception: a file with
  MS2 scans gets no TIC, with a warning on stderr, so its spectra stay readable. The oracle writes one (13283
  points for 13073 scans on the positive DDA run: one smoothed series per scan event, merged by time, plus MS2
  points with no scan), but in DDA files `Centroid SumTIC` holds whole-cycle sums and the smoothing differs
  from the MS1-only rule, so it is not reproduced. What is known (positive run, 2026-12-20):
  - There is one series per scan event (event 1 = MS1, events 2 and 3 = first and second dependent MS2),
    merged by time. `Mass Data Load Format/Profile Load Parameter` is identical in the DDA runs and the MS1-only
    fixture.
  - MS1 series: a time-weighted triangular average of the MS1 spectra's TIC, weight (500 ms − |Δt|), floored,
    is within ±3 of the oracle away from MS2 bursts (61-70% exact, best with Centroid TIC · 100 / divisor
    unrounded). 490 and 510 ms are clearly worse. On the MS1-only fixture the same family with 600 ms gives
    the verified (1 2 3 2 1) / 9 rule, so the width is not fixed, and the residual ±1 is unexplained.
  - Near MS2 bursts, and for the MS2 series, no tested model fits (index or time kernels, per event or
    combined, with the 210 extra points as zero, held or interpolated). The extra points sit about 51 ms
    before the first MS2 scan of a burst and 1-6 ms after the burst's last MS1 scan. Their values follow their
    neighbours after an isolated burst but dip towards 0 between nearby bursts.

## Single quadrupole (LCMS-2020, `Mass Raw Data`, since 2026-12-20)

Verified on MetaboLights MTBLS1960 `st.lcd` (2400 centroid scans, positive and negative alternating, 200-1000 m/z)
against pwiz 3.0.26121 (`crates/rawbridge/tests/shimadzu_round2.rs`, strict diff of every spectrum: equal).

- Scan record: a 64-byte header, then one peak per record: u16 m/z in 1/20 m/z, then the intensity in w bytes (w =
  header u16 at 0x34, 2 or 3; 3 when a count exceeds 65535). Peak count: header u16 at 0x36.
- m/z = (m · 500) · (1/10000), pwiz's own `MassMultiplier` arithmetic; peaks sorted by m/z, equal m/z in stored order.
- Polarity: header u16 at 0x2C, 0xA041 positive, 0xA045 negative; it must equal the scan event's value in the method.
- Scan window: the method's mass parameters (`GUMM_Information/ShimadzuLCMS2020.1/GUC.1.METHOD`, `<UPD
  ID="Mass">`, `CQLM2011Parameters`), per event, u32 1e-4 m/z.
- TIC per scan: `Mass Raw Data/TIC Data` (u64; checked equal to the peak sum). Base peak: the first most intense
  peak in m/z order. Scan time: `Retention Time` (ms).
- As pwiz writes it: `ms level` 0 and `MSn spectrum` on every scan, fileContent `MS1 spectrum`, and the Q-TOF
  instrument template (quadrupole, quadrupole, time-of-flight, microchannel plate detector).
- **TIC chromatogram not written** (warning on stderr). pwiz writes 1200 points at the positive scans' times: a
  smoothed per-cycle sum of both events (kernel about (1, 6, 11, 6, 1)/25), but it is 1-2 counts off and differs at
  the ends, so the rule is not known.

## Triple-quadrupole SRM (LCMS-8040/8050/8060, `TLM Raw Data`, since 2026-12-20)

SRM chromatograms are read; srmAsSpectra fails closed. pwiz switches LCMS-8060RX files to it; here they give
chromatograms, with a warning.
Verified against pwiz 3.0.26121 on the pwiz fixture `20140312_六mix_column_1 (scheduled) 一个试.lcd` (LCMS-8050,
reference written by an older pwiz with 32-bit times) and PRIDE PXD041820 `6.lcd`, PXD080316 `Jurkat-cont.lcd`,
PXD080393 `PRT_G495F-1F22.lcd` (LCMS-8060), and 12 public files drawn at random, in
`crates/rawbridge/tests/shimadzu_round2.rs`.

- Data: `Spectrum Index` (24-byte records: block size, event, u64 offset) points at zlib blocks in `MS Raw Data`
  (`ffffffff`, uncompressed size, compressed size, zlib). A block: time (ms) at 0, event at 8, cycle at 12, a
  44-byte header, then (Q1, Q3, intensity) u32 per channel, Q in 1/100 m/z.
- Q1 and Q3 are the block values ((q · 100) · (1/10000)), which is what pwiz reports; the method's values can be more
  precise (393.2658 for 393.25) and are only checked to agree within 0.05. Collision energy: the method's channel
  record (`TLM Raw Data/Mass Parameters`, i32 at +98, 1e-3 V, negative), reported as its absolute value. Times:
  ms · 0.001 s. Ids, activation, polarity and the instrument configuration (three quadrupoles, conversion dynode
  electron multiplier) as pwiz writes them.
- Equal to pwiz: every transition's Q1, Q3, CE, channel, event, polarity and time array (3,908 transitions).
- **Intensities are smoothed as msconvert's** (next section). Every point of the 16 files compared is equal
  (1,139,186 points). In the library, `SrmFile::chromatogram` gives the stored counts and `smoothed_chromatogram` msconvert's.
- The top bit of a stored intensity is a flag: three points of MTBLS16604 hold 0x81312D00, and msconvert's values follow
  from the 20,000,000 below it (probably the detector's limit). `TLM Raw Data/TIC Data` marks the same blocks with its
  own top bit, and otherwise equals the blocks' sums. It was read as part of the count before 2026-12-26. MTBLS12691 and
  MTBLS14566 have 43 and 116 such points. Triple-quadrupole scans carry the same flag, and msconvert masks it there too (an
  edited copy of MSV000087242). Q-TOF and
  single-quadrupole counts have no flag: their width in bytes is chosen per scan to fit the largest count (at most 7.6 million
  in nine Q-TOF runs), and single-quadrupole counts are checked against the stored sum of the scan.
- Record versions 7, 9, 11 and 22 of `Mass Parameters` have one layout. Another version is read with a warning, since the
  blocks confirm Q1, Q3, the channels and the polarity.
- **Older LabSolutions** (MSV000079642, LCMS-8040): no `Mass Parameters` stream; the same records are in the method
  (`GUM.METHOD`, `<UPD ID="Mass">`). Blocks are not compressed: a 296-byte header (time at 0, event at 12, mode at 44, channel
  count at 292), then 20 bytes per channel: Q1, Q3, 8 bytes that are 0, intensity.
- **Segment numbers are msconvert's.** Events with the same acquisition window in the method (start and end in ms, u32 at
  140 and 144 of the event record) are one segment. The windows, in event order, are sorted by end and then by start with
  the quicksort .NET had before version 4.5, which is not stable: that decides the order of windows with one start. Equal in
  all 16 files, among them 108 and 135 segments with up to 16 equal starts.
- **TIC**: always written: each event's sums over its channels, smoothed like a transition, at the block's time. Equal to
  pwiz's on every point of the eight files where pwiz writes one. It writes none for the other eight (its SDK call fails
  there; why is unknown).
- Polarity: bit 0 of the block's scan mode (u16 at 0x20) is negative polarity; the collision energy's sign in the method
  says the same (negative for positive ions) in all 1,342 transitions of the random files, 605 of them negative. Seen: 0x0D18
  to 0x0D1B, 0xCD18 to 0xCD1B, 0xDD1A, 0xDD1B; bit 1 changes from block to block without an effect on msconvert's output. Any
  other mode fails closed, as does an event whose polarity changes or contradicts the method, or any event, channel count or
  Q1/Q3 that disagrees with it.

## Triple-quadrupole scans (`TLM Raw Data`, since 2026-12-27)

Full, product ion, precursor ion and neutral loss scans, and SIM. Every spectrum of five public files drawn at random
(`crates/rawbridge/tests/shimadzu_scans.rs`: MSV000087242, MSV000088672, MSV000088974, MSV000094482, MSV000095616; 28,363
spectra, 281,632,449 profile points) has msconvert's m/z, intensities, time, polarity, MS level, precursor and scan window.

- **Not msconvert's: base peak and TIC of a profile.** The SDK takes them from its own peak picking, whose centroid position is
  not reproduced for asymmetric peaks. Here they are the highest point and the sum of the points of the profile; that sum is
  several times msconvert's TIC, since a peak has many points. No TIC chromatogram is written. One warning says so.
  SIM spectra have msconvert's base peak and TIC.
- **`peakPicking vendor`** has no stored centroids to return for the profiles: the local maximum picker is used, with a warning.
  It keeps samples of intensity 0, as msconvert's does, and these profiles hold every sample: 19,491 of 19,501 points of the
  first scan of MSV000087242 stay. `--filter "zeroSamples removeExtra"` or `peakPicking gaussian` leave the peaks.
- Blocks are found and compressed as those of SRM. Header: time (ms) at 0, event at 8, scan number from 0 at 16, scan mode (u16)
  at 20, polarity bit in the u16 at 32 and again at 36, point count at 40, the ranges of Q1 at 44 and of Q3 at 52 (two u32 each,
  1/100 m/z). A profile has a u32 count every 0.1 m/z from byte 60; SIM has SRM's channels from byte 44, with Q1 = Q3.
- Scan modes: 0x0A full, 0x0B SIM (both MS1), 0x0E product ion, 0x10 precursor ion, 0x12 neutral loss (all MS2). Another
  mode, or a file with SRM and scans, fails closed.
- **Profile**: a 9-point quadratic Savitzky-Golay filter (-21, 14, 39, 54, 59, 54, 39, 14, -21) / 231 over the whole block, with zeros
  beyond its ends, negative values 0, rounded down. The top bit of a count is a flag, as in SRM.
- **Scan window**: from the event record of the method, Q1 at 242 and Q3 at 250 (two u32 each, 1/10000 m/z); Q3's for product ion
  scans, else Q1's. The block starts and ends outside it; only points inside are reported. The first point need not
  be at the window's start: 350.04 for a window from 350 (MSV000088672).
- **Precursor**, as msconvert reports it: Q1 of a product ion scan, the product of a precursor ion scan, the loss
  of a neutral loss scan (Q1 minus Q3). MS1 scans have one too: the start of the block's range, or the first SIM channel.
- A SIM spectrum's scan window is the first channel to 0, as msconvert writes it.
- **The library differs** where these values mislead (`rawbridge convert` does not): no selected ion or isolation target for precursor
  ion and neutral loss scans, no precursor for MS1 and SIM scans, no scan window for SIM scans, the scan's own spectrum
  type, and the quadrupole as mass analyzer. The analyzer and the type (MS1) of single-quadrupole scans are corrected too.

## Chromatogram smoothing (2026-12-26)

Shimadzu's SDK smooths SRM chromatograms and the TIC with the settings of the file's data processing method, so msconvert
does too, and nothing in its output says so. This reader does the same.

- Settings: `Mass Data Processing/Peak Picking Parameter`, three u16 at 48: on (1) or off (0), width in 10 ms, passes.
  Without the stream, or when it is empty: 1 s, one pass. That is also what most files hold, and it only changes points less
  than 0.5 s apart. MTBLS16604 has 10 s and 10 passes, which lowers its peak intensities up to 3.0 times.
- Each pass replaces a point by a weighted mean, rounded down. H is half the width, but at most 25 times the
  shortest gap between two points of the chromatogram: one gap of 4 ms at the end of a transition of MTBLS15755 limits it to 0.1 s
  everywhere.
- Even spacing d over the whole chromatogram: weights k + 1 - |i| for the k = floor(H / d) points on each side.
- Otherwise, over the points up to H away: weight (1 - |m - t| / H) times s, never below 0, with s half the time between the point's two
  neighbours and m the middle between those neighbours. With fewer than two other points in reach the point stays as stored.
- Weights are kept from point to point, and from the end of one pass to the start of the next: when the last ones came from
  an evenly spaced window with as many points on each side, the next such window with as many points uses them again, also
  when its spacing is another.
- Before the first and after the last point their values are repeated, at the first and the last spacing.
- Exact ties depend on the order of the f64 operations; `crates/rawbridge-shimadzu/src/smooth.rs` has msconvert's.

Evidence: every point of the 16 SRM files, and of 21 copies of MTBLS14423 with chosen times, spikes, random counts and
settings, converted with pwiz 3.0.26121 (`crates/rawbridge/tests/shimadzu_round2.rs`, `srm_smoothing_*`); the TIC of the
Q-TOF fixture with three other settings (`shimadzu_reference.rs`, `tic_follows_the_smoothing_settings`). With a mode
other than 0 or 1 msconvert's values follow neither rule; then, and when the settings cannot be read or would take too long to
apply, SRM chromatograms hold the stored counts, with one warning.

## Read with a warning (2026-12-24)

What no spectrum needs does not refuse a run. It is left out, with one warning per cause that names it
(stderr, and `ReadReport.notes` in the library):

- The TIC chromatogram of Q-TOF runs, when `Centroid SumTIC` is missing or has another layout, or when the
  smoothing settings have an unknown mode.
- The scan windows of single-quadrupole spectra, when the method is not stored as an LCMS-2020 stores it (probably
  every other model). Polarity, time and peaks are in the scans, whose size and intensity sum are checked.
- SRM events that were never acquired (a run stopped early). SRM files without the LCMS-8040/8050/8060 method storage
  are read; every block is checked against the method's transitions.
- **An unknown instrument model.** msconvert 3.0.26121 refuses a run whose system name names no model (exit code 1), unless
  `--ignoreUnknownInstrumentError` is given. `rawbridge convert` and the library read it and write what msconvert writes with
  that flag: the term `Shimadzu instrument model`, and the name as the userParam `system name`. The name
  need not be a model: `LCMS-PDA` (MSV000085811), `DESKTOP-5FQBARN-Instrument1` (MTBLS14820), `Full LC-MS`
  (MSV000095616). A file without a name is read the same way. The flag has no effect on `.lcd` files.

## Fail-closed list (Error::Unsupported, with the reason)

- `.lcd` without `QTFL RawData`, `Mass Raw Data` or `TLM Raw Data`:
  - IT-TOF (`TTFL Raw Data`): pwiz 3.0.26121 refuses it too (`E_UNSUPPORTEDFILE`), so there is no oracle;
  - GC-MS;
  - PDA-only files.
- Single-quadrupole files with other scan modes or intensity widths.
- SRM: srmAsSpectra, and the other conditions above.
- MS2 scans without a `DDA` record (not data-dependent), MS levels above 2, scan header codes or events the
  decoder has not verified, and the other decoder conditions listed in
  `crates/rawbridge-shimadzu/docs/differences.md`.
- Within a scan, each of these was never observed:
  - a scan with no centroid peaks or no profile runs;
  - two runs separated by exactly one empty bin;
  - a raw intensity that rounds to 0.
- TIC with `globalChromatogramsAreMs1Only`. msconvert cannot set this option (it is API-only), so the oracle
  cannot run it. pwiz's reference for it was written by 3.0.25282 and has a different time axis: minutes, 0.02
  per 200 ms scan.
- No system name in `SystemInformation`.

Each of these needs a fixture with oracle output to be verified. **`peakPicking vendor` returns the stored centroid lists (2026-12-21).** See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking). The entry point is
`SpectrumListShimadzu::spectrum_centroided` (the same as Thermo's), called by the peakPicking filter.

## Upstream defects (for the coordinator to file)

- **OpenSZRaw 0.4.0.** On `pwiz-shimadzu-qtof-neg`, the centroid m/z is the raw TOF time / 1e12, not m/z. The
  file's calibration is (a + b·t)², from `LCMSQTOF Tuning/TOF Calibration Table`. Intensities are raw counts
  where the vendor reports raw·100/D (`Mass Parameters` field 140). Scan 1 (`scan=1`), peak 3:
  - OpenSZRaw: m/z 529.496444447541, intensity 103848;
  - oracle: m/z 126.9055, intensity 6577.

  This matches its own README ("QTOF m/z values are wrong") and gives the cause. OpenSZRaw also has no
  decoder for `QTFL RawData/Profile Data`; the token format above would add one.
