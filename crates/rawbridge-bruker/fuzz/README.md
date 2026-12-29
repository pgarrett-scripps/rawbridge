# Bounded parser fuzzing

This is a standalone unpublished cargo-fuzz workspace. It runs `rawbridge_bruker::tdf::fuzzing`, which reaches the private decoders and row parsers and is compiled only with `--cfg fuzzing` (cargo-fuzz sets it; for `cargo check` and `cargo test` here use `RUSTFLAGS="--cfg fuzzing"`). The normal library exposes no raw-buffer decoder API and has no libFuzzer dependency.

```sh
cargo +1.97.1 install cargo-fuzz --version 0.13.2 --locked
cargo +nightly-2026-09-25 fuzz build --dev
cargo +nightly-2026-09-25 fuzz run decoder --dev -- -max_total_time=30 -timeout=5 -rss_limit_mb=1024 -max_len=65536 -seed=20260926
cargo +nightly-2026-09-25 fuzz run schema_calibration --dev -- -max_total_time=30 -timeout=5 -rss_limit_mb=1024 -max_len=32768 -seed=20260926
cargo +nightly-2026-09-25 fuzz run spectrum_blobs --dev -- -max_total_time=30 -timeout=5 -rss_limit_mb=1024 -max_len=32768 -seed=20260926
mkdir -p corpus/sqlite # the seeds are the databases of the test fixtures
cargo +nightly-2026-09-25 fuzz run sqlite --dev corpus/sqlite ../tests/fixtures/tdf ../../rawbridge/tests/bruker_fixtures -- -max_total_time=30 -timeout=10 -rss_limit_mb=1024 -max_len=65536 -seed=20260926
```

The decoder target limits scans, peaks and decoded output before calling the production implementation. Its seeds include independent LZF and checked Zstandard fixtures. The schema target turns a JSON object into a typed SQLite row and exercises strict typed frame extraction, bounds checking and the mass and mobility models of the acquisition and of a recalibration. Its seeds are derived from the attributed fixtures documented in `NOTICE.md`.

The sqlite target takes a whole database file: every table through the crate's own SQLite reader (`src/tdf/sqlite.rs`), then the TDF, TSF and recalibration readers above it.

Fuzzing uses AddressSanitizer and development-only libFuzzer C++ tooling. The shipped reader remains a Rust-only runtime. The root workspace's CI checks that the targets compile and does not run them. A short fuzz run is a regression check, not proof that every malformed input is safe. Retain minimized crash inputs as ordinary regression fixtures after review.

Both development and optimized runs retain AddressSanitizer.
