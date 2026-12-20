# C and C++ dependencies: rawbridge and sage-plus

Branch `rb/c-deps` (from `origin/main` f1f319a), 2026-12-19. Read-only survey. Nothing was
built. Sources: `Cargo.lock` and `cargo tree --offline --locked -e normal,build -i <crate>` in
this workspace; `Cargo.lock`, the crate manifests and the same `cargo tree` (with
`--manifest-path`, `--locked`, so no lockfile write) for sage-plus at 225aa95. sage-plus pins
rawbridge by git rev 982a9c7, so its rawbridge rows reflect that rev.

"C dep" means a crate that compiles bundled C or C++ (cc, cmake) or links a system C library.
"Default path" means the crate is built by a plain `cargo build` of the named package with its
default features.

## Summary

- rawbridge library, default features (`thermo`, `bruker`, `mzml`, `mgf`): one C dep, zstd.
- rawbridge CLI (`rawbridge-cli`): zstd, C zlib, and HDF5 1.14 built from source with CMake.
- sage-plus `sage-cli`, default features (`mzmlb`, `cloud`): zstd, C zlib, HDF5 (old 0.8 bindings),
  blosc, LZF, SQLite (bundled), aws-lc.
- turso_core compiles no C in our build. It is still 193 of the 262 crates in the rawbridge
  library's default tree.
- No vendor reader needs HDF5. Agilent MassHunter `.d` is read from its own binary files
  (`crates/rawbridge-agilent`). HDF5 is only for the mzMLb and mz5 formats.

## Table

Effort is in agent-hours for the replacement itself, excluding parity reruns on the corpus.

| C dep | Pulled in by (path) | Default path? | Pure-Rust replacement | Cost |
|---|---|---|---|---|
| HDF5 1.14 (`hdf5-metno-sys` + `hdf5-metno-src`, CMake) | rawbridge: `rawbridge-cli` -> `rawbridge-msc-hdf5fmt` -> `hdf5-metno-sys` (`static`, `zlib`) -> `hdf5-metno-src`. Also `rawbridge` feature `mzmlb` (in `all-formats`). | Library: no (`mzmlb` is off). CLI: yes, `msc-hdf5fmt` is an unconditional dependency and `rawbridge` is pulled with `all-formats`. | Own HDF5 subset in `hdf5fmt`: superblock v0/v2, object headers, contiguous and chunked layout (B-tree v1/v2), deflate and shuffle filters. That covers mzMLb as pwiz writes it. No mature pure-Rust HDF5 writer is known; not checked online. | Biggest build cost (CMake, about a minute of C, needs cmake on PATH). Read-only subset: 15-25 h. Writer (mzMLb only): another 20-30 h. mz5 uses compound types: another 10-15 h. Byte-identical output to pwiz's HDF5 files is unlikely; parity must be semantic. |
| HDF5 1.10-era (`hdf5-sys` 0.8.1 + `hdf5-src`, CMake) | sage-plus: `sage-cli` feature `mzmlb` -> `sage-cloudpath/mzmlb` -> `mzdata` 0.67.4 (`mzmlb`, `hdf5_static`) -> `hdf5` 0.8.1 -> `hdf5-sys` -> `hdf5-src`. | Yes (`mzmlb` is in `sage-cli` default). | Read mzMLb through rawbridge (`mzmlb` feature, or the read-only subset above). | Read side only, so the 15-25 h reader covers it. Until then, make `mzmlb` default-off in sage-cli. |
| c-blosc (`blosc-src`, CMake) | sage-plus: `mzdata` -> `hdf5` 0.8.1 feature `blosc` (fixed in mzdata's manifest). | Yes, with `mzmlb`. | Drop with HDF5. A pure-Rust blosc decoder is only needed if real mzMLb files use the blosc filter; pwiz writes zlib. | 0 h if dropped with HDF5. Blosc decode (shuffle + lz4/zstd): 6-10 h if ever needed. |
| liblzf (`lzf-sys`, cc) | sage-plus: `mzdata` -> `hdf5` 0.8.1 feature `lzf`. | Yes, with `mzmlb`. | `lzf` 1.0.0, already used by `rawbridge-bruker-tdf`, is a pure-Rust port (marked deprecated upstream, about 200 lines). | 0 h if dropped with HDF5. As an HDF5 filter in our subset: 1-2 h. |
| zlib (`libz-sys`, cc, static or system) | rawbridge: `rawbridge-cli` enables `flate2/zlib`; feature unification switches every `flate2` user in the binary to C zlib. Also `hdf5-metno-sys`/`-src`. sage-plus: `mzdata` feature `zlib` -> `flate2/zlib` (same unification, so rawbridge's msc crates get C zlib too); `hdf5-sys`/`hdf5-src`. | Library: no (msc crates ask for `zlib-rs`; BAF uses `rust_backend`). CLI: yes. sage-plus: yes, with `mzmlb`. | `zlib-rs` (already the backend for every msc crate) or `miniz_oxide`. | Drop-in API (flate2 backend switch). zlib-rs is about as fast as C zlib. Cost: compressed bytes differ from pwiz in 8 of 10 encoder cases (`docs/differences/numcodec.md`); decoded values are identical. The CLI keeps C zlib on purpose for byte parity. HDF5 also needs C zlib, so zlib only goes when HDF5 goes. sage-plus: switch mzdata `zlib` to `zlib-rs`, 0.5 h. |
| zstd (`zstd-sys`, cc) | rawbridge: `rawbridge-msc-numcodec` -> `zstd` 0.13 (non-optional; read and write of zstd mzML arrays); `rawbridge-msc-mzpeak` and `rawbridge-bruker-tdf` feature `minitdf` -> `parquet` 60 feature `zstd` -> `zstd` 0.14. sage-plus: msc-numcodec via rawbridge; `sage-cli` and `sage-cloudpath` -> `parquet` feature `zstd` (Parquet output). | Yes, everywhere: the rawbridge library default reaches numcodec through msc-io. | Decode: `ruzstd` 0.9 (already in the tree, used by `rawbridge-bruker-tdf`). Encode: `ruzstd` has an encoder but only low levels, and its bytes differ from libzstd. Parquet 60 has no pure-Rust zstd backend. | numcodec decode on ruzstd: 2-3 h, slower than libzstd (roughly 1.5-3x on decode, unmeasured here). numcodec encode: loses the 6/6 byte match with pwiz zstd; keep libzstd behind a feature. Parquet: write with snappy (`snap` is pure Rust) or uncompressed; reading third-party zstd Parquet (miniTDF) still needs libzstd or a parquet codec patch, 6-10 h. Hardest to remove fully. |
| SQLite (`libsqlite3-sys`, `bundled`, cc) | sage-plus: `sage-cloudpath` -> `rusqlite` 0.41 (`bundled`) -> `libsqlite3-sys`. Used read-only in `src/denoise.rs` (TDF `Frames`, `GlobalMetadata`, `PRAGMA table_info`). Tests also write `analysis.tdf` fixtures with it. | Yes (non-optional). | The planned rawbridge read-only SQLite table reader, exposed from `rawbridge-bruker-tdf`. Tests: keep rusqlite as a dev-dependency (not shipped) or commit fixture files. | Covered by the planned reader. Port of denoise.rs to it: 2-3 h once the reader exists. |
| SQLite engine (`turso_core` 0.8.2) | rawbridge: `rawbridge-bruker-tdf` -> `turso_core` (`fs`, `uuid`, `json`, `pure-rust-crypto`, default features off). Reached by `rawbridge` default feature `bruker`. | Yes. | Planned: own read-only SQLite reader (decided by Ty, not started). | turso_core is pure Rust. With our features it compiles no C: `pure-rust-crypto` sets `aegis/pure-rust` (aegis's build.rs returns early; on macOS and Android turso forces it anyway); `simsimd` (C) sits behind the `simd` feature, which is off; `libloading` only calls the system `dlopen`. Remaining costs: `cc` is still built as aegis's build-dependency, turso's build.rs shells out to `git`, it pins `=0.8.2`, and it brings 193 crates. Read-only reader (file header, B-tree table pages, overflow pages, record format, `sqlite_schema`; no WAL, no indexes): 10-16 h. |
| AWS-LC (`aws-lc-sys`, CMake + cc) | sage-plus: `sage-cli` feature `cloud` -> `sage-cloudpath/cloud` -> `object_store` 0.14.1 (`aws`, `gcp`, `azure`) -> `aws-lc-rs` -> `aws-lc-sys`. The same features turn on `reqwest/rustls`, and rustls uses aws-lc-rs as its provider. | Yes (`cloud` is in sage-cli default). | `rustls-rustcrypto` provider (pure Rust, young, not audited). `ring` is not a replacement: it also compiles C and assembly. object_store's `aws-base`/`gcp-base`/`azure-base` features omit aws-lc-rs, but then the TLS provider and GCP request signing must be supplied by us. | Largest build cost after HDF5 (CMake, needs a C compiler; on Windows also NASM or the prebuilt path). Swapping crypto: 8-12 h plus risk on GCP service-account signing. Cheaper: make `cloud` default-off, 0.5 h. |
| ring (C + asm) | sage-plus `Cargo.lock` only (via `rustls-webpki`, `quinn-proto`). | No: `cargo tree -i ring --target all` prints nothing for sage-cli, so it is not built. | Not needed. | None. It returns if someone picks rustls's `ring` provider. |
| Target-only build scripts | `generator` (cc; via `loom`/`shuttle` under `cfg(loom)`/`cfg(shuttle)`), `iana-time-zone-haiku` (Haiku only), `errno-dragonfly` (sage-plus, DragonFly only). | No on Linux, macOS, Windows. | Not needed. | None. |

Not found in either lockfile: openssl-sys, bzip2-sys, lzma-sys, mimalloc, jemalloc, lz4-sys,
zlib-ng. `crc-fast`, `snap`, `sysinfo`, `core-foundation-sys` and `security-framework-sys` compile
no C (the last two bind macOS system frameworks).

## Proposed default-off features

1. `rawbridge-cli`: make `msc-hdf5fmt` optional behind `mzmlb` (default-off), and pull
   `rawbridge` with `all-formats` minus `mzmlb`. Without it: no mzMLb or mz5 input, no
   `--mzMLb` or `--mz5` output. Every vendor reader, mzML, mzXML, MGF, MS1/MS2 and mzPeak
   still work. Release binaries for the parity harness turn it on.
2. `rawbridge-cli`: move `flate2/zlib` behind a `pwiz-zlib-bytes` feature (default-off).
   Without it: zlib-compressed arrays are written by zlib-rs. Values are identical; bytes and
   `encodedLength` can differ from pwiz. The parity harness turns it on.
3. `rawbridge-msc-numcodec`: `zstd-c` feature (default on for now, see plan step 4). Without
   it: zstd arrays decode through ruzstd; writing zstd arrays returns an error or falls back
   to zlib.
4. sage-plus (proposal only, its owners decide): `mzmlb` and `cloud` default-off in
   `sage-cli`. Without `mzmlb`: no mzMLb input. Without `cloud`: no `s3://`, `gs://`,
   `az://` paths; local files only. Also switch mzdata's `zlib` feature to `zlib-rs`.
5. `rawbridge-bruker-tdf`: no feature needed for turso; it is pure Rust today. The planned
   reader replaces it outright.

## Plan, in priority order

1. Feature-gate HDF5 in `rawbridge-cli` (step 1 above). Removes CMake and the HDF5 build from
   the default CLI. 1-2 h.
2. Build the read-only SQLite table reader and drop `turso_core`. Removes 190-odd crates and
   the `=0.8.2` pin; sage-plus can then drop `rusqlite`. 10-16 h, plus 2-3 h for sage-plus.
3. Gate C zlib in the CLI (step 2 above). With step 1, a default CLI build compiles only
   zstd. 0.5 h.
4. Decode zstd with ruzstd in numcodec; keep libzstd behind `zstd-c` for writing and for
   Parquet. Makes the rawbridge library default build C-free. 3-5 h with tests.
5. Pure-Rust mzMLb reader subset in `hdf5fmt`, so mzMLb input works without the C library;
   writing stays behind `mzmlb`. 15-25 h. Only worth it if users need mzMLb input in default
   builds.
