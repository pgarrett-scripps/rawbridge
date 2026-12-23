# reader-bruker-baf

Bruker BAF input (`crates/rawbridge/src/adapters/bruker_baf`, package `rawbridge::adapters::bruker_baf`), plus identification of the
other non-timsTOF Bruker sources (YEP, FID, U2).

pwiz reads BAF through Bruker's BAF2SQL library. The clone decodes `analysis.baf` with the open decoder in
OpenReadout `openreadout-bruker-tims` 0.4.0 (crates.io, MIT OR Apache-2.0, module `baf`; layout in OpenReadout
`docs/formats/bruker-baf.md`), the only open BAF decoder. The pwiz glue (`Reader_Bruker::identify/read`,
`detail::Bruker::format`, `fillInMetadata`, `initializeInstrumentConfigurationPtrs`, the BAF paths of
`SpectrumList_Bruker` and `ChromatogramList_Bruker`) is ported line by line. No vendor binary or vendor API
source was consulted; what BAF2SQL reports beyond the decoder's values was reconstructed from eight oracle
fixtures, and output is limited to what they verify.

## Oracle evidence

- `pwiz-bruker-baf-csi` = pwiz corpus `CsI_Pos_0_G1_000003.d` (apex-Qe FT-ICR, writer id `BCC4_3_72_0`, one
  MS1 spectrum, float32 profile of 433465 samples, FT-ICR calibration, no `Calibrator.ami`). Both parity cells
  (`default`, `32-zlib-noindex`) are tier A, and the pwiz reference `CsI_Pos_0_G1_000003.mzML` matches (test
  `tests/reference.rs`).
- Three public Q-TOF acquisitions, all otofControl 4.0 (writer id `AIDA5.2.0.3`), PRIDE, CC0. Source, file,
  SHA-256 and the way each directory is built: `crates/rawbridge/tests/bruker_baf_public/fixtures.json`
  (`fetch.py` there downloads them; not committed). Test `tests/public_data.rs` diffs the reader's whole
  document (file description, instrument configuration, software, run, every spectrum with its arrays,
  TIC/BPC) against msconvert 3.0.26121 output with `DiffConfig::strict()`:

| Fixture | Instrument, mode | What it verifies | Result |
| --- | --- | --- | --- |
| PXD078006 `20240312_002b.d` | maXis plus, direct-infusion MS/MS, 58 profile MS2 | TOF calibration kind 10, packed profile coding, `Calibrator.ami` with the calibration of the acquisition, MS2 precursor (no charge), ESI | whole document matches (`default` cell); m/z within 1.2e-10 relative |
| PXD073886 `OV-media-1_RA3_01_10237.d` | compact, nano-LC DDA, 26604 spectra (7923 MS1, 18681 MS2, 10444 with a charge) | TOF kind 3, one packed profile then line (centroid) spectra, charge states 2-14, nano-ESI, BAF+U2 with the empty `.u2` | whole document matches (`default` cell); m/z within 4e-11 relative |
| PXD071586 `4928_QTOF1_32IS_sample_03_BB8_01_63101.d` | impact II, LC DDA, profile MS1 and MS2 | TOF kind 10 with a `Calibrator.ami` recalibration that applies, ESI, BAF+U2 | first 500 spectra (cell `--32 --zlib --filter "index 0-499"`), file metadata and TIC/BPC match; m/z equal to the oracle's float32 values |

Round 2 (2026-12-21) added four public acquisitions from MetaboLights and PRIDE (CC0), each with
msconvert 3.0.26121 run on the same directory (test `tests/bruker_baf_public_data.rs`, same strict diff):

| Fixture | Instrument, writer, mode | What it verifies | Result |
| --- | --- | --- | --- |
| MTBLS7727 `1-C14 CoM standard.d` | maXis, otofControl 4.0 (`AIDA5.2.0.3`), LC with targeted MS/MS, 6047 line spectra | negative polarity, negative collision energies (written as absolute values), `Calibrator.ami`, TOF kind 3, BAF+U2 | whole document matches |
| MTBLS2 `MSpos-Ex1-Col0-48h-Ag-4_1-A,1_01_9824.d` | micrOTOF-Q II, micrOTOFcontrol 3.0 (`BCC4_4_4_8`), LC MS1, 3566 spectra | micrOTOF series, the 0xBCA2 packed profile, line blocks with element code 1, a `.u2` holding a 14 MB UV trace | whole document matches |
| MTBLS14041 `1CB_000001.d` | solariX 2xR, ftmsControl 2.3 (`AIDA4.7.436.6`), direct infusion, one profile spectrum | solariX series, negative polarity, nonzero retention time, serial number, `API_SourceType` | whole document matches |
| PXD013039 `X19643QF.d` | maXis 4G, otofControl 3.2 (`AIDA4.7.374.0`), nano-LC DDA, 2030 spectra | older writer, `Source_Type` 9, 135 spectra with no data block, BAF+U2 | first 500 spectra (cell `--32 --zlib --filter "index 0-499"`), file metadata and TIC/BPC match |

The compact deposit also holds the depositor's BAF2SQL cache `analysis.sqlite`; msconvert's output is the same
with and without it (the test reads the directory without it). Its `Properties` table names what the vendor
API reports (InstrumentFamily 8, InstrumentSourceType 11, InstrumentSerialNumber `8255754.20128`), which is how
the rules below were found; the reader never reads it.

## Reconstructed vendor-API behaviour (all observed on CsI_Pos_0_G1_000003.d)

| What pwiz writes | Source here | Rule |
| --- | --- | --- |
| m/z array | decoder (FT-ICR calibration over the float32 profile) | every one of 433465 values within 1e-15 relative of the oracle |
| intensity array | decoder | exact (float32 samples) |
| TIC, base peak intensity | summary table line sum and maximum (f32) | 5.704013312e9, 7.81485056e8 |
| scan window | spectrum variables `MW_low`/`MW_high` | rounded to the nearest whole m/z: 346.5081143496826 -> 347.0, 2000.0 -> 2000.0, and on the solariX XR (PXD048811) 100.35360432809158 -> 100.0. A fraction of exactly 1/2 fails closed. Q-TOF scan ranges (`Mode_ScanBegin`/`Mode_ScanEnd`) must be whole |
| scan start time | spectrum record, ms | 0 in the fixture, so absent (pwiz writes it only when > 0). Spectra with a nonzero time fail closed |
| polarity | scan-type byte 0 | 0 -> positive scan, 1 -> negative scan, each only for the writers a fixture of that polarity verified (`polarity_verified`): positive on apex `BCC4_3_72_0` (CsI_Pos_0_G1_000003.d), maXis/impact/compact `AIDA5.2.0.3` (PXD078006, PXD073886, PXD071586) and `AIDA4.7.374.0` (PXD013039), micrOTOF-Q `BCC4_4_4_8` (MTBLS2), solariX XR `AIDA4.7.436.6` (PXD048811); negative on maXis/impact/compact `AIDA5.2.0.3` (MTBLS7727) and solariX 2xR `AIDA4.7.436.6` (MTBLS14041). solariX polarity is gated on the exact instrument string. Other solariX models, negative apex, micrOTOF-Q and otofControl 3.2 spectra, and other codes fail closed |
| startTimeStamp | header date block (UTC + offset) | UTC 16:55:29.157, offset -360 min -> `2008-11-04T10:55:29Z`: the local time, truncated to seconds, marked Z |
| acquisition software | header string table, strings 4 and 5 | "Apex Control" -> apexControl (pwiz `translateAsAcquisitionSoftware`), version "ApexControl 3.0.0.alpha.35 (development version, April 18, 2008)". Parsed here, not with the decoder's `parse_strings` (upstream defect below) |
| instrument series | instrument string "apex-Qe" | BAF2SQL InstrumentFamily FTMS -> `Bruker Daltonics apex series`; FT-ICR + inductive detector |
| ion source | spectrum variable `SourceType` = 1 | ESI + electrospray inlet. pwiz's FTMS fallback would test `Mobile Hexapole Position` (`KMmode` = 0, "MALDI" in this file), so the vendor API reports the source from `SourceType`, not the fallback |
| `instrument model` userParam | none | the oracle has none although the instrument string is "apex-Qe": BAF2SQL's instrument description is empty |
| instrument serial number | constant `-1.3` | no field of analysis.baf, .baf_idx or .baf_xtr holds -1.3 (searched as text, f32 and f64; `TgSER` is empty). Written only under the metadata gate below |
| TIC/BPC chromatograms | one point per spectrum | (retention time, TIC or base peak intensity), `ms level` integer array; no chromatography-data.sqlite |
| sourceFile | `<dir>\Analysis.baf` | Windows separator in the id; the reader hashes `analysis.baf` itself because the pwiz name differs in case |

## Recalibrated runs

DataAnalysis and MetaboScape store a recalibration in `calibration.sqlite`, one m/z calibration per spectrum, and
older DataAnalysis versions in `Calibrator.ami`. pwiz applies them, and so does this reader:

1. the state of `calibration.sqlite` with the highest `Id` that has a calibration for every spectrum, whatever its date;
2. else `Calibrator.ami`: its calibration of each spectrum when a lock-mass calibration wrote them, else its calibration
   for the spectrum's polarity at the spectrum's temperatures;
3. else the calibration of the acquisition.

Verified on five public runs (MassIVE MSV000092140, MSV000098901, MSV000093506, MSV000091278, MSV000100750; m/z equal
to 1e-10) and on six edited copies. The state moved the m/z by a median of 4.4 ppm (at most 59) in MSV000092140.
The adapter refuses four of the five for their writer version, so those were compared through the `rawbridge-bruker`
decoder. `Calibrator.ami` alone was verified the same way on MSV000083777, MSV000087224 (one calibration per spectrum),
MSV000084322 (no lock mass found), MSV000092553 (another calibration kind than the spectra's) and MSV000092141 (one
temperature), to 1e-13. The older form of
the file (micrOTOFcontrol 3.0, MTBLS2) is not applied by pwiz, nor here. A `Calibrator.ami` that holds something else is
refused.

**msconvert ignores `calibration.sqlite` when it cannot write to the `.d` folder**, without a message. Its output for
a read-only folder therefore differs from ours; ours equals its output for a writable one. The reference conversions of
the runs above without a `calibration.sqlite` are the same either way.

## Reconstructed vendor-API behaviour for maXis, impact and compact (the three public Q-TOF fixtures)

| What pwiz writes | Source here | Rule |
| --- | --- | --- |
| m/z array | decoder (TOF calibration of the profile, or the line positions) | kinds 3 and 10, K and Q as stored with the spectrum, `Calibrator.ami` applied (see above); equal to rounding |
| intensity array | decoder | exact |
| profile or centroid | profile block present -> profile (`getProfileData`), else the line block -> centroid (`getLineData`) | as pwiz: profile preferred, line data when there is none |
| scan start time | spectrum record, ms / 1000 | seconds, as stored (e.g. 85.872) |
| scan window | `Mode_ScanBegin`/`Mode_ScanEnd` of the segment list | whole values (50-1500, 150-2200) written as stored |
| MS level | 1 + number of precursors | MS2 only; more precursors fail closed |
| selected ion m/z, isolation target | the record's float32 precursor m/z, widened | both the same value (469.340759277344) |
| isolation window offsets | `Quadrupole_IsolationResolution_Act` / 2 | 4.524066933242662 -> 2.262033466621 each side |
| activation | `MSMS_FragmentationMode_Act` = 0 | CID; any other value fails closed |
| collision energy | `Collision_Energy_Act`, absolute value when non-zero | 28.62033466621331 |
| charge state | `MSMS_PreCursorChargeState` when > 0 | 0 is left out (no charge state written) |
| selected ion peak intensity | none | pwiz writes none for these files |
| TIC, base peak intensity | summary table line sum and maximum | left out when the TIC is 0 (14 compact spectra) |
| instrument series, components | instrument name starts with maXis, impact or compact | `Bruker Daltonics maXis series`; quadrupole, time-of-flight, microchannel plate detector, photomultiplier |
| ion source | `Source_Type` of the segment variable lists | 1 -> ESI + electrospray inlet; 9 (maXis 4G) and 11 (compact) -> nanoelectrospray + nanospray inlet; other values or lists that disagree fail closed |
| instrument serial number | record `0xBFA00024` (after the compressor record): three strings | "<first>.<third>": "1822843"/"maXis plus"/"20208" -> `1822843.20208`; also `8255754.20128`, `1825265.10020`. The middle string must equal the instrument name |
| `instrument model` userParam | none | not written (empty instrument description) |
| spectrum without a data block | neither profile nor line block (first 135 spectra of the maXis 4G); only for `AIDA4.7.374.0` maXis (`empty_spectrum_verified`), other writers fail closed | centroid spectrum, 0 points with empty arrays, no scan window, TIC and base peak 0 (also in the chromatograms, whatever the summary entry holds); precursor written as usual. An empty line block keeps its scan window (14 compact spectra) |
| acquisition software | header strings 4 and 5 | "otofControl" -> micrOTOFcontrol, version as stored |
| startTimeStamp | header date block | the same local-time rule as the apex fixture (UTC + offset, truncated, marked Z) |
| `.u2` contents | none | msconvert writes no spectrum or chromatogram from the `.u2`, empty (7168 bytes) or a 14 MB UV trace (MTBLS2); any `.u2` starting `#BFALCCHROM#` is admitted, others fail closed. Deliberately only the 12-byte header is checked, not the trace: pwiz reads the spectra from the BAF alone, so the `.u2`'s contents cannot change its output (a `.u2` with traces pwiz would report is not known) |
| BAF+U2 sourceFile | `<name>.u2` | id and name `<name>.u2`, location the `.d`'s parent (pwiz `change_extension(rootpath, ".u2")` points beside the `.d`), U2 nativeID format and U2 format, no SHA-1 |
| file content | BAF+U2 | `electromagnetic radiation spectrum` before MS1/MSn, though no LC spectrum is written |

## micrOTOF-Q II and solariX (round 2)

| What pwiz writes | Source here | Rule |
| --- | --- | --- |
| instrument series, components (micrOTOF-Q II) | instrument name starts with micrOTOF-Q, writer `BCC4_4_4_8` | `Bruker Daltonics micrOTOF series` (vendor family OTOFQ); quadrupole, time-of-flight, microchannel plate detector, photomultiplier, as maXis |
| serial number (micrOTOF-Q II) | record `0xBFA00024` | "<first>.<third>" as the Q-TOFs: "228888"/"micrOTOF-Q II"/"10224" -> `228888.10224` |
| profile (micrOTOF-Q II) | packed coding with marker 0xBCA2 | exponential Golomb of order 5 over sign-in-the-lowest-bit deltas, first byte the first sample (decoder `decode_golomb`); seven zero bits are an escape to a 32-bit sample value; all samples equal the oracle's (MTBLS2, and 601 profiles of MSV000080312 through the decoder). Read only on micrOTOF-Q `BCC4_4_4_8` (`packed_marker_verified`); marker 0xEE77 only on maXis/impact/compact (`AIDA5.2.0.3`, `AIDA4.7.374.0`); any other pairing fails closed when the file is opened |
| line data (micrOTOF-Q II) | line block, element code 1 | positions and intensities as the decoder reads them; equal to the oracle |
| instrument series, components (solariX) | instrument name starts with solariX, writer `AIDA4.7.436.6` | `Bruker Daltonics solarix series`; FT-ICR + inductive detector, as apex |
| serial number (solariX) | record `0xBFA00024`: "1272500", "FTMS", "1272500.00192" | the third string, which must be the first plus "." and digits |
| ion source (solariX) | spectrum variable `API_SourceType` | 1 -> ESI; other values fail closed |
| scan start time (solariX) | spectrum record, ms / 1000 | 353185 -> 353.185 (the apex rule of time 0 stays) |
| acquisition software | header strings 4 and 5 | "micrOTOFcontrol" -> micrOTOFcontrol; "ftmsControl" -> Compass (pwiz `translateAsAcquisitionSoftware` fallback) |

## solariX XR MS/MS (PXD048811)

PRIDE PXD048811 `FTocSGamL.d` (solariX XR, ftmsControl 2.3, writer `AIDA4.7.436.6`, LC with data-dependent
MS/MS, ECD switched on in the method; analysis.baf, `_idx`, `_xtr` and calib.bin of the deposit): 1335
float32 profiles, 1334 MS2 of m/z 946.0 and a last MS1. msconvert 3.0.26121 cells `--32 --zlib --filter
"index 0-19"` and `"index 1334"` match (first 20 and the last spectrum, metadata, TIC/BPC).

| What pwiz writes | Source here | Rule |
| --- | --- | --- |
| MS level, precursor | one record precursor (float32) | MS2; the m/z (946.0) as selected ion and isolation target |
| activation | none in the file | CID, although the method has ECD on: BAF2SQL reports no ECD for these spectra |
| isolation width, collision energy, charge | none | not written |
| serial number | record `0xBFA00024`: "271500", "FTMS", "271500.00015" | the solariX rule (third string) |

Admitted only for instrument "solariX XR", writer `AIDA4.7.436.6`, positive polarity and one precursor.

## Metadata gate

The instrument description, serial number and family come from BAF2SQL properties the open decoder does not
read. They are written only for these writer ids and instrument names (`VERIFIED_WRITERS`): `BCC4_3_72_0`
with apex (the CsI fixture); `AIDA5.2.0.3` with maXis, impact or compact (otofControl 4.0); `AIDA4.7.374.0`
with maXis (otofControl 3.2); `BCC4_4_4_8` with micrOTOF-Q (micrOTOFcontrol 3.0); `AIDA4.7.436.6` with
solariX (ftmsControl 2.3). Anything else fails closed naming its writer and instrument (for example an
impact written by `AIDA4.7.374.0`: no oracle has verified that pairing).

## Modes that fail closed

- Writer and instrument pairs outside the metadata gate: amaZon (no public BAF: amaZon writes `Analysis.yep`
  with a small `extension.baf`), micrOTOF without -Q, other otofControl, micrOTOFcontrol and ftmsControl
  versions.
- FT-ICR: time-of-flight calibrations, `Calibrator.ami` (recalibration), apex spectra with nonzero retention
  time, MS/MS other than positive MS2 of the solariX XR written by `AIDA4.7.436.6` (the ETD and ECD files of
  PXD031926 are bare `.baf` files, which pwiz refuses without the `_xtr`), line-only spectra.
- Q-TOF: calibration kinds other than 3 and 10, MS3 and above, fragmentation modes other than CID
  (`MSMS_FragmentationMode_Act` 0; ETD unverified: the one public maXis II ETD file, PXD024662, is a bare
  `.baf` without `analysis.baf_xtr`, and PXD038066's maXis II ETD run used CID only), MS2 without
  `Quadrupole_IsolationResolution_Act`, `Collision_Energy_Act` or `MSMS_PreCursorChargeState`, isolation
  width 0, `Source_Type` other than 1, 9 or 11, line blocks with element codes other than 3 (1 on the
  micrOTOF-Q II), MS/MS on the micrOTOF-Q II, spectra without data blocks outside the otofControl 3.2
  maXis (`AIDA4.7.374.0`, PXD013039).
- Profile codings other than float32 (`09 04 ff 00`, FT-ICR) and the packed coding (Q-TOF); packed marker
  0xEE77 outside maXis/impact/compact (`AIDA5.2.0.3`, `AIDA4.7.374.0`), 0xBCA2 outside the micrOTOF-Q
  (`BCC4_4_4_8`), other markers; zlib float32 is decoded upstream but unverified here. Empty profiles.
- Polarities without a fixture for the writer (negative apex, micrOTOF-Q and otofControl 3.2 maXis; solariX
  other than positive solariX XR and negative solariX 2xR), unknown polarity codes (other than 0 and 1), no summary entry, no scan range (on a spectrum with a data
  block), ids not 1..N.
- No trailer index (unfinished acquisition), chromatography-data.sqlite present.
- A `calibration.sqlite` that is present and cannot be used (see "Recalibrated runs"), or that has a state for an
  FT-ICR run; `Calibrator.ami` with an FT-ICR run.
- Values that would otherwise be guessed (silent-default check, 2026-12-21): `TOF_SwitchTempCompensation`
  missing, not 0 or 1, or different between segment lists; a TOF spectrum whose calibration kind, delay, time
  base or t0 is not the first spectrum's (polarity switching: the temperature reference and the recalibration
  are chosen for the first spectrum); a recalibration that cannot be brought to a spectrum's temperatures; a
  `Calibrator.ami` that is present but not read; a trailer index entry that leads nowhere, or an index that
  disagrees with the spectra's block flags or the summary table's count; Q-TOF scan modes other than full scan
  (0) and MS/MS (2), broad-band CID included; segment lists with different scan ranges when none has the
  spectrum's scan type.
- BAF+U2 whose `.u2` does not start with the HyStar header `#BFALCCHROM#`.
- `preferOnlyMsLevel` other than 0 and `globalChromatogramsAreMs1Only` (passed to BAF2SQL; unverified).
- `peakPicking vendor` (pwiz `spectrum(index, detail, msLevelsToCentroid)` reads BAF2SQL line spectra):
  `SpectrumListBrukerBaf::spectrum_centroided` fails closed when asked for centroids. **No stored centroids are returned (2026-12-21).** `peakPicking vendor` runs the local maximum picker and warns once. See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking).
- YEP (`Analysis.yep`, esquire/HCT): no open decoder. FID (flex MALDI `fid` + `acqus`): OpenReadout's flex reader
  is not in a released crate and no FID oracle cell exists. U2 alone: no open decoder. These are
  identified with pwiz's type names ("Bruker YEP", "Bruker FID", "Bruker U2") and refused at read time.

## Identification

`format` is pwiz `detail::Bruker::format`, except that subdirectories are visited sorted by name (pwiz uses
file-system order). This reader claims BAF, BAF+U2, YEP, FID and U2; `rawbridge::adapters::bruker` claims only TDF and
TSF, so no input is claimed by both. pwiz registers `Reader_Bruker_BAF` (whose `identify` covers every Bruker
format) before the TDF/TSF entries; the registry line goes before `rawbridge::adapters::bruker::ReaderBruker`.

## Upstream decoder defects (openreadout-bruker-tims 0.4.0)

- `records::parse_strings` stops at the first empty string (offset 0). On CsI_Pos_0_G1_000003.d the operator
  string is empty, so the decoder returns only [source path, "apex-Qe"] and loses the acquisition software
  ("Apex Control"), its version, the method and the sample name that BAF2SQL reports. Worked around here by
  parsing the string table consumer-side (`baf::header_strings`).
- The scan window of FT-ICR spectra is missing: the decoder reads `Mode_ScanBegin`/`Mode_ScanEnd` of the
  segment lists, which this apex file does not have (its segment has no lists). BAF2SQL reports 347.0-2000.0
  from `MW_low`/`MW_high`. Worked around here (`baf::scan_bound`).
