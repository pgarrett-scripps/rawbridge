# CLAUDE.md

Notes for an agent here. `CONTRIBUTING.md` stays authoritative; this holds what the code does not show.

This crate merged rawbridge-bruker-tdf (module `tdf`, `src/tdf/`, feature `tdf`) and
rawbridge-bruker-baf (module `baf`, `src/baf/`, feature `baf`). The sections below up to
"BAF module" are the TDF crate's notes, with paths relative to `src/tdf/` and
`tests/fixtures/tdf/`; the BAF crate's notes follow. `src/lib.rs` holds format detection
(`detect`, `open`).

## What the crate is, and is not

A read-only reader for completed Bruker TDF and TSF `.d` acquisitions and ProteoScape
miniTDF spectra: frames, calibration, metadata and typed tables, pure Rust, `#![forbid(unsafe_code)]`.

Everything downstream of reading belongs to [Sage
Plus](https://github.com/pgarrett-scripps/sage-plus): summing, smoothing, centroiding, window
splitting, spectrum synthesis, writing acquisition files, the Bruker SDK, native C SQLite or
Zstandard. A task asking for one of those is in the wrong repository. Default features stay
pure Rust; only the optional `minitdf` feature pulls in C code, via `parquet`.

## The public API is load-bearing

Sage Plus depends on this crate from crates.io, not from this directory, so a change here
is invisible to it until a release is published. Adding an item is cheap. Renaming or
removing one, or changing a signature, breaks Sage Plus's build and needs Ty's approval
first. Prefer additive changes, and say in the commit message what a caller must do.

## Layout

`src/` is flat, one concern per file, and the layering is the repository's main invariant:

- `database.rs` reads `analysis.tdf` through `sqlite.rs` (pages, b-trees, records) and
  `sql_ddl.rs` (column lists of `CREATE TABLE`), read-only, and enforces
  `MetadataLimits`, `schema.rs` interprets columns, `tables.rs` exposes typed rows. Keep
  that order: no SQL above `database.rs`, no column names above `schema.rs`.
- `reader.rs` (`TdfReader`), `tsf.rs` (`TsfReader`) and `minitdf.rs` (`MiniTdfReader`) are
  the three public readers, over `compression.rs` (Zstandard and LZF), `mass.rs` and
  `mobility.rs` (calibration), and `error.rs`.
- `Limits` bounds every allocation a file can ask for. A new parser reads through it and
  reports an exceeded bound as `ErrorKind::ResourceLimit`, malformed bytes as
  `ErrorKind::CorruptData`.

## Before you commit

`scripts/local-gate.sh` runs every CI check that can run on one Linux machine and
prints which of the ten CI jobs it covered. Run it, not a hand-written subset: a
subset is how commit a430347 reached CI with a fuzz harness that did not compile,
because the ad-hoc command left the fuzz workspace out. It labels each step with
the CI job it stands for, keeps building in `~/.cache` on the root drive, and
runs every step even after one fails, so one run names everything that is wrong;
`LOCAL_GATE_PASSED` on the last line is the thing to look for.

This machine is shared, so the gate goes through the `ajs` scheduler, never
`exclusive=true` unless the timing will be reported; only `cargo fmt` and a
single-crate `cargo check` run directly.

```sh
ajs submit --cpu 6 --mem 12G --max-runtime 30m --title "sage-plus-tdf local gate" \
  --description "what this gates" --meta est=12m \
  -- bash -lc 'SAGE_PLUS_MINITDF_ZENODO=~/Data/sage-plus-tdf-testdata/minitdf-zenodo-10908040/extracted \
  ~/Repos/sage-plus-tdf/scripts/local-gate.sh'
```

Three CI jobs it cannot finish here, and nothing local replaces them: `test
(macos-latest)` and `test (windows-latest)` need those hosts, and `fuzz-smoke`
runs libFuzzer under a pinned nightly with AddressSanitizer, which this machine
has no cargo-fuzz for. The gate compiles the fuzz workspace instead, which is
what catches a source change the harness cannot follow. A green gate still needs
GitHub CI green before a branch is reported as done.

## Fixtures are evidence

`tests/fixtures/` and the two SDK reference JSONs have their origin, licence and
independently obtained expected values recorded in `NOTICE.md`. They are inputs: do not
regenerate, re-round or edit one to make a test pass. A failing fixture means the code is
wrong, or the expectation was never justified. New malformed-input tests use synthetic
fixtures (`scripts/generate_synthetic_fixtures.py`) or build the bytes in the test, and
private acquisition data is never committed.

## Calibration stays exact

Conversions use recorded source metadata and equations justified in `NOTICE.md`. An
unsupported `ModelType` returns `ErrorKind::Unsupported` (`src/mass.rs:157`), never an
approximation or a silently linear scale. Document model changes in the README.

## Releases and upstream

`RELEASING.md` is the process: pushing a `vX.Y.Z` tag runs `.github/workflows/release.yml`,
which checks the tag against `Cargo.toml`, tests on three platforms, publishes to crates.io
and creates the GitHub release. Nothing is published by hand. `UPSTREAM.md` records the
merge base against MannLabs timsrust and which upstream releases were reviewed, and why each
does or does not apply; add an entry there rather than re-judging a reviewed release.

## Ask Ty first

A version bump in `Cargo.toml`, a dated CHANGELOG heading, a tag, a crates.io publish, a
push to `main`, a force-push, a public API removal or rename, or anything sent upstream. An
`[Unreleased]` CHANGELOG entry and a pushed feature branch need no permission.

## BAF module (`src/baf/`, formerly rawbridge-bruker-baf)

A pure-Rust reader for Bruker BAF acquisitions (`analysis.baf` in a `.d`): no vendor library,
`unsafe_code = "forbid"`, now the module `rawbridge_bruker::baf` (`src/baf/`).
A fork of the `baf` module of [OpenReadout](https://github.com/openreadout/openreadout)
(`openreadout-bruker-tims`, tag v0.5.0, `f529b57`) plus the `openreadout-core` pieces it needs
(`src/baf/common/`). It is meant for [sage-plus](https://github.com/pgarrett-scripps/sage-plus), which
would consume it **from crates.io**: nothing here reaches sage-plus until a release is published,
and every release needs Ty.

### Layout

- `src/baf/baf/`: upstream's decoder (`records`, `spectrum`, `calibration`, `dataset`), kept close to
  upstream so fixes can be compared and cherry-picked. `src/baf/baf/mod.rs` replaces upstream's
  `FormatReader` impl with `BrukerBafReader::{open, open_input, sniff}`.
- `src/baf/common/`: `bytes`, `error`, `source`, `provenance` from `openreadout-core` (only imports
  changed); `model.rs` is upstream's model trimmed to the types BAF fills; `zlib.rs` replaces the
  `openreadout-codecs` dependency.
- Public surface: the re-exports in `src/baf/mod.rs`. `baf::*` parser modules are public but unstable, as
  upstream documents them.

### Upstream

`upstream` is openreadout/openreadout. Its history was rewritten into this layout with
`git filter-repo`, so upstream commits do not apply directly: cherry-pick with the path rename
(`crates/openreadout-bruker-tims/src/baf/` -> `crates/rawbridge-bruker/src/baf/baf/`,
`crates/openreadout-core/src/` -> `crates/rawbridge-bruker/src/baf/common/`) and say so in the message.
Nothing is sent upstream (issues, PRs) without Ty.

### Running things

MSRV is the merged crate's (1.97). `cargo fmt`, `cargo clippy -p rawbridge-bruker` and `cargo check` run
directly; `cargo test` goes through `ajs`. Vendor files are never committed: tests that need one
fetch it pinned by SHA-256 (`scripts/fetch_public_fixtures.py`).
