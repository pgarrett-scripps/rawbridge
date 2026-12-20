# rawbridge-msc-model

Rust library name `msc_model`.

Rust port of the ProteoWizard pwiz::msdata MSData model used by the rawbridge msconvert port.

This crate is an internal part of [rawbridge](https://github.com/pgarrett-scripps/rawbridge), a pure-Rust port of ProteoWizard msconvert 3.0.26121 (`ed8dc8a`). Its API follows the pwiz code it ports and may change between releases without notice. Use the [`rawbridge`](https://crates.io/crates/rawbridge) library crate or the [`rawbridge-cli`](https://crates.io/crates/rawbridge-cli) command line instead of depending on it directly.

## Licence

`Apache-2.0 AND BSL-1.0`: the real-number formatter in lexical.rs follows boost::spirit::karma (BSL-1.0), the rest Apache-2.0. Ported ProteoWizard code and other third-party code are listed in [NOTICE](NOTICE).
