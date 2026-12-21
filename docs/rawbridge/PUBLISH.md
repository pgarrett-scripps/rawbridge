# Publishing rawbridge to crates.io

Status 2026-12-19 (branch `rb/publish-ready`). Nothing has been published. Versions, tags and
the publish itself are the owner's call.

Update (branch `rb/rename`, option 1 of the naming proposal, docs/rawbridge/NAMING.md on
`rb/naming-proposal`): 13 crates are published. The 22 `rawbridge-msc-*` crates are folded into
the crates below as modules; nothing named `msc` is published. Sections further down that count 33
or 31 crates describe the earlier `rb/publish-ready` state; their old crate names map as in the
table below.

## What is published

The command line `rawbridge-cli` (binary `rawbridge`), the library `rawbridge`, and every crate
they depend on by path: 13 crates.

| crate | made of (old crates) | licence | needed by |
|---|---|---|---|
| rawbridge | umbrella + `rawbridge-msc-reader-{thermo,bruker,bruker-baf,waters,sciex,agilent,shimadzu}` as module `adapters` (hidden, behind the vendor features) | Apache-2.0 | entry point; rawbridge-cli |
| rawbridge-cli | `rawbridge-cli` (app) + `rawbridge-msc-cli`, `-convert`, `-report` as modules `cli`, `convert`, `report` | Apache-2.0 | entry point |
| rawbridge-msdata | `rawbridge-msc-model`, `-io`, `-numcodec` as modules `model`, `io`, `numcodec` | Apache-2.0 AND BSL-1.0 | rawbridge (feature `msc`), rawbridge-filters, rawbridge-formats, rawbridge-cli |
| rawbridge-cv | `rawbridge-msc-cv` | Apache-2.0 AND CC-BY-4.0 | rawbridge-msdata and every crate above it |
| rawbridge-formats | `rawbridge-msc-mzml`, `-mgf`, `-ms12`, `-mzxml`, `-text`, `-hdf5fmt`, `-mzpeak`, one feature per format (all default; `hdf5-c-write` off) | Apache-2.0 | rawbridge (features `mzml`, `mgf`, `mzmlb`), rawbridge-cli |
| rawbridge-filters | `rawbridge-msc-filters` | Apache-2.0 AND MPL-2.0 AND BSD-3-Clause AND Apache-2.0 WITH LLVM-exception | rawbridge (feature `msc`), rawbridge-cli |
| rawbridge-core, rawbridge-thermo, rawbridge-bruker, rawbridge-waters, rawbridge-sciex, rawbridge-agilent, rawbridge-shimadzu | unchanged | their own (IMPORT.md) | rawbridge |

Licences after folding: every module folded into rawbridge, rawbridge-cli and rawbridge-formats
was `Apache-2.0`, so those stay `Apache-2.0`. rawbridge-msdata takes rawbridge-msc-model's
`Apache-2.0 AND BSL-1.0` (src/model/lexical.rs); io and numcodec were `Apache-2.0`. rawbridge-cv and
rawbridge-filters keep their expressions (table "Licence expressions" below). `LICENSE` and
`NOTICE` in every msconvert-layer crate are copies of the root files (symlinks until `rb/readiness`,
which packaged as their target path on Windows; crates/app/tests/package_files.rs keeps the copies
equal to the root), and rawbridge-msdata also ships `LICENSE-BSL-1.0`; the root NOTICE names the
new paths.

Not published (`publish = false`): `rawbridge-msc-diff` (crates/diff, msdiff port, a
dev-dependency only), `rawbridge-cli-contract` (crates/cli-contract: the msconvert command line
with a stub engine, binary `msc-cli-contract`, and its oracle contract tests; kept out of
rawbridge-cli so `cargo install rawbridge-cli` installs only `rawbridge`) and
`rawbridge-robustness`. `cargo package` drops path-only dev-dependencies, so none of them blocks a
publish. The standalone fuzz and `compare-sage-plus` projects are outside the workspace.

## Publish order

Dependencies first. `cargo publish --workspace --exclude rawbridge-msc-diff --exclude
rawbridge-cli-contract --exclude rawbridge-robustness` (cargo 1.90 or newer; it skips
`publish = false` crates anyway, the excludes make that explicit; CI job `publish-dry-run` runs it
with `--dry-run` on Linux, macOS and Windows) works the order out itself; done by hand it is
(`scripts/publish.sh` checks its list against `cargo metadata`):

1. rawbridge-cv, rawbridge-core, rawbridge-thermo, rawbridge-shimadzu
2. rawbridge-msdata, rawbridge-bruker, rawbridge-agilent, rawbridge-sciex, rawbridge-waters
3. rawbridge-filters, rawbridge-formats
4. rawbridge
5. rawbridge-cli

13 new crates at crates.io's default new-crate rate (burst 5, then one per 10 minutes) take about
(13 - 5) x 10 min = 80 minutes.

## API stability in 0.1.x

0.1.x releases add, they do not break. Types that are likely to gain fields or variants are
`#[non_exhaustive]` (branch `rb/non-exhaustive`, list in CHANGELOG.md), so a new field on a
returned record (as rawbridge-thermo's `ScanEvent` gained `source_fragmentations`) or a new
`Format`, `MassAnalyzer` or error variant is a patch or minor release, not 0.2.

- Marked: records and reports the library returns and callers only read (`Spectrum`,
  `Precursor`, `ReadReport`, the vendor readers' scan, frame and file records, core's computed
  outputs and stats), error enums, and enums that will grow (`Format`, `MassAnalyzer`,
  `Dissociation`, `IonMobilityUnit`, peak pickers). Callers read their fields and match them with
  a `_` arm. Outside the crate they cannot be built with a struct literal, not even with
  `..Default::default()`; the ones with `Default` are built with `T::default()` and field
  assignment.
- Not marked: settings that callers build (`rawbridge::Settings` and its per-vendor sections),
  because `#[non_exhaustive]` would also forbid `Settings { thermo: .., ..Default::default() }`.
  They keep every field public with `#[serde(default)]`; a new field is added with a default and
  callers that use `..Default::default()` keep compiling. Also not marked: what reader
  implementations build for rawbridge-core's `Dataset` and `FormatReader` traits (`FileInfo`,
  `ImageInfo`, `Spectrum`, `Trace`, `Table`, `Plane`, `Detection`, ...), enums that other
  workspace crates match exhaustively by design (rawbridge-thermo `InstrumentModelType` and
  `MassAnalyzerType`, rawbridge-msdata `io::Format`), enums with an `Other`/`Unknown` variant that
  sage-plus matches (rawbridge-bruker `AcquisitionType`, rawbridge-shimadzu `LcdKind`), closed sets
  (`Polarity`, `SqlValue`), and small value pairs (`IonMobility`, `IonMobilityArray`, `Frame`,
  `DiaFrameMsMsInfo`, `MzCalibration`).
- rawbridge-cv, rawbridge-msdata, rawbridge-filters and rawbridge-formats are internal (their
  READMEs say so) and follow pwiz's object model, which their users build; only their error enums,
  `numcodec::Compression` and `CVTermInfo` are marked. CV terms are `CVID` constants, not an enum:
  a new CV release adds constants, which is never breaking, and matching a `CVID` already needs a
  `_` arm.
- A field or variant is removed or renamed only in 0.2.

## Checks run on `rb/rename` (13 crates, 2026-12-20)

- `cargo package --locked --workspace --exclude rawbridge-msc-diff --exclude rawbridge-cli-contract --no-verify`:
  all 13 `.crate` files built (plus rawbridge-robustness, which packages but is `publish = false`).
  Largest: rawbridge-filters 1.1 MB, rawbridge-cv 0.36 MB, rawbridge-formats 0.22 MB.
- `cargo publish --dry-run --locked --workspace --exclude rawbridge-msc-diff --exclude rawbridge-cli-contract`
  (cargo 1.100.1, local overlay registry): all 13 crates packaged, verified (built from their
  `.crate` files) and reached "aborting upload due to dry run"; exit 0. Only warnings: tests
  excluded from the packages ("ignoring test ... not included"), as intended.
- Per crate, outside the workspace overlay, `cargo publish --dry-run -p X` can only pass for crates
  with no workspace dependency (rawbridge-cv, -core, -thermo, -shimadzu) until the crates before
  them in the order are on crates.io; the workspace dry run above is the check for the others.

## What `rb/publish-ready` changed (33 crates, before the rename)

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

## Checks run on `rb/publish-ready` (33 crates, before the rename)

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

## Package rename, first step (branch `rb/rename`, superseded by option 1 above)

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
| rawbridge-filters | `Apache-2.0 AND MPL-2.0 AND BSD-3-Clause AND Apache-2.0 WITH LLVM-exception` | crates/filters/src/spectrum/demultiplex/nnls.rs:1 (`SPDX-License-Identifier: MPL-2.0`, Eigen NNLS); crates/filters/src/spectrum/charge_state_predictor/libsvm.rs:2,6 (LIBSVM, BSD-3-Clause); crates/filters/src/msvc_sort.rs:6 (`Apache-2.0 WITH LLVM-exception`, microsoft/STL); NOTICE:22-28,33-37 |
| rawbridge-msdata (was rawbridge-msc-model) | `Apache-2.0 AND BSL-1.0` | crates/msdata/src/model/lexical.rs:2-3 (boost::spirit::karma real_inserter, reimplemented from boost 1.86 real_utils.hpp); NOTICE:20-21. Arguably not a copy (the header says "reimplemented from its documented algorithm"); BSL-1.0 kept to be safe |
| rawbridge-cv | `Apache-2.0 AND CC-BY-4.0` | crates/cv/src/generated.rs (PSI-MS 4.1.232 and UO term names and definitions); crates/cv/tools/PROVENANCE.txt:10-15; NOTICE:14-19 |

Open points for Ty:

1. **CSpline input checks** in rawbridge-filters (crates/filters/src/spectrum/demultiplex/spline.rs:1-17,
   NOTICE:29-31) are under James Bremner's "modified BSD" licence (old Berkeley advertising-clause
   wording, with "Web server pages" added). It has no exact SPDX identifier; it is close to
   `BSD-4.3TAHOE`. Not in the expression; options: add `LicenseRef-CSpline` plus `license-file`, or
   drop the ported checks (a few lines) and rewrite them.
2. **UNIMOD** rows in crates/cv/src/generated.rs (accession, name, is_a only): licence unconfirmed
   (PROVENANCE.txt:16).
3. **rawbridge-formats** (hdf5fmt, formerly rawbridge-msc-hdf5fmt) stays `Apache-2.0`: hdf5-pure (MIT OR Apache-2.0) and blosc-decode (MIT)
   are dependencies, and with its feature `hdf5-c-write` HDF5 (BSD-3-Clause) and zlib are built by its
   dependency hdf5-metno-src; none of them is shipped in this crate's source.
4. Checked and left `Apache-2.0` (old crate names; now modules of rawbridge-cli, rawbridge, rawbridge-msdata, rawbridge-formats): rawbridge-msc-cli (po.rs:1-3, Boost program_options behaviour,
   "no Boost code is copied"), rawbridge-msc-reader-waters / -bruker-baf (build on the MIT OR Apache-2.0
   readers through the dependency, no code copied: reader-waters/src/raw.rs:3, reader-bruker-baf/src/baf.rs:3),
   rawbridge-msc-numcodec (MS-Numpress, Apache-2.0), rawbridge-msc-mzpeak (spec text not copied).

## Decisions for the owner

1. **Prefix and layout.** Done on `rb/rename`: first `rawbridge-msc-*` instead of `msc-*`, then
   option 1 (13 crates, no `msc`; section "What is published").
2. **Licence expressions.** Done on `rb/rename` for the three mixed crates; confirm the table above.
3. **Version and first release.** All crates are 0.1.0. Publishing is permanent (yank only).
   rawbridge-msc-* crates are internal; the READMEs say so.
4. **crates.io new-crate rate limit.** crates.io's rate limiter defaults (src/rate_limiter.rs in
   rust-lang/crates.io, read 2026-12-19): new crates burst 5, then one per 10 minutes; new versions
   of existing crates burst 30, then one per minute. Production may override these through config.
   13 new crates therefore take about (13 - 5) x 10 min = 80 minutes. `scripts/publish.sh` paces
   itself to this.
5. **NOTICE title.** Done: the root NOTICE now opens with "rawbridge".

## Publishing, when decided

```sh
git checkout main && git pull
cargo publish --dry-run --locked --workspace --exclude rawbridge-msc-diff --exclude rawbridge-cli-contract
scripts/publish.sh                                                  # dry run, crate by crate
RAWBRIDGE_PUBLISH_CONFIRM=yes scripts/publish.sh --for-real         # owner only; resumable
```

rawbridge-formats reads and writes mzMLb with hdf5-pure (pure Rust). Only its feature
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

