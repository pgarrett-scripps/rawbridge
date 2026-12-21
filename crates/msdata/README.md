# rawbridge-msdata

Rust library name `rawbridge_msdata`.

The ProteoWizard `pwiz::msdata` layer of rawbridge's msconvert port, in three modules:

- `model`: the `MSData` model (spectra, chromatograms, CV params, lists).
- `io`: the reader, writer and conversion-driver interfaces shared by the format crates.
- `numcodec`: binary data array codecs (zlib, MS-Numpress, zstd). Feature `zstd-encode` (off by
  default) writes zstd arrays through the C libzstd so the bytes match pwiz's; reading is pure Rust.

This crate is an internal part of [rawbridge](https://github.com/pgarrett-scripps/rawbridge), a pure-Rust port of ProteoWizard msconvert 3.0.26121 (`ed8dc8a`). Its API follows the pwiz code it ports and may change between releases without notice. Use the [`rawbridge`](https://crates.io/crates/rawbridge) library crate or the [`rawbridge-cli`](https://crates.io/crates/rawbridge-cli) command line instead of depending on it directly.

## Licence

`Apache-2.0 AND BSL-1.0`: the real-number formatter in `src/model/lexical.rs` follows boost::spirit::karma (BSL-1.0), the rest Apache-2.0. Ported ProteoWizard code and other third-party code are listed in [NOTICE](NOTICE).
