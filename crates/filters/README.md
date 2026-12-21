# rawbridge-filters

Rust library name `rawbridge_filters`.

Msconvert spectrum and chromatogram filters (--filter), ported from ProteoWizard spectrum_processing (rawbridge).

This crate is an internal part of [rawbridge](https://github.com/pgarrett-scripps/rawbridge), a pure-Rust port of ProteoWizard msconvert 3.0.26121 (`ed8dc8a`). Its API follows the pwiz code it ports and may change between releases without notice. Use the [`rawbridge`](https://crates.io/crates/rawbridge) library crate or the [`rawbridge-cli`](https://crates.io/crates/rawbridge-cli) command line instead of depending on it directly.

## Licence

`Apache-2.0 AND MPL-2.0 AND BSD-3-Clause AND Apache-2.0 WITH LLVM-exception`: demultiplex/nnls.rs is MPL-2.0 (Eigen NNLS), charge_state_predictor/libsvm.rs BSD-3-Clause (LIBSVM), msvc_sort.rs Apache-2.0 WITH LLVM-exception (microsoft/STL), the rest Apache-2.0. Ported ProteoWizard code and other third-party code are listed in [NOTICE](NOTICE).
