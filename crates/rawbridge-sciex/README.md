# rawbridge-sciex

Fork of `openreadout-sciex` from [OpenReadout](https://github.com/openreadout/openreadout) by The OpenReadout Authors; not affiliated with OpenReadout or SCIEX.

Pure-Rust reader for legacy SCIEX `.wiff` files with their `.wiff.scan` companions, for [rawbridge](https://github.com/pgarrett-scripps/rawbridge): the acquisition method (experiments, MRM transitions and their scheduling windows), sample information, the scan index, MRM intensities and TripleTOF/ZenoTOF time-of-flight scans with per-scan calibration and data-dependent precursors. `.wiff2` files are recognised and refused (they are encrypted). No vendor library is used. Formerly `sage-plus-sciex`. The minimum supported Rust version is 1.91.

Upstream copyright and MIT OR Apache-2.0 licensing are retained. See [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE) and [NOTICE](NOTICE).

## Usage

```rust,no_run
use std::path::Path;

use rawbridge_sciex::SciexWiffReader;
use rawbridge_sciex::openreadout_core::FormatReader;

let mut dataset = SciexWiffReader.open(Path::new("run.wiff"))?; // run.wiff.scan beside it
let info = dataset.info()?; // method, sample and scan index only
println!("{} spectra", info.spectra[0].scan_count);
let spectrum = dataset.read_spectrum(0, 0)?;
println!("MS{}: {} m/z values", spectrum.ms_level, spectrum.mz.len());
# Ok::<(), rawbridge_sciex::openreadout_core::Error>(())
```

## Layout

- `src/lib.rs`, `src/dataset.rs`, `src/layout.rs`, `src/assurance.rs`: the SCIEX reader, as upstream's `crates/openreadout-sciex`.
- `rawbridge_sciex::openreadout_core`: the crate `rawbridge-core`, the modules of `openreadout-core` the reader uses; image, archive, batch and command-line modules are left out.
- `MAINTAINING.md`: upstream's maintainer notes for the reader (paths in it refer to the OpenReadout repository).

## Relation to upstream

Forked from OpenReadout tag v0.5.0 (f529b57), so the reader's and the vendored core modules' history is kept. Fixes made here that belong upstream are listed in `CHANGELOG.md`.
