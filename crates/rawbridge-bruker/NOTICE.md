# Source attribution

rawbridge-bruker merges two decoders with different origins, and keeps every notice of both:

- The TDF/TSF/miniTDF decoder (module `tdf`, `src/tdf/`, formerly rawbridge-bruker-tdf and
  sage-plus-tdf): the attribution below, `LICENSE` (MannLabs MIT), `LICENSE-MIT-SAGE`,
  `LICENSE-MIT-TDFPY` and `LICENSE-APACHE`.
- The BAF decoder (module `baf`, `src/baf/`, formerly rawbridge-bruker-baf and sage-plus-baf), a
  fork of OpenReadout v0.5.0: `NOTICE-OPENREADOUT` (upstream's NOTICE, unchanged; it lists sources
  for all of OpenReadout, most of which this crate does not contain), `LICENSE-MIT` and
  `LICENSE-APACHE`, under either of which the OpenReadout code is licensed.

The package licence `Apache-2.0 AND MIT` covers both: the TDF code needs both licences, and the
BAF code is available under each of them.

## TDF/TSF/miniTDF decoder

This repository preserves the Git history of MannLabs TimsRust through commit `80e235a331057e0ef922eb3c784b7a631c9b9666` (0.6.6).

The TDF byte shuffling, scan offsets and TOF reconstruction in `src/tdf/compression.rs` derive from the upstream `crates/timsrust-tdf/src/frame_reader/compression1.rs` and `compression2.rs`. Bounds checks, resource limits and error paths were rewritten for the narrowed reader API.

The ddaPASEF MS2 merging in `src/tdf/precursor_spectra.rs` (sum per TOF index, smoothing, centroiding) comes from Sage Plus `crates/sage-cloudpath/src/tdf_spectra.rs` (MIT), which reproduces the spectrum reader of upstream `crates/timsrust-tdf` 0.6.6 (Apache-2.0). The mobility of the merged peaks was added here.

Mobility equations and the reference fixture come from the local Sage Plus `crates/sage-cloudpath/src/tims_mobility.rs` and `tests/data/bruker/tims_calibration_sdk.json`. The latter records outputs of Bruker `tims_scannum_to_oneoverk0`, including fractional coordinates and boundary continuation. No Bruker SDK code or binaries are included.

The calibration states of `calibration.sqlite` (`src/tdf/recalibration.rs`) were implemented from the tables in public MassIVE files and from ProteoWizard 3.0.26121's output for those files and for edited copies of one. That the file holds the recalibrations, and that its rows carry no temperature term, was learned from the description of OpenMS pull request 11044; no OpenMS code was used.

Synthetic SQLite and compressed frame fixtures were generated locally for these regression tests. No private acquisition is included.

The original repository license notice and upstream package license declaration are both retained. Dependencies keep their own licenses.

The ModelType 1 mass equations were first adapted from MSConvert RS source calibration, which documents the timsrust-calibration 0.1.1 equations. The full model, including the `dC2` and `T2` drift and the `C2`, `C3` and `C4` terms, is checked against Bruker `tims_index_to_mz` and `tims_mz_to_index` outputs recorded in `tests/fixtures/tdf/mz_calibration_sdk.json`. That fixture holds only calibration coefficients, temperatures, coordinates and SDK outputs for the tdfpy v2.2.0 public test acquisitions described below. No Bruker SDK code or binaries are included.


The TSF line spectrum layout in `src/tdf/tsf.rs` derives from upstream `crates/timsrust-tsf` 0.6.6, and the miniTDF blob layout, precursor columns and isolation width heuristic in `src/tdf/minitdf.rs` from upstream `crates/timsrust-minitdf` 0.6.6. Both crates declare Apache-2.0. `tests/fixtures/tdf/minitdf.d` is a copy of the upstream `src/tests/test2.ms2` test data, renamed to a directory.

The TSF `FrameMsMsInfo` precursor mapping (trigger mass as the isolation center and selected ion, isolation width split evenly) follows ProteoWizard's Bruker TSF reader (`pwiz_aux/msrc/utility/vendor_api/Bruker`, Apache-2.0); no ProteoWizard code is included. The TSF ModelType 2 m/z model was reconstructed from public data: the calibration rows of ProteoWizard's `timsTOF_autoMSMS_Urine_50s_neg.d` test acquisition and the Bruker SDK centroid m/z values in its reference mzML. The SDK reference points in `tests/fixtures/tdf/tsf.d` and the unit tests come from that file. No Bruker SDK code or binaries are included.

### Source revisions and license interpretation

The MannLabs root `LICENSE` at `80e235a331057e0ef922eb3c784b7a631c9b9666` contains the MIT grant and Copyright 2026 MannLabs. At the same revision, `crates/timsrust-tdf/Cargo.toml` declares Apache-2.0. Both texts are retained. The package expression `Apache-2.0 AND MIT` preserves the obligations of the mixed source origins and does not assert that recipients can choose either license.

The Sage Plus source was inspected at revision `d7ab67d80ea01304f644b9e9335acd8d022fe7dd`. Its mobility adapter was last changed at `ec12bd8055dc5d77467d95610c93f72dd140d0c9`. The source crate declares MIT. `LICENSE-MIT-SAGE` retains the original Copyright (c) 2022 Michael Lazear notice from that repository.

The MSConvert RS source calibration adapter was inspected at `e6b9936d6137dd66b404e73430298406b95d45a5`, whose repository license is Apache-2.0. Its documented equation source is `timsrust-calibration` 0.1.1, whose manifest and bundled license both declare Apache-2.0. The applicable text is included as `LICENSE-APACHE`.

This derivative replaces upstream workspace and spectrum-processing APIs with read-only frame parsing, adds bounded decoding and metadata execution, and adds explicit source-calibration models and typed metadata tables. The package is renamed `sage-plus-tdf`. These modifications do not remove the notices of the retained source material.


### Calibration fixture provenance

The calibration reference JSON was generated through the documented Sage Plus adapter using metadata from the public `tacular-omics/tdfpy` v2.2.0 test acquisitions. The `analysis.tdf` SHA256 values recorded in the JSON match that tag's `tests/data/example_dda.d`, `example_dia.d` and `example_prm.d` inputs exactly. Source: [tdfpy v2.2.0 test acquisitions](https://github.com/tacular-omics/tdfpy/tree/v2.2.0/tests/data).

Only the calibration coefficients, scan coordinates, expected numeric outputs and source hashes are included here. The original public data source's MIT notice is retained in `LICENSE-MIT-TDFPY`. No vendor SDK code or binary is redistributed. Numerical reference values were obtained from Bruker `tims_scannum_to_oneoverk0` as documented in the fixture.
