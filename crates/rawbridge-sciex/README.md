# rawbridge-sciex

Fork of `openreadout-sciex` from [OpenReadout](https://github.com/openreadout/openreadout) by The OpenReadout Authors; not affiliated with OpenReadout or SCIEX.

Pure-Rust reader for legacy SCIEX `.wiff` files with their `.wiff.scan` companions, for [rawbridge](https://github.com/pgarrett-scripps/rawbridge): the acquisition method (experiments, MRM transitions and their scheduling windows), sample information, the scan index, MRM intensities and TripleTOF/ZenoTOF time-of-flight scans with per-scan calibration and data-dependent precursors. `.wiff2` files are recognised and refused (they are encrypted). No vendor library is used. Formerly `sage-plus-sciex`. The minimum supported Rust version is 1.91.

Upstream copyright and MIT OR Apache-2.0 licensing are retained. See [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE) and [NOTICE](NOTICE).

## Usage

```rust,no_run
use rawbridge_sciex::SciexDataset;

let mut data = SciexDataset::open("run.wiff")?;
println!("{:?}: {} spectra", data.info().instrument_model, data.len());
let spectrum = data.read_spectrum(0, 0)?; // run 0, first spectrum
println!("MS{} at {:?} s: {} points", spectrum.ms_level, spectrum.rt_s, spectrum.mz.len());
# Ok::<(), rawbridge_sciex::Error>(())
```

## Layout

- `src/lib.rs`, `src/dataset.rs`, `src/layout.rs`: the SCIEX reader, as upstream's `crates/openreadout-sciex`.
- `rawbridge-core`: the parts of `openreadout-core` the reader uses.
- `MAINTAINING.md`: upstream's maintainer notes for the reader (paths in it refer to the OpenReadout repository).

## Relation to upstream

Forked from OpenReadout tag v0.5.0 (f529b57), so the reader's and the vendored core modules' history is kept. Fixes made here that belong upstream are listed in `CHANGELOG.md`.
