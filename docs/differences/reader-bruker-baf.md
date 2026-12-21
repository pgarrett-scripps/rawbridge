# reader-bruker-baf

Bruker BAF input (`crates/rawbridge/src/adapters/bruker_baf`, package `rawbridge::adapters::bruker_baf`), plus identification of the
other non-timsTOF Bruker sources (YEP, FID, U2).

pwiz reads BAF through Bruker's BAF2SQL library. The clone decodes `analysis.baf` with the open decoder in
OpenReadout `openreadout-bruker-tims` 0.4.0 (crates.io, MIT OR Apache-2.0, module `baf`; layout in OpenReadout
`docs/formats/bruker-baf.md`), the only open BAF decoder. The pwiz glue (`Reader_Bruker::identify/read`,
`detail::Bruker::format`, `fillInMetadata`, `initializeInstrumentConfigurationPtrs`, the BAF paths of
`SpectrumList_Bruker` and `ChromatogramList_Bruker`) is ported line by line. No vendor binary or vendor API
source was consulted; what BAF2SQL reports beyond the decoder's values was reconstructed from four oracle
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
| PXD078006 `20240312_002b.d` | maXis plus, direct-infusion MS/MS, 58 profile MS2 | TOF calibration kind 10, packed profile coding, `Calibrator.ami` without a matching calibration, MS2 precursor (no charge), ESI | whole document matches (`default` cell); m/z within 1.2e-10 relative |
| PXD073886 `OV-media-1_RA3_01_10237.d` | compact, nano-LC DDA, 26604 spectra (7923 MS1, 18681 MS2, 10444 with a charge) | TOF kind 3, one packed profile then line (centroid) spectra, charge states 2-14, nano-ESI, BAF+U2 with the empty `.u2` | whole document matches (`default` cell); m/z within 4e-11 relative |
| PXD071586 `4928_QTOF1_32IS_sample_03_BB8_01_63101.d` | impact II, LC DDA, profile MS1 and MS2 | TOF kind 10 with a `Calibrator.ami` recalibration that applies, ESI, BAF+U2 | first 500 spectra (cell `--32 --zlib --filter "index 0-499"`), file metadata and TIC/BPC match; m/z equal to the oracle's float32 values |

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
| scan window | spectrum variables `MW_low`/`MW_high` | 346.5081143496826 -> 347.0, 2000.0 -> 2000.0. Round-to-nearest and round-up agree here; bounds with a fraction at or below 1/2 fail closed |
| scan start time | spectrum record, ms | 0 in the fixture, so absent (pwiz writes it only when > 0). Spectra with a nonzero time fail closed |
| polarity | scan-type byte 0 | 0 -> positive scan. Other codes fail closed |
| startTimeStamp | header date block (UTC + offset) | UTC 16:55:29.157, offset -360 min -> `2008-11-04T10:55:29Z`: the local time, truncated to seconds, marked Z |
| acquisition software | header string table, strings 4 and 5 | "Apex Control" -> apexControl (pwiz `translateAsAcquisitionSoftware`), version "ApexControl 3.0.0.alpha.35 (development version, April 18, 2008)". Parsed here, not with the decoder's `parse_strings` (upstream defect below) |
| instrument series | instrument string "apex-Qe" | BAF2SQL InstrumentFamily FTMS -> `Bruker Daltonics apex series`; FT-ICR + inductive detector |
| ion source | spectrum variable `SourceType` = 1 | ESI + electrospray inlet. pwiz's FTMS fallback would test `Mobile Hexapole Position` (`KMmode` = 0, "MALDI" in this file), so the vendor API reports the source from `SourceType`, not the fallback |
| `instrument model` userParam | none | the oracle has none although the instrument string is "apex-Qe": BAF2SQL's instrument description is empty |
| instrument serial number | constant `-1.3` | no field of analysis.baf, .baf_idx or .baf_xtr holds -1.3 (searched as text, f32 and f64; `TgSER` is empty). Written only under the metadata gate below |
| TIC/BPC chromatograms | one point per spectrum | (retention time, TIC or base peak intensity), `ms level` integer array; no chromatography-data.sqlite |
| sourceFile | `<dir>\Analysis.baf` | Windows separator in the id; the reader hashes `analysis.baf` itself because the pwiz name differs in case |

## Reconstructed vendor-API behaviour for maXis, impact and compact (the three public Q-TOF fixtures)

| What pwiz writes | Source here | Rule |
| --- | --- | --- |
| m/z array | decoder (TOF calibration of the profile, or the line positions) | kinds 3 and 10, drift-compensated, `Calibrator.ami` applied when it holds a calibration of the spectra's kind (decoder rules); within 1.2e-10 relative on all three |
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
| ion source | `Source_Type` of the segment variable lists | 1 -> ESI + electrospray inlet; 11 -> nanoelectrospray + nanospray inlet; other values or lists that disagree fail closed |
| instrument serial number | record `0xBFA00024` (after the compressor record): three strings | "<first>.<third>": "1822843"/"maXis plus"/"20208" -> `1822843.20208`; also `8255754.20128`, `1825265.10020`. The middle string must equal the instrument name |
| `instrument model` userParam | none | not written (empty instrument description) |
| acquisition software | header strings 4 and 5 | "otofControl" -> micrOTOFcontrol, version as stored |
| startTimeStamp | header date block | the same local-time rule as the apex fixture (UTC + offset, truncated, marked Z) |
| BAF+U2 sourceFile | `<name>.u2` | id and name `<name>.u2`, location the `.d`'s parent (pwiz `change_extension(rootpath, ".u2")` points beside the `.d`), U2 nativeID format and U2 format, no SHA-1 |
| file content | BAF+U2 | `electromagnetic radiation spectrum` before MS1/MSn, though no LC spectrum is written |

## Metadata gate

The instrument description, serial number and family come from BAF2SQL properties the open decoder does not
read. They are written only for acquisitions with writer id `BCC4_3_72_0` and an instrument string starting
with "apex" (the CsI fixture), or writer id `AIDA5.2.0.3` and an instrument string starting with maXis,
impact or compact (the three public fixtures). Anything else fails closed naming its writer and instrument:
for example the maXis impact files of PRIDE PXD070785 (writer `AIDA4.7.374.0`).

## Modes that fail closed

- Writers other than `BCC4_3_72_0` (apex) and `AIDA5.2.0.3` (maXis/impact/compact), and other instruments
  (micrOTOF, solariX, amaZon, and maXis/impact/compact files from older otofControl versions).
- FT-ICR: time-of-flight calibrations, `Calibrator.ami` (recalibration), spectra with nonzero retention time,
  MS/MS, line-only spectra.
- Q-TOF: calibration kinds other than 3 and 10, MS3 and above, fragmentation modes other than CID
  (`MSMS_FragmentationMode_Act` 0; ETD unverified), MS2 without `Quadrupole_IsolationResolution_Act`,
  `Collision_Energy_Act` or `MSMS_PreCursorChargeState`, isolation width 0, `Source_Type` other than 1 or 11,
  line blocks with element codes other than 3.
- Profile codings other than float32 (`09 04 ff 00`, apex) and the packed coding (Q-TOF); zlib float32 is
  decoded upstream but unverified here. Empty profiles.
- Negative or unknown polarity (no public negative-mode Q-TOF BAF was verified), no summary entry, no scan
  range, ids not 1..N.
- No trailer index (unfinished acquisition), chromatography-data.sqlite present.
- BAF+U2 whose `.u2` is not the empty HyStar trace file (SHA-256 `0bf051e3...`, 7168 bytes, byte-identical in
  the compact and impact II deposits): LC traces need a U2 decoder, and none exists.
- `preferOnlyMsLevel` other than 0 and `globalChromatogramsAreMs1Only` (passed to BAF2SQL; unverified).
- `peakPicking vendor` (pwiz `spectrum(index, detail, msLevelsToCentroid)` reads BAF2SQL line spectra):
  `SpectrumListBrukerBaf::spectrum_centroided` fails closed when asked for centroids. **Vendor peak picking is not supported (2026-12-19).** `peakPicking vendor` runs the local maximum picker for every format and warns once; the `register_vendor_centroiding` wiring is removed. See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking).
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
