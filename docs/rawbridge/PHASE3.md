# rawbridge consolidation, phase 3: the `rawbridge` spectra API

Branch `rb/api` (from `consolidate` 1a21051), 2026-12-18. Requirements:
`agent-teams/projects/sageplus/audits/spectra-api-requirements-2026-12.md`. Crate docs, feature
table and settings table: `crates/rawbridge/README.md`.

## Surface

```rust
pub fn open(path) -> Result<Run>;
pub fn open_with(path, &Settings) -> Result<Run>;
pub fn detect(path) -> Result<Format>;
impl Run {   // Send + Sync, every call &self
    fn format(&self) -> Format; fn path(&self) -> &Path; fn len(&self) -> usize; fn is_empty(&self) -> bool;
    fn get(&self, i) -> Result<Spectrum>; fn get_metadata(&self, i) -> Result<Spectrum>;
    fn spectra(&self) -> impl Iterator<Item = Result<Spectrum>>;
    fn par_spectra(&self) -> impl IndexedParallelIterator<Item = Result<Spectrum>>;   // feature rayon
    fn settings_used(&self) -> &Settings; fn read_report(&self) -> ReadReport;
    fn tdf(&self) -> Result<&bruker::TdfReader>;                                       // feature bruker-frames
}
pub mod bruker { pub use rawbridge_bruker::tdf::*; pub fn open_tdf(path) -> Result<TdfReader>; }
```

`Spectrum`: index, native_id, ms_level, rt (seconds), polarity, centroided, mz `Vec<f64>`,
intensity `Vec<f32>`, ion_mobility (per-peak, with unit: 1/K0 V·s/cm² or drift time ms),
scan_ion_mobility, faims_cv, injection_time_ms, tic, base peak m/z and intensity, scan_window,
filter_string, mass_analyzer, precursors (selected m/z, isolation target and lower/upper offsets, charge,
intensity, ion mobility, activation, collision energy, precursor scan id), metadata_only.

Settings: `Settings { thermo, bruker, waters, sciex, agilent, shimadzu }`, serde with defaults.
Errors: one `thiserror` enum that fails closed (`Io`, `UnknownFormat`, `FeatureDisabled`,
`Unsupported`, `Reader`, `Spectrum`, `Decode`, `IndexOutOfRange`); `Decode` keeps the reader's
typed error as its source (Thermo), and `Error::kind()` gives an `ErrorKind` (io, corrupt,
unsupported, invalid input, other). `ReadReport`: read, metadata-only, by MS
level, failed with each failure kind, dropped peaks, MSn without precursor m/z, scans left out
and why, notes.

## Layering choice

| Path | Built on | Why |
|---|---|---|
| Thermo `.raw` | rawbridge-thermo directly | sage-plus's hot path. Reading the records sage-plus-raw returns makes the switch an identity (checked below) with no msconvert model in the build. One parsed structure, a pool of file handles: parallel reads without a decode lock. |
| timsTOF frames | rawbridge-bruker-tdf directly (`Run::tdf`, `rawbridge::bruker`) | sage-plus-tdf renamed; sage-plus keeps its processing on top (below). |
| Waters, SCIEX, Agilent, Shimadzu, Bruker spectra view (TDF/TSF/BAF), mzML, mzMLb, MGF | msconvert-rs `SpectrumList` adapters | Parity-tested against pwiz (tier A). The adapter builds each spectrum on request through `&self`; rawbridge reads the PSI-MS terms off it. The per-vendor conversion exists once, so the values are msconvert's by construction. |

The brief preferred building every vendor on the bare reader crates with the adapters' conversion
factored out. That was done where the shared piece is self-contained: **Thermo profile padding**
(the zero-intensity bins RawFileReader adds around each profile chunk) moved from
`rawbridge::adapters::thermo` into rawbridge-thermo as `Profile::padded_mz_intensity`; the adapter now calls
it, and the API calls it for `thermo.centroid = false`. The rest of each adapter's conversion
(Thermo's pwiz precursor rules, SIM/SRM handling, Waters lock mass and drift bins, SCIEX
transitions, Agilent IMS frames) is woven into building the msconvert model; lifting it out would
have meant rewriting thousands of parity-tested lines for no change in output. For Thermo
precursors the API offers both: `thermo.precursors = "reader"` (default, sage-plus-raw's) or
`"msconvert"` (feature `thermo-msconvert`: precursors from the adapter, peaks still direct).

Lean build: `default-features = false, features = ["thermo", "bruker-frames"]` links only the two
reader crates. Adapter-backed features bring `rawbridge_msdata::model`/`rawbridge-cv` (the in-memory model and PSI-MS
term table) but no writer, filter or CLI crate; `mzmlb` (HDF5 C) is opt-in.

## timsTOF choice

Frames, not processed spectra. `Run::tdf()` returns rawbridge-bruker-tdf's `TdfReader` (Send +
Sync, `&self` reads): frame table, `read_frame`, PASEF and diaPASEF tables, precursors, m/z and
mobility scales and calibrations, metadata DB. sage-plus keeps `BrukerProcessingConfig` (DDA-PASEF
MS2 merged per precursor, diaPASEF window splitting, MS1 centroiding, calibrated vs linear 1/K0,
dnoise): that is search-engine policy, it is not msconvert's conversion, and moving it would put
sage-plus's output at risk for no gain. The switch for sage-plus is a rename
(`sage_plus_tdf::` to `rawbridge::bruker::`). The simple spectra view (`Run::get` on a `.d`) is
msconvert's: one spectrum per frame / PASEF precursor with a 1/K0 array
(`bruker.combine_ion_mobility_spectra = true`, default) or one per TIMS scan.

## Proof 1: equal to msconvert's conversion (`crates/rawbridge/tests/equality.rs`)

msconvert-rs converts each fixture to mzML (default encoding) and rawbridge reads both the vendor
file and that mzML; every spectrum must agree on native id, MS level, RT, m/z, intensity, ion
mobility array and precursors (selected m/z, charge, intensity, isolation target and offsets,
precursor mobility) at relative 1e-6.

| Vendor | Fixture | Settings | Spectra equal |
|---|---|---|---|
| Thermo | BSA-FT-HCD, BSA-FT-ETD, FT-HCD-MSX, IsolationMzOffset-ReportedMassOffset, 090701-LTQVelos-unittest-01 | `centroid=false, include_sim=false, precursors=msconvert` | 1, 1, 1, 1, 85 |
| Thermo (centroid) | same, vs msconvert `peakPicking vendor` in memory | defaults + `precursors=msconvert` | 1, 1, 1, 1, 28 (57 ion-trap profile scans refused by msconvert) |
| Bruker TDF | Hela_QC_PASEF_Slot1-first-6-frames.d | combined / per scan | 15 / 1850 |
| Bruker BAF | CsI_Pos_0_G1_000003.d | defaults | 1 |
| Waters | DDA_IsolationWindow, MSe_Short, Minimal_DDA, HDMSe_Short_noLM (combined IMS, drift-time arrays) | defaults | 2, 3, 9, 2 |
| SCIEX | Enolase_repeats_AQv1.4.2.wiff (MRM) | `srm_as_spectra=true` (0 spectra by default) | 2651 |
| Agilent | RS080806_APCI_PIscan_CE35.d | defaults | 170 |
| Shimadzu | 10nmol_Negative_MS_ID_ON_055.lcd | defaults | 150 |
| Waters (peak picking) | MSe_Short, Minimal_DDA, HDDDA_Short_noLM, DDA_IsolationWindow; HDDDA also CWT | `peak_picking.enabled` (local maximum, `1-`) vs msconvert-rs `--filter "peakPicking false 1-"` / `"peakPicking cwt msLevel=1-"` | 3, 9, 400, 2; 400 |
| Agilent (peak picking) | RS080806_APCI_PIscan_CE35.d | same, local maximum and CWT | 170, 170 (all MS2 centroided) |
| MGF | msconvert MGF of BSA-FT-HCD | | MS2 peaks and precursor m/z equal |
| mzMLb | msconvert mzMLb of 090701-LTQVelos-unittest-01 | feature `mzmlb` | 85, peaks and times equal to the `.raw` |

Peak picking against pwiz 3.0.26121 itself (`peak_picking_equals_pwiz_oracle`, cached oracle
cells and pwiz's reference mzML): RS080806 local maximum vs the oracle's `peakPicking vendor
msLevel=1-` (MHDAC cannot centroid triple-quadrupole data, so pwiz falls back to the local
maximum): 170 of 170 equal. MSe_Short local maximum and CWT vs the oracle's `peakPicking false
1-` / `peakPicking cwt msLevel=1-` on pwiz's MSe_Short.mzML: 3 of 3 equal each. HDDDA_Short_noLM
(drift-bin spectra) is the one known difference: its m/z are within 2e-7 of pwiz's but not
bit-identical (`docs/differences/reader-waters.md`; 184,456 of 525,857 points differ by ulps), so
99 of 400 spectra pick differently (a peak more, fewer or at a neighbouring point) with CWT (vs pwiz's reference
HDDDA_Short_noLM-centroid-cwt.mzML, pinned in the test) and 114 of 400 with local maximum (vs a
fresh oracle run, not cached). Non-IMS Waters m/z are bit-identical, and so are their picks.

`Spectrum::mass_analyzer` (added on `rb/analyzer`): the last analyzer of the scan's instrument
configuration, compared in every row above (msconvert-rs's mzML) and, in `mass_analyzer_per_vendor`,
pinned per fixture and checked against ProteoWizard's own reference mzML by native id:

| Fixture | Analyzer |
|---|---|
| BSA-FT-HCD, BSA-FT-ETD, FT-HCD-MSX, IsolationMzOffset-ReportedMassOffset (anonymised, no model) | FT-ICR (pwiz: FTMS on an unknown model) |
| 090701-LTQVelos-unittest-01, source_cid_test_3scans (Stellar) | radial ejection linear ion trap |
| IT-HCD-SPS (no model, all ITMS) | radial ejection linear ion trap (one configuration, from the first scan) |
| Hela_QC_PASEF (TDF) / CsI_Pos (BAF) | time-of-flight / FT-ICR |
| Waters MSe_Short | none (pwiz writes no components) |
| SCIEX Enolase (4000 QTRAP, MRM) | axial ejection linear ion trap (pwiz's one QTRAP configuration ends in the trap, MRM scans included) |
| Agilent RS080806 / Shimadzu 10nmol | quadrupole / time-of-flight |

The Thermo direct path takes the pwiz model table, analyzer translation and configuration
analyzers from `rawbridge_thermo::pwiz`, which rawbridge::adapters::thermo now re-exports and uses (moved
there, as the profile padding was); a reader-thermo test checks the shared configuration analyzers
against its full configuration templates for every model.

Plus: detection by content (a Thermo file renamed `.wiff` is still Thermo), typed errors, read
report and `decode_ms1=false`, SIM exclusion counted in the report, `par_spectra == spectra`, and
timsTOF frame access.

### Thermo: where the defaults differ from msconvert, and why

The defaults reproduce sage-plus; these are the differences from msconvert they carry, measured
on the fixtures above:

1. **Precursors** (`precursors = "reader"`): FT-HCD-MSX lists 1 precursor where msconvert lists 4
   (one per multiplexed window; rawbridge's is one of them). IsolationMzOffset-ReportedMassOffset:
   selected m/z 384.715 (the trailer's monoisotopic m/z) where msconvert writes 379.711 (pwiz
   resets a monoisotopic m/z outside the isolation window to the isolation m/z). LTQ Velos: 41 of
   85 MS2 differ: no isolation width (msconvert takes it from the instrument method), no
   activation/CE, no precursor intensity, and the precursor scan is the master scan (scan 3, a
   zoom scan) where msconvert searches back to the survey scan (scan 2). All gone with
   `precursors = "msconvert"`.
2. **SIM scans** (`include_sim = true`): LTQ Velos has 14 SIM scans that msconvert reports as
   chromatograms; rawbridge returns them as spectra like sage-plus-raw. `include_sim = false`
   matches msconvert and counts them in `ReadReport::excluded`.
3. **Fail-closed gates**: msconvert-rs refuses IT-HCD-SPS.raw and source_cid_test_3scans.raw
   (turbo scan rate, unverified against pwiz) and ion-trap profile scans under vendor peak
   picking; rawbridge reads them as sage-plus-raw does.
4. **Profile** (`centroid = false`) now matches msconvert, padding included (it did not before
   the padding moved into rawbridge-thermo: 509 vs 1077 points on BSA-FT-HCD).

## Proof 2: against the readers sage-plus pins today

`crates/rawbridge/compare-sage-plus/` (standalone, outside the workspace and lockfile) reads each
file with rawbridge (default settings) and with sage-plus-raw 0.3.0 / sage-plus-tdf 0.3.0 from
crates.io, and compares bit for bit every field sage-plus uses.

| File | Compared | Differences |
|---|---|---|
| 6 pwiz Thermo fixtures + LTQ Velos | every scan (107) | 0 |
| ~/Data/PXD015669/QEHF1_09762_JB.raw (Q Exactive HF, 3252 scans) | every scan, 507,956 peaks | 0 |
| ~/Data/PXD066701_Astral/...DIA200pg.raw (Astral, FAIMS) | first 6000 of 36,030 scans, 1,560,587 peaks, 5853 precursors, FAIMS CV on all | 0 |
| Hela_QC_PASEF_Slot1-first-6-frames.d, diaPASEF.d | all frames, all tables | 0 |
| timsTOF_autoMSMS_Urine_50s_neg.d, 20percLaser_100fold_1_0_H6_MS.d (TSF) | frame table, MS/MS table, m/z scale, every line spectrum (50, 1) | 0 |
| ~/Data/dnoise/.../LFQ_Ultra2_PASEF_5min_50ng_Condition_C_REP3.d (DDA-PASEF) | tables + first 400 of 8638 frames | 0 |
| ~/Data/dnoise/.../HeLa_Con7_156pg_R2_I50_L25_Slot1-46_1_3164.d | tables + first 400 of 24,048 frames | 0 |

Thermo fields: native id, MS level, RT, filter string, TIC, injection time, FAIMS CV,
centroided, polarity, m/z and intensity bits, precursor selected/target m/z, half width, charge,
master scan, collision energy, and the metadata-only path (RT, level, filter). One mapping to note
for the coder: rawbridge reports a Thermo charge of 0 as `None`; no compared scan had charge 0.
timsTOF TDF: frame table, acquisition type, PASEF, precursors, diaPASEF info and windows, m/z and
mobility scales, TIMS calibrations, and decoded frames (scan offsets, TOF indices, intensities).

Read-loop timing (ajs 4678, exclusive; `compare-sage-plus --time`, open plus a sequential read of
every scan, best of five): QE HF file 3252 scans / 507,956 peaks, sage-plus-raw 0.014 s vs
rawbridge 0.016 s (+16%, 0.6 µs per scan); LTQ Velos 99 scans 0.003 s both (+3%). The difference
is the owned `Vec` per spectrum and the handle-pool lock; sage-plus-raw's loop reuses two buffers
and builds nothing. sage-plus already allocates its own spectrum per scan, so the end-to-end cost
should be smaller; the gate's search-level timing will say.

Not yet done for the gate: the search-output identity check (two sage-plus binaries) and the
search-level exclusive timing run; those need the sage-plus switch, which is the coder's.

## Gates

ajs 4644 on `rb/api`: `cargo fmt --all --check`; `cargo clippy --locked --workspace --all-targets
-- -D warnings` on stable and 1.97.1; the same for `-p rawbridge --all-features` on both;
`cargo deny check` (advisories, bans, licenses, sources ok); `cargo test --locked --workspace`
1114 passed / 0 failed / 40 ignored (phase 2: 1100; +14 are the new crate's default-feature
tests: 8 integration, 5 unit, 1 doctest). `rawbridge` all-features tests: 16 + 5 unit
+ 1 doctest, all passing with the fixtures present.

## Left over

- miniTDF: re-exported behind feature `bruker-minitdf` (`rawbridge::bruker::MiniTdfReader`), not
  compared against sage-plus-tdf (no miniTDF fixture here).
- The Thermo pwiz precursor rules live only in the adapter; `precursors = "msconvert"` reuses them
  at the cost of a second open and the adapter's metadata pass.
- Precursor 1/K0 in the Bruker spectra view: msconvert writes CCS, not 1/K0, on combined PASEF
  MS2, so `Precursor::ion_mobility` is empty there; the frame API has it.
- Not published; versions stay 0.1.0.
