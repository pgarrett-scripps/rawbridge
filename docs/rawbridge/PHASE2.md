# rawbridge consolidation, phase 2: one workspace

Branch `consolidate`, 2026-12-17. Phase 1 (`IMPORT.md`) imported seven reader repos with history
under `vendor-import/`. Phase 2 moved them into the root workspace as `rawbridge-*` crates,
deduplicated the OpenReadout core, and pointed msconvert's reader adapters at the new crates.
`vendor-import/` is gone; every move was a `git mv`, so `git log --follow` reaches the source
repos' history (for example `crates/rawbridge-thermo/src/lib.rs`, `crates/rawbridge-core/src/model.rs`).
origin/main (PRs #6 EThcD and #7 README) was merged first.

## Crates

All are version 0.1.0, `publish = false`, never published.

| Crate | From | Licence (unchanged) | Licence files in crate dir |
|---|---|---|---|
| rawbridge-core | the four vendored openreadout-core 0.5.0 copies (new crate) | MIT OR Apache-2.0 | LICENSE-MIT, LICENSE-APACHE, NOTICE (OpenReadout attribution) |
| rawbridge-thermo | sage-plus-raw | Apache-2.0 | LICENSE, NOTICE, ATTRIBUTION.md |
| rawbridge-bruker | new facade: features `tdf`, `baf` (default both), `minitdf` | MIT OR Apache-2.0 | LICENSE-MIT, LICENSE-APACHE |
| rawbridge-bruker-tdf | sage-plus-tdf | Apache-2.0 AND MIT | LICENSE, LICENSE-APACHE, LICENSE-MIT-SAGE, LICENSE-MIT-TDFPY, NOTICE.md |
| rawbridge-bruker-baf | sage-plus-baf | MIT OR Apache-2.0 | LICENSE-MIT, LICENSE-APACHE, NOTICE |
| rawbridge-waters | sage-plus-waters | MIT OR Apache-2.0 | LICENSE-MIT, LICENSE-APACHE, NOTICE, ATTRIBUTION.md |
| rawbridge-sciex | sage-plus-sciex | MIT OR Apache-2.0 | LICENSE-MIT, LICENSE-APACHE, NOTICE |
| rawbridge-agilent | sage-plus-agilent | MIT OR Apache-2.0 | LICENSE-MIT, LICENSE-APACHE, NOTICE, ATTRIBUTION.md |
| rawbridge-shimadzu | sage-plus-shimadzu | Apache-2.0 | LICENSE, NOTICE |

**Why Bruker is three crates, not one.** TDF and BAF carry different licences
(`Apache-2.0 AND MIT` vs `MIT OR Apache-2.0`), and a crate has one `license` field: one merged
crate could not keep both "exactly as today". Merging would also have meant rewriting every
`crate::` path in both decoders into submodules. So `rawbridge-bruker` is the one crate users
depend on, with features `tdf` and `baf` that re-export `rawbridge-bruker-tdf` (`rawbridge_bruker::tdf`)
and `rawbridge-bruker-baf` (`rawbridge_bruker::baf`); a BAF-only build does not compile the TDF SQLite reader.

Superseded on branch `rb/bruker-merge`: the two decoders are now modules of rawbridge-bruker itself
(`src/tdf/`, `src/baf/`, the `crate::` paths rewritten), with package licence `Apache-2.0 AND MIT`,
which the BAF code's `MIT OR Apache-2.0` satisfies. The public paths `rawbridge_bruker::tdf::*` and
`rawbridge_bruker::baf::*` did not change.

Library names changed with the crates (`sage_plus_raw` -> `rawbridge_thermo`, and so on); every
`.rs` file, test and fuzz target was updated. The two cargo-fuzz projects
(`crates/rawbridge-thermo/fuzz`, `crates/rawbridge-bruker-tdf/fuzz`) stay standalone and are
excluded from the workspace.

## What moved where

- `vendor-import/sage-plus-raw/crates/sage-plus-raw` -> `crates/rawbridge-thermo`; the repo-level
  files (README, CHANGELOG, ATTRIBUTION.md, CORPUS.md, benchmarks/, scripts/, ...) moved into the
  same directory. Same pattern for waters, agilent and baf.
- `vendor-import/sage-plus-{tdf,sciex,shimadzu}` (single-package repos) -> `crates/rawbridge-{bruker-tdf,sciex,shimadzu}`.
- Waters' `src/openreadout_core/` -> `crates/rawbridge-core/src/` (`mod.rs` -> `lib.rs`); `cfb.rs`
  and `transitions.rs` from the SCIEX copy and `xmljson.rs` from the Agilent copy moved in beside it.
- The forks keep their old module paths as re-exports (`rawbridge_waters::openreadout_core`,
  `rawbridge_sciex::openreadout_core`, `rawbridge_agilent::core` = `rawbridge_core`); internal
  code calls `rawbridge_core::` directly.
- `rawbridge-bruker-baf/src/common/` keeps only `model.rs` (its trimmed `FileInfo`), `zlib.rs` and
  re-exports; `bytes`, `error`, `source`, `provenance` and the other model types come from
  rawbridge-core.

## Core dedupe: differences resolved

The four copies were diffed after rewriting `crate::openreadout_core::` / `crate::core::` /
`crate::common::` / `super::` to `crate::` and running rustfmt on both sides.

| Copy | Modules | Result after normalising |
|---|---|---|
| Waters | 23 (`acquisition_mode` .. `vocab`) | reference |
| SCIEX | Waters' 23 + `cfb`, `transitions` | identical, file for file; only `mod.rs` doc header and module list differ |
| Agilent | Waters' 23 + `transitions`, `xmljson` | identical, file for file (the raw diff was paths and rustfmt line wrapping only) |
| BAF | `bytes`, `error`, `source`, `provenance`, trimmed `model`, own `zlib` | `bytes`, `source` identical; see below |

All four say openreadout-core 0.5.0 (tag v0.5.0, f529b57), so there was no "newest" to choose:
rawbridge-core is the union (Waters' 23 modules + `cfb` + `transitions` + `xmljson`), with the
re-exports of `mod.rs`, which were identical in all three full copies. The BAF differences, each
resolved in favour of the shared core:

1. `error.rs`: the core's `hint()` has one more branch (output-is-input hint) and one more test
   assertion; BAF had dropped them. BAF now uses the core's (a superset; BAF never produces that error).
2. `provenance.rs`: the core derives `JsonSchema` on `Confidence` and `Source`; BAF did not. Now derived.
3. `model.rs` `CheckReport`: the core's has two extra `Option` fields (`acquisition`, `assurance`),
   `None` and skipped in JSON for BAF, so BAF output is unchanged.
4. `model.rs` `FileInfo`: kept BAF-local. The core's `FileInfo` has `format: FormatDescriptor` and
   required `images`/`plane_count`; BAF's public API returns the trimmed shape with `format: String`.
   Switching would change BAF's public type for no gain. Every other model type BAF uses
   (`InstrumentInfo`, `LsEntry`, `Severity`, `Finding`, `SpectraInfo`, `Spectrum`, `SpectrumView`)
   was field-for-field identical and now comes from the core.
5. `zlib.rs` stays in BAF (14 lines over flate2; no other reader uses it, so the core does not take
   a flate2 dependency).

The brief's "codecs, jpegxr" are not in any of the four copies (the forks dropped them upstream of
this branch), so there was nothing to dedupe there.

## msconvert reader adapters

`crates/reader-*` now depend on the path crates; `openreadout-waters`, `-sciex`, `-agilent-ms`,
`-bruker-tims`, `openreadout-core` (all =0.4.0), `sage-plus-raw` 0.3.0, `sage-plus-tdf` 0.3.0 and
reader-shimadzu's direct `cfb` dependency are gone from the root lockfile.

The pre-check adapter work (local branch `clone/fork-precheck`, 52a0e73 and 3c46f75) applied cleanly
and was reused: waters raw points and `_CHROMS.INF` from the fork (-77 lines of our parser), BAF
string table and scan window from the decoder (-84), SCIEX transitions and sample start from
`SciexDataset` (our `SampleTable` reader gone; +start-time `.000` fix), Agilent import rename.
reader-shimadzu's own 942-line copy of the `.lcd` decoder (`src/lcd.rs`) is deleted; it now uses
rawbridge-shimadzu, whose `lcd` module is a superset (adds `correction`, `precursor_mz`, DDA
MS levels). Adapter sources: +250 / -310 lines, plus the 942-line `lcd.rs`.

## Tests

`cargo test -p <crate>` (ajs 4504) and `cargo test --workspace` (ajs 4505). Core tests now run once,
in rawbridge-core, instead of once per fork: each fork's baseline = its own tests + the core tests its
copy carried.

| Crate | Passed / failed / ignored | Phase 1 baseline | Reconciliation |
|---|---|---|---|
| rawbridge-thermo | 229 / 0 / 20 | 229 / 0 / 20 | equal |
| rawbridge-bruker-tdf | 68 / 0 / 0 | 68 | equal |
| rawbridge-bruker-baf | 12 / 0 / 2 | 23 / 0 / 2 | + 10 core unit tests + 1 core doctest (`source`) now in rawbridge-core |
| rawbridge-bruker (facade) | 0 | | tdf + baf = 80 + 11 in core = 91 = 68 + 23 |
| rawbridge-waters | 20 / 0 / 2 | 109 / 0 / 2 | + 87 core unit + 2 core doctests |
| rawbridge-sciex | 15 / 0 / 3 | 105 / 0 / 3 | + 89 core unit + 1 core doctest |
| rawbridge-agilent | 17 / 0 / 3 | 107 / 0 / 3 | + 89 core unit + 1 core doctest |
| rawbridge-shimadzu | 6 / 0 / 6 | 6 / 0 / 6 | equal |
| rawbridge-core | 92 / 0 / 0 | (new) | 90 unit (union of the copies' tests) + 2 doctests |
| msconvert crates | 641 / 0 / 4 | 645 / 0 / 4 | + 2 from merged main, - 1 net from the pre-check adapter changes (BAF `string_table_keeps_slots_after_an_empty_string` gone with our string-table parser; SCIEX `start_time_stamps` replaced by `start_time_stamp_drops_the_offset`), - 5 `lcd.rs` tests that live on, by name, in rawbridge-shimadzu |
| whole workspace | 1100 / 0 / 40 | | |

No test was lost: every test of every source repo runs in exactly one crate.

## Gates

- `cargo clippy --workspace --all-targets -- -D warnings`: clean on stable and on 1.97.1. 1.97.1
  needed three lint allows in the OpenReadout-derived crates: `unknown_lints` (their
  `assert_is_empty` allow is newer than 1.97.1), `float_cmp` and `duration_suboptimal_units`
  (fired by 1.97.1 on upstream test code; later clippy does not).
- `cargo deny check`: advisories, bans, licenses, sources ok. A root `deny.toml` replaces the seven
  per-crate ones (union of licence allow-lists: Apache-2.0, Apache-2.0 WITH LLVM-exception, MIT,
  BSD-2/3-Clause, BSL-1.0, CC0-1.0, ISC, Unicode-3.0, Unlicense, Zlib; `yanked = "deny"`; the one shared
  advisory ignore, RUSTSEC-2026-0543 chrono unmaintained, also in `.cargo/audit.toml`; hdf5-metno-src
  clarified as BSD-3-Clause). Every workspace crate is now `publish = false`, which also lets
  cargo-deny accept the path dependencies.
- `cargo audit --deny warnings`: clean.

## Parity

Full matrix, all fixtures and cells: `parity/parity run --candidate <release msconvert at d314835>
--fixtures '*' --cells '*' --out ~/.cache/msconvert-rs/e2e-rb2` (18 ajs chunks, oracle fully cached),
compared per cell with `~/.cache/msconvert-rs/e2e-tdf03/merged-matrix.json`.

- 1084 of 1084 cells present; **0 tier changes** (A 48, B 835, C 42, E 106, UB 12, fail 41, as before).
- 4 cells changed candidate exit code without changing tier: `pwiz-waters-hdmse-short::peakPicking-vendor*`
  stay `fail` but now exit 1 instead of writing output. That is the Waters vendor-centroiding fail-closed
  gate (ddb9c58), which is newer than the baseline binary; the fork pre-check saw the same four cells.

## Dropped

- Per-repo `Cargo.toml` workspaces, `Cargo.lock`s, `rust-toolchain.toml` (tdf, sciex) and `.github/`
  folders (CI, release and issue templates): the root workspace, lockfile and CI replace them.
- Per-crate `deny.toml` (merged into the root one).
- Per-repo `[profile.*]` settings (agilent/sciex `opt-level = 2` for dependencies, shimadzu
  `opt-level = 1`, tdf `debug = 0`): profiles only apply at the workspace root.
- Crate `include`, `repository`, `documentation`, `keywords` metadata pointing at the old sage-plus
  repos (no publish).
- Identical duplicate licence files where a repo had them both at repo and crate level. Agilent's
  repo-level README differed from its crate README and is kept as `WORKSPACE-README.md`.
- Nothing else; no source file was dropped except the duplicated core copies and reader-shimadzu's
  `lcd.rs`.
