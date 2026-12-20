# Changelog

Changes to rawbridge and `rawbridge convert` that change output. Per-reader changes are also in each
`crates/rawbridge-*/CHANGELOG.md`; differences from pwiz are in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).

## [Unreleased]

### Changed

- **Thermo EThcD scans report EThcD, not ETD.** Scans flagged EThcD now carry ETD plus a supplemental
  beam-type CID activation, the supplemental collision energy from the HCD reaction and `sa` in the filter
  string, as pwiz does (commit a42034f, "reader-thermo: read EThcD/ETciD supplemental activation as pwiz
  does"). ETciD scans are read the same way with CID as the supplemental step. Before, rawbridge-thermo
  named these scans ETD and `rawbridge convert` refused them. Code that reads activation from rawbridge-thermo's
  `qualified_activation` sees EThcD for these scans. See
  [docs/DIFFERENCES.md](docs/DIFFERENCES.md#behaviour-changes).
