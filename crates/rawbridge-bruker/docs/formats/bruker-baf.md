# Bruker BAF (`analysis.baf` in a `.d` directory)

Bruker's TOF and Q-TOF instruments outside the timsTOF line (micrOTOF, micrOTOF-Q, maXis, impact, compact) and its FT-ICR instruments (apex, solariX) write each run as `analysis.baf` in a `.d` directory, with `analysis.baf_idx`, `analysis.baf_xtr` and, once processing software has opened the run, `analysis.sqlite` and `Calibrator.ami`. OpenReadout reads the spectra (centroid lists and profiles) with their retention times, MS levels, precursors and m/z. Derived from public files compared with the depositors' vendor-library conversions; no specification or prior reader exists. Provenance: `docs/provenance/bruker-baf.md`. Reader: crate `openreadout-bruker-tims`, module `baf`, format id `bruker-baf`. (timsTOF TDF/TSF directories: `docs/formats/bruker-tdf.md`.)

Detection (`locate`): a directory holding `analysis.baf`, or that file itself; the file starts with the pointer record. Only `analysis.baf` and `Calibrator.ami` are read.

## Records

The file is a chain of records, each a u32 length (the whole record), a u32 tag `0xBFA0xxxx` (`TAG_BASE`) and a payload; several records hold a header and a chain of sub-records with the same framing (`walk`, `RecordRef` { `offset`, `len`, `tag` }). Little-endian unless stated.

| tag | constant | content |
| --- | --- | --- |
| `BFA00009` | `TAG_POINTERS` | first record: u32 `0xBFA00005`, then u64 offsets of the acquisition header, the summary table and the trailer index (`parse_pointers`, `Pointers` { `acquisition`, `summary`, `trailer` }) |
| `BFA04001` | `TAG_WRITER` | 32-byte writer id (`AIDA6.4.0.1`, `BCC4_3_72_0`): `format_version` |
| `BFA04003` | `TAG_COMPRESSOR` | a GUID and the compressor's name (`Variable VLI2 based compressor`) |
| `BFA03001` | `TAG_ACQUISITION` | acquisition header (below) |
| `BFA02001` | `TAG_SEGMENT` | an acquisition segment: u32 header size, u32 0, u32 segment number, then one sub-record `BFA0000D` (`TAG_SEGMENT_VARIABLES`) per scan type: u32 header size, u32 count, 4 scan-type bytes, then (u16 variable id, 8-byte value) pairs (`parse_segment`, `Segment` { `number`, `lists` }, `SegmentList` { `scan_type`, `values` }) |
| `BFA02002` | `TAG_SPECTRUM` | a spectrum (below) |
| `BFA01001` | `TAG_PROFILE` | a profile block (below) |
| `BFA01002` | `TAG_LINES` | a centroid block (below) |
| `BFA00008` | `TAG_SUMMARY` | one entry per spectrum: retention time, segment, id, block flags, five line statistics (all -1 for a spectrum without data; minimum -1, maximum and sum 0 for a profile without lines), scan-type bytes and (MS1) the calibration (`parse_summary`, `SummaryEntry` { `id`, `segment`, `rt_ms`, `flags`, `stats`, `scan_type` }) |
| `BFA0000A` | `TAG_TRAILER` | (u32 id, u64 offset) pairs after a 64-byte header for every segment, spectrum, profile, centroid and end-of-spectrum record (`parse_trailer`) |

The reader takes record offsets from the trailer index (each checked to be a record) and walks the chain one record at a time when the pointer record or the trailer index is missing (an acquisition that did not finish); `info` → `extra.index_source` says which.

## Acquisition header

`parse_acquisition` → `AcquisitionHeader` { `started_utc`, `analysis_name`, `strings`, `variables`, `reference_calibrations` } (`string`, `variable_id`, `variables_json`): a date block 40 bytes into the body (44 in the 2008 file): u8 day, u8 month, u16 year, i16 UTC offset in minutes, u16 milliseconds, u8 second, minute, hour in UTC; the analysis name; then sub-records. The string table (`TAG_STRINGS`, `parse_strings`): u32 header size, u32 offsets of strings 2 to n up to the first 0, string 1 at the header size; in order the source path, instrument, operator (left out of `info`), acquisition software, its version, method, a dotted version, a role and the sample name. Variable definitions (`TAG_VARIABLE_DEFS`, `parse_variable_defs`, `VariableDef` { `name`, `group`, `label`, `value_text`, `format`, `unit`, `kind` }, `decode`, `text_of`): u16 header size, u16 count, entries of u16 length, u16 id, u8 type (10 double; 0, 1, 3, 4, 5 64-bit integer), u8 0xFF and seven u16 offsets of strings. Calibration sub-records (`TAG_CALIBRATION`) hold the reference calibrations.

## Spectra

A spectrum record (`parse_spectrum`, `SpectrumRecord` { `segment`, `id`, `flags`, `rt_ms`, `scan_type`, `variables`, `precursors`, `calibration` }): u32 header size (40), segment, id (1-based, the scan number; native id `scan=<id>`), block flags (3 profile and centroids, 2 centroids, 0 no data), retention time in milliseconds, 0, the scan-type bytes (polarity 0 positive, 1 negative; scan mode in byte 2), then sub-records: the variable list (`TAG_VARIABLES`, `parse_variable_list`), the precursor list (`TAG_PRECURSORS`: u32, u32 n, n × f32 isolation m/z) and the calibration (`TAG_CALIBRATION`, payload after 12 bytes). MS level (`ms_level`) = 1 + the number of precursors, and 2 for broad-band CID (scan mode 5, no precursor), whose isolation window is the scan range; the precursor m/z is the last one (all of them in `extra.precursors` for MS³ and above); the isolation window is ± half of `Quadrupole_IsolationResolution_Act`, or not given when that is 0 or missing; the collision energy is `Collision_Energy_Act`; the activation is the value text of `MSMS_FragmentationMode_Act` (`0:CID;1:ETD`); the precursor charge is `MSMS_PreCursorChargeState` when it is not 0 (as the vendor library reports it; values such as 13 occur). The scan window is `Mode_ScanBegin`/`Mode_ScanEnd` of the segment's list for the spectrum's scan type; TIC and base-peak intensity are the summary table's line sum and maximum.

A centroid block (`parse_lines`, `LineBlock` { `id`, `element_code`, `stats`, `position`, `intensity`, `width` }): u32 header size (52), id, id, element code, line count, u32, five f32 statistics; then u32 count and eight u32 array offsets; each array's element size (4 or 8) is its length divided by the count. Positions are fractional sample indices, converted to m/z by the calibration; the third array (element codes 1 and 3) is kept unread as widths.

A profile block (`parse_profile`): u32 header size (44), id, id, four coding bytes, u32 A, u32 B. Coding `09 04 FF 00`: A float32 samples. Coding `02 01 06 00`: A packed bytes (`decode_packed`, `PACKED_MARKER`, `MAX_SAMPLES`): u32 marker `0xEE77`, u32 sample count, u32 big-endian table length (26), the table (nine class widths 0, 4, 5, 6, 7, 9, 10, 11, 32; code lengths 1 to 9; one extra symbol of length 10), then a bit stream read most significant bit first: a class code of c zero bits and a one; class 0 repeats the current value; classes 1 to 7 read width + 1 bits u, magnitude (u >> 1) + base (1, 17, 49, 113, 241, 753, 1777), negative when u is odd; class 8 a 32-bit two's-complement delta; class 9 a 32-bit run of the current value. A packed profile whose marker is `0xBCA2` (`GOLOMB_MARKER`, `decode_golomb`; micrOTOFcontrol 2.3 and 3.0, micrOTOF-Q and micrOTOF-Q II) is an exponential-Golomb coding: u32 marker, u32 sample count, u32 word (1), then a bit stream read most significant bit first whose first byte is the first sample and whose codes are the deltas to the next samples: q zero bits, a one, then 5 + q bits r; u = 2^(5+q) − 2^5 + r, magnitude u >> 1, negative when u is odd; for q = 7 the next 32 bits are instead the sample itself. Every code after the first byte is at least 6 bits, so a sample count above 1 + (8 · stream bytes − 8) / 6 is corrupt (exit 4) and is refused before anything is allocated; another header word or a first byte of 255 exits 6. Coding `02 01 09 00` (`ZLIB_CODING`, the solariX XR file): A zlib-compressed bytes that inflate to float32 samples. Other tables, markers or codings exit 6. Sample i is at sample index i. The spectrum's primary view is the profile when one is stored, the centroids otherwise; `--view centroid` gives the centroids.

## Calibration

`parse_payload` → `Calibration` { `Tof`, `Ft` } (`mz`, `name`); `CalibrationIssue` { `Unknown`, `Damaged` }.

- **Time of flight, kind 3** (`TofCalibration` { `kind`, `delay_ns`, `timebase_ns`, `t0_ns`, `k`, `q`, `poly`, `poly_range`, `shift`, `temperatures` }): t = delay + timebase · index; k1 = 10⁶ / √K; √(m/z) = 2 (t − t0) / (k1 + √(k1² + 4Q(t − t0))), the form without a difference of nearly equal terms, as the vendor library computes it; then m/z −= p(clamp(m, lo, hi)) · exp(−d²) with d the distance outside [lo, hi] in Da; when that one step leaves an error of 1e-5 Th or more (it can near the ends of the range) the equation is iterated, as the vendor library does. The word after the kind is 1 when the payload has a polynomial block and 0 when it has none. The two detector temperatures follow; files of otofControl 3.2 hold only the first (at byte 48).
- **Kind 10** (maXis): the same quadratic, then m/z −= a mass shift; a non-zero sixth constant exits 6.
- **FT-ICR** (`FtCalibration` { `c1`, `c2`, `c3`, `n_fft`, `f_high` }; kind word 0x0101): f = f_high · (1 − index / N). Type 4 (u32 at byte 4): f + c2 = c3 / m, so m/z = c3 / (f + c2). Type 5 has a quadratic term (byte 8) and stores c2 with the other sign: f + c2 = c3 / m + c1 / m², m/z = (c3 + √(c3² + 4 c1 (f + c2))) / 2 (f + c2).
- **Drift compensation** (`DriftSettings` { `reference`, `gradient`, `enabled`, `one_sensor` }, `factor`): with reference temperatures r and gradients g, f = 1 − 10⁻⁶ (g1 (T1 − r1) + g2 (T2 − r2)) at a spectrum's temperatures T (the second term left out when `TOF_UseOnlyOneTemperature` is set, no compensation when `TOF_SwitchTempCompensation` is 0), K = K_ref · f, Q = Q_ref / f. The acquisition software applied it to the K and Q it stored with each spectrum, from the header's reference calibration (`ReferenceCalibration` { `t0_ns`, `k`, `q`, `reference`, `gradient` }, `parse_reference`). Some stored values belong to the temperatures of an earlier spectrum (up to 4·10⁻⁸ off); the vendor library uses the stored values, and so does the reader. Only a recalibration needs the formula; it is refused when `TOF_SwitchTempCompensation` is missing or another value. The segments' own `TOF_DeviceTempGradient1/2` differ from the reference's gradients and are not used.
- **Calibration states**: when the directory holds `calibration.sqlite` with a state that covers every spectrum, that state's calibration of the spectrum applies as it is (`rawbridge_bruker::tdf::CalibrationState`; needs feature `tdf`, without which such a directory is refused).
- **Recalibration** (`Calibrator.ami`, otherwise; `parse_calibrator` → `Recalibration` { `PerSpectrum`, `LockMassLost`, `PerPolarity`, `Text` }). A list with one calibration per spectrum (written by a lock-mass calibration) is used as it is, in the order of the spectra. Without one, or when no spectrum had a lock mass, the calibration of the spectrum's polarity (`PolarityCalibration` { `negative`, `constants`, `reference`, `gradient` }) applies with K · f and Q / f at the spectrum's temperatures, f from this calibration's own reference temperatures and gradients. Its kind may differ from the spectra's; its time base must be theirs and its delay the first spectrum's. Segments of one polarity can start at another delay (maXis MSV000095122: 24064 ns, then 34848 ns); a spectrum's own delay applies with the other constants of the recalibration. An FT-ICR calibration is used as it is; its transform size and highest frequency must be the spectra's. A file without calibrations changes nothing. Anything else is refused: another number of spectra, spectra without a lock mass before the last one with it, an unknown layout. The older form of the file, with the calibration in force as text (micrOTOFcontrol 3.0, MTBLS2), is not applied: vendor exports use the acquisition's calibration, as if the file were not there.

### Calibrator.ami

Little-endian; the parts the reader uses (public files of otofControl 3.2 to 6.x):

- u32 2, u32 0, u32 length of the rest, u32 `0xBFA070CD`, version (`01 00 02 00`; `01 00 00 00` in the text form), one byte, u32 `0xBFA36DF5`, version;
- a list (u32 `0xBFA00001`, u32 count), one entry per polarity: u32 `0xBFA1F2D3`, u32 0x30000, u32 polarity (0 positive, 1 negative), u32 1, u32 `0xBFA1F2D3`, u32 1, then the payload (u32 `0xBFA00001`, u32 size, bytes). Payload kind 2 is kind 3 at its reference temperatures, and kind 12 is kind 10; kind 0x0101 is an FT-ICR payload as on a spectrum. Kinds 2 and 12 hold the same constants, with 4 more bytes before the first temperature and the polynomial block 12 bytes later (kind 2), then `2, 2`, two reference temperatures and two gradients. The 92-byte form of otofControl 3.2 has one temperature (byte 52) and one gradient (byte 60). In the text form the second version word is 0x20000 and a string follows;
- a history of the calibrations made, not read;
- after a lock-mass calibration a list whose entries are u32 `0xBFA41C49`, u32 0x30001, u32 1 and a payload of kind 3 or 10, or u32 0 and nothing for a spectrum without a lock mass; one entry per spectrum, in their order. Spectra after the last entry with a payload are read with that one, K · f / f₀ and Q · f₀ / f, as msconvert does (MSV000102129): f and f₀ are the drift compensation at the spectrum's and at that payload's temperatures, with the reference temperatures and gradients of the polarity's calibration. A gap before it is refused, and so is a spectrum of the other polarity than the last one with a payload.

## Integrity checks (`check`)

`index` (warnings found while opening), `missing_blocks` (spectra without a centroid block), `gaps` (spectrum ids not consecutive), `summary_mismatch` (summary table and spectrum records disagree), `calibration` (spectra whose calibration is not read), `bad_block` (a block that does not decode; full check).

## Vocabulary (every public identifier of the `baf` module must appear here)

| identifier | meaning |
| --- | --- |
| `BafDataset`, `FORMAT_ID`, `open`, `locate` | reader, detection and opened dataset |
| `TAG_BASE`, `TAG_POINTERS`, `TAG_SUMMARY`, `TAG_TRAILER`, `TAG_ACQUISITION`, `TAG_VARIABLE_DEFS`, `TAG_STRINGS`, `TAG_SEGMENT`, `TAG_SPECTRUM`, `TAG_PROFILE`, `TAG_LINES`, `TAG_WRITER`, `TAG_COMPRESSOR`, `TAG_VARIABLES`, `TAG_PRECURSORS`, `TAG_CALIBRATION`, `TAG_SEGMENT_VARIABLES` | record tags |
| `RecordRef` { `offset`, `len`, `tag` }, `walk`, `cstr`, `Pointers` { `acquisition`, `summary`, `trailer` }, `parse_pointers`, `parse_trailer` | record chain |
| `AcquisitionHeader` { `started_utc`, `analysis_name`, `strings`, `variables`, `reference_calibrations` }, `string`, `variable_id`, `variables_json`, `parse_acquisition`, `parse_strings` | acquisition header |
| `VariableDef` { `name`, `group`, `label`, `value_text`, `format`, `unit`, `kind` }, `decode`, `text_of`, `parse_variable_defs`, `parse_variable_list`, `variable` | variables |
| `Segment` { `number`, `lists` }, `SegmentList` { `scan_type`, `values` }, `parse_segment` | segments |
| `SummaryEntry` { `id`, `segment`, `rt_ms`, `flags`, `stats`, `scan_type` }, `parse_summary` | summary table |
| `SpectrumRecord` { `segment`, `id`, `flags`, `rt_ms`, `scan_type`, `variables`, `precursors`, `calibration` }, `ms_level`, `parse_spectrum`, `SpectrumEntry` { `record`, `offset`, `lines`, `profile`, `summary` } | spectra |
| `LineBlock` { `id`, `element_code`, `stats`, `position`, `intensity`, `width` }, `parse_lines`, `parse_profile`, `decode_packed`, `PACKED_MARKER`, `ZLIB_CODING`, `MAX_SAMPLES` | centroid and profile blocks |
| `Calibration` { `Tof`, `Ft` }, `TofCalibration` { `kind`, `delay_ns`, `timebase_ns`, `t0_ns`, `k`, `q`, `poly`, `poly_range`, `shift`, `temperatures` }, `FtCalibration` { `c2`, `c3`, `n_fft`, `f_high` }, `CalibrationIssue` { `Unknown`, `Damaged` }, `parse_payload`, `mz`, `name` | calibrations |
| `DriftSettings` { `reference`, `gradient`, `enabled`, `one_sensor` }, `factor`, `ReferenceCalibration` { `t0_ns`, `k`, `q`, `reference`, `gradient` }, `parse_reference` | drift compensation |
| `Recalibration` { `PerSpectrum`, `LockMassLost`, `PerPolarity`, `Text` }, `PolarityCalibration` { `negative`, `constants`, `reference`, `gradient` }, `parse_calibrator` | recalibration in `Calibrator.ami` |
| `baf`, `calibration`, `dataset`, `records`, `spectrum` | modules |

`runs()[0].extra`: `acquired_utc`, `utc_offset_minutes`, `method`, `sample_name`, `analysis_name`, `writer`, `compressor`, `segments`, `profile_spectra`, `calibration`, `mz_calibration_source`, `index_source`, `analysis_sqlite`, `profile_coding`, `centroid_element_code`, `polarities`. Per spectrum `extra`: `segment`, `scan_mode_code`, `precursors`.

## Oracle mapping (corpus harness)

`oracle/gen.py` (`bruker_baf`): the depositor's mzML (ProteoWizard with the vendor library, or CompassXport), read with pyteomics like the other vendor-export oracles; scans by scan number.

## Known gaps

- Of `Calibrator.ami` only the calibration in force is read, not the history.
- `analysis.baf_xtr` (where the vendor library finds a refined precursor m/z for some instruments), the integer and real list sub-records and the third centroid array are not decoded.
- Calibration kinds, profile codings and code tables other than the ones above exit 6.
