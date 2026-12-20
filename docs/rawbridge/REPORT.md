# rawbridge consolidation: report

Branch `consolidate`, 2026-12-18. Seven reader repos are now one workspace with one spectra API
and one command line. Nothing is published, tagged or released; every crate is `publish = false`.
Details per phase: [IMPORT.md](IMPORT.md) (P1), [PHASE2.md](PHASE2.md) (P2),
[PHASE3.md](PHASE3.md) (P3).

## Crates

| Crate | What it is | From |
|---|---|---|
| `rawbridge` | Umbrella spectra API: `open`, `open_with`, `detect`, `Run` | new (P3) |
| `rawbridge-cli` | Binary `rawbridge`: `convert` (msconvert 3.0.26121 flags and output), `info` | crates/app, was package `msconvert` (P4) |
| `rawbridge-core` | Shared reader core (bytes, CFB, errors, provenance, model) | four vendored openreadout-core 0.5.0 copies |
| `rawbridge-thermo` | Thermo RAW | sage-plus-raw |
| `rawbridge-bruker` | Bruker TDF, TSF, miniTDF (module `tdf`) and BAF (module `baf`); features `tdf`, `baf`, `minitdf` | sage-plus-tdf and sage-plus-baf, merged on `rb/bruker-merge` |
| `rawbridge-waters` | Waters MassLynx `.raw` | sage-plus-waters |
| `rawbridge-sciex` | SCIEX `.wiff` | sage-plus-sciex |
| `rawbridge-agilent` | Agilent MassHunter `.d` | sage-plus-agilent |
| `rawbridge-shimadzu` | Shimadzu `.lcd` | sage-plus-shimadzu |

The `msc-*` crates (model, writers, filters, readers' msconvert adapters) are the msconvert
implementation and are unchanged in role. Every move was a `git mv`, so `git log --follow`
reaches the source repos' history. Bruker stays three crates because TDF and BAF carry different
licences (PHASE2.md).

## Umbrella API

`rawbridge::open(path)` sniffs the content and returns a `Run` (Send + Sync, all methods `&self`):
`len`, `get(i)`, `get_metadata(i)`, `spectra()`, `par_spectra()` (feature `rayon`),
`settings_used()`, `read_report()`, and `tdf()` for the timsTOF frame API. One error enum, one
serde settings struct per vendor, a feature per vendor.

- Equal to msconvert output per vendor at 1e-6 relative (`crates/rawbridge/tests/equality.rs`).
- Equal to sage-plus-raw / sage-plus-tdf 0.3.0, bit for bit, on every field sage-plus uses
  (`crates/rawbridge/compare-sage-plus/`).
- Thermo defaults keep sage-plus behaviour; `precursors = "msconvert"` with `include_sim = false`
  gives msconvert's output (PHASE3.md lists the measured differences).
- Read loop on a QE HF file: 0.016 s against sage-plus-raw's 0.014 s (one owned `Vec` per spectrum).

## Command line

The default binary is `rawbridge`. A binary named `msconvert` (same code path, byte-identical
output, checked by `crates/app/tests/convert_equals_msconvert.rs`) is built only with the
off-by-default feature `msconvert-bin`; the parity harness builds it that way.

## Fixes made during consolidation

- EThcD when the supplemental HCD reaction shares the precursor m/z (rawbridge-thermo).
- Header-only TDF frames with `NumPeaks = 0` decode to empty scans instead of a Zstandard error
  (rawbridge-bruker-tdf; 88 such frames in AD_MS_036_AS1_S4-G1_1_5550.d).

## Dropped

- Per-repo workspaces, lockfiles, toolchain files, `.github/` folders, `deny.toml`s and
  `[profile.*]` settings (the root ones replace them).
- Crate metadata pointing at the old sage-plus repos (`include`, `repository`, `documentation`,
  `keywords`).
- Duplicated core copies and reader-shimadzu's own `lcd.rs`.
- Git tags of the source repos (they would clash).

No other source file was dropped.

## Checks

Workspace tests 1132 passed, 0 failed, 41 ignored; clippy `-D warnings` (default and
`--all-features`), `cargo fmt --check` and `cargo deny check` clean. Parity matrix after P2:
1084 of 1084 cells, 0 tier changes.

## Not done here

- sage-plus switching to rawbridge (its own gate: identical search output and an exclusive
  search-level timing).
- Publishing to crates.io, versions, tags: needs Ty.
