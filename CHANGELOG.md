# Changelog

Changes to rawbridge and `rawbridge convert` that change output. Per-reader changes are also in each
`crates/rawbridge-*/CHANGELOG.md`; differences from pwiz are in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).

## [Unreleased]

### Changed

- **mzMLb and mz5 in the default build, through pure-Rust HDF5 (branch `rb/hdf5-pure`).**
  rawbridge-msc-hdf5fmt reads mzMLb and mz5 and writes mzMLb with `hdf5-pure` 0.48.0 (pinned;
  no C, no CMake), so a default `cargo install rawbridge-cli` converts from and to mzMLb and
  from mz5. Only `--mz5` output needs the HDF5 C library: `rawbridge-cli`'s feature `mzmlb` is
  replaced by `mz5-write` (off by default; release binaries build with
  `--features mz5-write,pwiz-zlib-bytes`). Without it, `--mz5` stops with an error naming the
  feature. The `rawbridge` library's feature `mzmlb` (mzMLb and mz5 reading) no longer builds C.
  - Values are unchanged: every pwiz oracle cell stays strict-diff equal, and a round-trip
    guard reads every file the writers produce with hdf5-pure and, with `mz5-write`, with
    libhdf5, comparing every dataset value, attribute and variable-length member.
  - File bytes differ from before (version 3 superblock, extensible-array chunk indexes,
    another deflate backend; mzMLb files are up to about half the size). Writing mzMLb spools
    the arrays to `$TMPDIR` first. See docs/differences/hdf5.md.
  - **pwiz cannot read mzMLb written by this version.** hdf5-pure writes chunked datasets only
    in the HDF5 1.10 format; pwiz 3.0.26121 links HDF5 1.8.7 and reports "don't know how to
    read" (24 of 24 oracle mzMLb cells). Readers on HDF5 1.10 or newer are unaffected; mz5
    output is unaffected.
  - New: Blosc-compressed mzMLb arrays (HDF5 filter 32001, as mzdata can write) are read, with
    `blosc-decode` 0.3.0.

- **C dependencies are optional (branch `rb/c-features`).** `rawbridge-cli` has two new cargo
  features, both off by default and both on in release binaries
  (`--features mzmlb,pwiz-zlib-bytes`, docs/rawbridge/PUBLISH.md):
  - `mzmlb`: mzMLb and mz5 input and output, through the HDF5 C library (built from source with
    CMake). Without it, `--mzMLb`, `--mz5` or an HDF5 input stops with an error that says to
    rebuild with `--features mzmlb`. (Replaced by `mz5-write` on `rb/hdf5-pure`, above.)
  - `pwiz-zlib-bytes`: C zlib for every zlib stream, so compressed arrays are byte-identical to
    pwiz's. Without it, zlib-rs writes them: decoded values are identical, compressed bytes and
    `encodedLength` can differ (tier A instead of B/C for zlib cells).

  A default `cargo install rawbridge-cli` therefore builds neither HDF5 nor C zlib; libzstd
  remains (zstd writing, mzPeak/miniTDF Parquet). rawbridge-msc-numcodec decodes zstd arrays with
  ruzstd (pure Rust, values equal to libzstd's on every fixture) and writes them with libzstd
  behind its new feature `zstd-encode` (default on; off in the crates the `rawbridge` library
  uses), so the `rawbridge` library's default features build no C. See docs/rawbridge/C-DEPS.md.

- **Thermo EThcD scans report EThcD, not ETD.** Scans flagged EThcD now carry ETD plus a supplemental
  beam-type CID activation, the supplemental collision energy from the HCD reaction and `sa` in the filter
  string, as pwiz does (commit a42034f, "reader-thermo: read EThcD/ETciD supplemental activation as pwiz
  does"). ETciD scans are read the same way with CID as the supplemental step. Before, rawbridge-thermo
  named these scans ETD and `rawbridge convert` refused them. Code that reads activation from rawbridge-thermo's
  `qualified_activation` sees EThcD for these scans. See
  [docs/DIFFERENCES.md](docs/DIFFERENCES.md#behaviour-changes).
