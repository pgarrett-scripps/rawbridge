# Parity harness

Owner: S0-parity. Proves the msconvert-rs clone against ProteoWizard msconvert 3.0.26121 (`ed8dc8a`), run from
the docker image `proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a`.
Background: `docs/clone/research/parity-data.md` and `docs/clone/research/output-formats.md`.

The entry point is `parity/parity` (a `uv run` wrapper; Python 3.12, numpy, lxml). No `just` needed.

## Everyday use

The candidate is the drop-in binary named `msconvert`, which the default build no longer produces. Build it
with the `msconvert-bin` feature (same code path and output as `rawbridge convert`), plus `mzmlb` (mzMLb and mz5
cells) and `pwiz-zlib-bytes` (C zlib, so zlib cells can reach tier B/C), the release configuration:

```
cargo build --release --locked -p rawbridge-cli --features msconvert-bin,hdf5-c-write,pwiz-zlib-bytes
parity/parity run --candidate target/release/msconvert --fixtures 'pwiz-mzml-*' --cells 'default,32-zlib-noindex'
parity/parity run --candidate target/release/msconvert --filter-cells 'filter-msLevel' --msdiff
parity/parity cells --fixtures pwiz-mzml-thermo-ltqvelos        # list cells and oracle cache state
parity/parity compare ORACLE_FILE CANDIDATE_FILE [--precision 1e-6]   # one-off file or directory compare
```

`run` writes `matrix.json` and `summary.md` to `~/.cache/msconvert-rs/parity/results/<checkout name>/` (never inside a source tree; `--out FILE` or `--out DIR`, or `$MSPARITY_RESULTS`) and exits non-zero if
any selected cell is below tier A. A failing cell's first difference names the element path, native ID, array
index and both values, for example
`/spectrum[0 id='controllerType=0 controllerNumber=1 scan=1']/binaryDataArrayList[0]/binaryDataArray[0] [MS:1000514 m/z array][0]: array value beyond tolerance`.
Candidate outputs of failing cells are kept under `~/.cache/msconvert-rs/parity/candidate/` (path in the
matrix); passing ones are deleted (`--keep` keeps them).

Heavy cells (vendor input over 50 MB) are not run in the foreground: `run` and `oracle` re-submit themselves
through `ajs` (cpu 2, memory from input size) and wait, unless they are already inside an ajs job
(`$AJS_CPU` set) or `--no-ajs` is given.

## Commands

| Command | What it does |
| --- | --- |
| `fixtures list\|check\|fetch\|hash PATH...` | list the manifest; verify size and SHA-256; extract tarballs / download URLs into `~/.cache/msconvert-rs/fixtures/`; hash a new file or directory |
| `cells` | expand fixtures x cell sets, show oracle cache state |
| `oracle` | run (or reuse) oracle conversions for the selected cells (`--jobs N`, `--force`) |
| `seed` | submit `ajs` jobs that fill the oracle cache: chunks under 25 min (`--chunk-minutes`), cpu 2, heavy inputs one cell per job, chained with `--after-ok` (`--no-chain` to disable), `--dry-run` to plan |
| `run --candidate BIN` | run the candidate for every selected cell, compare with the oracle, write the matrix. `--candidate docker-oracle` runs the oracle image itself (self-test) |
| `compare A B` | tier A/B/C compare of two files or two output directories |
| `msdiff A B` | the image's `msdiff` on two files (index removed and input location masked on both) |
| `selftest` | everything through `compare_dirs`: oracle vs oracle (C; E for error cells; A(truncated) for crashed writes) and probes on cached outputs: metadata edits, tolerance edges, index corruption/presence, gz, error-cell stderr, staging vs foreign location |
| `cache` | oracle cache size |
| `report-differences MATRIX [--out FILE]` | group every cell below tier C by cause (rules in `report.py`) and write the appendix `docs/differences/matrix-cells.md` |

Selection flags on every command: `--fixtures GLOB[,GLOB]`, `--cells GLOB[,GLOB]` (alias `--filter-cells`;
matches the cell id or the full `fixture::cell` key), `--cell-file FILE`.

## Manifest (`parity/fixtures.toml`)

Each `[[fixture]]` has `id`, one of `path` / `archive`+`member` / `url`, `sha256`, `size`, `vendor`,
`input_format`, `mode`, `licence`, `cellsets`, optional `precision` and `tags`. Paths use `${PWIZ}` (the pwiz
checkout at `~/.cache/msconvert-rs/pwiz`), `${FIXTURES}` (extraction dir) or `~`. Fixture data is never
committed; `~/Data` files are referenced read-only, never copied. Directory inputs (Bruker `.d`, Waters `.raw`)
are hashed as a tree.

`[cellset.NAME]` tables list cells `{ id, args, kind }`. Standard sets:

- `vendor`: `default`, `32-zlib-noindex` (`--32 --zlib --noindex`, the pwiz reference mode).
- `vendor-tims-local`: local timsTOF files only. `default-first50k` and `32-zlib-noindex-first50k` (same flags
  plus `--filter "index 0-49999"`) and `combineIMS`. A full default conversion writes one spectrum per frame and
  scan: measured ~29 GB per cell for the 132 MB timsTOF HT file, ~100 GB projected for the SCP file, which is
  over the oracle cache budget.
- `open-formats`: `default`, `32-zlib-noindex`, `64`, `numpress-all` (`-n`), `gzip` (`-g`), `mzXML`, `mgf`,
  `ms1`, `ms2`, `cms1`, `cms2`, `text`.
- `filters`: one cell per spectrum filter in `docs/clone/research/filters.json` with typical arguments, plus
  `--chromatogramFilter "index 0"`. Run on mzML input only, so no vendor reader is needed. Not covered:
  `mzRefiner` and `diaUmpire` (they need identification / params files). A filter that does not apply to a
  fixture is still a valid cell: the candidate must reproduce the oracle's output or exit code.

To add cells for your unit, add a `[cellset.*]` or extend a fixture's `cellsets`, then `parity seed`.
`parity fixtures hash PATH` prints `sha256` and `size` for a new fixture.

## Oracle cache

`~/.cache/msconvert-rs/oracle/<input-sha256>/<hash of input name + args + oracle image>/` holds `out/` (exactly
what msconvert wrote), `stdout.txt`, `stderr.txt` and `meta.json` (docker argv, wine argv, exit code, duration,
output SHA-1/SHA-256, image). Entries written before the image joined the key are still found when their
meta.json names the same image. A vendor run is mounted at `/in` as a writable copy made for that
call and thrown away after it; an open-format input's parent directory is mounted read-only (why:
[docs/differences/oracle-read-only.md](../docs/differences/oracle-read-only.md)). The output is mounted at
`/out`, the container runs in `/` and msconvert gets `in/<name> -o out <args>`, so `sourceFile/@location` is
`file:///Z:\in` (`file://Z:\in\<name>.d` for vendor directories). Bind-mounting a `.d` directory directly
fails in Wine ("Specified path is not a directory"), hence the parent mount. Inputs outside the harness caches
(`~/Data`) have their SHA-256 re-checked (stat-cached) before every oracle run.

The candidate runs the same way from a staging directory (`cwd`) whose `in` points at the input directory, so
the `MS:1001885` command line is identical on both sides. For inputs under `~/Data`, `in` points at a verified,
write-protected copy under `~/.cache/msconvert-rs/parity/inputs/<sha256>/`, never into `~/Data`. Only that
exact staging path is masked in locations (also in the POSIX form `file:////home/...`).

## Tiers

- **A, semantic (acceptance bar).** Same exit code and output file names; then per file:
  - mzML: mzML root attributes, every metadata list (cvList, fileDescription with sourceFiles and SHA-1,
    referenceableParamGroupList, samples, software, scanSettings, instrumentConfiguration, dataProcessing),
    run, spectrumList/chromatogramList attributes, and every spectrum and chromatogram in order: all attributes
    except `encodedLength`, all cvParams and userParams by position (paramGroup refs expanded),
    scanList/scan/scanWindow, precursor/isolationWindow/selectedIon/activation, product, and decoded arrays.
    Streaming, so multi-GB files work.
  - Indexed iff the oracle is indexed. The index is checked exactly, also inside `.gz` outputs: one entry per
    spectrum and chromatogram, in document order, with the element's id and the byte position of its `<`;
    indexListOffset and fileChecksum (mzXML: offsets per scan, indexOffset, sha1).
  - mzXML: msRun, parentFile, msInstrument, dataProcessing, every scan attribute, precursorMz, decoded peaks.
  - MGF, MS1/MS2: every record field in order and every peak. CMS1/CMS2: every binary header field, charge and
    EZ entries, and the zlib peak arrays. `--text`: line by line, `binary:` lines as arrays.
  - When the oracle exit code is non-zero, or neither side wrote output, stderr must match too (only the Wine
    path spelling is normalised: backslashes, `Z:`).
  - Masked: the input directory in `sourceFile/@location` (and mzXML `parentFile/@fileName`), and the
    MS1/MS2/CMS `CreationDate` header.
- **E, error matches.** No output on either side; exit code and stderr match. Passes, never C.
- **A(truncated).** msconvert crashed mid-write; both files have the same length and last 4 KB and agree up to
  the cut. Passes.
- **B, canonical text.** Identical bytes after masking the input location, index offsets, indexListOffset,
  fileChecksum / sha1, and CreationDate.
- **C, byte-exact.** Identical SHA-1.
- **UB.** Cells listed in `[[oracle_ub]]` in the manifest (the oracle crashes or writes heap garbage). Reported
  with the reason and whether the candidate failed cleanly; never pass or fail, and never fail a run.

Values follow the msc-diff strict mode (`crates/diff`, `DiffConfig::strict`), not pwiz's lenient Diff: numbers
are equal when `|a-b| / max(|a|,|b|)` is within tolerance or `|a-b| <= 1e-12`; NaN only equals NaN; integers
must be equal; other strings must be identical. Metadata (cvParams, userParams, attributes, peak-list fields)
uses 1e-6. Only binary arrays and peaks use the fixture tolerance: 1e-6 by default, vendor input from Thermo
1e-2 and Waters 1e-5 (pwiz's `diffPrecision`, which in pwiz's own msdiff is also a relative array measure);
override per fixture with `precision`. 32-bit oracle arrays: candidate values are rounded to float32 first.
pwiz's sig-fig verdict (at 1e-2 it treats 12.5 and 13.4 as equal) is shown only as a diagnostic note on a
difference, never used for the tier.

Sanity check of the comparator against an independent observation: comparing pwiz's committed reference
`BSA-FT-HCD.mzML` (written by pwiz 3.0.23188) with the oracle's `--32 --zlib --noindex` conversion of
`BSA-FT-HCD.raw` at 1e-2 reports exactly the differences found by hand in `research/parity-data.md`: the MS and
UO cv versions (and the UO URI), the input location, the pwiz software version and the renamed CV term
MS:1000079. Spectra and arrays match.

## msdiff cross-check

`run --msdiff` and `selftest --msdiff` also run the image's `msdiff -p <precision>` on each mzML output pair.
Both copies get the index removed and the input location masked. msdiff reads each file through pwiz's reader,
which appends a sourceFile for the file itself; the files are mounted at `/a` and `/b`, so that location always
differs. That one known difference is filtered (`oracle.only_reader_location_differs`); any other msdiff output
counts as "different". Agreement is recorded per file in the matrix.

Measured (self-test, 180 mzML probes, 2026-12-16): msdiff agrees with tier A on 162. The 18 disagreements are
all cases where tier A is deliberately stricter than pwiz's lenient Diff, so msdiff calls the files equal while
tier A fails: a 32-bit to 64-bit precision term change with the same values, a scan start time off by 1.5e-6
relative (pwiz rounds to 6 significant figures), and swapped cvParam order (pwiz compares params as a set).
msdiff never passed a probe that tier A failed for any other reason, and never failed one that tier A passed.

## Known gaps

- mz5 and mzMLb outputs have no comparator yet (reported as `error`, never as a pass).
- zstd array compression (`MS:1003780`-`1003785`) cannot be decoded (reported as `error`).
- Numpress arrays are decoded but the self-test cannot perturb them (no encoder).
- msdiff is run for mzML outputs only.
- When msconvert crashes mid-write (non-zero exit, truncated mzML/mzXML, seen for some filter cells), two equally
  truncated files compare equal up to the cut and the cell notes it; the exit code must still match.
- `local-thermo-astral-dia` (332 MB) is in the manifest but not seeded; local timsTOF fixtures are seeded only
  through the bounded `vendor-tims-local` cells (see above).
- Heavy `run`/`oracle` invocations outside ajs are split into ajs chunks (cpu = max(2, --jobs)) and the
  partial matrices are merged.
- `parity cache --orphans` / `--prune` list or delete cache entries no manifest cell refers to (for example after
  changing a cell's arguments).
