# Thermo RAW reader (crates/reader-thermo, unit S4-thermo)

Port of pwiz `Reader_Thermo`, `SpectrumList_Thermo`, `ChromatogramList_Thermo` and
`Reader_Thermo_Detail` at ed8dc8a onto sage-plus-raw 0.3.0. pwiz's vendor_api layer (the
RawFileReader calls) is not ported; `src/raw.rs` and `src/filter.rs` reimplement what it returns
from black-box study of RAW files against oracle output.

## Parity measured (2026-12-16, after review rework)

Cells `default` and `32-zlib-noindex`, compared with the parity harness at 1e-2 (Thermo) and,
for the pwiz corpus, with the image's `msdiff` (equal on every tier-A cell).

| Fixture | Spectra | Result |
| --- | --- | --- |
| pwiz-thermo-bsa-ft-hcd | 1 | tier A, both cells |
| pwiz-thermo-bsa-ft-etd | 1 | tier A, both cells |
| pwiz-thermo-ft-hcd-msx | 1 | tier A, both cells (MSX precursors) |
| pwiz-thermo-it-hcd-sps | 1 | fails closed: turbo scan (below). Its ion-trap profile data is now read (sage-plus-raw 0.3.0) but cannot be checked here while the turbo scan is refused |
| pwiz-thermo-isolation-offset | 1 | tier A, both cells |
| pwiz-thermo-source-cid | 3 | fails closed: turbo scan (scan 1), source CID (scans 2-3) |
| pwiz-thermo-ltqvelos | 85 | tier B, both cells (sage-plus-raw 0.3.0, 2026-12-16): ion-trap profile spectra, MS3 chains and the three `SIM SIC` chromatograms. `peakPicking vendor` fails closed (ion-trap centroiding, below) |
| local-thermo-velos-dda | 6363 | tier A, both cells |
| local-thermo-hcdot-phospho | 7465 | tier A, both cells |
| local-thermo-lumos-dia | 61061 | tier A, both cells |
| local-thermo-qehf-dda | 3252 | fail: only the 2 pump pressure chromatograms are missing (warning printed) |
| local-thermo-lumos-dda | 1053 | fail: only the 2 pump pressure chromatograms are missing (warning printed) |

**Vendor peak picking is not supported (2026-12-19).** `peakPicking vendor` runs the local maximum picker for every format and warns once; the `register_vendor_centroiding` wiring is removed. See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking).

Before that, `peakPicking vendor`: `SpectrumListThermo::spectrum_centroided` reproduces the arrays of pwiz's
own `*-centroid.mzML` references (made with `peakPicking true 1-`) for every FT spectrum of
BSA-FT-HCD, BSA-FT-ETD, FT-HCD-MSX and IsolationMzOffset. `SpectrumList_PeakPicker` (crates/filters)
does not call it yet: it has to downcast its inner list to `SpectrumListThermo`, as pwiz does with
`dynamic_cast<SpectrumList_Thermo*>`.

Not run: local-thermo-astral-dia (no cached oracle output).

All 54 Thermo RAW cells after the move to sage-plus-raw 0.3.0 (2026-12-16, `parity run --fixtures
'pwiz-thermo-*,local-thermo-*' --cells '*'`, matrix `~/.cache/msconvert-rs/e2e-sp03/matrix.json`):
28 B, 6 A, 20 fail, against 26 B, 6 A, 22 fail in the previous full matrix (e2e-full2). The two
LTQ Velos conversion cells moved from fail to B; no cell regressed.

## sage-plus-raw 0.3.0 (2026-12-16)

Fixed upstream and re-enabled here, each proved by the parity cells above:

- **Ion-trap profile m/z.** 0.3.0 places bin `q` of a profile without calibration coefficients
  at `first_value + (q + 1) * step`. `pad_profile` takes the signal positions from
  `Profile::to_mz_intensity` and checks that its own zero-bin grid gives the same values.
  Verified: every ITMS profile spectrum of LTQ Velos (steps 0.0833 and 0.02), tier B.
- **Multi-range SIM scans.** 0.3.0 reads one peak list per mass range. Without
  `--simAsSpectra` the SIM scans become `SIM SIC <q1>` chromatograms: one per scan range of
  each SIM filter, each point the summed centroid intensity of one scan inside the range.
  Verified: the three LTQ Velos chromatograms (14 points each), tier B.
- **Astral analyzer.** `Analyzer::ASTMS` (code 7) replaces this crate's own byte-40 check;
  output unchanged (local-thermo-astral-dia, both cells).

Also re-enabled, by the same LTQ Velos cells: MSn chains above MS2 without SPS in RAW format 64
(LTQ Velos MS3 CID scans). Formats 65 and 66 still fail closed on them.

The decoded enums are `#[non_exhaustive]` from 0.3.0. A code sage-plus-raw names in a later
release (analyzer, polarity, scan mode, ionization, trailer value type) fails closed with the
preamble byte and its value; it is never mapped to a guess.

## Differences and gaps

Principle: anything not verified against an oracle fixture fails closed with a precise error.

- **Chromatograms of non-MS controllers are not produced.** pwiz writes "Pump Pressure n", "UV n"
  and "CAD n" chromatograms from non-MS controllers. sage-plus-raw reads only the MS controller,
  so these are missing (qehf-dda and lumos-dda: 2 each) and a warning is printed. Spectra are
  unaffected.
- **Fails closed** (precise error, no output) on:
  - TSQ/SRM flat-peak scan data, SRM/CRM/Q1/Q3 scan types, SRM chromatograms.
  - Controller device types other than 0 (MS), 2 (pump pressure; qehf-dda, lumos-dda), 4
    (pumps without oracle chromatograms; hcdot-phospho) and 5 (RawFileReader `Device.Other`,
    pwiz's 64-bit `Controller_Other`, for which ChromatogramList_Thermo writes nothing; the
    PXD028735 Q Exactive HF-X and deephela Exploris 480 files, table `[2, 2, 5, 0]`). pwiz's
    ControllerType and Thermo's Device numbering disagree on UV and PDA, so 1 and 3 are not guessed. More than one MS controller, or
    a run header chosen by sage-plus-raw that is not the single type-0 controller's.
  - Reaction words other than the verified 1 (CID), 9 (ETD) and 11 (HCD), including every even
    word (flag bit 0 unobserved); a word that disagrees with sage-plus-raw's
    `qualified_activation()` or with the preamble's electron-transfer flag.
  - Supplemental activation (a reaction without precursor m/z: EThcD, ETciD) and nonzero
    reaction flags.
  - MSn above MS2 without SPS in RAW formats 65 and 66; SPS scans whose first SPS mass is not the MSn-1 reaction m/z
    (within the trailer's 0.005 rounding).
  - A precursor with no `MSn Isolation Width:` trailer value and no method isolation width.
  - Neutral loss, neutral gain and parent scans (MS order not readable).
  - RAW format versions other than 64-66.
  - Source CID (preamble byte 8) and turbo scan rate (byte 9) switched on: both read from one
    fixture only, and sage-plus-raw does not expose the source CID energy
    (source_cid_test_3scans: oracle sid=10.00 and 20.00).
  - SIM scans as spectra (`--simAsSpectra`): no oracle cell verifies their scan ranges and
    arrays. SIM chromatograms of SIM scans above MS1, of negative-polarity scans, and of a range
    that two SIM filters share (pwiz reads them with RawFileReader's partial filter match
    `SIM ms [<range>]`, which is not reconstructed).
  - Profile scans without a decoded profile packet, and an unreadable profile/centroid byte.
  - (Removed 2026-12-19: vendor centroiding of ion-trap profile scans; `peakPicking vendor` now runs the local maximum picker.)
  - "Multi Inject Info:" values pwiz cannot parse, except the observed `IT=a;b;c` form
    (FT-HCD-MSX), which gives no MultiFillTime as in the oracle.
- **Output atomicity:** errors raised while writing spectra leave no output file: the driver
  writes to a temporary file and renames it on success (crates/convert/src/output.rs). The
  exception is an output name too long for a temporary name, which pwiz also writes in place.
- **Consumer-side parse pending upstream API** (sage-plus-raw 0.3.0 does not expose these, so
  `src/raw.rs` reads them from fixed offsets found by black-box study):
  - Controller table: located by searching the file head for the controllers' addresses.
  - Filter mass precision: u32 at run header + 7404.
  - InstID block (name, model, serial number, software version) at run header + 7576.
  - Reaction activation words 1, 9 and 11 (above).
- **Instrument model: ported** from pwiz `nameToModelMapping` and `parseInstrumentModelType`
  (`pwiz_aux/msrc/utility/vendor_api/thermo/RawFileTypes.h` at ed8dc8a, Apache-2.0, pwiz-authored;
  no vendor format knowledge), entry for entry and in pwiz order, with RawFile.cpp's "LTQ Velos" /
  "LTQ" disambiguation (those model strings parse the InstID name instead). Every table name and
  the model strings seen in RAW files are unit-tested against pwiz's own function compiled
  standalone. Not ported: RawFile.cpp's second hack (an "LTQ Orbitrap" model with an empty name
  takes "Model" from the tune data), since tune data is not read. No match is pwiz's unknown
  instrument ("Thermo Electron instrument model" plus an "instrument model" userParam; an error
  with `unknownInstrumentIsError`).
- **Reimplemented from observation, not ported** (vendor_api is not opened):
  - Filter strings: tokens for analyzer, polarity, data type, ionization, `d`, `cv=`, scan type,
    `msx`, MS order, precursors with activation and energy, and scan ranges. Tokens whose source
    is unknown (enhanced `E`, wideband `w`, ultra `u`, `lock`, and others) are never written, so a
    file using them gives a different filter string.
  - Profile arrays include the zero-intensity points RawFileReader adds (see `pad_profile`).
  - The primary precursor's isolation width without an `MSn Isolation Width:` trailer value
    comes from the instrument method's "Isolation Width:" for the scan event (LTQ Velos).
  - Precursor charge is reported for MS2 only (the oracle reports none for SPS MS3 even when the
    trailer has one).
- **`adjustUnknownTimeZonesToHostTimeZone`** has no effect: the start time stamp is the file's
  local creation time marked `Z`, which is what the oracle writes on its UTC host.
- **`ignoreZeroIntensityPoints`** is not used by pwiz's Thermo reader and has no effect here
  either.

## Orbitrap Astral analyzer (E2E-1, 2026-12-16)

- **Analyzer code 7 is read as the Astral analyzer.** sage-plus-raw 0.2.0 had no `Analyzer`
  variant for preamble byte 40 = 7 (0.3.0 names it `Analyzer::ASTMS`), so the reader used to fail closed (`unknown mass analyzer
  code 7`). Black-box against the oracle on `local-thermo-astral-dia` (Orbitrap Astral, FAIMS,
  DIA, 36030 spectra): every scan with code 7 has an oracle filter string starting `ASTMS` and
  refers to the instrument configuration with `asymmetric track lossless time-of-flight
  analyzer` (MS:1003379) and `electron multiplier`. The reader now renders `ASTMS` and maps the
  scan to `MassAnalyzerType::Astral` (pwiz `MassAnalyzerType_Astral`). Measured: `default` and
  `32-zlib-noindex` tier A at 1e-2. Other unknown analyzer codes still fail closed.
