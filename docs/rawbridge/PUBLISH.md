# Publishing rawbridge to crates.io

Status 2026-12-19 (branch `rb/publish-ready`). Nothing has been published. Versions, tags and
the publish itself are the owner's call.

## What is published

The command line `rawbridge-cli` (binary `rawbridge`), the library `rawbridge`, and every crate
they depend on by path: 33 crates. All were `publish = false`; this branch removes that flag from
all 33, because crates.io cannot take a crate whose normal dependencies are not on crates.io.

Not published: `msc-diff` (still `publish = false`). It is only a dev-dependency of other
crates; `cargo package` drops path-only dev-dependencies, so it does not block anything.
The standalone fuzz and `compare-sage-plus` projects are outside the workspace and not published.

Crates flipped from `publish = false`, and why each is needed:

| crate | needed by |
|---|---|
| rawbridge-cli, rawbridge | the two published entry points |
| msc-cv, msc-model, msc-numcodec, msc-io, msc-filters | rawbridge (feature `msc`) and every msc-* crate |
| msc-cli, msc-convert, msc-text, msc-ms12, msc-mzxml, msc-mzpeak, msc-report | rawbridge-cli |
| msc-mzml, msc-mgf, msc-hdf5fmt | rawbridge (features `mzml`, `mgf`, `mzmlb`) and rawbridge-cli |
| msc-reader-thermo, -bruker, -bruker-baf, -waters, -sciex, -agilent, -shimadzu | rawbridge (vendor features) and rawbridge-cli |
| rawbridge-thermo, rawbridge-bruker, rawbridge-bruker-tdf, rawbridge-bruker-baf | rawbridge, msc-reader-* |
| rawbridge-core, rawbridge-waters, rawbridge-sciex, rawbridge-agilent, rawbridge-shimadzu | msc-reader-* |

## Publish order

Dependencies first. `cargo publish --workspace --exclude msc-diff` (cargo 1.90 or newer) works the
order out itself; done by hand it is:

1. msc-cv, msc-numcodec, rawbridge-core, rawbridge-bruker-tdf, rawbridge-shimadzu, rawbridge-thermo
2. msc-model, rawbridge-agilent, rawbridge-bruker-baf, rawbridge-sciex, rawbridge-waters
3. msc-io, msc-filters, rawbridge-bruker
4. msc-cli, msc-mzml, msc-mgf, msc-text, msc-mzpeak, msc-reader-thermo, msc-reader-bruker,
   msc-reader-bruker-baf, msc-reader-waters, msc-reader-sciex, msc-reader-agilent,
   msc-reader-shimadzu
5. msc-convert, msc-ms12, msc-mzxml, msc-hdf5fmt
6. msc-report, rawbridge
7. rawbridge-cli

## What this branch changed

- `publish = false` removed (33 crates, table above).
- Every path dependency in `[dependencies]` now also carries `version = "0.1.0"`. A version bump
  must update these along with `[workspace.package] version` and the reader crates' own
  `version` lines. Dev-dependencies stay path-only on purpose (cargo strips them when packaging).
- `repository = "https://github.com/pgarrett-scripps/rawbridge"` (workspace and reader crates),
  keywords and categories on every published crate, descriptions on the msc-* crates that had none.
- READMEs: new short `README.md` in each msc-* crate and in `crates/app` (rawbridge-cli),
  saying the msc-* crates are internal and pointing to `rawbridge` / `rawbridge-cli`. The
  `rawbridge` and reader crates keep their existing READMEs.
- Licence files: the Apache-2.0 workspace crates (msc-*, rawbridge, rawbridge-cli) get `LICENSE`
  and `NOTICE` as symlinks to the root files; `cargo package` follows them, so each `.crate`
  carries the Apache-2.0 text and the pwiz NOTICE. The reader crates already ship their own
  licence and NOTICE files. On Windows checkouts without symlink support these are small text
  files; only the Linux packaging job reads them.
- `exclude`: `tests/` everywhere (fixtures, oracle outputs), `src/**/testdata/` in msc-*,
  and `fuzz/`, `scripts/`, `benchmarks/`, `CLAUDE.md` in the reader crates. Unit tests inside
  `src/` stay but are `cfg(test)` only. Largest `.crate`: msc-filters 1.1 MB (embedded ETD SVM
  models it needs at run time), then msc-cv 0.37 MB; all far under the 10 MB limit.
- `rawbridge-bruker-baf` `rust-version` 1.88 -> 1.91: it depends on rawbridge-core, which
  requires 1.91, so 1.88 could never build it (found by the MSRV check below).
- CI: new `package` job, `cargo package --locked --workspace --exclude msc-diff --no-verify`
  (no compilation, under a minute). CI already builds and tests on Linux, macOS and Windows plus
  Rust 1.97.1 on Linux.

## Checks run

- `cargo package --list` for all 33 crates: no fixtures, no files over 3 MB (msc-cv's generated
  CV table, `src/generated.rs`, is the largest source file).
- `cargo package --workspace --exclude msc-diff --no-verify`: all 33 `.crate` files built.
- `cargo publish --dry-run --locked --workspace --exclude msc-diff` (cargo 1.100.1, which packages
  the workspace into a local overlay registry, so crates whose dependencies are not yet on
  crates.io are still fully verified): all 33 crates packaged, built from
  their `.crate` files and reached "aborting upload due to dry run"; exit 0, about 13 minutes
  on 4 cores. One warning: msc-convert has an unused dependency on msc-filters (cargo's
  `unused_dependencies` lint); harmless, worth removing or moving to dev-dependencies later.
- MSRV (`cargo +X check --locked -p crate` with the workspace lockfile): rawbridge-thermo 1.85,
  rawbridge-shimadzu 1.88, rawbridge-core / -agilent / -sciex / -waters 1.91 pass; rawbridge-bruker-baf
  failed on 1.88 (needs rawbridge-core's 1.91; fixed). The workspace crates declare 1.97 and CI
  tests 1.97.1. rawbridge-bruker and rawbridge-bruker-tdf declare 1.97.

## Name check on crates.io (2026-12-19)

All 34 workspace names are free: rawbridge, rawbridge-cli, rawbridge-core, rawbridge-thermo,
rawbridge-bruker, rawbridge-bruker-tdf, rawbridge-bruker-baf, rawbridge-waters, rawbridge-sciex,
rawbridge-agilent, rawbridge-shimadzu, and every msc-* name (checked against
`https://crates.io/api/v1/crates/<name>`, 404 for each). Nearby names that are taken and
unrelated: `msc` (Smash 4 MotionScript), `msc-rs`, `msc-weather`, `cotton-usb-host-msc` (USB
mass storage). `msconvert` is also free.

## Decisions for the owner

1. **The msc-* prefix.** Publishing 21 crates as `msc-*` claims a short prefix that other
   projects already use for unrelated things (USB mass storage, Smash bytecode, Meteorological
   Service of Canada). Option: rename the packages to `rawbridge-msc-*` before the first publish
   (code can keep `msc_*` lib names with `[lib] name`). Names cannot be taken back after publish.
2. **Licence expressions of ported crates.** msc-filters is `Apache-2.0` but contains an MPL-2.0
   file (demultiplex/nnls.rs), BSD-3-Clause LIBSVM code, Apache-2.0 WITH LLVM-exception
   (msvc_sort.rs) and modified-BSD CSpline input checks; msc-model's lexical.rs follows boost
   (BSL-1.0); msc-cv carries CC-BY-4.0 PSI-MS and UO data. NOTICE covers attribution, but the
   crates.io `license` field could be made exact, e.g. msc-filters
   `Apache-2.0 AND MPL-2.0 AND BSD-3-Clause AND Apache-2.0 WITH LLVM-exception`. Not changed here.
3. **Version and first release.** All crates are 0.1.0. Publishing is permanent (yank only).
   msc-* crates are internal; consider documenting them as unstable (the new READMEs say so).
4. **crates.io new-crate rate limit.** crates.io limits how fast one account can create new
   crates (a small burst, then about one every ten minutes, as of the last documented policy).
   33 new crates may take several hours, or ask crates.io support to raise the limit first.
5. **NOTICE title.** The root NOTICE still opens with "MSConvert RS"; it now ships inside every
   msc-* and rawbridge crate. Rename to rawbridge if wanted.

## Publishing, when decided

```sh
git checkout main && git pull
cargo publish --dry-run --locked --workspace --exclude msc-diff
cargo publish --locked --workspace --exclude msc-diff     # owner only
```

The HDF5 C library builds from source for msc-hdf5fmt, so the publishing machine needs a C
compiler and CMake for the verify step.
