# reader-bruker-baf

Bruker BAF input (`crates/reader-bruker-baf`, package `msc-reader-bruker-baf`), plus identification of the
other non-timsTOF Bruker sources (YEP, FID, U2).

pwiz reads BAF through Bruker's BAF2SQL library. The clone decodes `analysis.baf` with the open decoder in
OpenReadout `openreadout-bruker-tims` 0.4.0 (crates.io, MIT OR Apache-2.0, module `baf`; layout in OpenReadout
`docs/formats/bruker-baf.md`), the only open BAF decoder. The pwiz glue (`Reader_Bruker::identify/read`,
`detail::Bruker::format`, `fillInMetadata`, `initializeInstrumentConfigurationPtrs`, the BAF paths of
`SpectrumList_Bruker` and `ChromatogramList_Bruker`) is ported line by line. No vendor binary or vendor API
source was consulted; what BAF2SQL reports beyond the decoder's values was reconstructed from the one oracle
fixture, and output is limited to what that fixture verifies.

## Oracle evidence

One fixture: `pwiz-bruker-baf-csi` = pwiz corpus `CsI_Pos_0_G1_000003.d` (apex-Qe FT-ICR, writer id
`BCC4_3_72_0`, one MS1 spectrum, float32 profile of 433465 samples, FT-ICR calibration, no
`Calibrator.ami`). Both parity cells (`default`, `32-zlib-noindex`) are tier A, and the pwiz reference
`CsI_Pos_0_G1_000003.mzML` matches (test `tests/reference.rs`).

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

## Metadata gate

The instrument description, serial number and family come from BAF2SQL properties the open decoder does not
read. They are written only for acquisitions with writer id `BCC4_3_72_0` and an instrument string starting
with "apex" (the verified fixture). Anything else fails closed naming its writer and instrument.

## Modes that fail closed

- Writers other than `BCC4_3_72_0`, instruments other than apex (all micrOTOF, maXis, impact, compact,
  solariX files).
- Time-of-flight calibrations (kinds 3 and 10): the decoder's m/z can differ from the vendor library by a few
  ppm on recalibrated runs, above the 1e-6 tier A tolerance, and no TOF oracle exists here.
- MS/MS spectra (precursors, isolation window, activation, collision energy, charge are unverified).
- Spectra without a profile block (line-only), profile codings other than float32 (`09 04 ff 00`; the packed
  and zlib codings are decoded upstream but unverified here), empty profiles.
- Spectra with nonzero retention time, negative or unknown polarity, SourceType other than 1, no summary entry,
  no `MW_low`/`MW_high`, ids not 1..N.
- No trailer index (unfinished acquisition), `Calibrator.ami` present (recalibration), chromatography-data.sqlite
  present.
- `preferOnlyMsLevel` other than 0 and `globalChromatogramsAreMs1Only` (passed to BAF2SQL; unverified).
- `peakPicking vendor` (pwiz `spectrum(index, detail, msLevelsToCentroid)` reads BAF2SQL line spectra):
  `SpectrumListBrukerBaf::spectrum_centroided` fails closed when asked for centroids. **Vendor peak picking is not supported (2026-12-19).** `peakPicking vendor` runs the local maximum picker for every format and warns once; the `register_vendor_centroiding` wiring is removed. See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking).
- YEP (`Analysis.yep`, esquire/HCT): no open decoder. FID (flex MALDI `fid` + `acqus`): OpenReadout's flex reader
  is not in a released crate and no FID oracle cell exists. U2 and BAF+U2: no open decoder. All three are
  identified with pwiz's type names ("Bruker YEP", "Bruker FID", "Bruker U2"; BAF+U2 is "Bruker BAF") and
  refused at read time.

## Identification

`format` is pwiz `detail::Bruker::format`, except that subdirectories are visited sorted by name (pwiz uses
file-system order). This reader claims BAF, BAF+U2, YEP, FID and U2; `msc-reader-bruker` claims only TDF and
TSF, so no input is claimed by both. pwiz registers `Reader_Bruker_BAF` (whose `identify` covers every Bruker
format) before the TDF/TSF entries; the registry line goes before `msc_reader_bruker::ReaderBruker`.

## Upstream decoder defects (openreadout-bruker-tims 0.4.0)

- `records::parse_strings` stops at the first empty string (offset 0). On CsI_Pos_0_G1_000003.d the operator
  string is empty, so the decoder returns only [source path, "apex-Qe"] and loses the acquisition software
  ("Apex Control"), its version, the method and the sample name that BAF2SQL reports. Worked around here by
  parsing the string table consumer-side (`baf::header_strings`).
- The scan window of FT-ICR spectra is missing: the decoder reads `Mode_ScanBegin`/`Mode_ScanEnd` of the
  segment lists, which this apex file does not have (its segment has no lists). BAF2SQL reports 347.0-2000.0
  from `MW_low`/`MW_high`. Worked around here (`baf::scan_bound`).
