# rawbridge

Pure-Rust readers for mass spectrometry vendor files (Thermo, Bruker, Waters, SCIEX, Agilent, Shimadzu) with one spectra API, and a native drop-in replacement for ProteoWizard `msconvert` 3.0.26121 (`ed8dc8a`).

- **Library:** the `rawbridge` crate opens any supported file and returns spectra one at a time, in batch or in parallel: `rawbridge::open(path)?.spectra()`. See [crates/rawbridge/README.md](crates/rawbridge/README.md).
- **Command line:** the `rawbridge` binary runs msconvert as `rawbridge convert`, with pwiz's command line, help text, exit codes and output. A binary literally named `msconvert` (same code path, so existing scripts call it unchanged) is built with the off-by-default cargo feature `msconvert-bin`. No .NET runtime, vendor DLL, Wine or Docker is needed to convert.

Output is checked cell by cell against the pwiz oracle (`parity/`). Every known difference, and every mode that fails closed instead of writing unverified output, is listed in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).

## Build

Rust 1.97 or newer.

```sh
cargo build --release --locked -p rawbridge-cli
./target/release/rawbridge convert --help
./target/release/rawbridge info sample.raw      # detected format and spectrum count

# Optional drop-in binary named msconvert (identical output to `rawbridge convert`)
cargo build --release --locked -p rawbridge-cli --features msconvert-bin
./target/release/msconvert --help
```

On Windows the binary is `.\target\release\rawbridge.exe`. Building needs crates.io access once; conversion runs offline. `crates/hdf5fmt` (mz5, mzMLb) builds HDF5 from source, so a C compiler and CMake are required.

## Usage

The options of `rawbridge convert` are pwiz's (`rawbridge convert --help`, `--help-filter NAME`, `--show-examples`). The return value is the number of failed files.

```sh
# Thermo RAW to mzML (default format), 32-bit, zlib
rawbridge convert sample.raw --32 --zlib -o out

# Centroid (local maximum), keep MS2 only, write MGF
rawbridge convert sample.raw --filter "peakPicking true 1-" --filter "msLevel 2" --mgf -o out

# Several inputs from a file list, gzipped mzML
rawbridge convert -f files.txt --gzip -o out

# pwiz config file (optionName=value)
rawbridge convert sample.d -c options.txt
```

Writers: mzML (indexed or `--noindex`), mzXML, MGF, MS1/CMS1, MS2/CMS2, pwiz text, mz5 and mzMLb, with zlib, zstd, numpress, truncation and delta/linear prediction as in pwiz. Spectrum and chromatogram filters are ported one module per pwiz filter (`crates/filters`).

Vendor peak picking is not supported; use `peakPicking true` (local maximum, window 3).
`--filter "peakPicking vendor ..."` still runs, with the local maximum picker and one warning on
stderr. On a 1-file Orbitrap HCD comparison searched with sage (1% FDR), local maximum gave 113
PSMs and 68 peptides in 14 s; CWT gave 0 PSMs in 89 s
([docs/DIFFERENCES.md](docs/DIFFERENCES.md#vendor-peak-picking)).

## Extras (not in pwiz)

These go beyond pwiz msconvert 3.0.26121. Defaults and every pwiz flag are unchanged; an extra
is only active when asked for by name.

### `--threads N`: parallel reading

Worker threads that read, decode and filter spectra ahead of the writer, which
consumes them strictly in index order, so the output is byte-identical for every `N`
(pwiz `SpectrumWorkerThreads`, with at most `4 * N` spectra buffered). Default: `$AJS_CPU` if
set, else the available cores. `--threads 1` or `--singleThreaded` runs on one thread. Runs
whose filters need neighbouring spectra or shared state (`precursorRecalculation`,
`mzRefiner`, `lockmassRefiner`, `precursorRefine`, `sortByScanTime`, `scanSumming`,
`demultiplex`, `turbocharger`, `diaUmpire`) stay on one thread. The option is removed before
pwiz's option parsing, so it is not recorded in the output's command-line parameters.

### `--mzPeak`: mzPeak output (experimental)

| Extra | What it does | Status |
| --- | --- | --- |
| `--mzPeak` | Writes [mzPeak](https://github.com/HUPO-PSI/mzPeak-specification), the HUPO-PSI columnar format (Parquet tables in a ZIP), extension `.mzpeak`. `rawbridge convert x.mzpeak` reads it back. | **Experimental**, mzPeak specification 0.9 Draft 6 (commit `c376de7`) |

mzPeak notes: precision follows `--32`/`--64`/`--mz32`/`--inten64` (64-bit m/z, 32-bit intensity
by default); zlib, numpress and `--gzip` do not apply. The extra option matches only its exact name,
so pwiz's option abbreviations behave as before. mzML converted to mzPeak and back is equal at
parity tier A (strict `msdiff`); what is not kept, the reader's limits and size and speed against
mzML are in [docs/differences/mzpeak.md](docs/differences/mzpeak.md).

```sh
# Thermo RAW to mzPeak (experimental)
rawbridge convert sample.raw --mzPeak -o out
```

### `--report <PATH>`: JSON run report

```sh
rawbridge convert sample.raw --filter "peakPicking true 1-" -o out --report run.json
rawbridge convert -f files.txt -o out --report - --report-hash   # report on stdout, with input SHA-256
```

Writes one JSON document per invocation to `PATH` (`-` is stdout, after msconvert's own status lines; not allowed with `-o -`, where stdout carries the converted data). Format: [docs/report.schema.json](docs/report.schema.json) (`"schema": "msconvert-report/1"`). Per input file it records:

- the input path, size, SHA-256 (only with `--report-hash`, since hashing a large file takes time), the reader that identified it and the vendor, the file format CV term, and the instrument model and serial number when the file has them;
- the output paths and their sizes;
- `status` (`ok`, `error`, or `skipped` when an earlier user error aborted the run), the error text exactly as msconvert prints it, and the file's share of the exit code;
- wall time and peak resident set size (Linux: per file, through `/proc/self/clear_refs`; macOS and other Unix: `getrusage`; Windows: `GetProcessMemoryInfo`; the last two are process peaks);
- spectrum counts by MS level, centroid and profile counts, the number of chromatograms, the retention time range in seconds, the m/z range, and whether ion mobility values are present, with their range;
- the filters applied and the warnings (every stderr line written while the file converted; on Windows only the console's own messages).

With `--merge` the file entries record how reading each input went, and the merged output is under `merged`. `totals` sums the files and gives msconvert's exit code.

The statistics come from the spectra the writer pulls (a pass-through spectrum list installed after the filters), so the data is read once. The MGF and MS2 writers read MS1 spectra and skip them, so those spectra are counted although the output file does not contain them. The report flags are removed from the command line before pwiz's parser sees it, so the output files, including the MS:1001885 command line in mzML, the console text and the exit code are the same as for the command without them; `crates/app/tests/report.rs` checks this on the mini parity cells. `--report` is not a pwiz option (pwiz 3.0.26121 has no option starting with `report`, so boost's prefix matching cannot take it either).

## Supported inputs

| Input | Reader |
| --- | --- |
| mzML, mzXML, MGF, MS1/MS2, mz5, mzMLb (and gzip) | project readers |
| mzPeak (extra, experimental: point layout without transforms) | `crates/mzpeak` |
| Thermo RAW | `crates/rawbridge-thermo` |
| Bruker TDF/TSF (timsTOF), miniTDF | `crates/rawbridge-bruker-tdf` |
| Bruker BAF | `crates/rawbridge-bruker-baf` |
| Agilent MassHunter `.d` | `crates/rawbridge-agilent` |
| Waters MassLynx `.raw` | `crates/rawbridge-waters` |
| SCIEX `.wiff` | `crates/rawbridge-sciex` |
| Shimadzu `.lcd` | `crates/rawbridge-shimadzu` |

The vendor readers were imported from sage-plus-raw, sage-plus-tdf and the OpenReadout-derived sage-plus forks; [docs/rawbridge/IMPORT.md](docs/rawbridge/IMPORT.md) records where each came from.

Each vendor reader covers the acquisition modes verified against the oracle and fails with an error naming the mode otherwise. The per-reader lists are in [docs/DIFFERENCES.md](docs/DIFFERENCES.md#known-unsupported-fails-closed).

## Tests and parity

```sh
cargo test --workspace --locked
cargo test --locked -p rawbridge-cli --test mini_parity
```

The mini parity test converts small pwiz inputs and compares them with cached oracle output. The full matrix runs through `parity/parity` against the pwiz docker image; see [parity/README.md](parity/README.md). Fuzz targets for the filter parser and the open-format readers are in `fuzz/` (`cargo fuzz run filters`, `cargo fuzz run open_formats`).

Project layout and work units: [docs/CLONE-PLAN.md](docs/CLONE-PLAN.md) and [docs/clone/WORKBOARD.md](docs/clone/WORKBOARD.md). The earlier `msconvert-rs` prototype CLI was retired on 2026-12-16; see [docs/clone/RETIREMENT.md](docs/clone/RETIREMENT.md) for what it did and which of its features may return.

## Trademarks

Thermo Fisher Scientific, Bruker, SCIEX, Agilent, Waters, Shimadzu and the names of their instruments and file formats are trademarks of their owners. They are used here only to say which files this software reads. rawbridge is not affiliated with or endorsed by any of these companies, or by the ProteoWizard project.

## Licensing

Apache-2.0. Ported pwiz code and third-party code are listed in [NOTICE](NOTICE). Dependencies keep their own licences.
