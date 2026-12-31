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
| pwiz-thermo-source-cid | 3 | read (2026-12-20): `sid=10.00`, `sid=20.00` from the scan events' source fragmentation values (`source_cid_matches_oracle`) |
| pwiz-thermo-ltqvelos | 85 | tier B, both cells (sage-plus-raw 0.3.0, 2026-12-16): ion-trap profile spectra, MS3 chains and the three `SIM SIC` chromatograms. `peakPicking vendor` fails closed (ion-trap centroiding, below) |
| local-thermo-velos-dda | 6363 | tier A, both cells |
| local-thermo-hcdot-phospho | 7465 | tier A, both cells |
| local-thermo-lumos-dia | 61061 | tier A, both cells |
| local-thermo-qehf-dda | 3252 | tier A, `default` (2026-12-20: pump pressure chromatograms written) |
| local-thermo-lumos-dda | 1053 | tier A, `default` (2026-12-20: pump pressure chromatograms written) |

**`peakPicking vendor` returns the stored centroid lists (2026-12-21).** FT profile scans have one. Ion-trap profile scans have none (RawFileReader computes them), so the local maximum picker runs on those, with a warning. A file with both names both pickers and marks each open-picked spectrum. See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking).

`SpectrumListThermo::spectrum_centroided` reproduces the arrays of pwiz's
own `*-centroid.mzML` references (made with `peakPicking true 1-`) for every FT spectrum of
BSA-FT-HCD, BSA-FT-ETD, FT-HCD-MSX and IsolationMzOffset. `peakPicking vendor` reaches the same lists
through `StoredCentroids` (crates/filters), pwiz's `dynamic_cast<SpectrumList_Thermo*>`.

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

- **Non-MS controllers (2026-12-20).** Analog controllers (table types 2 and 4) give "Pump
  Pressure n" (axis label containing "Pressure"; repeated values dropped, bar to pascal) and
  "CAD n" (label ending in "pA"; scaled by 1e-6 to picoampere) chromatograms, numbered within
  their table type, from each controller's scan index (rawbridge-thermo `controller_data`); a
  controller with any other label gives none, as in pwiz. PDA controllers (table type 3) give
  one absorption spectrum per scan after the MS spectra (`controllerType=4`), a PDA instrument
  configuration, "electromagnetic radiation spectrum" in the file content and a "PDA n" total
  scan chromatogram.
- **Profile chunks that start before the scan's first bin (2026-12-22).** The file stores a chunk's
  first bin as a signed number. pwiz moves such a chunk up to bin 1 and squeezes the points it then
  overlaps in 1e-5 apart; rawbridge keeps the chunk's own m/z. The stored centroids show which is
  right: MassIVE MSV000092002 `IL22-Fc SA8 DIA-PTCR.raw` scan 29 has a stored centroid at 2018.511,
  rawbridge's profile apex is at 2018.512 and pwiz's at 2027.105. Stored centroids are the same in both.
- **One closing zero more (2026-12-22).** In one scan (PRIDE PXD000129, scan 314 of 2284, LTQ FT) the
  last signal bin lies 7 bins before the end of the scan range, and rawbridge writes the zero-intensity
  point at the last bin, which pwiz leaves out. Scan 1222 of the same file also has one point more than
  pwiz's. pwiz's rule is not known.
- **Damaged centroids (2026-12-23).** pwiz writes a centroid list with garbage in it as it is (m/z and
  intensity up to 1e34, PXD015669 damaged download) and an empty spectrum for a packet it cannot read, both without a
  message; rawbridge stops with an error. The check is an m/z more than 1 below the one before; the small
  steps back in Orbitrap Astral lists (at most 0.057 m/z, PXD066701) are written as pwiz writes them.
- **One LCQ intensity above 2^32 (2026-12-23).** PRIDE PXD000187 scan 2574 stores a peak of
  4,450,130,944, which is also the base peak of its scan index; pwiz writes 155,163,648, 2^32 less.
  rawbridge writes the stored value. The other 659,144 centroids of the file are equal.
- **Fails closed** (precise error, no output) on:
  - TSQ/SRM flat-peak scan data of any scan type other than SRM, CRM, Q1 and Q3
    (`flat_peak_scans_fail_closed`), CRM, Q1 and Q3 scan types themselves, and format-63 SRM files
    outside the verified layout (flat peaks, no per-scan events, no trailer, a template table:
    `v63_needs_the_verified_layout`).
  - An SRM scan without Q3 ranges, and analyzer code 6 on any scan type but SRM (`analyzer_byte_6_only_on_srm_scans`).
  - A run header chosen by sage-plus-raw that is not the first type-0 controller's. The table numbers the controllers MS 0, ADCard 2
    (pump pressure), PDA 3, UV-type 4 (CAD, pumps) and Other 5 (pwiz writes nothing for it).
  - Reaction words other than the verified 1 (CID), 9 (ETD), 11 (HCD), 17 (PTR), 23 (UVPD) and 29 (IRMPD), including every even
    word (flag bit 0 unobserved); a word that disagrees with sage-plus-raw's
    `qualified_activation()` or with the preamble's electron-transfer flag.
  - A reaction without precursor m/z, nonzero second reaction words, and any reaction-word flag
    other than the chained-activation flag 0x1000 on an EThcD/ETciD supplemental step.
  - MSn above MS2 without SPS in RAW format 65 (formats 64 and 66 are verified); SPS scans whose
    first SPS mass is not the MSn-1 reaction m/z (within the trailer's 0.005 rounding).
  - A multiplexed (msx, preamble byte 124 = 1) MS1 scan that is neither SIM nor Full.
- **Read with a warning (2026-12-24).** What no spectrum needs, or only the instrument's name, does not refuse a
  run. One warning per cause names it (stderr; `ReadReport.notes` in the library):
  - LC and detector devices that cannot be read are left out: a device type other than 0, 2, 3, 4 and 5; an analog
    channel whose label is empty or starts with "UV" with a channel code not seen with msconvert's output
    (`analog_channels_by_label_and_code`) or with nonzero flag words; a PDA unlike the verified one. A trace that
    fails while it is written has no points and the user parameter `unreadable chromatogram`.
  - SRM on other instruments than TSQ Altis, Altis Plus and Quantiva (RAW 66), TSQ Vantage (63, 64, 66), TSQ Quantum
    Ultra (64) and TSQ Quantum (63, Xcalibur 1.4); RAW formats 57 to 63 from other models.
    The data layout is checked, the name is not.
  - Filter strings whose token order is not known: `sid=` with `cv=`, `r`, `w` or `sa`; `w` with `t`, `cv=` or `sa`;
    `lock` or `E` beyond plain full MS1 scans; turbo with rapid; an unknown scan rate. The order is ours.
  - SIM chromatograms of MSn scans, and of files with SIM scans of both polarities, are left out
    (`--simAsSpectra` writes the scans); where filter and m/z order differ, their order may differ from msconvert's.
  - An MS2 precursor with no `MS2 Isolation Width:` trailer value and no method that could give it has no isolation
    offsets, as pwiz writes a width of 0.
  - With several MS controllers the first is read, as in pwiz.
  - Sample names, comments and paths with invalid UTF-16 (half of a character cut off by a field) are read lossily.
  - Neutral loss, neutral gain and parent scans (MS order not readable).
  - RAW formats 57, 60, 62 and 63 from an instrument model without oracle output
    (`old_formats_are_read_on_verified_instruments_only`), LCQ files other than from an LCQ Deca XP, and
    every other format below 64.
  - Source CID (preamble byte 8) switched on in a scan event without a source fragmentation
    value.
  - SIM chromatograms of SIM scans above MS1 (no file found), of a file with SIM scans of both
    polarities, and of SIM filters whose string order differs from their m/z order (the
    chromatograms follow RawFileReader's sorted filter list, verified where the two agree).
  - Profile scans without a decoded profile packet, and an unreadable profile/centroid byte.
  - (Removed 2026-12-19: vendor centroiding of ion-trap profile scans; `peakPicking vendor` runs the local maximum picker on them.)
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
- **Isolation offset: ported** from RawFile.cpp `calculateIsolationMzWithOffset` (ed8dc8a, Apache-2.0, pwiz-authored).
  "MS2 Isolation Offset:" is added to the reported m/z when that is further from "Monoisotopic M/Z:" than the isolation
  width plus the offset. Equal to the oracle in all 31697 MSn scans of PXD003558 (offset 0.3 in every scan, added in 218)
  and all 2247 of PXD066444 (0.3, added in none). It is pwiz's guess: in PXD003558 the reported m/z equals the
  monoisotopic m/z in most scans that have one, so the offset is probably missing from the other centers too.
  Not ported: a scan with a "Scan Description:" takes its offset from the instrument method; no local file has both, and
  a scan that does is read without the offset, with a warning from `convert`.
- **Reimplemented from observation, not ported** (the rest of vendor_api is not opened):
  - Filter strings: tokens for analyzer, polarity, data type, ionization, `t`, `r`, `cv=`, `d`,
    `w`, `sa`, scan type, `lock`, `msx`, MS order, precursors with activation and energy (chained
    `@etd..@hcd..` for flagged supplemental steps), and scan ranges. Tokens whose source
    is unknown (enhanced `E`, ultra `u`, and others) are never written, so a file using
    them gives a different filter string. Enhanced is preamble byte 45 = 0 (869 scans
    of PXD000312), read on plain full MS1 scans and refused beside other tokens; ultra has no known byte and is not checked; lock is preamble byte 42 = 0 (round 2).
  - Profile arrays include the zero-intensity points RawFileReader adds (see `pad_profile`).
    One that its chunk's m/z correction puts at or below the point before it is written 1e-5 above
    that point (zero-intensity points in MTBLS5657 and GPST000122, signal in PXD029089).
  - The primary precursor's isolation width without an `MSn Isolation Width:` trailer value
    comes from the instrument method's "Isolation Width:" for the scan event (LTQ Velos). With
    neither, an MS3 precursor has no isolation offsets, as in the oracle (PXD021708); an MS2
    without either is still refused.
  - Precursor charge is the trailer's for every scan except one with several SPS masses,
    where the oracle reports none even when the trailer has one (PXD016766): MS2, zoom scans,
    MS3 without SPS masses and MS3 with one (MSV000095009).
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
| Source CID | pwiz source_cid_test_3scans | read since round 2 (below) |
| PDA detector (controller table type 3) | MSV000096510 20220301_OK_75_OK2_50_29_1_neg.raw (Q Exactive Focus, UHPLC-PDA) | read since round 2 (below) |

## Round 2 (2026-12-20, branch rb/thermo-round2)

Same method: a public file holding the mode, the oracle run on it, a failing test, then the
change. Files under `~/Data/public/rawbridge/thermo/<accession>/`, SHA-256 in
`crates/rawbridge/tests/thermo_public_data.rs`.

| Mode | File | Result |
| --- | --- | --- |
| Source CID (`sid=`, source offset voltage) | pwiz source_cid_test_3scans; PXD055586 01_TK_THP-1_ADPr_inSource_26V.raw (Exploris 480, 14541 scans at 26 V) | reads, tier A: the value is the scan event's first source fragmentation value (rawbridge-thermo `ScanEvent::source_fragmentations`) |
| msx full MS1 (`Full msx ms`) | PXD015669 QEHF1_09763_JB.raw (Q Exactive HF, 23 scans) | reads, tier A |
| FAIMS with `sa` (EThcD) | PXD067389 01_TK_THP-1_pool_ADPr_EThcD_mz400-900_CV-85.raw (Fusion Lumos) | reads, tier A: `cv=-85.00 d sa` |
| FAIMS with rapid ion trap | PXD081612 25-1010_..._ORBIA2323.raw (Orbitrap Ascend, 65764 MS2) | reads, tier A: `cv=` goes before `r` (`cv=-35.00 r d`), so `cv=` is now written before the scan rate |
| Wideband with rapid ion trap | PXD029089 ACE_0298_JP01.raw (Orbitrap Elite, 10859 MS2) | reads, tier A: `r d w` |
| Negative SIM chromatograms | MSV000100659 190317_796_107_tSIM-GM-Cells-15N-Neg_01.raw (Q Exactive tSIM, MassIVE) | reads, tier A: `- SIM SIC` ids; SIM chromatograms now follow RawFileReader's sorted filter list (acquisition order differed) |
| Pump pressure chromatograms | PXD015669, MSV000100659, PXD081612, local qehf-dda and lumos-dda | written, tier A (was a known difference with a warning) |
| CAD chromatogram, PDA spectra and chromatogram | MSV000096510 (Q Exactive Focus, Vanquish PDA, 10801 PDA scans) | reads, tier A (was fail closed): PDA packets decoded (rawbridge-thermo `pda_index`, `pda_spectrum`), wavelengths accumulated as RawFileReader does |
| Lock mass (`lock`, preamble byte 42 = 0) | MSV000096510 (1073 `Full lock ms` MS1 scans) | reads, tier A; refused with msx or above MS1 (unseen) |
| SRM, TSQ (format 64+) | PXD072595, PXD064022 (TSQ Altis) | reads, tier A, default and `--srmAsSpectra`: scan events from the template table after the error log (rawbridge-thermo `scan_event_at`; it starts 4 bytes after an empty error log), no analyzer token (byte 40 = 6, read as the triple quadrupole for the instrument configuration), reaction word 12 as an unknown activation (bare precursor mass, CID with the reaction energy), "SRM SIC q1,q3" chromatograms, trailer labels missing from the schema read as 0 |
| SRM, TSQ Quantum (RAW 63) | PXD020246 joh_wt2_3-1.RAW | reads, tier A, default and `--srmAsSpectra`: format 63 is read for single-controller TSQ SRM files only; flat peak records with the peak count searched (every peak plausible); filters listed with numbers compared as numbers (330.681 before 1008.046); collision energies of SRM scans rounded from 15 significant digits ("@cid19.92" for 19.915; other scans keep exact rounding, which no oracle contradicts) |
| SRM, TSQ Altis Plus and Quantiva (RAW 66) | PXD057351, PXD054661 (Altis Plus); PXD052260, PXD022314, PXD024448, PXD019525, PXD017262 (Quantiva); also PXD059393 (Altis, Xcalibur 3.4.3292) | reads, default and `--srmAsSpectra`; filters with the same Q1 are listed by their number of Q3 ranges first (PXD052260) |
| SRM in both polarities | Panorama Public 2233 (TSQ Altis, 75 of 111 files have negative scans) | reads, default and `--srmAsSpectra`: negative filters are listed first. msconvert's filter for a positive chromatogram names no polarity, so "SRM SIC 489.3,454.3" has the 600 positive scans and also the 26 negative ones of "- SRM SIC 489.3,454.3"; `rawbridge convert` writes the same. The library (`Run::chromatograms`) keeps the polarities apart. A transition no scan was recorded for (230906-04.raw, stopped before its negative segment) has an empty chromatogram, as in msconvert |
| Proton transfer (reaction word 17) | MSV000092002 (two files), MSV000095009 | reads: `@ptr`, no activation term, as pwiz; an MS3 with one SPS mass keeps the trailer's charge state (MSV000095009), with several it has none (PXD016766) |
| IRMPD (reaction word 29) | MSV000099804 (two files, Orbitrap Chromium: read with `--ignoreUnknownInstrumentError` only, as msconvert) | reads: `@modeC` in the filter string, CID with the reaction's energy in the activation, as pwiz |
| UVPD (reaction word 23) | MSV000102883, PXD025884, PXD043713 | reads: `@uvpd`, photodissociation, no collision energy |
| UV channel, unlabelled pump channels | PXD029252 ("UV 1" after the pump chromatograms; values times 1000, as pwiz), PXD001819 (none for a pump channel without a label) | reads |
| SRM, TSQ Vantage and Quantum Ultra (RAW 63, 64, 66) | Vantage: PXD041914 (63), PXD042394, PXD008606, PXD011263, PXD014272 (64), PXD036704 (66); Quantum Ultra: PXD006054 (64) | reads, default and `--srmAsSpectra`: scan packet type 24, whose descriptors give the address and size of the peaks (rawbridge-thermo `read_srm_packet`); TSQ Quantum files use the same packets |
| RAW formats 57 to 63 | 57 LTQ (PXD000874, PXD001199, PXD000730), LCQ Deca XP (PXD000187); 60 LTQ (PXD000235, PXD000967, PXD001191), LTQ Orbitrap (PXD000238); 62 LTQ (PXD000297, PXD000763, PXD000393), LTQ FT (PXD000129), LTQ Orbitrap (PXD001014); 63 LTQ (PXD000594), LTQ XL (PXD001156), LTQ Velos (PXD000212, PXD000593), LTQ FT Ultra (PXD001353, PXD001020), LTQ Orbitrap (PXD000117, PXD000341), LTQ Orbitrap Discovery (PXD000689), LTQ Orbitrap XL (PXD000985, PXD001340, PXD000016, PXD000023, PXD000268, PXD000417, PXD001101) | reads: the MS controller is type 0 in a table of 64 slots, the error log starts with its entry count, a format 57 peak list has 4-byte m/z whatever its flag says, the scan trailer is the last thing in the file, and an isolation width missing from it comes from the scan event or the segment default of the method. ETD is read in format 63 (PXD000312, PXD000192). Refused: ETD in formats 57 to 62 (no supplemental activation flag) |
| LCQ (scan packet types 14 and 15) | LCQ Deca XP, RAW 57 (PXD000187, 3176 spectra) | reads: packets of their own, decoded from the file against the oracle (rawbridge-thermo `read_lcq_packet`); no analyzer token in the filter, no isolation offsets. The model "LCQ" (PXD000012, PXD000162, PXD000301, RAW 62; PXD000233, RAW 60) and RAW 50 (PXD000211) stay refused, no gap: pwiz fails on them. The library reads the first four; their 10,887 spectra equal pwiz with `--ignoreUnknownInstrumentError` |
| ECD | LTQ FT, RAW 62 (three files of MSV000081157: MS2, and MS4 after two CID steps) | reads: reaction word 5 |
| HCD over a range (second reaction word 1) | Q Exactive all-ion fragmentation (MTBLS3415, MTBLS4938); Q Exactive UHMR windows of 4000 and 5000 m/z (MSV000100578, MSV000100579) | reads, on MS2 with one HCD reaction only. The word is 1 where the window is not around an ion; full MS1 scans of Q Exactive files have it too. The UHMR files were acquired with IRMPD, going by their names, but the scan records HCD, and pwiz writes `@hcd`: so does rawbridge |
| ETD with supplemental activation (`sa`) | PXD000312, PXD000192 (RAW 63), PXD000474 (RAW 64), PXD006767 (Orbitrap Velos Pro, RAW 66) | reads: preamble byte 120 is the supplemental activation flag, 0 on plain ETD (PXD070496); with one ETD reaction the oracle writes a supplemental CID step of energy 0. It was left out |
| FAIMS with turbo ion trap | MSV000098360 60010_SJ_..._f06_FAIMS_....raw (Fusion Lumos, 49645 turbo and 59416 rapid MS2) | reads, tier A: `cv=-40.00 t d` |

Found on the way: a zoom scan's trailer charge state is the selected-ion charge pwiz reports
for an MS2 whose isolation m/z falls in its range (only visible with `--simAsSpectra` on LTQ
Velos, where no skipped scan breaks pwiz's index+1 scan lookup).

rawbridge-thermo: `ScanEvent::has_supplemental_reaction` now also takes the flagged HCD word
(4107), so `qualified_activation` names these PXD070496 scans EThcD instead of ETD and its
filter renders `@etd@hcd`; sage-plus reads activation from that filter, so its EThcD scans of
such files change from ETD to EThcD when it moves to this code.

All 54 cached Thermo parity cells were rerun against this build: no cell regressed; the two
IT-HCD-SPS conversion cells moved from fail to B.

## Profile calibration

2026-12-30, branch `rb/thermo-calibration-reuse`. Every scan event holds the calibration coefficients that turn
the frequencies of the scan's profile into m/z. msconvert does not always use the scan's own: it gives a scan the
coefficients of an earlier scan when the two scan events are equal and every coefficient is within 0.01 (absolute).
`rawbridge convert` does the same; the library does with `thermo.profile_calibration = "msconvert"`, and uses the
scan's own by default. Stored centroids have their m/z in the file and are not affected.

**The rule** (`rawbridge_thermo::msconvert_calibration_events`), found by comparing outputs of msconvert 3.0.26121
(`--64`), with no vendor code:

- All scan events of the run take part, in scan order, centroid scans included.
- Two events are compared by their fixed part, reactions, mass ranges and source CID values, which must be
  identical, and last by their coefficients, all of them, each with the tolerance of 0.01. A NaN equals nothing.
- "Within 0.01" is not transitive, so the order of the search decides which earlier scan is found. It is neither the
  first match nor the last, nor that of a binary search in a sorted list. It is that of a red-black tree that splits
  full nodes on the way down and searches and inserts in one pass. A match elsewhere in the tree can be missed; the scan then
  keeps its own coefficients.

**Evidence.** m/z arrays equal to msconvert's in every bit, of all spectra of the file:

| File | Coefficients | Spectra | convert | Library default | First match | Last match |
| --- | --- | --- | --- | --- | --- | --- |
| Panorama 1795 27042023_SP_T52L1_RT0A_P1 | 5 | 4,838 | 4,838 | 4,159 | 4,825 | 4,807 |
| PXD065497 20230214_SL_296 | 5 | 20,598 | 20,598 | 12,612 | - | - |
| PXD065497 20230214_SL_295 | 5 | 23,260 | 23,260 | 18,752 | - | - |
| PXD066444 NB_Q_06_tSIM1 | 5 | 7,878 | 7,878 | 6,734 | 7,861 | 7,806 |
| PXD067389 ..._EThcD_mz400-900_CV-85 | 7 | 9,823 | 9,823 | 8,316 | 9,748 | 9,702 |
| PXD029089 ACE_0298_JP01 | 7 | 16,343 | 16,343 | 15,598 | 16,338 | 16,324 |
| PXD001353 Sample8_AspN (LTQ FT) | 4 | 2,267 | 2,267 | 1,832 | - | - |
| PXD000129 Dredd_2h_N_1 (LTQ FT, NaN) | 4 | 2,284 | 2,282 | 2,282 | - | - |

The two scans of PXD000129 differ by one closing zero (above). Ten more files with 5 or 7 coefficients are equal in all spectra,
and four in all MS1 profiles (MSV000098360, PXD021708, PXD081612, PXD003881). In PXD065497 20230214_SL_295 a
search followed by a separate insertion is wrong for 5 scans. Few scans show that centroid scans take part
(PXD021708) and that the source CID values are compared before the coefficients (MSV000098360, PXD081612).

**Size.** Up to 1.5e-4 ppm on Q Exactive files, 2.1e-4 ppm on an LTQ Orbitrap Discovery and an Orbitrap Velos Pro, 1.8e-3 ppm on the LTQ FT.

**Four coefficients (LTQ FT).** The last bit of m/z was wrong in many points (293 of 795 in scan 1 of Sample8_AspN):
msconvert computes the formula A + B/f + C/f² as A + (B + C/f)/f.

## Where the library's Thermo defaults differ from msconvert

`rawbridge convert` has none of these; they apply to `rawbridge::open` with default settings
(measured on pwiz fixtures):

1. **Precursors** (`precursors = "reader"`): FT-HCD-MSX lists 1 precursor where msconvert lists 4
   (one per multiplexed window; the library's is one of them). IsolationMzOffset-ReportedMassOffset:
   selected m/z 384.715 (the trailer's monoisotopic m/z) where msconvert writes 379.711 (pwiz
   resets a monoisotopic m/z outside the isolation window to the isolation m/z). LTQ Velos: 41 of
   85 MS2 differ: no isolation width (msconvert takes it from the instrument method), no
   precursor intensity. None of
   these remain with `precursors = "msconvert"`.
2. **SIM scans** (`include_sim = true`): LTQ Velos has 14 SIM scans that msconvert reports as
   chromatograms; the library returns them as spectra. `include_sim = false` matches msconvert and
   counts them in `ReadReport::excluded`.
3. **Activation and energy**: the same as msconvert's for the same ion, with five exceptions (5. is the fifth). Proton
   transfer (PTR), for which pwiz writes no term, is named. UVPD is `uvpd` where pwiz writes the general
   "photodissociation": the instrument method says `ActivationType = UVPD` (PXD025884, where its `UVPD Activation
   Time = 30` is the value of the scan's reaction, and PXD043713), those scans have reaction word 23, as have those of
   MSV000102883, whose file has no method, and pwiz's own filter string says `@uvpd`. EThcD and ETciD are ETD and one
   supplemental step, where pwiz writes that step a second time as a plain HCD or CID. And the collision energy of EThcD and ETciD is the supplemental step's, where pwiz
   writes the ETD reaction time (123.04 ms in PXD070496) as electronvolts.
4. **Charge of multiplexed scans** (MSX): none, since the trailer has one charge for all windows; pwiz
   writes it for each.
5. **IRMPD** is `irmpd` without a collision energy, where pwiz writes CID and the laser power as electronvolts.
6. **Precursor scan**: where the trailer names no master scan, the survey scan before, also when pwiz writes none
   (data-independent runs such as PXD031322). The first precursor of an SPS scan differs too: the library's is
   the first mass of the scan's list, which is the lowest (469.16 for scan 5 of PXD016766), and pwiz lists them from the
   last (954.46). All of them were isolated together.
   **MS3 and higher:** one precursor, the ion isolated for the last stage, where pwiz also lists the earlier stages and every
   SPS mass. The files state these stages: the two scans of MassIVE MSV000081157 are MS4, with three reactions in the scan event
   (786.00 CID 0, 786.00 CID 0, 785.70 ECD 3.2). The two CID steps at energy 0 isolated the ion again without
   fragmenting it, so pwiz's two extra precursors "CID 0 eV" are no further ions. The filter string has all stages, and so
   has `precursors = "msconvert"`.
7. **Precursor intensity**: none; pwiz takes it from the peaks of the survey scan.
8. **PDA spectra** are left out and counted in `ReadReport::excluded`.
9. **Profile m/z** (`profile_calibration = "scan"`): from the scan's own calibration, where msconvert often uses an
   earlier scan's. See [Profile calibration](#profile-calibration).

`filter_string` is the string `rawbridge convert` writes, from the same function
(`rawbridge_thermo::scan_filter`).

SIM and SRM chromatograms of scans without centroids (ion-trap profile scans) are summed from the
profile, by `convert` too, with a warning: no such file was compared with msconvert. The points of a profile
add up to the scan's total ion current on every LTQ and LTQ Velos scan at hand.
