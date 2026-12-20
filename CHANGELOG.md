# Changelog

Changes to rawbridge and `rawbridge convert` that change output. Per-reader changes are also in each
`crates/rawbridge-*/CHANGELOG.md`; differences from pwiz are in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).

## [Unreleased]

### Changed

- **C dependencies are optional (branch `rb/c-features`).** `rawbridge-cli` has two new cargo
  features, both off by default and both on in release binaries
  (`--features mzmlb,pwiz-zlib-bytes`, docs/rawbridge/PUBLISH.md):
  - `mzmlb`: mzMLb and mz5 input and output, through the HDF5 C library (built from source with
    CMake). Without it, `--mzMLb`, `--mz5` or an HDF5 input stops with an error that says to
    rebuild with `--features mzmlb`.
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
