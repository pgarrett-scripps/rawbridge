# mzRefiner (rawbridge-filters `spectrum/mz_refiner`)

Append-only. One entry per difference: what differs, measured effect, cause.

## Parity measured 2026-12-16

- **14 oracle cells, all match.** 8 conversions and 6 error cases on pwiz's own test pair
  (`SpectrumList_MZRefinerTest.data/JD_06232014_sample4_C.mzML` with its `.mzid`, plus a
  pepXML made from that mzid by the image's `idconvert`, and modified copies).
  - **Conversions:** `msc-msdiff --strict` (built locally with the mzML reader, because the
    branch's `msc-msdiff` has no readers) reports only the source file `location` lines (the
    oracle's `Z:\in` against the local path). It reports no spectrum, processing method or
    userParam difference.
  - **m/z text:** every refined m/z cvParam string is byte-identical to the oracle's,
    including the `Shift range` and `Global Median Mass Measurement Error (PPM)` userParams.
  - **Error cases:** exit code, stdout and stderr are identical. The messages are the
    filter's own console lines (`Adjusted filters:`, `Low number of good identifications
    found...`, `Excluding file ...`) and the error texts.
  - **Stats file:** `<identfile>.mzRefinement.tsv` is byte-identical in every cell, including
    the CRLF line ends.
- **Oracle cache:** `~/.cache/msconvert-rs/oracle-mzrefiner/`.
  - `in/`: inputs.
  - `oracle/COMMANDS.txt`: exact commands and exit codes.
  - `oracle/<cell>/` and `oracle/<cell>.std{out,err}`: oracle outputs.
  - `tools/oracle.sh`, `tools/oracle2.sh`: oracle runs.
  - `tools/make_mod_variants.py`: makes the modified inputs.
  - `tools/cand.sh <worktree>`: runs the candidate and judges every cell.
  - `tools/make_fixture.py`: cuts the unit-test fixtures.
- **Each oracle run:** `docker run --rm --cpus 1 -e WINEDEBUG=-all -w / -v in:/in:ro -v
  out:/out proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a wine
  msconvert in/JD_06232014_sample4_C.mzML -o out --filter "<filter>"`. The stats file falls
  back to the working directory because `/in` is read-only.
- **Unit tests:** `mz_refiner/tests.rs` ports pwiz `SpectrumList_MZRefinerTest` for the MS1
  shift: MS1 metadata and arrays, and precursor m/z values. It checks pwiz's expected values
  at 1e-2 and the oracle's strings exactly. The test does not include MS2 arrays (the fixture
  would be several MB), so pwiz's MS2 fragment-ion checks are covered by the cells above
  (`default`, `unittest`, `mzid-mods`, `pepxml-mods` refine MS2 spectra).

### Cells for the harness manifest

Fixture: `pwiz-mzml-thermo-qe-mzrefiner`. Inputs:

- `JD_06232014_sample4_C.mzML` (610 spectra, Q Exactive) and `JD_06232014_sample4_C.mzid`
  (MS-GF+), from pwiz `SpectrumList_MZRefinerTest.data`.
- `JD_06232014_sample4_C.pepXML`: made with `idconvert in/JD_06232014_sample4_C.mzid --pepXML`.
- `mods/` and `cterm/` copies: made by `tools/make_mod_variants.py`.

The identification file name must contain the run id (`JD_06232014_sample4_C`), because
mzRefiner picks the file by that name. Output format: mzML.

| Cell | `--filter` | Oracle result |
| --- | --- | --- |
| default | `mzRefiner in/JD_06232014_sample4_C.mzid` | mzML; MS1 m/z shift, MS2 scan time shift |
| unittest | `mzRefiner in/JD_06232014_sample4_C.mzid thresholdScore=specEValue thresholdValue=-1e-10 msLevels=1-2` | mzML (pwiz unit test arguments) |
| ms1only | `mzRefiner in/JD_06232014_sample4_C.mzid msLevels=1` | mzML; MS2 peaks unchanged, precursors shifted |
| steps | `mzRefiner in/JD_06232014_sample4_C.mzid thresholdValue=-1e-14 thresholdStep=10 maxSteps=3` | mzML; 3 "Adjusted filters" messages |
| glob-evalue | `mzRefiner in/*.mzid thresholdScore=MS-GF:EValue thresholdValue=-1e-7 assumeHighRes=true` | mzML; global shift (318 identifications) |
| pepxml | `mzRefiner in/JD_06232014_sample4_C.pepXML` | mzML |
| mzid-mods | `mzRefiner in/mods/JD_06232014_sample4_C.mzid` | mzML; N-terminal, M and two-at-one-site modifications |
| pepxml-mods | `mzRefiner in/mods/JD_06232014_sample4_C.pepXML` | mzML; `mod_aminoacid_mass`, `mod_nterm_mass` |
| err-toofew | `mzRefiner in/JD_06232014_sample4_C.mzid thresholdValue=-1e-40` | exit 1, `[mzRefiner::ctor] Less than 100 (0) values in identfile that pass the threshold.` |
| err-range | `mzRefiner in/JD_06232014_sample4_C.mzid thresholdValue=1-2-` | exit 1, same message (`1-2-` reads as >= 1) |
| err-cterm | `mzRefiner in/cterm/JD_06232014_sample4_C.mzid` | exit 1, `invalid string position` (C-terminal modification) |
| err-chars | `mzRefiner in/JD_06232014_sample4_C.mzid thresholdValue=-1e-10x` | exit 1, user error `[mzRefiner::parseRange] invalid characters` |
| err-ms2only | `mzRefiner in/JD_06232014_sample4_C.mzid msLevels=2` | exit 1, `[mzRefiner::ctor] Shift calculation failed.` |
| err-nofile | `mzRefiner in/nothere.mzid` | exit 1, `[mzRefiner] no files found matching "in/nothere.mzid"` then `[read_file_header()] Unable to open file  (file does not exist)` |

## Differences

- **Paths are spelled as on Windows.** pwiz globs the identification file names with
  `FindFirstFileExW` and joins `parent \ name`. The "Identification File" userParam and the
  messages therefore say `in\JD_06232014_sample4_C.mzid` for the argument
  `in/JD_06232014_sample4_C.mzid`. The port keeps this spelling for the text and opens the
  real path. The stats file is written with CRLF line ends, like the oracle's text-mode
  `ofstream`. Effect: none against the oracle.
- **Glob matching is a simplified Win32 match.** `*` and `?` match case-insensitively within
  the last path component. Results are sorted by upper-cased name, close to NTFS order. Not
  emulated: 8.3 short names, and the rule that a 3-character extension pattern matches longer
  extensions. A name without wildcards is used if it exists (file or directory). Effect: none
  measured (`glob-evalue`).
- **Unsupported identification formats fail closed.** These fail with a runtime error naming
  the file, where pwiz would read them:
  - gzip-compressed identification files (pwiz reads gzip transparently);
  - protXML (pwiz reads it and the pepXML it references).

  mzIdentML 1.0/1.1 and pepXML are supported. Other files fail with pwiz's
  `[IdentDataFile::readFile()] Unsupported file format.`
- **Only the identification fields mzRefiner uses are read.** These are:
  - analysis software names;
  - spectrum identification results (`spectrumID`, cvParams);
  - items (charge, experimental and calculated m/z, rank, peptide, cvParams and userParams);
  - peptides with modification location and monoisotopic delta.

  pwiz validates and converts much more, and throws on some malformed content the port
  skips. Examples: a pepXML `search_database` of an unknown type, or an `aminoacid_modification`
  for an unsupported residue (pwiz's `translateParameters`). The pepXML
  `precursor_mass_type` and `fragment_mass_type` checks and `snapModificationsToUnimod`'s
  null-peptide error are ported. Effect: none on valid files.
- **pepXML attributes that pwiz reads into uninitialised variables.**
  - **`mod_nterm_mass` and `mod_cterm_mass`:** absent means no terminal modification.
    Measured: the `pepxml-mods` cell has 98 `modification_info` elements without them and
    matches the oracle.
  - **`retention_time_sec`:** absent means no scan start time. It only matters for
    identifications whose spectrum is not in the data file.
  - **`precursor_neutral_mass` (absent):** fails closed with a runtime error.
- **Undefined behaviour in pwiz fails closed.** In each case below the conversion fails with
  a runtime error naming the cause, instead of guessing. Effect: none on the tested files.
  - **A threshold with one number and an inner `-` at index 1, such as `1-5`.** pwiz keeps the
    `-` in the number and then reads a second number past the end of its list. `10-50` and
    `-5-5` work.
  - **A modification location outside 0..length+1.** A location of length+1 (C-terminal)
    gives pwiz's own `invalid string position`, as the `err-cterm` cell shows.
  - **An identification item without a peptide.**
  - **A scan without an instrument configuration** when not all data is high resolution.
  - **A matched high-resolution MSn spectrum with no or an empty m/z array, or an empty
    peptide sequence.**
  - **`msLevels` with 2 but not 1, and fewer than 100 fragment-ion points.** pwiz
    dereferences a null shift. With enough points both fail the same way:
    `Shift calculation failed.`
- **`pow(x, 2)` is computed as `x * x`.** The variance sums use MSVC's `pow`. Measured effect:
  none (all shift strings and stats are identical).

## Harness runs (E2E-1, 2026-12-16)

- **Stats file location in the parity harness.** pwiz writes `<identfile>.mzRefinement.tsv`
  next to the identification file, then falls back to the working directory, then the temp
  directory. The oracle's `/in` is read-only, so it falls back to `/`. The candidate's staging
  `in` link pointed at the writable fixture directory, so the first full matrix wrote (and
  appended to) the stats file there and the cells failed on output file names. The port was
  correct; the fixture directories `~/.cache/msconvert-rs/oracle-mzrefiner/in{,/mods,/cterm}`
  are now read-only (and the stray stats files removed), which makes the 8 conversion cells
  tier A and the 5 error cells that write a stats file tier C.
- **`mzrefiner-err-nofile` stays failing: a harness asymmetry, not a port difference.** With no
  identification file pwiz's path is empty and boost's `replace_extension` gives
  `.mzRefinement.tsv`; pwiz writes its header there before failing. Confirmed in the image: after
  the run `/.mzRefinement.tsv` exists (286 bytes, the header line, CRLF). The harness's oracle
  collector (`for f in /*.tsv` in `oracle.py`) skips dot files, while the candidate collector
  (`staging.glob("*.tsv")` in `candidate.py`) includes them. The port writes the same file.
  Fix belongs in the harness: collect dot files on both sides (and re-seed the cell) or skip them
  on both.
