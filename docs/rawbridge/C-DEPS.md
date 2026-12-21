# C and C++ dependencies: rawbridge and sage-plus

Branch `rb/c-deps` (from `origin/main` f1f319a), 2026-12-19. Read-only survey. Nothing in the repo was
built. Sources: `Cargo.lock` and `cargo tree --offline --locked -e normal,build -i <crate>` in
this workspace; `Cargo.lock`, the crate manifests and the same `cargo tree` (with
`--manifest-path`, `--locked`, so no lockfile write) for sage-plus at 225aa95. sage-plus pins
rawbridge by git rev 982a9c7, so its rawbridge rows reflect that rev.

"C dep" means a crate that compiles bundled C or C++ (cc, cmake) or links a system C library.
"Default path" means the crate is built by a plain `cargo build` of the named package with its
default features.

## Status (branch `rb/hdf5-pure`, 2026-12-20)

Done: plan step 5. rawbridge_formats::hdf5fmt reads mzMLb and mz5 with `hdf5-pure` `=0.48.0` in every
build. Its new feature `hdf5-c-write` (default off) writes both mz5 and mzMLb with the HDF5 C
library in the HDF5 1.8 format, which pwiz reads; without it mzMLb is written by hdf5-pure in the
HDF5 1.10 format (pwiz cannot read it; a stderr note says so) and mz5 cannot be written. Blosc
mzMLb arrays are read with `blosc-decode` `=0.3.0`. rawbridge-cli: feature `mzmlb` is gone;
mzMLb read/write and mz5 read are in the default build. Release binaries:
`--features hdf5-c-write,pwiz-zlib-bytes`, so they write pwiz-readable mzMLb and mz5.

| package, features | lines before (main 37ab0e3) | lines after | `*-sys` crates with C before | after |
|---|---|---|---|---|
| `rawbridge-cli`, default | 168 | 178 | `zstd-sys` | `zstd-sys` |
| `rawbridge-cli`, release (`mzmlb` before, `hdf5-c-write` after, `pwiz-zlib-bytes`) | 181 | 188 | `hdf5-metno-sys`, `libz-sys`, `zstd-sys` | the same |
| `rawbridge --features mzmlb` | 101 | 98 | `hdf5-metno-sys`, `libz-sys` | none |

The default CLI gains 7 crates.io packages: `hdf5-pure`, `-core`, `-filter`, `-format`,
`-space`, `byteorder`, `blosc-decode` (all MIT and/or Apache-2.0, or Unlicense OR MIT), under the
40-crate threshold set for this step, so mzMLb and mz5 reading are not feature-gated.

What closes the gaps found in the evaluation below:

- vlen members of mz5 compounds: `crates/formats/src/hdf5fmt/pure.rs` resolves them from the global
  heap (collection parse, bounds-checked, cached), and a reference to no object is an error.
- hdf5-pure's dangling-reference writes: the round-trip guard (`src/verify.rs`) reads every file
  the writers produce, resolving every heap reference; with `hdf5-c-write` libhdf5 reads it too and
  the two readings must be value-equal. A test writes a vlen compound with hdf5-pure from raw
  bytes and checks the guard rejects it. mz5 is never written by hdf5-pure.
- pwiz compatibility: hdf5-pure 0.48 writes chunked, filtered or resizable datasets only in the
  HDF5 1.10 format (it refuses them under `LibVer::V18`, in `FileBuilder` and `repack`), and
  pwiz 3.0.26121 links HDF5 1.8.7, so pwiz cannot open mzMLb written by hdf5-pure (24 of 24
  oracle cells). The evaluation below checked read-back with libhdf5 1.14 only. Hence
  `hdf5-c-write` also writes mzMLb, and release binaries are built with it.
- Malformed input: each dataset's declared storage is checked against the file size (and
  chunks against a decode-expansion bound) before hdf5-pure reads it. Mutation tests
  (`crates/rawbridge-robustness`, `hdf5_*`, `ROBUSTNESS_PANIC_ABORTS=1 ROBUSTNESS_CASES=1000`):
  pwiz's DDA_IsolationWindow.mzMLb and BSA-FT-ETD.mz5 and an hdf5-pure-written mzMLb, 3000
  truncations and overwrites, 0 panics, hangs or allocations over 256 MiB. hdf5-pure therefore
  stays the reader for input (no C fallback needed).

## Status (branch `rb/c-features`, 2026-12-20)

Done: plan steps 1, 3 and 4 below. Measured with `cargo tree -e normal --prefix none | sort -u`
(no build):

| package, default features | lines before | lines after | `*-sys` crates with C before | after |
|---|---|---|---|---|
| `rawbridge-cli` | 180 | 168 | `hdf5-metno-sys`, `libz-sys`, `zstd-sys` | `zstd-sys` |
| `rawbridge` | 89 | 87 | `zstd-sys` | none |
| `rawbridge-cli --features mzmlb,pwiz-zlib-bytes` (release) | 180 | 181 | all three | all three |

(`linux-raw-sys` also appears; it is pure Rust.) What still pulls `zstd-sys` into the default CLI:
numcodec's `zstd-encode` (zstd array writing, for byte parity with pwiz) and `parquet` feature `zstd`
(mzPeak writer and miniTDF reader). Dropping it from the CLI needs the Parquet work in the zstd row.

- `rawbridge-cli` feature `mzmlb` (default off): HDF5. Without it, mzMLb/mz5 input or output is an
  error that says "rebuild with --features mzmlb".
- `rawbridge-cli` feature `pwiz-zlib-bytes` (default off): flate2's C zlib. Without it, zlib-rs.
- `rawbridge_msdata::numcodec`: zstd decoding on ruzstd 0.9.1 (equal to libzstd on all 6 pwiz fixture
  payloads and on random round trips); encoding on libzstd behind feature `zstd-encode` (off by
  default since `rb/rename`, which folded numcodec into rawbridge-msdata; rawbridge-cli turns it on).
- Release binaries and the parity harness build with `--features mzmlb,pwiz-zlib-bytes`
  (docs/rawbridge/PUBLISH.md, CI release build).

## Summary (survey, before `rb/c-features`)

- rawbridge library, default features (`thermo`, `bruker`, `mzml`, `mgf`): one C dep, zstd.
- rawbridge CLI (`rawbridge-cli`): zstd, C zlib, and HDF5 1.14 built from source with CMake.
- sage-plus `sage-cli`, default features (`mzmlb`, `cloud`): zstd, C zlib, HDF5 (old 0.8 bindings),
  blosc, LZF, SQLite (bundled), aws-lc.
- turso_core is gone (rb/bruker-sqlite): rawbridge-bruker (`tdf`) has its own read-only SQLite
  reader.
- No vendor reader needs HDF5. Agilent MassHunter `.d` is read from its own binary files
  (`crates/rawbridge-agilent`). HDF5 is only for the mzMLb and mz5 formats.

## Table

Effort is in agent-hours for the replacement itself, excluding parity reruns on the corpus.

| C dep | Pulled in by (path) | Default path? | Pure-Rust replacement | Cost |
|---|---|---|---|---|
| HDF5 1.14 (`hdf5-metno-sys` + `hdf5-metno-src`, CMake) | rawbridge: `rawbridge-cli` -> `rawbridge_formats::hdf5fmt` -> `hdf5-metno-sys` (`static`, `zlib`) -> `hdf5-metno-src`. Also `rawbridge` feature `mzmlb` (in `all-formats`). | Library: no (`mzmlb` is off). CLI: no since `rb/c-features` (feature `mzmlb`, off by default; on in release binaries). Before: yes, unconditional. | `hdf5-pure` 0.48 (pure Rust, MIT OR Apache-2.0). It reads every fixture value-equal and writes mzMLb that libhdf5 reads back value-equal. It cannot write mz5's compound types with variable-length members. See "hdf5-pure evaluation" below. | Biggest build cost (CMake, about a minute of C, needs cmake on PATH). With hdf5-pure: mzMLb read 4-6 h, mz5 read 8-12 h, mzMLb write 6-10 h. mz5 write is not covered: keep libhdf5 for it behind a feature, or add vlen-compound writing to hdf5-pure upstream (15-25 h). Byte-identical output to pwiz's HDF5 files is not possible either way; parity must be semantic. |
| HDF5 1.10-era (`hdf5-sys` 0.8.1 + `hdf5-src`, CMake) | sage-plus: `sage-cli` feature `mzmlb` -> `sage-cloudpath/mzmlb` -> `mzdata` 0.67.4 (`mzmlb`, `hdf5_static`) -> `hdf5` 0.8.1 -> `hdf5-sys` -> `hdf5-src`. | Yes (`mzmlb` is in `sage-cli` default). | Read mzMLb through rawbridge (`mzmlb` feature, or the hdf5-pure reader above). | Read side only, so the 4-6 h hdf5-pure mzMLb reader covers it. Until then, make `mzmlb` default-off in sage-cli. |
| c-blosc (`blosc-src`, CMake) | sage-plus: `mzdata` -> `hdf5` 0.8.1 feature `blosc` (fixed in mzdata's manifest). | Yes, with `mzmlb`. | Drop with HDF5. No fixture uses blosc; pwiz never writes it, but mzdata can (`with_blosc_zstd_compression`, opt-in). `blosc-decode` 0.3.0 (MIT, no dependencies, no unsafe) decodes Blosc 1.x with blosclz, lz4, zlib, zstd, shuffle and bitshuffle. | 0 h if dropped with HDF5. Reading blosc mzMLb through hdf5-pure's raw chunk list plus `blosc-decode`: 2-4 h. Writing our own decoder instead: 8-12 h. |
| liblzf (`lzf-sys`, cc) | sage-plus: `mzdata` -> `hdf5` 0.8.1 feature `lzf`. | Yes, with `mzmlb`. | `lzf` 1.0.0, already used by `rawbridge-bruker` (`tdf`), is a pure-Rust port (marked deprecated upstream, about 200 lines). | 0 h if dropped with HDF5. As an HDF5 filter in our subset: 1-2 h. |
| zlib (`libz-sys`, cc, static or system) | rawbridge: `rawbridge-cli` enables `flate2/zlib`; feature unification switches every `flate2` user in the binary to C zlib. Also `hdf5-metno-sys`/`-src`. sage-plus: `mzdata` feature `zlib` -> `flate2/zlib` (same unification, so rawbridge's msc crates get C zlib too); `hdf5-sys`/`hdf5-src`. | Library: no (msc crates ask for `zlib-rs`; BAF uses `rust_backend`). CLI: no since `rb/c-features` (feature `pwiz-zlib-bytes`, off by default; on in release binaries; HDF5 also brings it with `mzmlb`). sage-plus: yes, with `mzmlb`. | `zlib-rs` (already the backend for every msc crate) or `miniz_oxide`. | Drop-in API (flate2 backend switch). zlib-rs is about as fast as C zlib. Cost: compressed bytes differ from pwiz in 8 of 10 encoder cases (`docs/differences/numcodec.md`); decoded values are identical. The CLI keeps C zlib on purpose for byte parity. HDF5 also needs C zlib, so zlib only goes when HDF5 goes. sage-plus: switch mzdata `zlib` to `zlib-rs`, 0.5 h. |
| zstd (`zstd-sys`, cc) | rawbridge: `rawbridge_msdata::numcodec` -> `zstd` 0.13 (non-optional; read and write of zstd mzML arrays); `rawbridge_formats::mzpeak` and `rawbridge-bruker` (`tdf`) feature `minitdf` -> `parquet` 60 feature `zstd` -> `zstd` 0.14. sage-plus: rawbridge_msdata::numcodec via rawbridge; `sage-cli` and `sage-cloudpath` -> `parquet` feature `zstd` (Parquet output). | Library: no since `rb/c-features` (numcodec decodes with ruzstd; libzstd only behind `zstd-encode`, which the library leaves off). CLI: yes (`zstd-encode` and Parquet). Before: yes, everywhere. | Decode: `ruzstd` 0.9 (already in the tree, used by `rawbridge-bruker` (`tdf`)). Encode: `ruzstd` has an encoder but only low levels, and its bytes differ from libzstd. Parquet 60 has no pure-Rust zstd backend. | numcodec decode on ruzstd: 2-3 h, slower than libzstd (roughly 1.5-3x on decode, unmeasured here). numcodec encode: loses the 6/6 byte match with pwiz zstd; keep libzstd behind a feature. Parquet: write with snappy (`snap` is pure Rust) or uncompressed; reading third-party zstd Parquet (miniTDF) still needs libzstd or a parquet codec patch, 6-10 h. Hardest to remove fully. |
| SQLite (`libsqlite3-sys`, `bundled`, cc) | sage-plus: `sage-cloudpath` -> `rusqlite` 0.41 (`bundled`) -> `libsqlite3-sys`. Used read-only in `src/denoise.rs` (TDF `Frames`, `GlobalMetadata`, `PRAGMA table_info`). Tests also write `analysis.tdf` fixtures with it. | Yes (non-optional). | The planned rawbridge read-only SQLite table reader, exposed from `rawbridge-bruker` (`tdf`). Tests: keep rusqlite as a dev-dependency (not shipped) or commit fixture files. | Covered by the planned reader. Port of denoise.rs to it: 2-3 h once the reader exists. |
| SQLite engine (was `turso_core` 0.8.2) | rawbridge: none since branch `rb/bruker-sqlite`. `rawbridge-bruker` (`tdf`) reads `analysis.tdf`/`.tsf` with its own read-only reader (`src/sqlite.rs`, `src/sql_ddl.rs`): pages, table and `WITHOUT ROWID` b-trees, overflow chains, records, `CREATE TABLE` column lists, `SELECT * FROM table` views and Bruker's `Properties` view; no SQL engine, no WAL. | No. | Done (rb/bruker-sqlite). | Pure Rust, no C, no build script. Dependency lines (`cargo tree -e normal --prefix none \| sort -u \| wc -l`): `-p rawbridge-bruker-tdf` 185 -> 12, `-p rawbridge --features bruker` 249 -> 91; Cargo.lock loses 127 packages. Cold `cargo build --release -p rawbridge-bruker-tdf` (fresh target dir, 8 jobs, ajs exclusive): 36.4 s -> 2.3 s. Same rows as turso on 14 files (6,731,362 rows). Equal to python3's sqlite3 value for value on every table and the `Properties` view of 6 files (16,076,739 rows). Other views return `Unsupported`. |
| AWS-LC (`aws-lc-sys`, CMake + cc) | sage-plus: `sage-cli` feature `cloud` -> `sage-cloudpath/cloud` -> `object_store` 0.14.1 (`aws`, `gcp`, `azure`) -> `aws-lc-rs` -> `aws-lc-sys`. The same features turn on `reqwest/rustls`, and rustls uses aws-lc-rs as its provider. | Yes (`cloud` is in sage-cli default). | `rustls-rustcrypto` provider (pure Rust, young, not audited). `ring` is not a replacement: it also compiles C and assembly. object_store's `aws-base`/`gcp-base`/`azure-base` features omit aws-lc-rs, but then the TLS provider and GCP request signing must be supplied by us. | Largest build cost after HDF5 (CMake, needs a C compiler; on Windows also NASM or the prebuilt path). Swapping crypto: 8-12 h plus risk on GCP service-account signing. Cheaper: make `cloud` default-off, 0.5 h. |
| ring (C + asm) | sage-plus `Cargo.lock` only (via `rustls-webpki`, `quinn-proto`). | No: `cargo tree -i ring --target all` prints nothing for sage-cli, so it is not built. | Not needed. | None. It returns if someone picks rustls's `ring` provider. |
| Target-only build scripts | `generator` (cc; via `loom`/`shuttle` under `cfg(loom)`/`cfg(shuttle)`), `iana-time-zone-haiku` (Haiku only), `errno-dragonfly` (sage-plus, DragonFly only). | No on Linux, macOS, Windows. | Not needed. | None. |

Not found in either lockfile: openssl-sys, bzip2-sys, lzma-sys, mimalloc, jemalloc, lz4-sys,
zlib-ng. `crc-fast`, `snap`, `sysinfo`, `core-foundation-sys` and `security-framework-sys` compile
no C (the last two bind macOS system frameworks).

## Proposed default-off features

Items 1-3 are done on `rb/c-features` (feature `zstd-encode` instead of `zstd-c`, see Status).

1. `rawbridge-cli`: make `rawbridge_formats::hdf5fmt` optional behind `mzmlb` (default-off), and pull
   `rawbridge` with `all-formats` minus `mzmlb`. Without it: no mzMLb or mz5 input, no
   `--mzMLb` or `--mz5` output. Every vendor reader, mzML, mzXML, MGF, MS1/MS2 and mzPeak
   still work. Release binaries for the parity harness turn it on.
2. `rawbridge-cli`: move `flate2/zlib` behind a `pwiz-zlib-bytes` feature (default-off).
   Without it: zlib-compressed arrays are written by zlib-rs. Values are identical; bytes and
   `encodedLength` can differ from pwiz. The parity harness turns it on.
3. `rawbridge_msdata::numcodec`: `zstd-c` feature (default on for now, see plan step 4). Without
   it: zstd arrays decode through ruzstd; writing zstd arrays returns an error or falls back
   to zlib.
4. sage-plus (proposal only, its owners decide): `mzmlb` and `cloud` default-off in
   `sage-cli`. Without `mzmlb`: no mzMLb input. Without `cloud`: no `s3://`, `gs://`,
   `az://` paths; local files only. Also switch mzdata's `zlib` feature to `zlib-rs`.
5. `rawbridge-bruker` (`tdf`): nothing to gate; turso_core is replaced by its own reader.

## Plan, in priority order

1. Feature-gate HDF5 in `rawbridge-cli` (step 1 above). Removes CMake and the HDF5 build from
   the default CLI. 1-2 h.
2. Done on rb/bruker-sqlite: own read-only SQLite reader, `turso_core` dropped (127 lock
   packages, the `=0.8.2` pin). sage-plus can then drop `rusqlite`. 10-16 h, plus 2-3 h for sage-plus.
3. Gate C zlib in the CLI (step 2 above). With step 1, a default CLI build compiles only
   zstd. 0.5 h.
4. Decode zstd with ruzstd in numcodec; keep libzstd behind `zstd-c` for writing and for
   Parquet. Makes the rawbridge library default build C-free. 3-5 h with tests.
5. Done on `rb/hdf5-pure`: `hdf5fmt` on hdf5-pure for mzMLb read and write and mz5 read, so these
   work without the C library. libhdf5 writes mz5 and pwiz-readable mzMLb behind `hdf5-c-write`.

## hdf5-pure evaluation

Date 2026-12-19. Crate `hdf5-pure` 0.48.0 (crates.io; MIT OR Apache-2.0; not 0.34 as first
noted). It has no C: its whole tree is its own four sub-crates plus `flate2` on
`miniz_oxide`. A scratch crate outside the repo read and wrote the oracle fixtures with
hdf5-pure and checked every value against libhdf5 (`hdf5-metno-sys` 0.12.8). It ran once
through ajs (job 4986). rawbridge was not changed.

### HDF5 features our code uses

- mzMLb: rank-1 chunked datasets of `char`, `int64`, `float`, `double` and 1-byte opaque
  (numpress). Filters: shuffle, deflate, fletcher32. One fixed-length string attribute
  (`version`). Unlimited max size, grown with `H5Dset_extent`, written by hyperslab.
- mz5: rank-1 datasets of integers, floats and compound types. Ten of the compound datasets
  have variable-length members: vlen strings and vlen sequences of compounds (for example
  `SpectrumMetaData`, `Run`, `ControlledVocabulary`). Filters: shuffle and deflate.
- Both: root-group listing, `H5Lexists`, partial (hyperslab) reads, cache settings.

### Results

| Check | Files | Datasets | Result |
|---|---|---|---|
| Read, pwiz files (`oracle-hdf5/out`) | 36 (24 mzMLb, 12 mz5) | 899 over all 73 files | All values equal to libhdf5, including every vlen compound. |
| Read, our files (`oracle-hdf5/candidate`) | 36 (24 mzMLb, 12 mz5) | (above) | All values equal. |
| Read, mzdata-written `tiny.mzMLb` | 1 | (above) | All values equal. Its root attribute is a vlen string; read fine. |
| Write mzMLb (rewrite of our files), read back by libhdf5 | 24 | all | 24 of 24 value-equal, attributes included. |
| Write mz5 (rewrite of our files), read back by libhdf5 | 12 | 16-23 per file | 0 of 12. Plain datasets are fine; the 9-10 vlen compound datasets per file fail to read. |
| Byte-identical to our writer's output | 36 | - | 0 of 36. Bytes differ from offset 8 (superblock version). |

### Reading

- hdf5-pure reads all the datatypes, layouts and filters above.
- Its public API does not resolve vlen members inside compounds. `read_raw` returns the
  global-heap IDs. The scratch crate needed its own 40-line global-heap reader to get the
  values. A port of the mz5 reader needs the same.
- Fixed and vlen string attributes come back as `AsciiStringSized` and `VarLenString`. The
  text matched libhdf5 in every file.
- It supports row-range reads (`read_raw_rows`), which matches how our readers fetch one
  spectrum at a time.

### Writing

- mzMLb: every dataset, filter and attribute was written and read back value-equal.
- mz5: hdf5-pure has no API to write compound types with vlen members (its compatibility
  table marks this unsupported). Worse, `with_raw_data` accepted such data without an error
  and wrote dangling global-heap references. libhdf5 then fails to read those datasets.
  Any use of hdf5-pure for mz5 output needs a guard against this.
- Not byte-identical, and not close. hdf5-pure writes a version 3 superblock by default (we
  write version 2) and newer chunk indexes. Its mzMLb files are 0.1-63% smaller: about half
  for small compressed files (30714 vs 16303 bytes), 0.1% for large uncompressed ones. `with_libver_bounds` can
  ask for the 1.8 format; not tried. Our files are not byte-identical to pwiz's either, so
  parity stays semantic.
- Its deflate uses miniz_oxide, so compressed chunk bytes would also differ from libhdf5's
  zlib. Decoded values do not.

### Blosc

- No fixture uses blosc. All filters seen: deflate (1), shuffle (2), fletcher32 (3).
- pwiz never writes blosc. mzdata can (`with_blosc_zstd_compression`), so third-party
  mzMLb with filter 32001 can exist. Our libhdf5 build has no blosc plugin, so rawbridge
  cannot read those files today either.
- hdf5-pure has no filter plugin hook. It does list each chunk's file address and stored
  size (`Dataset::chunks`), so blosc datasets can be read by decoding those chunks ourselves.
- `blosc-decode` 0.3.0 (MIT, no runtime dependencies, `forbid(unsafe_code)`) decodes Blosc
  1.x: blosclz, lz4, zlib, zstd, byte shuffle and bitshuffle. It decoded its c-blosc
  reference chunk (lz4 + shuffle) correctly in the scratch run.
- Using it: 2-4 h (chunk list + decode + tests). Writing our own instead: 8-12 h (framing
  2 h, blosclz 2-3 h, lz4/zlib/zstd through existing pure-Rust crates 1-2 h, shuffle and
  bitshuffle 1-2 h, tests 2-3 h).

### Recommendation

- Use hdf5-pure for mzMLb read and write and for mz5 read. Costs: mzMLb read 4-6 h, mz5
  read 8-12 h (global-heap reader and compound decoding), mzMLb write 6-10 h. Parity reruns
  on top.
- Keep libhdf5 for mz5 writing only, behind an opt-in feature. The alternative is adding
  vlen-compound writing to hdf5-pure upstream, 15-25 h.
- Add blosc reading with `blosc-decode` only if a user brings a blosc mzMLb.
- Risk: hdf5-pure is large (about 34,000 lines in the main crate) and young (0.48, frequent
  releases). Pin it and keep the libhdf5 oracle test as the cross-check.
