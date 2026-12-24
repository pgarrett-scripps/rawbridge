# Release readiness (branch `rb/readiness`, 2026-12-20)

Base: main `f5546d9` (PR #20, 13 published crates after the rename). No versions, tags or
publishing changed. Three checks, each with the fixes made on this branch.

## 1. Publish dry run on three OSes

CI job `publish-dry-run` (.github/workflows/ci.yml), on ubuntu-latest, macos-latest and
windows-latest:

1. `cargo publish --dry-run --locked --workspace --exclude rawbridge-msc-diff --exclude rawbridge-cli-contract --exclude rawbridge-robustness`
   (all 13 crates packaged into a local overlay registry and built from their `.crate` files).
2. `cargo package ... --no-verify`, then a check that exactly the 13 crates were packaged and
   each `.crate` carries `LICENSE*` and `NOTICE*` files of real licence text (over 500 bytes), and
   that rawbridge-msdata carries `LICENSE-BSL-1.0`.

Exclusions: the three `publish = false` crates are excluded by name. cargo 1.100 already skips
`publish = false` crates in `publish --workspace` (rawbridge-robustness was skipped without the
exclude), but `cargo package --workspace` does package it, so the older `package` job now
excludes it too.

Local run (ajs job, cargo 1.100.1, Linux): all 13 crates verified, "aborting upload due to dry
run" for each, exit 0; the `.crate` check passes.

| crate | description | license (SPDX) | repository | readme | keywords / categories | rust-version | licence files in .crate |
|---|---|---|---|---|---|---|---|
| rawbridge | yes | Apache-2.0 | yes | README.md | 5 / 2 | 1.97 | LICENSE, NOTICE |
| rawbridge-cli | yes | Apache-2.0 | yes | README.md | 5 / 2 | 1.97 | LICENSE, NOTICE |
| rawbridge-msdata | yes | Apache-2.0 AND BSL-1.0 | yes | README.md | 5 / 2 | 1.97 | LICENSE, LICENSE-BSL-1.0 (new), NOTICE |
| rawbridge-cv | yes | Apache-2.0 AND CC-BY-4.0 | yes | README.md | 5 / 2 | 1.97 | LICENSE, NOTICE (CC BY URI added) |
| rawbridge-formats | yes | Apache-2.0 | yes | README.md | 5 / 2 | 1.97 | LICENSE, NOTICE |
| rawbridge-filters | yes | Apache-2.0 AND MPL-2.0 AND BSD-3-Clause AND Apache-2.0 WITH LLVM-exception | yes | README.md | 5 / 2 | 1.97 | LICENSE, NOTICE; BSD text in libsvm.rs and spline.rs, MPL notice in nnls.rs |
| rawbridge-core | yes | MIT OR Apache-2.0 | yes | README.md | 3 / 2 | 1.91 | LICENSE-APACHE, LICENSE-MIT, NOTICE |
| rawbridge-thermo | yes | Apache-2.0 | yes | README.md | 5 / 2 | 1.85 | LICENSE, NOTICE |
| rawbridge-bruker | yes | Apache-2.0 AND MIT | yes | README.md | 5 / 2 | 1.97 | LICENSE, LICENSE-APACHE, LICENSE-MIT(-SAGE, -TDFPY), NOTICE.md, NOTICE-OPENREADOUT |
| rawbridge-waters | yes | MIT OR Apache-2.0 | yes | README.md | 4 / 2 | 1.91 | LICENSE-APACHE, LICENSE-MIT, NOTICE |
| rawbridge-sciex | yes | MIT OR Apache-2.0 | yes | README.md | 4 / 2 | 1.91 | LICENSE-APACHE, LICENSE-MIT, NOTICE |
| rawbridge-agilent | yes | MIT OR Apache-2.0 | yes | README.md | 4 / 2 | 1.91 | LICENSE-APACHE, LICENSE-MIT, NOTICE |
| rawbridge-shimadzu | yes | Apache-2.0 | yes | README.md | 4 / 2 | 1.88 | LICENSE, NOTICE |

Findings and fixes:

| finding | fix | test |
|---|---|---|
| `LICENSE`/`NOTICE` in the six msconvert-layer crates were symlinks; a Windows checkout packages them as a one-line path | real copies of the root files | `crates/app/tests/package_files.rs` (`licence_and_notice_are_real_copies_of_the_root_files`), CI `.crate` check |
| rawbridge-msdata declares BSL-1.0 but shipped no Boost licence text (BSL asks for it with the source) | `crates/msdata/LICENSE-BSL-1.0` | `msdata_ships_the_boost_licence_text`, CI `.crate` check |
| NOTICE named `crates/filters/src/spectrum/msvc_sort.rs`, which does not exist (duplicate line) | line removed; CC BY entries carry the licence URI | `notice_paths_exist` |
| CI `package` job packaged rawbridge-robustness | `--exclude rawbridge-robustness` | CI |

## 2. README and DIFFERENCES against the evidence

Most vendor rows are backed only by tests that skip (or are `#[ignore]`) when the pwiz corpus or
public data are absent; CI has none of them. The always-run vendor oracle tests are
`bruker_public_slices.rs` (committed timsTOF slices) and the unit tests in `src/`. This is the
"local" note below.

| row | evidence | verdict |
|---|---|---|
| `--mz5` without `hdf5-c-write` errors naming the feature | `crates/app/tests/hdf5_default.rs` `mz5_output_names_the_feature` | backed |
| `--mzMLb` default: hdf5-pure, HDF5 1.10, one stderr note | `hdf5_default.rs` `mzmlb_output_and_input_work` | backed |
| mzMLb and mz5 input pure Rust | `hdf5_default.rs` `mzmlb_output_and_input_work`, `mz5_input_works` | backed |
| pwiz reads the libhdf5 mzMLb/mz5 | `crates/formats/tests/hdf5fmt/oracle_parity.rs` (local) + `scripts/candidate_back.sh` (manual) | backed, local |
| `--threads N` byte-identical | `crates/app/tests/threads_identical.rs` (mini parity mzML cells) | backed |
| `--mzPeak` round trip at tier A | `crates/formats/src/mzpeak/tests.rs`; flag parsing `config_contents.rs` `mzpeak_extra` | backed (library; no end-to-end CLI read-back test) |
| `--report` schema and unchanged outputs | `crates/app/tests/report.rs` (every mini parity cell, errors, `-`, `--merge`, threads) | backed (`skipped` status, per-file RSS and vendor fields: code only) |
| peak picker comparison numbers (113 PSMs etc.) | a manual run outside the repository | **fixed**: only in DIFFERENCES.md, with its limits |
| `peakPicking vendor` returns stored centroids, else local maximum + warning | `crates/app/tests/stored_centroids.rs`, `peak_picking_vendor.rs`, `parity/fixtures.toml` | backed |
| Thermo DDA/MSX/SPS/turbo, DIA, EThcD, SIM, FAIMS | `thermo_pwiz_fixtures.rs`, `thermo_public_data.rs` (ignored), `parity/fixtures.toml` | backed, local |
| Thermo Pump Pressure, CAD, PDA (round 2) | `thermo_public_data.rs` `msv000096510_pda_and_cad_match_oracle`, `pxd015669_msx_full_ms1_matches_oracle`, `msv000100659_negative_sim_chromatograms_match_oracle` (ignored), `parity/fixtures.toml` | backed, local (was "not written, warning") |
| Thermo source CID (round 2) | `thermo_pwiz_fixtures.rs` `source_cid_matches_oracle`, `thermo_public_data.rs` `pxd055586_source_cid_matches_oracle` (ignored) | backed, local (was fails closed) |
| Thermo TSQ flat-peak scans fail closed | `adapters/thermo/raw.rs` `flat_peak_scans_fail_closed`, `analyzer_byte_6_only_on_srm_scans`, `v63_needs_the_verified_layout` (unit) | backed (unit tests; TSQ SRM reads are file-tested below) |
| Thermo TSQ SRM reads | `thermo_public_data.rs` `pxd072595_tsq_srm_*`, `pxd020246_tsq_quantum_raw63_srm_matches_oracle` (ignored); robustness `thermo_raw_srm_tsq_altis`, `thermo_raw_srm_tsq_quantum`, `thermo_raw_pda_and_cad` | backed, local |
| Thermo SRM/neutral loss/RAW 65 fail closed | code only (`adapters/thermo/raw.rs`, `filter.rs`) | **fixed**: column names the checks (was "none") |
| Bruker ddaPASEF Pro 2/HT/Ultra/SCP | `bruker_public_slices.rs` (committed), `bruker_reference.rs`, parity `local-bruker-ht-ddapasef` | backed; HT fixture added to the row |
| Bruker prm-PASEF, diaPASEF, TSF | `bruker_reference.rs`, `bruker_public_slices.rs`, matrix | backed, local |
| Bruker `--passEntireDiaPasefFrame`, schema > 3 fail closed | was "none" | **fixed**; round 2 (2026-12-20): whole diaPASEF frames read (Synchro-PASEF fixture), schema 4 refused as the SDK refuses it (`schema_4_fails_as_the_sdk_does`) |
| Bruker BAF apex, Q-TOF, maXis negative, maXis 4G, micrOTOF-Q II, solariX | `bruker_baf_reference.rs`, `bruker_baf_public_data.rs` (seven public fixtures) | backed, local |
| Bruker BAF other writers, polarities, packed markers, data-less spectra fail closed | unit tests `polarities_follow_their_fixtures`, `packed_markers_follow_their_fixtures`, `empty_spectra_follow_their_fixture` in `adapters/bruker_baf/baf.rs`; writer gate code only | backed for the three gates, code only for the writer gate |
| Bruker YEP/FID/U2 | `bruker_baf_reference.rs`, unit tests in `adapters/bruker_baf/mod.rs` | backed |
| Waters "public Xevo G2-S / G2-XS layouts", "PXD084819 1899 spectra" | unit tests on layout constants; one manual comparison | **overstated, fixed**: split into its own row saying "matched once by hand, no full-file test" |
| Waters HDMSe/HDDDA/SONAR/combine, ddaProcessing | `waters_reference.rs` | backed, local |
| Waters SIR, lockmassRefiner fail closed | `lockmass_refiner/tests.rs`; SIR code only | **fixed**: column |
| SCIEX MRM, sMRM, SWATH, DDA | `sciex_reference.rs`, `sciex_scheduled_mrm.rs`, `sciex_swath.rs`, `sciex_dda.rs` | backed, local |
| SCIEX other modes fail closed | only `--srmAsSpectra` on sMRM is tested | **fixed**: column says "other modes: untested" |
| Agilent QQQ, TOF, Q-TOF | `agilent_reference.rs`, `agilent_public_data.rs`, `agilent_qtof.rs` | backed, local |
| Agilent ion mobility "unsupported" | test asserts an error naming ion mobility | **fixed**: "fails closed" |
| Agilent zero-intensity one-point MRM with `--srmAsSpectra` | `agilent_reference.rs` `zero_intensity_mrm_spectrum_has_no_lowest_observed_mz` | **read** since 2026-12-24 (`zero_intensity_mrm_spectrum_has_no_lowest_observed_mz`) |
| Shimadzu MS1, DDA, single quadrupole | `shimadzu_reference.rs`, `shimadzu_dda.rs`, `shimadzu_round2.rs` | backed, local (single quadrupole and MTBLS14820 DDA added 2026-12-20) |
| Shimadzu IT-TOF/GC-MS/QQQ/PDA fail closed | QQQ tested; others share the no-`QTFL RawData`, no-`Mass Raw Data` check (single quadrupole is read since 2026-12-20) | **fixed**: column says so |
| DIFFERENCES "no vendor centroider for any format" | Agilent and Shimadzu adapters have oracle-tested `spectrum_centroided` | **superseded** (2026-12-21): `peakPicking vendor` returns stored centroids (F1) |
| DIFFERENCES mz5/mzMLb row | mz5 check is in the writer, mzMLb integer check in the reader | **fixed** wording |
| README fuzz targets | four targets exist | **fixed** |

## 3. Every vendor mode equals pwiz or fails closed

The msconvert command line passes eight reader options (`crates/app/src/cli/parse.rs`):
simAsSpectra, srmAsSpectra, combineIonMobilitySpectra, ddaProcessing, ignoreCalibrationScans,
acceptZeroLengthSpectra, ignoreMissingZeroSamples, ignoreUnknownInstrumentError. "local" = the
oracle test skips without its fixture.

| adapter | matches pwiz (oracle test) | fails closed (check, test) |
|---|---|---|
| thermo | FT/IT DDA, ETD, EThcD/ETciD, SPS-MS3, turbo, wideband (`pxd022452_wideband_matches_oracle`, `r d w`: `pxd029089_wideband_rapid_matches_oracle`), SIM (negative: `msv000100659_negative_sim_chromatograms_match_oracle`), `--simAsSpectra`, FAIMS (with `sa`: `pxd067389_faims_ethcd_matches_oracle`; with `r`: `pxd081612_faims_rapid_ion_trap_matches_oracle`; with `t`: `msv000098360_faims_turbo_and_rapid_match_oracle`), TSQ SRM chromatograms and `--srmAsSpectra` (`pxd072595_tsq_srm_chromatograms_match_oracle`, `pxd072595_tsq_srm_as_spectra_match_oracle`, `pxd020246_tsq_quantum_raw63_srm_matches_oracle`), source CID (`source_cid_matches_oracle`, `pxd055586_source_cid_matches_oracle`), msx full MS1 and pump pressure (`pxd015669_msx_full_ms1_matches_oracle`), PDA, CAD and lock mass (`msv000096510_pda_and_cad_match_oracle`) (`thermo_pwiz_fixtures.rs`, `thermo_public_data.rs`, ignored); DIA (parity, local) | non-SRM TSQ flat-peak scans (`raw.rs` `flat_peak_scans_fail_closed`), analyzer code 6 off SRM (`analyzer_byte_6_only_on_srm_scans`), format 63 outside the verified layout (`v63_needs_the_verified_layout`); SRM on unverified instruments, writer versions or negative polarity, SRM without Q3 ranges, CRM/Q1/Q3, neutral loss/gain/parent, unknown codes (`spectrum_list.rs`, `raw.rs`, `chromatogram_list.rs`, no test); wideband together with `t`, `cv=` or `sa`, FAIMS with `sid=` (`filter.rs`, no test); `sid=` with `r`, `w` or `sa`, `lock` on any scan but full MS1 (`filter.rs` `unverified_sid_and_lock_combinations_fail_closed`); UV-labelled or flagged analog controllers, controller type 1, PDA packets unlike the verified one (`chromatogram_list.rs`, `raw.rs`, rawbridge-thermo `controller_data.rs`, no test); unknown instrument without `--ignoreUnknownInstrumentError` (`mod.rs`) |
| bruker (TDF/TSF) | ddaPASEF per scan and combined (`bruker_public_slices.rs`, committed); diaPASEF, prm, TSF, MALDI (`bruker_reference.rs`, local) | round 2 (2026-12-20): Synchro-PASEF and prm-PASEF (committed slices), sortAndJitter (pwiz `-combineIMS` refs), overlaps and missing isolation rows (edited slices, local); schema > 3 and unknown MsMsType still fail closed, as the SDK does |
| bruker_baf | apex FT-ICR, Q-TOF DDA, maXis negative, maXis 4G, micrOTOF-Q II, solariX (`bruker_baf_reference.rs`, `bruker_baf_public_data.rs`, local) | preferOnlyMsLevel, globalChromatogramsAreMs1Only (`unverified_config_fails_closed`); YEP/FID/U2 (`yep_and_fid_fail_closed`); polarity, packed marker and data-less spectrum per writer (`baf.rs` unit tests); other writers, MS3, ETD (code only) |
| waters | MSe, DDA, MRM, SONAR, HDMSe/HDDDA, `--combineIonMobilitySpectra`, `--ddaProcessing` (also on HDDDA: `dda_processing_on_ion_mobility_dda`), `--srmAsSpectra` (`srm_as_spectra`), negative-ion SIR and MS2 code 11 (public MTBLS209 QC10: `public_xevo_tq_sir_mrm_ms2_pda`), analog/PDA (`waters_reference.rs`, local) | ddaProcessing on SONAR/HDMSe/MSe (pwiz fails too), reportSonarBins (`unsupported_modes_fail_closed`); SIR with more than one channel (`sir_function_with_several_channels_fails_closed`, a QC10 copy with two channels in function 1); positive-ion SIR and MS2 code 11 (`mod.rs`, no test); MRM functions with more than 32 transitions (`raw.rs`, no test); unverified function type codes (`detail.rs` unit test); lockmassRefiner m/z (`lockmass_refiner/tests.rs`). No longer refused since 2026-12-20: peakPicking on drift-bin profile spectra (F2), ignoreCalibrationScans with a lock mass function (F3) |
| sciex | MRM, `--srmAsSpectra`, sMRM, SWATH, DDA, pressure/flow (`sciex_*.rs`) | `.wiff2` (`wiff2_cases_fail_closed`); srmAsSpectra on sMRM (`sciex_scheduled_mrm.rs`); SIM/Q1/Q3/EMS/EPI, negative MRM, polarity switching, DynaMRM, option combinations (`wiff.rs`, `mod.rs`, no test) |
| agilent | QQQ, `--srmAsSpectra`, TOF/Q-TOF, DAD/VWD/pumps (`agilent_*.rs`, local) | SIM (`sim_fails_closed`), ion mobility (`ion_mobility_fails_closed`), zero-intensity MRM (`zero_intensity_mrm_spectrum_has_no_lowest_observed_mz`); all-ions, mixed ion modes, unknown devices (`data.rs`, no test) |
| shimadzu | LCMS-9030 MS1, DDA; LCMS-2020 single quadrupole (`shimadzu_reference.rs`, `shimadzu_dda.rs`, `shimadzu_round2.rs`, local) | SRM / triple quad, MS level > 2 (`srm_fails_closed`), globalChromatogramsAreMs1Only TIC |

Findings (read without an oracle and without an error), most severe first:

| # | finding | status |
|---|---|---|
| F1 | `peakPicking vendor`, `true` and bare `peakPicking` run the local maximum picker on every vendor's profile data; output differs from pwiz's vendor centroids (Thermo FT most of all). Only `vendor` warns. The adapters' vendor-centroid refusals and their `*_vendor_centroiding_fails_closed` tests now cover code the CLI never calls. | **decided** (2026-12-21): `peakPicking vendor` returns the stored centroids (Thermo FT, Bruker TDF/TSF, Shimadzu Q-TOF, Agilent TOF/Q-TOF); `true` and bare keep the open picker (DIFFERENCES "Vendor peak picking") |
| F2 | Waters drift-bin profile spectra: the peak picking refusal lived in `spectrum_centroided`, unreachable since F1's change, so `peakPicking` on HDMSe/HDDDA/SONAR wrote output unlike pwiz's (99 of 400 spectra on HDDDA_Short_noLM) with no message | **documented difference** (2026-12-20, one open picker for every vendor, no vendor picking): the readiness pass made it fail closed (`SpectrumList::open_peak_picking_refusal`); that refusal, its hook and the library opt-in `ReaderConfig::allow_unverified_open_peak_picking` are removed. `peakPicking` (any form) runs the open local maximum picker on drift-bin and SONAR-block profile spectra; picked peaks differ from pwiz on some spectra (HDDDA_Short_noLM 99 of 400, HDMSe 150 of 400), documented in reader-waters.md. Test: `waters_reference.rs` `open_peak_picking_runs_on_drift_bins` |
| F3 | Waters `--ignoreCalibrationScans` with a lock mass function: no usable oracle (pwiz's one reference, HDDDA_Short_noLM, is CWT-picked drift-bin data, which fails closed) | **fixed** (2026-12-20): read; the lock mass function's spectra are dropped and nothing else, equal to pwiz 3.0.26121 on public PXD026505 (MSe) and PXD084819 (DDA, also with `--ddaProcessing`), 0 differences (compared once by hand). Test: `waters_reference.rs` `ignore_calibration_scans_drops_the_lock_mass_function` (MSe_Short, HDDDA_Short_noLM) |
| F4 | Thermo wideband scans read with a filter string missing `w` | **fixed**: fails closed in the readiness pass, then read since `rb/raw-fixes`: filter.rs writes `w` after `d` as pwiz does on PXD022452 (tier A; `pxd022452_wideband_matches_oracle`, `wideband_scans_read`); `w` with `t`, `cv=` or `sa` still fails closed (`r d w` read since round 2, PXD029089). `lock` is read since round 2 (preamble byte 42, MSV000096510). Enhanced `E` and ultra `u` have no known preamble byte: unchecked, open |
| F5 | Thermo non-MS controllers (pump pressure, UV, PDA): chromatograms dropped with a warning (parity: chromatogram count differs on qehf-dda and lumos-dda) | **fixed** in round 2 (`rb/thermo-round2`): pump pressure, CAD and PDA read and match pwiz (qehf-dda, lumos-dda tier A; `msv000096510_pda_and_cad_match_oracle`); UV-labelled channels and controller type 1 fail closed |
| F6 | Shimadzu DDA and single-quadrupole files: TIC dropped with a warning | documented; **Ty decides** (same pattern as F5) |
| F7 | Vendor oracle tests skip silently without fixtures; the parity matrix (2026-12-16) predates the 2026-12-19 vendor-picking change | **done**: `RAWBRIDGE_REQUIRE_FIXTURES=1` (item 3 below); matrix re-run, see item 3 |
| F8 | Refusals without a test: Thermo SRM family, SCIEX SIM/negative/polarity switching, Agilent all-ions/devices, BAF other writers | open: needs mock lists or fixtures |
| F9 | Bruker: a `PasefFrameMsMsInfo` row naming a precursor missing from `Precursors` becomes isolation m/z with intensity 0, charge 0; NULL `IsolationWidth`/`PrecursorCharge` in `FrameMsMsInfo` become 0 (`tims.rs`). pwiz behaviour unverified | open (low): a fail-closed check needs a new synthetic TDF fixture |
| F10 | Waters MS1-only TIC: a missing Collision Energy stat counts the function as MS1 (`chromatogram_list.rs`; library settings only) | open (low) |

## Only Ty can decide

1. ~~F1: what `peakPicking vendor` does on vendor input~~ decided 2026-12-21: stored centroids where
   the file has them, the open picker with a warning elsewhere.
2. F5/F6: keep dropping Thermo non-MS controller chromatograms and the Shimadzu DDA TIC with a
   warning, or fail closed unless an opt-in is given (failing closed would refuse common QE HF
   and Lumos files).
3. ~~F7: make the vendor oracle tests fail when a fixture is missing under an env var (e.g.
   `RAWBRIDGE_REQUIRE_FIXTURES=1`) in the local gate, and re-run the vendor and peak picking
   parity matrix after the 2026-12-19 change.~~ **Done.** With `RAWBRIDGE_REQUIRE_FIXTURES=1`
   (anything but empty or `0`) every skip-on-missing-fixture path in the vendor oracle and
   real-data tests panics and names the missing path or variable, instead of printing
   `skipped: ...` and passing. The helper is `tests/support/require_fixtures.rs`, included by
   path from each crate's integration tests (the `tests/` directories are not published); the
   one unit test that reads a fixture (`adapters/bruker/tims.rs`) checks the variable inline.
   The local gate script sets it; CI does not. `#[ignore]` tests are unchanged: they run only
   with `--ignored` and already panic when their data or variable is missing. The Bruker
   `SAGE_PLUS_PWIZ_BRUKER` / `SAGE_PLUS_TSF_URINE` tests now fall back to the pwiz checkout and
   fixture cache under `~/.cache/msconvert-rs` when the variable is unset; the miniTDF test still
   needs `SAGE_PLUS_MINITDF_ZENODO` (Zenodo 10908040), which the local gate sets. The parity matrix
   was re-run after the 2026-12-19 change (`docs/differences/matrix-cells.md`).
4. ~~The Waters drift-bin refusal (F2) refuses the whole file whenever any profile drift-bin
   function exists.~~ **No longer applies** (2026-12-20): nothing is refused; the open picker runs
   on every spectrum and the difference from pwiz is documented.
5. ~~Library behaviour: should the `rawbridge` library fail closed on Waters drift-bin picking
   too?~~ **No longer applies**: the library and the msconvert command line both run the open
   picker; the opt-in is removed and the library's read report still notes the difference.
