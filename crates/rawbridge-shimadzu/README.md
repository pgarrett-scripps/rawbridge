# sage-plus-shimadzu

[![CI](https://github.com/pgarrett-scripps/sage-plus-shimadzu/actions/workflows/ci.yml/badge.svg)](https://github.com/pgarrett-scripps/sage-plus-shimadzu/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

Pure-Rust reader for Shimadzu LabSolutions `.lcd` mass spectrometry files, for
[Sage Plus](https://github.com/pgarrett-scripps/sage-plus). No vendor SDK, DLL or .NET.
The package is `sage-plus-shimadzu` and the library is `sage_plus_shimadzu`. The minimum
supported Rust version is 1.88. Not yet released on crates.io.

The decoder was moved from [msconvert-rs](https://github.com/pgarrett-scripps/msconvert-rs)
(`crates/reader-shimadzu/src/lcd.rs`, Apache-2.0), with its history. It is a clean-room
reimplementation written from public ProteoWizard test files next to ProteoWizard
msconvert's output. Not affiliated with Shimadzu. See [LICENSE](LICENSE) and [NOTICE](NOTICE).

## Scope

Supported, and verified bit for bit against ProteoWizard's reference output:

- LCMS-9030 Q-TOF data (`QTFL RawData` storage): MS1 and data-dependent MS/MS (DDA), positive
  and negative polarity, with or without a post-acquisition mass correction
- profile and centroid spectra, MS2 precursor m/z, scan times, instrument name and run date
- the TIC chromatogram of MS1-only files
- LCMS-2020 single-quadrupole centroid scans (`Mass Raw Data` storage, `QuadFile`); no TIC chromatogram
- LCMS-8040/8050/8060 triple-quadrupole SRM chromatograms (`TLM Raw Data` storage, `SrmFile`):
  one chromatogram per transition and a TIC
- triple-quadrupole full, product ion, precursor ion and neutral loss scans as profiles, and SIM (`ScanFile`); base
  peak and TIC of a profile are its own, not those of the SDK's peak picking

Fixtures: ProteoWizard's Shimadzu test data (MS1, negative) and two public DDA runs from
MetaboLights MTBLS13204 (CC0, positive and negative), 26,327 scans in all; public runs from
MTBLS14820 (LCMS-9030 DDA) and MTBLS1960 (LCMS-2020) are checked by the rawbridge tests. Everything else fails closed with
`Error::Unsupported`: non-DDA MS2, MS levels above 2, IT-TOF, GC-MS and PDA-only files,
the TIC of files with MS2 scans. Each decoding rule and the
fixture it was observed on is in [docs/differences.md](docs/differences.md).

## Usage

```rust,no_run
use sage_plus_shimadzu::LcdFile;

let lcd = LcdFile::open(std::path::Path::new("run.lcd"))?;
for scan in 1..=lcd.scan_count() {
    let s = lcd.spectrum(scan)?;
    let (mz, intensity) = &s.centroid;
    println!(
        "scan={scan} ms{} rt={} s precursor={:?} peaks={}",
        lcd.ms_level(scan),
        s.scan_time_ms / 1000.0,
        s.precursor_mz,
        mz.len()
    );
    let _ = intensity;
}
# Ok::<(), sage_plus_shimadzu::Error>(())
```

## Tests

```sh
cargo test
python scripts/fetch_public_fixtures.py   # pwiz test data + MTBLS13204 DDA runs (~110 MB), SHA-256 checked
SHIMADZU_PUBLIC_CORPUS=corpus/public cargo test --tests -- --ignored
```

## License

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
