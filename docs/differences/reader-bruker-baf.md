# reader-bruker-baf

Bruker BAF input (`crates/rawbridge/src/adapters/bruker_baf`, package `rawbridge::adapters::bruker_baf`), plus identification of the
other non-timsTOF Bruker sources (YEP, FID, U2).

pwiz reads BAF through Bruker's BAF2SQL library. The clone decodes `analysis.baf` with the open decoder in
OpenReadout `openreadout-bruker-tims` 0.4.0 (crates.io, MIT OR Apache-2.0, module `baf`; layout in OpenReadout
`docs/formats/bruker-baf.md`), the only open BAF decoder. The pwiz glue (`Reader_Bruker::identify/read`,
`detail::Bruker::format`, `fillInMetadata`, `initializeInstrumentConfigurationPtrs`, the BAF paths of
`SpectrumList_Bruker` and `ChromatogramList_Bruker`) is ported line by line. No vendor binary or vendor API
source was consulted; what BAF2SQL reports beyond the decoder's values was reconstructed from msconvert output
of public acquisitions, and output is limited to what they verify.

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
| scan window | spectrum variables `MW_low`/`MW_high` | rounded to the nearest whole m/z: 346.5081143496826 -> 347.0, 2000.0 -> 2000.0, and on the solariX XR (PXD048811) 100.35360432809158 -> 100.0. A fraction of exactly 1/2 fails closed. Q-TOF scan ranges (`Mode_ScanBegin`/`Mode_ScanEnd`) are rounded the same way (19.99367686 -> 20.0, MSV000092140) |
| scan start time | spectrum record, ms | 0 in the fixture, so absent (pwiz writes it only when > 0). Spectra with a nonzero time fail closed |
| polarity | scan-type byte 0 | 0 -> positive scan, 1 -> negative scan, each only for the writers and instruments a run of that polarity verified (`VERIFIED` in `baf.rs`, table under "Metadata gate"); other codes fail closed |
| startTimeStamp | header date block (UTC + offset) | UTC 16:55:29.157, offset -360 min -> `2008-11-04T10:55:29Z`: the local time, truncated to seconds, marked Z |
| acquisition software | header string table, strings 4 and 5 | "Apex Control" -> apexControl (pwiz `translateAsAcquisitionSoftware`), version "ApexControl 3.0.0.alpha.35 (development version, April 18, 2008)". Parsed here, not with the decoder's `parse_strings` (upstream defect below) |
| instrument series | instrument string "apex-Qe" | BAF2SQL InstrumentFamily FTMS -> `Bruker Daltonics apex series`; FT-ICR + inductive detector |
| ion source | spectrum variable `SourceType` = 1 | ESI + electrospray inlet. pwiz's FTMS fallback would test `Mobile Hexapole Position` (`KMmode` = 0, "MALDI" in this file), so the vendor API reports the source from `SourceType`, not the fallback |
| `instrument model` userParam | none | the oracle has none although the instrument string is "apex-Qe": BAF2SQL's instrument description is empty |
| instrument serial number | constant `-1.3` | no field of analysis.baf, .baf_idx or .baf_xtr holds -1.3 (searched as text, f32 and f64; `TgSER` is empty). Written only under the metadata gate below |
| TIC/BPC chromatograms | one point per spectrum | (retention time, TIC or base peak intensity), `ms level` integer array; the traces of chromatography-data.sqlite follow (see "Chromatograms") |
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
`Calibrator.ami` alone was verified on MSV000083777, MSV000087224 (one calibration per spectrum),
MSV000102129 (none for the last 135 of 10,244 spectra: they keep the last one, corrected for the
detector temperature), MSV000084322 (no lock mass found), MSV000092553 (another calibration kind than the spectra's) and MSV000092141 (one
temperature), to 1e-13. The older form of
the file (micrOTOFcontrol 3.0, MTBLS2) is not applied by pwiz, nor here. A `Calibrator.ami` that holds something else is
refused.

**Segments with another delay (2026-12-25).** In maXis MSV000095122 spectra 1 to 30 start 24064 ns after the pulse and the
other 1,535 at 34848 ns. A spectrum's own delay applies, with the other constants of `Calibrator.ami`. m/z and
intensities of all 1,565 spectra equal msconvert's, with `Calibrator.ami` and with it removed. One difference is on purpose: from
spectrum 31 on msconvert writes the scan window 48-817, rawbridge 100-1000. The file stores 100-1000 for those segments
and has lines up to m/z 1004; 48.43 and 816.92 are what 100 and 1000 become with the first segment's delay.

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
| ion source | `Source_Type` of the segment variable lists | 1 and 10 (impact II MSV000100513) -> ESI + electrospray inlet; 9 (maXis 4G) and 11 (compact) -> nanoelectrospray + nanospray inlet; other values or lists that disagree fail closed |
| instrument serial number | record `0xBFA00024` (after the compressor record): three strings | "<first>.<third>": "1822843"/"maXis plus"/"20208" -> `1822843.20208`; also `8255754.20128`, `1825265.10020`. The middle string must equal the instrument name |
| `instrument model` userParam | none | not written (empty instrument description) |
| spectrum without a data block | neither profile nor line block, and the file says so: block flags 0 in the spectrum record and the summary table, and -1 for all five summary statistics (first 135 spectra of the maXis 4G PXD013039, 949 of maXis MSV000089596, 1,921 of maXis II PXD010741). Q-TOF and timsTOF runs of any writer; a spectrum without a block that the summary table describes as one with data is refused, and so is any on FT-ICR (none seen) | centroid spectrum, 0 points with empty arrays, no scan window, TIC and base peak 0 (also in the chromatograms); precursor written as usual. An empty line block keeps its scan window (14 compact spectra) |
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
| profile (micrOTOF-Q II) | packed coding with marker 0xBCA2 | exponential Golomb of order 5 over sign-in-the-lowest-bit deltas, first byte the first sample (decoder `decode_golomb`); seven zero bits are an escape to a 32-bit sample value; all samples equal the oracle's (MTBLS2, and 601 profiles of MSV000080312 as well). Marker 0xBCA2 is read for micrOTOF-Q `BCC4_4_4_8` and `BCC4_3_84_1`, 0xEE77 for every other Q-TOF entry; any other pairing fails closed when the file is opened |
| line data, element code 2 (maXis of otofControl 3.2, micrOTOF-Q MSV000091217) | three arrays of 8-byte values: positions, intensities, widths | the decoder's values; the vendor API's intensities differ by at most one rounding step of a double (38.99999999999999 for a stored 39) |
| line data (micrOTOF-Q II) | line block, element code 1 | positions and intensities as the decoder reads them; equal to the oracle |
| instrument series, components (solariX) | instrument name starts with solariX, writer `AIDA4.7.436.6` | `Bruker Daltonics solarix series`; FT-ICR + inductive detector, as apex |
| serial number (solariX) | record `0xBFA00024`: "1272500", "FTMS", "1272500.00192" | the third string, which must be the first plus "." and digits |
| ion source (solariX) | spectrum variable `API_SourceType` | 1 and 3 (MSV000100692) -> ESI; other values fail closed |
| m/z array (solariX) | FT-ICR calibration of type 4 (f + c2 = c3 / m) or 5 (f = c3 / m + c1 / m² + b) | equal to rounding; a `Calibrator.ami` calibration for the polarity replaces it (MSV000088013) |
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

Admitted only for writer `AIDA4.7.436.6`, positive polarity and one precursor (also MSV000100692).

## Broad-band CID, timsTOF without mobility

| What pwiz writes | Source here | Rule |
| --- | --- | --- |
| broad-band CID (bbCID) spectra | Q-TOF scan mode 5, no precursor (compact MSV000093095) | MS2; the whole scan range as isolation window, its middle as selected ion, `in-source collision-induced dissociation`, `Collision_Energy_Act` |
| timsTOF Pro run stored as BAF | instrument name starts with timsTOF | `Bruker Daltonics instrument model` instead of a series, and a component list with the source alone; the rest as maXis |

## Chromatograms

TIC and BPC, then every trace of `chromatography-data.sqlite` in order, as `ChromatogramList_Bruker` does for TDF
(the same code here, `adapters/bruker/chromatogram_list.rs`; units in [reader-bruker.md](reader-bruker.md)). A stored
TIC or BPC trace (`BPC,±MS`, also `EIC...`: trace type 1) is written with the run's own TIC or BPC values, as pwiz
does. Verified with every chromatogram of MSV000092140, MSV000098901, MSV000093506, MSV000091278, MSV000093095 and
MSV000101737.

## Metadata gate

The instrument description, serial number and family come from BAF2SQL properties the open decoder does not
read. They are written only for these writer ids and instrument names (`VERIFIED` in `baf.rs`), each verified by
msconvert 3.0.26121 output of the runs named (all metadata, all chromatograms, chosen spectra; m/z equal to 2e-15):

| Writer (software) | Instruments | Polarity | Runs |
| --- | --- | --- | --- |
| `BCC4_3_72_0` | apex | + | CsI fixture |
| `AIDA4.7.436.6` (ftmsControl 2.3) | solariX 2xR | - | MTBLS14041 |
| | solariX XR | both | PXD048811, MSV000100692, MSV000092130, MSV000088013, MSV000102979 |
| | solariX | both | MSV000088109, MSV000083374 |
| `AIDA4.7.374.0` (otofControl 3.2) | maXis | + | PXD013039 |
| `AIDA4.7.378.0` (3.2) | maXis | both | MSV000092141, MSV000096835, MSV000102267 |
| `AIDA4.7.428.0` (3.3) | maXis | + | MSV000078567 |
| `AIDA4.7.436.7` (3.4) | maXis, impact | both | MSV000081080, MSV000080036, MSV000080382, MSV000089596, MSV000095821 |
| `AIDA5.2.0.3` (4.0) | maXis, impact, compact | both | PXD078006, PXD073886, PXD071586, MTBLS7727, MSV000081681, MSV000083777, PXD010741 |
| `AIDA5.5.0.7` (4.1) | impact | both | MSV000087224, MSV000089104 |
| | maXis | + | MSV000102663 |
| | compact | - | MSV000102129 |
| `AIDA5.6.2.11` (5.0) | timsTOF | + | MSV000092410 |
| `AIDA5.6.2.14` (5.2) | maXis, impact, compact | both | MSV000091278, MSV000093095, MSV000098901, MSV000092681, MSV000100513 |
| `AIDA6.4.1.0` (6) | impact | both | MSV000093506, MSV000092408 |
| `AIDA6.4.3.0` (6) | compact | - | MSV000101737 |
| | timsTOF | + | MSV000102015 |
| `AIDA6.1.0.5` (6) | timsTOF | + | MSV000092140 |
| `AIDA6.4.0.1` (6) | timsTOF | + | PXD044484 |
| `AIDA6.4.0.2` (6) | timsTOF | + | MSV000096502 |
| `BCC4_3_84_1` (micrOTOFcontrol 2.3) | micrOTOF-Q | + | MSV000080312 |
| `BCC4_4_4_8` (3.0) | micrOTOF-Q | + | MTBLS2 |
| `AIDA4.7.436.7` (3.4) | micrOTOF-Q | both | MSV000086335, MSV000091217, MSV000092553 |

All of them are in `tests/bruker_baf_public_data.rs` or `tests/bruker_baf_reference.rs`. Names are matched by their start, without case.

Any other FT-ICR run fails closed naming its writer and instrument; for other Q-TOF and timsTOF runs see the next section. In a survey of one run from each of 415 public
datasets (GNPS index, 79,655 runs), these pairs, without the three added on 2026-12-24
(compact `AIDA5.5.0.7`, timsTOF `AIDA5.6.2.11` and `AIDA6.4.0.2`), cover 396 datasets with 99% of the runs. The largest
others: apex-Ultra `BCC4_4_4_7` (150 runs), timsTOF Pro `AIDA6.1.0.0` (123; never compared with msconvert, so it gets
the checks below), micrOTOF-Q and microTOF II `AIDA4.7.378.0` (about 200; msconvert could not read the runs tried).

## Writers that are not listed (2026-12-24)

A Q-TOF or timsTOF run of a writer the table does not list is read, with one warning, when the file confirms its own
decoding. Nothing in the decoder depends on the writer, and the file stores numbers a wrong decode does not reproduce.
Every spectrum is checked before anything is written:

| Check | Limit | Known runs |
| --- | --- | --- |
| m/z of the stored first and last sample, by the spectrum's stored calibration, against `Mode_ScanBegin` and `Mode_ScanEnd` | 2e-6 (relative) | at most 1.1e-6 |
| maximum and sum of the lines against the stored base peak and TIC | 1e-5 (relative) | at most 6e-6 |
| lines against the profile around them (2 samples): median deviation in each third of a spectrum with 5 or more lines | 0.5 | no spectrum above it |
| lines against the profile maximum next to them: median over the run, with 20 or more such spectra | 0.5 samples | at most 0.39 |

The limits come from 39 public runs of 13 writers and were fixed before a run of any other writer was tried. Then three
other versions were compared with msconvert in every spectrum and chromatogram (compact `AIDA5.5.0.7`, 10,244 spectra;
timsTOF `AIDA6.4.0.2`, 13,727; timsTOF `AIDA5.6.2.11`, 2,685). All are equal, after two corrections this comparison led
to: the temperature after the last lock mass, and the last bit of the retention time. The checks accepted the first two
runs and refused the third. A run that fails a check, or stores no scan range, is refused with the reason. The checks
can be wrong on a good file: timsTOF `AIDA5.6.2.11` (MSV000092410) stores line intensities 4.4 to 4.9 times its profile
maxima, which none of the 39 runs do. The message asks for a report. Calibration kinds, layouts and codings the decoder
does not know stay errors, as for listed writers.

The same holds for what the entry of a listed Q-TOF or timsTOF writer does not name: a polarity, a profile coding, or
line data of another code. Such a run gets the checks from its first spectrum on, and its warning
says that runs of this writer were compared with msconvert, but none with that. What the entry names is read as before. All polarities, profile and line codings it knows are read. An
instrument name without a known series is written without one, as msconvert does for the timsTOF.

What the checks do not see:

- An m/z error below 2 ppm at the ends of the range: that is the limit of the first check. A smaller error passes
  unseen, as one of 0.01 ppm did in 120 spectra of compact `AIDA5.5.0.7` (MSV000102129), found only by comparing with
  msconvert and since corrected.
- An error in the calibration's residual polynomial or mass shift, which acts between the two ends of the range: a few
  ppm. Leaving it out went unseen in 25 of the 39 runs.
- A recalibration (`Calibrator.ami`, `calibration.sqlite`): the check uses the stored calibration.
- A profile shifted by one sample, in runs with fewer than 20 spectra to compare, and anything in profiles with too few
  lines. The warning then names it as not checked. A large step lost where few lines follow it is not seen at all.

The second check can also be wrong: the maXis II run PXD010741 (`AIDA5.2.0.3`, a listed writer, so not checked) stores a
TIC of 46,279,364 for spectrum 8,678, whose lines add up to 46,279,910 (1.2e-5), and pwiz returns the same lines.

FT-ICR runs stay on the list: their stored range is only good to 5e-5, and one solariX writer has been seen.

## Modes that fail closed

- FT-ICR writer and instrument pairs outside the metadata gate, and other unlisted runs that do not confirm their own
  decoding: amaZon (no public BAF: amaZon writes `Analysis.yep`
  with a small `extension.baf`), micrOTOF without -Q, other otofControl, micrOTOFcontrol and ftmsControl
  versions.
- FT-ICR: time-of-flight calibrations, apex spectra with nonzero retention time, MS/MS other than positive MS2
  of solariX acquisitions written by `AIDA4.7.436.6` (the ETD and ECD files of
  PXD031926 are bare `.baf` files, which pwiz refuses without the `_xtr`), line-only spectra.
- Q-TOF: calibration kinds other than 3 and 10, MS3 and above, line blocks with an element code other than 1, 2 and 3.
- Profile codings other than float32 (`09 04 ff 00`, FT-ICR) and the packed coding (Q-TOF); packed
  markers other than 0xBCA2 and 0xEE77; zlib float32 is decoded upstream but unverified here. Empty profiles.
- Polarities the table above does not list for an FT-ICR writer, unknown polarity codes (other than 0 and 1), no summary entry, ids not 1..N.
- No trailer index (unfinished acquisition; msconvert fails on these too: MSV000081955, MSV000092952).
- A `calibration.sqlite` that is present and cannot be used (see "Recalibrated runs"), or that has a state for an
  FT-ICR run.
- Values that would otherwise be guessed (silent-default check, 2026-12-21): `TOF_SwitchTempCompensation`
  missing, not 0 or 1, or different between segment lists; a TOF spectrum whose calibration kind, time
  base or t0 is not the first spectrum's (polarity switching: the temperature reference and the recalibration
  are chosen for the first spectrum); another delay than the first spectrum's in the other polarity, or in a run with a
  calibration per spectrum (lock mass, `calibration.sqlite`); a recalibration that cannot be brought to a spectrum's temperatures; a
  `Calibrator.ami` that is present but not read; a trailer index entry that leads nowhere, or an index that
  disagrees with the spectra's block flags or the summary table; Q-TOF scan modes other than full scan
  (0), MS/MS (2) and broad-band CID (5).
- `preferOnlyMsLevel` other than 0 and `globalChromatogramsAreMs1Only` (passed to BAF2SQL; unverified).
- `peakPicking vendor` (pwiz `spectrum(index, detail, msLevelsToCentroid)` reads BAF2SQL line spectra):
  `SpectrumListBrukerBaf::spectrum_centroided` fails closed when asked for centroids. **No stored centroids are returned (2026-12-21).** `peakPicking vendor` runs the local maximum picker and warns once. See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking).
- YEP (`Analysis.yep`, esquire/HCT): no open decoder. FID (flex MALDI `fid` + `acqus`): OpenReadout's flex reader
  is not in a released crate and no FID oracle cell exists. U2 alone: no open decoder. These are
  identified with pwiz's type names ("Bruker YEP", "Bruker FID", "Bruker U2") and refused at read time.

## Read with a warning (2026-12-24)

What no spectrum needs does not refuse a run. It is left out, with one warning per cause that names it
(stderr, and `ReadReport.notes` in the library):

- LC traces of chromatography-data.sqlite, as in [bruker](reader-bruker.md).
- The ion source: `Source_Type` other than 1, 9, 10 or 11, or segment lists that disagree; on FT-ICR another
  `SourceType`. The serial number, when the instrument record is missing or has another form. The acquisition date.
- The scan window, when the lists disagree or none is stored, when a bound is not positive, and when its
  fraction is exactly 1/2 (the vendor's rounding is unknown).
- Isolation width, collision energy or charge of an MS2 spectrum that does not store it, and the activation when
  `MSMS_FragmentationMode_Act` is not 0 (CID) or not in the file. msconvert writes CID for a file without it (238 MS2 spectra
  of maXis MSV000095122). The one public maXis II ETD file, PXD024662, is a bare `.baf`
  without `analysis.baf_xtr`; PXD038066's maXis II ETD run used CID only.
- A `.u2` that does not start with the HyStar header `#BFALCCHROM#` is named as a source file, like the others.

The writer and instrument gate stays: it also selects the peak codings and calibrations that were compared.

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
