# Publishing rawbridge to crates.io

Status 2026-12-19 (branch `rb/publish-ready`). Nothing has been published. Versions, tags and
the publish itself are the owner's call.

Update (branch `rb/bruker-merge`): rawbridge-bruker-tdf and rawbridge-bruker-baf are merged into
rawbridge-bruker (modules `tdf` and `baf`, features `tdf`, `baf`, `minitdf`), so 31 crates are
published, not 33. The counts and checks below are those of `rb/publish-ready`; the order and the
table above it are current.

## What is published

The command line `rawbridge-cli` (binary `rawbridge`), the library `rawbridge`, and every crate
they depend on by path: 33 crates. All were `publish = false`; this branch removes that flag from
all 33, because crates.io cannot take a crate whose normal dependencies are not on crates.io.

Not published: `rawbridge-msc-diff` (still `publish = false`). It is only a dev-dependency of other
crates; `cargo package` drops path-only dev-dependencies, so it does not block anything.
The standalone fuzz and `compare-sage-plus` projects are outside the workspace and not published.

Crates flipped from `publish = false`, and why each is needed:

| crate | needed by |
|---|---|
| rawbridge-cli, rawbridge | the two published entry points |
| rawbridge-msc-cv, rawbridge-msc-model, rawbridge-msc-numcodec, rawbridge-msc-io, rawbridge-msc-filters | rawbridge (feature `msc`) and every rawbridge-msc-* crate |
| rawbridge-msc-cli, rawbridge-msc-convert, rawbridge-msc-text, rawbridge-msc-ms12, rawbridge-msc-mzxml, rawbridge-msc-mzpeak, rawbridge-msc-report | rawbridge-cli |
| rawbridge-msc-mzml, rawbridge-msc-mgf, rawbridge-msc-hdf5fmt | rawbridge (features `mzml`, `mgf`, `mzmlb`) and rawbridge-cli |
| rawbridge-msc-reader-thermo, -bruker, -bruker-baf, -waters, -sciex, -agilent, -shimadzu | rawbridge (vendor features) and rawbridge-cli |
| rawbridge-thermo, rawbridge-bruker | rawbridge, rawbridge-msc-reader-* |
| rawbridge-core, rawbridge-waters, rawbridge-sciex, rawbridge-agilent, rawbridge-shimadzu | rawbridge-msc-reader-* |

## Publish order

Dependencies first. `cargo publish --workspace --exclude rawbridge-msc-diff` (cargo 1.90 or newer) works the
order out itself; done by hand it is:

1. rawbridge-msc-cv, rawbridge-msc-numcodec, rawbridge-core, rawbridge-shimadzu, rawbridge-thermo
2. rawbridge-msc-model, rawbridge-agilent, rawbridge-bruker, rawbridge-sciex, rawbridge-waters
3. rawbridge-msc-io, rawbridge-msc-filters
4. rawbridge-msc-cli, rawbridge-msc-mzml, rawbridge-msc-mgf, rawbridge-msc-text, rawbridge-msc-mzpeak, rawbridge-msc-reader-thermo, rawbridge-msc-reader-bruker,
   rawbridge-msc-reader-bruker-baf, rawbridge-msc-reader-waters, rawbridge-msc-reader-sciex, rawbridge-msc-reader-agilent,
   rawbridge-msc-reader-shimadzu
5. rawbridge-msc-convert, rawbridge-msc-ms12, rawbridge-msc-mzxml, rawbridge-msc-hdf5fmt
6. rawbridge-msc-report, rawbridge
7. rawbridge-cli

## What this branch changed

- `publish = false` removed (33 crates, table above).
- Every path dependency in `[dependencies]` now also carries `version = "0.1.0"`. A version bump
  must update these along with `[workspace.package] version` and the reader crates' own
  `version` lines. Dev-dependencies stay path-only on purpose (cargo strips them when packaging).
- `repository = "https://github.com/pgarrett-scripps/rawbridge"` (workspace and reader crates),
  keywords and categories on every published crate, descriptions on the rawbridge-msc-* crates that had none.
- READMEs: new short `README.md` in each rawbridge-msc-* crate and in `crates/app` (rawbridge-cli),
  saying the rawbridge-msc-* crates are internal and pointing to `rawbridge` / `rawbridge-cli`. The
  `rawbridge` and reader crates keep their existing READMEs.
- Licence files: the Apache-2.0 workspace crates (rawbridge-msc-*, rawbridge, rawbridge-cli) get `LICENSE`
  and `NOTICE` as symlinks to the root files; `cargo package` follows them, so each `.crate`
  carries the Apache-2.0 text and the pwiz NOTICE. The reader crates already ship their own
  licence and NOTICE files. On Windows checkouts without symlink support these are small text
  files; only the Linux packaging job reads them.
- `exclude`: `tests/` everywhere (fixtures, oracle outputs), `src/**/testdata/` in rawbridge-msc-*,
  and `fuzz/`, `scripts/`, `benchmarks/`, `CLAUDE.md` in the reader crates. Unit tests inside
  `src/` stay but are `cfg(test)` only. Largest `.crate`: rawbridge-msc-filters 1.1 MB (embedded ETD SVM
  models it needs at run time), then rawbridge-msc-cv 0.37 MB; all far under the 10 MB limit.
- `rawbridge-bruker-baf` `rust-version` 1.88 -> 1.91: it depends on rawbridge-core, which
  requires 1.91, so 1.88 could never build it (found by the MSRV check below).
- CI: new `package` job, `cargo package --locked --workspace --exclude rawbridge-msc-diff --no-verify`
  (no compilation, under a minute). CI already builds and tests on Linux, macOS and Windows plus
  Rust 1.97.1 on Linux.

## Checks run

- `cargo package --list` for all 33 crates: no fixtures, no files over 3 MB (rawbridge-msc-cv's generated
  CV table, `src/generated.rs`, is the largest source file).
- `cargo package --workspace --exclude rawbridge-msc-diff --no-verify`: all 33 `.crate` files built.
- `cargo publish --dry-run --locked --workspace --exclude rawbridge-msc-diff` (cargo 1.100.1, which packages
  the workspace into a local overlay registry, so crates whose dependencies are not yet on
  crates.io are still fully verified): all 33 crates packaged, built from
  their `.crate` files and reached "aborting upload due to dry run"; exit 0, about 13 minutes
  on 4 cores. One warning: rawbridge-msc-convert has an unused dependency on rawbridge-msc-filters (cargo's
  `unused_dependencies` lint); harmless, worth removing or moving to dev-dependencies later.
- MSRV (`cargo +X check --locked -p crate` with the workspace lockfile): rawbridge-thermo 1.85,
  rawbridge-shimadzu 1.88, rawbridge-core / -agilent / -sciex / -waters 1.91 pass; rawbridge-bruker-baf
  failed on 1.88 (needs rawbridge-core's 1.91; fixed). The workspace crates declare 1.97 and CI
  tests 1.97.1. rawbridge-bruker and rawbridge-bruker-tdf declare 1.97.

## Name check on crates.io (2026-12-19)

All 34 workspace names are free: rawbridge, rawbridge-cli, rawbridge-core, rawbridge-thermo,
rawbridge-bruker, rawbridge-bruker-tdf, rawbridge-bruker-baf, rawbridge-waters, rawbridge-sciex,
rawbridge-agilent, rawbridge-shimadzu, and every rawbridge-msc-* name (checked against
`https://crates.io/api/v1/crates/<name>`, 404 for each; `cargo search rawbridge-msc` finds nothing).
Nearby names that are taken and unrelated: `msc` (Smash 4 MotionScript), `msc-rs`, `msc-weather`,
`cotton-usb-host-msc` (USB mass storage).

## Package rename (branch `rb/rename`)

The 22 former `msc-*` packages are now `rawbridge-msc-*` (msc-model -> rawbridge-msc-model, and so on;
msc-diff -> rawbridge-msc-diff, still `publish = false`). Only manifests changed: each renamed crate sets
`[lib] name = "msc_<name>"`, and every dependent keeps its old key with `package =`, e.g.
`msc-model = { package = "rawbridge-msc-model", version = "0.1.0", path = "../model" }`, so every
`use msc_model::...` is unchanged. Binary names (`msc-cli-contract`, `msc-msdiff`) are unchanged.

## Licence expressions (for Ty to confirm)

The root LICENSE is the Apache License 2.0 text. Crates not listed keep the workspace default
`Apache-2.0` (our code plus Apache-2.0 pwiz ports). The reader crates (rawbridge-*) keep their own
licence fields and files. The three crates below now carry an exact SPDX expression.

| crate | SPDX `license` | evidence |
|---|---|---|
| rawbridge-msc-filters | `Apache-2.0 AND MPL-2.0 AND BSD-3-Clause AND Apache-2.0 WITH LLVM-exception` | crates/filters/src/spectrum/demultiplex/nnls.rs:1 (`SPDX-License-Identifier: MPL-2.0`, Eigen NNLS); crates/filters/src/spectrum/charge_state_predictor/libsvm.rs:2,6 (LIBSVM, BSD-3-Clause); crates/filters/src/msvc_sort.rs:6 (`Apache-2.0 WITH LLVM-exception`, microsoft/STL); NOTICE:22-28,33-37 |
| rawbridge-msc-model | `Apache-2.0 AND BSL-1.0` | crates/model/src/lexical.rs:2-3 (boost::spirit::karma real_inserter, reimplemented from boost 1.86 real_utils.hpp); NOTICE:20-21. Arguably not a copy (the header says "reimplemented from its documented algorithm"); BSL-1.0 kept to be safe |
| rawbridge-msc-cv | `Apache-2.0 AND CC-BY-4.0` | crates/cv/src/generated.rs (PSI-MS 4.1.232 and UO term names and definitions); crates/cv/tools/PROVENANCE.txt:10-15; NOTICE:14-19 |

Open points for Ty:

1. **CSpline input checks** in rawbridge-msc-filters (crates/filters/src/spectrum/demultiplex/spline.rs:1-17,
   NOTICE:29-31) are under James Bremner's "modified BSD" licence (old Berkeley advertising-clause
   wording, with "Web server pages" added). It has no exact SPDX identifier; it is close to
   `BSD-4.3TAHOE`. Not in the expression; options: add `LicenseRef-CSpline` plus `license-file`, or
   drop the ported checks (a few lines) and rewrite them.
2. **UNIMOD** rows in crates/cv/src/generated.rs (accession, name, is_a only): licence unconfirmed
   (PROVENANCE.txt:16).
3. **rawbridge-msc-hdf5fmt** stays `Apache-2.0`: hdf5-pure (MIT OR Apache-2.0) and blosc-decode (MIT)
   are dependencies, and with its feature `hdf5-c-write` HDF5 (BSD-3-Clause) and zlib are built by its
   dependency hdf5-metno-src; none of them is shipped in this crate's source.
4. Checked and left `Apache-2.0`: rawbridge-msc-cli (po.rs:1-3, Boost program_options behaviour,
   "no Boost code is copied"), rawbridge-msc-reader-waters / -bruker-baf (build on the MIT OR Apache-2.0
   readers through the dependency, no code copied: reader-waters/src/raw.rs:3, reader-bruker-baf/src/baf.rs:3),
   rawbridge-msc-numcodec (MS-Numpress, Apache-2.0), rawbridge-msc-mzpeak (spec text not copied).

## Decisions for the owner

1. **Prefix.** Done on `rb/rename`: `rawbridge-msc-*` instead of `msc-*` (section above).
2. **Licence expressions.** Done on `rb/rename` for the three mixed crates; confirm the table above.
3. **Version and first release.** All crates are 0.1.0. Publishing is permanent (yank only).
   rawbridge-msc-* crates are internal; the READMEs say so.
4. **crates.io new-crate rate limit.** crates.io's rate limiter defaults (src/rate_limiter.rs in
   rust-lang/crates.io, read 2026-12-19): new crates burst 5, then one per 10 minutes; new versions
   of existing crates burst 30, then one per minute. Production may override these through config.
   33 new crates therefore take about (33 - 5) x 10 min = 4 h 40 min, unless crates.io support
   raises the limit first. `scripts/publish.sh` paces itself to this.
5. **NOTICE title.** Done: the root NOTICE now opens with "rawbridge".

## Publishing, when decided

```sh
git checkout main && git pull
cargo publish --dry-run --locked --workspace --exclude rawbridge-msc-diff
scripts/publish.sh                                                  # dry run, crate by crate
RAWBRIDGE_PUBLISH_CONFIRM=yes scripts/publish.sh --for-real         # owner only; resumable
```

rawbridge-msc-hdf5fmt reads and writes mzMLb with hdf5-pure (pure Rust). Only its feature
`hdf5-c-write` builds the HDF5 C library, so the verify step needs a C compiler and CMake only when
that feature is verified.

## Release binaries

Prebuilt `rawbridge` binaries (and the parity harness candidate) are built with the two C features
of rawbridge-cli, which are off for `cargo install rawbridge-cli` (branches `rb/c-features`,
`rb/hdf5-pure`):

```sh
cargo build --release --locked -p rawbridge-cli --features hdf5-c-write,pwiz-zlib-bytes
# parity harness / drop-in: add msconvert-bin
cargo build --release --locked -p rawbridge-cli --features hdf5-c-write,pwiz-zlib-bytes,msconvert-bin
```

- `hdf5-c-write`: mz5 and mzMLb output through the HDF5 C library in the HDF5 1.8 format, so
  pwiz can read both (HDF5 from source: C compiler and CMake). Without it, mzMLb is written by
  hdf5-pure in the HDF5 1.10 format (pwiz cannot read it) and `--mz5` fails. Reading is pure
  Rust in every build.
- `pwiz-zlib-bytes`: C zlib, so zlib-compressed output is byte-identical to pwiz's.

CI (`.github/workflows/ci.yml`) builds and smoke-tests the release binary this way on Linux,
macOS and Windows. There is no release or dist workflow yet; a future one must pass these features.

