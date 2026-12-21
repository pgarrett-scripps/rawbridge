# Thermo RAW reader (crates/rawbridge/src/adapters/thermo, unit S4-thermo)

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
| pwiz-thermo-it-hcd-sps | 1 | tier B, both cells (2026-12-19: turbo scan rate read, ion-trap profile SPS MS3) |
| pwiz-thermo-isolation-offset | 1 | tier A, both cells |
| pwiz-thermo-source-cid | 3 | fails closed: source CID (scans 2-3); its turbo scan 1 is read |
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
    ControllerType and Thermo's Device numbering disagree on UV and PDA, so 1 and 3 are not guessed.
    Table type 3 is a PDA detector (MSV000096510, a Q Exactive Focus UHPLC-PDA file, table
    `[5, 4, 5, 0, 3]`): pwiz writes its 10801 absorption spectra (`controllerType=4`) and a
    "PDA 1" chromatogram, and the type-4 controller there gives "CAD 1"; no decoder for PDA or
    analog detector data exists, so the file fails closed when opened. No public or local file
    with table type 1 was found (537 local RAW files, PRIDE and MassIVE searches). More than one MS controller, or
    a run header chosen by sage-plus-raw that is not the single type-0 controller's.
  - Reaction words other than the verified 1 (CID), 9 (ETD) and 11 (HCD), including every even
    word (flag bit 0 unobserved); a word that disagrees with sage-plus-raw's
    `qualified_activation()` or with the preamble's electron-transfer flag.
  - A reaction without precursor m/z, nonzero second reaction words, and any reaction-word flag
    other than the chained-activation flag 0x1000 on an EThcD/ETciD supplemental step.
  - MSn above MS2 without SPS in RAW format 65 (formats 64 and 66 are verified); SPS scans whose
    first SPS mass is not the MSn-1 reaction m/z (within the trailer's 0.005 rounding).
  - FAIMS together with a scan-rate token (`t`, `r`) or `sa`: the position of `cv=` against them
    is not observed. Preamble byte 129 values other than 0, 1 and 2; turbo and rapid together.
  - Wideband activation (`w`, preamble byte 32 = 1) together with `t`, `r`, `cv=` or `sa`: only
    `d w` is observed.
  - A multiplexed (msx, preamble byte 124 = 1) MS1 scan that is not SIM.
  - A precursor with no `MSn Isolation Width:` trailer value and no method isolation width.
  - Neutral loss, neutral gain and parent scans (MS order not readable).
  - RAW format versions other than 64-66.
  - Source CID (preamble byte 8) switched on: read from one fixture only, and sage-plus-raw
    does not expose the source CID energy (source_cid_test_3scans: oracle sid=10.00 and 20.00).
  - SIM chromatograms of SIM scans above MS1 and of negative-polarity scans.
  - Profile scans without a decoded profile packet, and an unreadable profile/centroid byte.
  - (Removed 2026-12-19: vendor centroiding of ion-trap profile scans; `peakPicking vendor` now runs the local maximum picker.)
  - "Multi Inject Info:" values pwiz cannot parse, except the observed `IT=a;b;c` form
    (FT-HCD-MSX), which gives no MultiFillTime as in the oracle.
- **Output atomicity:** errors raised while writing spectra leave no output file: the driver
  writes to a temporary file and renames it on success (crates/app/src/convert/output.rs). The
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
  - Filter strings: tokens for analyzer, polarity, data type, ionization, `t`, `r`, `cv=`, `d`,
    `w`, `sa`, scan type, `msx`, MS order, precursors with activation and energy (chained
    `@etd..@hcd..` for flagged supplemental steps), and scan ranges. Tokens whose source
    is unknown (enhanced `E`, ultra `u`, `lock`, and others) are never written, so a file using
    them gives a different filter string. Enhanced, ultra and lock have no known preamble byte and
    are not checked.
  - Profile arrays include the zero-intensity points RawFileReader adds (see `pad_profile`).
  - The primary precursor's isolation width without an `MSn Isolation Width:` trailer value
    comes from the instrument method's "Isolation Width:" for the scan event (LTQ Velos). With
    neither, an MS3 precursor has no isolation offsets, as in the oracle (PXD021708); an MS2
    without either is still refused.
  - Precursor charge is the trailer's for every scan except SPS (the oracle reports none for
    SPS MS3 even when the trailer has one): MS2, zoom scans and non-SPS MS3.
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

## Pre-release gaps (2026-12-19, branch rb/raw-gaps)

Every mode below is checked against the oracle (pwiz 3.0.26121 docker image) on a whole public
file, `default` cell, compared with `parity compare --precision 1e-2`, and pinned by an ignored
test in `crates/rawbridge/tests/thermo_public_data.rs` (files under
`~/Data/public/rawbridge/thermo/<accession>/`, PRIDE, CC0, SHA-256 in the test header) or
`tests/pwiz_fixtures.rs`. RAW files cannot be sliced, so none is committed.

| Mode | File | Result |
| --- | --- | --- |
| Turbo scan rate ion trap (`t`, preamble byte 9 = 0) | pwiz IT-HCD-SPS.raw | reads, tier B (was fail closed) |
| Rapid scan rate ion trap (`r`, preamble byte 129 = 1) | PXD016766 dq_00096_11cell_90min_sps_A3.raw (Eclipse) | reads, tier B (the `r` token was missing) |
| TMT SPS-MS3, RAW 66 | PXD016766 (18089 SPS MS3) | reads, tier B |
| MS3 without SPS, RAW 66 | PXD021708 PXP0641_..._0093.raw (Fusion Lumos MS2-MS3 crosslink) | reads, tier A (was fail closed) |
| EThcD/ETciD, supplemental word flagged 0x1000 (`@etd..@hcd..`, `@etd..@cid..`) | PXD070496 02309a_GB9-...-ETD-1h-R1.raw (ProteomeTools) | reads, tier A (was fail closed) |
| EThcD/ETciD, two unflagged reactions | Peng2021 Herceptin (local, already read) | unchanged |
| FAIMS, CV per scan, DDA | PXD066683 240612_HA_64.raw (Exploris 480) | spectra tier B (`cv=` now before `d`); file fails only on the known missing pump-pressure chromatograms |
| FAIMS DIA | local-thermo-astral-dia (PXD066701) | tier A, unchanged |
| SIM as spectra (`--simAsSpectra`) | pwiz LTQ Velos; PXD066444 NB_Q_06_tSIM1.raw (Q Exactive HF msx tSIM) | reads, tier B and A (was fail closed); msx SIM (`SIM msx ms`, preamble byte 124 = 1) |
| SIM chromatograms, a range shared by two filters | PXD066444 | reads, tier B (was fail closed): each filter's chromatogram of that range holds the scans of both, as RawFileReader's partial filter match does |
| Wideband activation (`w`, preamble byte 32 = 1) | PXD022452 16-1103_Govorun_PGC_M_6_b_ORBI1968.raw (LTQ Orbitrap Velos, RAW 64, 25754 `d w` CID MS2) | reads, tier A (was fail closed) |
| Source CID | pwiz source_cid_test_3scans | still fails closed (energy not readable) |
| PDA detector (controller table type 3) | MSV000096510 20220301_OK_75_OK2_50_29_1_neg.raw (Q Exactive Focus, UHPLC-PDA) | still fails closed: pwiz writes 10801 PDA spectra, "PDA 1" and "CAD 1"; no PDA or analog data decoder |

Found on the way: a zoom scan's trailer charge state is the selected-ion charge pwiz reports
for an MS2 whose isolation m/z falls in its range (only visible with `--simAsSpectra` on LTQ
Velos, where no skipped scan breaks pwiz's index+1 scan lookup).

rawbridge-thermo: `ScanEvent::has_supplemental_reaction` now also takes the flagged HCD word
(4107), so `qualified_activation` names these PXD070496 scans EThcD instead of ETD and its
filter renders `@etd@hcd`; sage-plus reads activation from that filter, so its EThcD scans of
such files change from ETD to EThcD when it moves to this code.

All 54 cached Thermo parity cells were rerun against this build: no cell regressed; the two
IT-HCD-SPS conversion cells moved from fail to B.
