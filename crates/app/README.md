# rawbridge-cli

The `rawbridge` command line: `rawbridge convert`, a native drop-in for ProteoWizard msconvert 3.0.26121 (`ed8dc8a`), and `rawbridge info`.

```sh
cargo install rawbridge-cli            # installs the `rawbridge` binary
rawbridge convert --help
rawbridge info sample.raw
rawbridge info --json sample.raw       # instrument, serial number, software, start time
cargo install rawbridge-cli --features msconvert-bin   # also a binary named `msconvert`
```

The default build needs no CMake: only libzstd is C (bundled, built by `cc`). mzMLb input and
output and mz5 input are pure Rust (hdf5-pure). Cargo features, all off by default:

- `hdf5-c-write`: mz5 output (`--mz5`) and pwiz-readable mzMLb, both written by the HDF5 C
  library, built from source (needs a C compiler and CMake). Without it, `--mz5` stops with an
  error naming the feature, and mzMLb is written in the HDF5 1.10 format, which pwiz 3.0 (HDF5
  1.8) cannot read.
- `pwiz-zlib-bytes`: C zlib, so zlib-compressed arrays are byte-identical to pwiz's. Without it,
  zlib-rs writes them: same decoded values, different compressed bytes.
- `msconvert-bin`: also a binary named `msconvert`.

Release binaries are built with `--features hdf5-c-write,pwiz-zlib-bytes`:

```sh
cargo install rawbridge-cli --features hdf5-c-write,pwiz-zlib-bytes
```

Usage, supported formats and every known difference from pwiz msconvert are documented in the [rawbridge repository](https://github.com/pgarrett-scripps/rawbridge).

## Licence

Apache-2.0. Ported ProteoWizard code and other third-party code are listed in [NOTICE](NOTICE).
