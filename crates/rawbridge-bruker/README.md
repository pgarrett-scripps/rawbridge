# rawbridge-bruker

Pure-Rust readers for Bruker `.d` acquisitions, part of
[rawbridge](https://github.com/pgarrett-scripps/rawbridge). No vendor library, no Bruker SDK, no
`unsafe`.

| Feature | Default | Module | Reads |
|---|---|---|---|
| `tdf` | yes | `rawbridge_bruker::tdf` | timsTOF TDF frames and TSF spectra (`analysis.tdf`, `analysis.tsf`) |
| `minitdf` | no (implies `tdf`) | `rawbridge_bruker::tdf::MiniTdfReader` | ProteoScape miniTDF spectra (Parquet; builds the C `zstd` library) |
| `baf` | yes | `rawbridge_bruker::baf` | BAF acquisitions (`analysis.baf`: maXis, impact, micrOTOF, solariX, apex) |

This crate merges rawbridge-bruker-tdf (formerly sage-plus-tdf) and rawbridge-bruker-baf
(formerly sage-plus-baf). Each module keeps its old crate root's API:
`rawbridge_bruker_tdf::X` is `rawbridge_bruker::tdf::X` and `rawbridge_bruker_baf::X` is
`rawbridge_bruker::baf::X`.

The minimum supported Rust version is 1.97 (edition 2024).

## Use

`detect` names what a `.d` holds and `open` opens the matching reader:

```rust,no_run
fn main() -> Result<(), rawbridge_bruker::Error> {
    match rawbridge_bruker::open("acquisition.d")? {
        rawbridge_bruker::Reader::Tdf(reader) => println!("{} frames", reader.frames().count()),
        rawbridge_bruker::Reader::Tsf(reader) => println!("{} TSF frames", reader.frames().count()),
        rawbridge_bruker::Reader::Baf(run) => {
            println!("{} spectra", run.info()?.spectra[0].scan_count)
        }
        _ => {}
    }
    Ok(())
}
```

A directory with none of `analysis.tdf`, `analysis.tsf` and `analysis.baf`, or a format whose
feature is off, is an error, never a guess.

## TDF, TSF and miniTDF (`tdf`)

A read-only reader that reads the file and nothing else: frames, calibration, metadata and typed
tables. Summing, smoothing, centroiding and window splitting belong to the application.

- `analysis.tdf` through the crate's own read-only SQLite file reader (`src/tdf/sqlite.rs`): no
  SQL engine and no C SQLite. A file with a non-empty `-wal` or `-journal` sidecar is refused.
- `analysis.tdf_bin` frames, Zstandard and LZF, with positional reads so one `&TdfReader` can be
  shared across threads. Raw frame IDs, scan offsets, TOF indices and intensities; nothing is
  rescaled.
- Typed tables (`Frames`, `GlobalMetadata`, `PasefFrameMsMsInfo`, `Precursors`, the DIA window
  tables, both calibration tables); any other table as raw `SqlValue` rows through
  `TdfReader::metadata`.
- Calibration: the full ModelType 1 m/z model, agreeing with libtimsdata to better than 0.001 ppm;
  the ModelType 2 m/z model when its C3 and C4 equal C0 and C2; and the ModelType 2 mobility model.
  Other models return `Unsupported`. A recalibration stored in `calibration.sqlite` is applied, as
  Bruker's library does (`calibration_state` tells which).
- TSF (`TsfReader`): line and profile spectra, `FrameMsMsInfo` precursors.
- miniTDF (`MiniTdfReader`, feature `minitdf`): `ms2spectrum.parquet` and `ms2spectrum.bin`.

`Limits::default()` allows 256 MiB compressed data, 512 MiB decompressed data, 32 million peaks
and 100,000 scans per frame; `TdfReader::with_limits` takes others. `Error::kind()` separates
unsupported features, corrupt input, resource ceilings, I/O and database failures.

```sh
cargo run --example inspect -- /path/to/acquisition.d
```

## BAF (`baf`)

The BAF decoder of [OpenReadout](https://github.com/openreadout/openreadout) v0.5.0
(`openreadout-bruker-tims`, module `baf`), with the parts of `openreadout-core` it uses. The
supported API is what `rawbridge_bruker::baf` re-exports; the parser modules
(`baf::baf::records`, `spectrum`, `calibration`) are public but may change in any release.
Format notes: `docs/formats/bruker-baf.md`; provenance: `docs/provenance/bruker-baf.md`;
`baf::KNOWN_GAPS` lists what the reader does not do.

## Tests

`cargo test` runs the synthetic fixtures under `tests/fixtures/tdf/` and `tests/fixtures/baf/`
(written by `scripts/generate_synthetic_fixtures.py` and `scripts/make_baf_fixtures.py`). Tests
against public vendor acquisitions read them from an environment variable or download them at a
pinned revision and check their SHA-256; no vendor file is committed. `fuzz/` holds the TDF
decoder's cargo-fuzz harness.

## Attribution and licence

`Apache-2.0 AND MIT`. The two halves came with different licences, and every notice of both is
kept; see `NOTICE.md`.

- TDF/TSF/miniTDF: fork of [MannLabs timsrust](https://github.com/MannLabs/timsrust) 0.6.6 by
  Sander Willems and contributors (`80e235a`); not affiliated with MannLabs. The MannLabs MIT
  notice is in `LICENSE`, the Sage MIT notice in `LICENSE-MIT-SAGE`, the tdfpy MIT notice in
  `LICENSE-MIT-TDFPY` and the Apache-2.0 text in `LICENSE-APACHE`; `Apache-2.0 AND MIT` keeps the
  obligations of those mixed origins. `UPSTREAM.md` records which upstream releases were
  reviewed.
- BAF: fork of OpenReadout by The OpenReadout Authors; not affiliated with OpenReadout. Licensed,
  as upstream, under either of the MIT licence (`LICENSE-MIT`) or the Apache License, Version 2.0
  (`LICENSE-APACHE`), at your option. Upstream's NOTICE is kept unchanged as
  `NOTICE-OPENREADOUT`.

No Bruker SDK code or binaries are included. rawbridge is not affiliated with or endorsed by
Bruker or any other instrument vendor.

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md),
[`fuzz/README.md`](fuzz/README.md), [RELEASING.md](RELEASING.md) and
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
