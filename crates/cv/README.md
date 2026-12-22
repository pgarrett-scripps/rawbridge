# rawbridge-cv

Rust library name `rawbridge_cv`.

PSI-MS, UO, UNIMOD and related controlled-vocabulary terms as ProteoWizard 3.0.26121 knows them (rawbridge).

This crate is an internal part of [rawbridge](https://github.com/pgarrett-scripps/rawbridge), a pure-Rust port of ProteoWizard msconvert 3.0.26121 (`ed8dc8a`). Its API follows the pwiz code it ports and may change between releases without notice. Use the [`rawbridge`](https://crates.io/crates/rawbridge) library crate or the [`rawbridge-cli`](https://crates.io/crates/rawbridge-cli) command line instead of depending on it directly.

## Licence

`Apache-2.0 AND CC-BY-4.0`: the term table carries PSI-MS and UO data (CC BY 4.0), the code is Apache-2.0. The table's UNIMOD rows (accession, name and relations) are derived from [Unimod](https://www.unimod.org), Copyright (C) 2002-2006 Unimod, and stay under the Design Science License, which has no SPDX identifier: notice and licence text in [LICENSE-unimod.txt](LICENSE-unimod.txt). Ported ProteoWizard code and other third-party code are listed in [NOTICE](NOTICE).
