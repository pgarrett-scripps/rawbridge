# rawbridge-cli

The `rawbridge` command line: `rawbridge convert`, a native drop-in for ProteoWizard msconvert 3.0.26121 (`ed8dc8a`), and `rawbridge info`.

```sh
cargo install rawbridge-cli            # installs the `rawbridge` binary
rawbridge convert --help
rawbridge info sample.raw
cargo install rawbridge-cli --features msconvert-bin   # also a binary named `msconvert`
```

Building needs a C compiler and CMake (mz5 and mzMLb build the HDF5 C library from source).

Usage, supported formats and every known difference from pwiz msconvert are documented in the [rawbridge repository](https://github.com/pgarrett-scripps/rawbridge).

## Licence

Apache-2.0. Ported ProteoWizard code and other third-party code are listed in [NOTICE](NOTICE).
