# rawbridge-formats

Rust library name `rawbridge_formats`.

Open mass-spectrometry formats of rawbridge's msconvert port, one module and one cargo feature per
format (all on by default):

| Feature / module | Format | Port of |
| --- | --- | --- |
| `mzml` | mzML reader and writer | pwiz Serializer_mzML |
| `mgf` | MGF reader and writer | Serializer_MGF |
| `ms12` | MS1, CMS1, MS2, CMS2, BMS1, BMS2 | Serializer_MSn |
| `mzxml` | mzXML reader and writer | Serializer_mzXML |
| `text` | msconvert `--text` output | TextWriter |
| `hdf5fmt` | mzMLb and mz5 readers and writers (pure Rust, hdf5-pure) | pwiz mzmlb/, mz5/ |
| `mzpeak` | experimental mzPeak (Parquet) writer and reader | an extra, not in pwiz |

`hdf5-c-write` (off by default) writes mz5 and pwiz-readable mzMLb through the HDF5 C library,
built from source (needs CMake and a C compiler).

This crate is an internal part of [rawbridge](https://github.com/pgarrett-scripps/rawbridge), a pure-Rust port of ProteoWizard msconvert 3.0.26121 (`ed8dc8a`). Its API follows the pwiz code it ports and may change between releases without notice. Use the [`rawbridge`](https://crates.io/crates/rawbridge) library crate or the [`rawbridge-cli`](https://crates.io/crates/rawbridge-cli) command line instead of depending on it directly.

## Licence

Apache-2.0. Ported ProteoWizard code and other third-party code are listed in [NOTICE](NOTICE).
