# mzPeak (extra, crate `rawbridge_formats::mzpeak`)

`--mzPeak` writes the HUPO-PSI mzPeak format. It is an msconvert-rs extra: ProteoWizard
3.0.26121 has no mzPeak support, so there is no oracle and no parity cell. It is
**experimental**, like the specification it follows.

## Specification and implementation choice

- Specification: mzPeak **0.9 Draft 6** (`metadata.version` `0.9.0`), HUPO-PSI
  `mzPeak-specification` at commit `c376de7` (2026-12-08). The document is a working draft
  under CC BY-NC 4.0; it is not copied into this repository.
- Reference implementation: HUPO-PSI `mzPeak` at `638597a` (2026-12-09), Rust crate
  `mzpeak_prototyping` 0.1.0 with Python and R readers. The repository has no licence file
  and the crate is not on crates.io (no `mzpeak` crate exists there; `mzpeaks` is an unrelated
  peak-list crate). Its README calls it a work in progress with no stability guarantee.
- Choice: an independent writer and reader on `parquet`/`arrow` 60.2 (Apache-2.0), option (b).
  Depending on the reference crate (option a) was ruled out by the missing licence, and it is
  not published as a library. No code was taken from it; its example files were used only to
  check the table layout and for the interoperability checks below.
- The mzPeak name is held in trust by OpenMS Inc. for HUPO-PSI. The output aims to be a
  conformant archive; anything the draft allows us to leave out is listed below.

## Command line

- `--mzPeak` selects the format; the output extension is `.mzpeak`. It counts as a format
  flag (`Multiple format flags specified.` with another one).
- The option matches only its exact name. pwiz's abbreviation rules are unchanged: `--mzP` is
  still an unknown option and `--mz` lists the same alternatives as pwiz.
- `--help` lists it after the mzMLb options, marked experimental with the specification
  version. The brief usage, `--doc` and `--show-examples` are pwiz's texts, unchanged.
- `--outfile name.mzpeak` loses its `.mzpeak` only when writing mzPeak, so pwiz's output names
  are unchanged for every pwiz format.
- `--gzip` is ignored and adds no `.gz` (the archive is a stored ZIP of zstd-compressed Parquet
  files). `-o -`
  writes the archive to stdout.
- Precision follows the pwiz flags (`--32`, `--64`, `--mz32`, `--inten64`, ...; default 64-bit
  m/z and time, 32-bit intensity). zlib, zstd, numpress, truncation and prediction flags do
  not apply.
- The mzPeak reader is registered after every pwiz reader, so only inputs no pwiz reader
  accepts reach it: a ZIP or a directory holding `mzpeak_index.json`.

## What is written

A stored (uncompressed) ZIP, `mzpeak_index.json` last, with a SHA-512 checksum per member:

| Member | Content |
| --- | --- |
| `spectra_data.parquet` | profile spectra, point layout: `spectrum_index`, `mz`, `intensity`, ion mobility array columns when the first spectrum has them |
| `spectra_peaks.parquet` | centroid spectra, same layout |
| `spectra_metadata.parquet` | one row per spectrum; `ms_level`, `spectrum_type`, polarity, representation, base peak, TIC, observed m/z range, `spectra_combination`, `number_of_data_points` or `number_of_peaks`, `parameters`, `auxiliary_arrays`; file-level metadata also in the footer |
| `spectra_metadata_scans.parquet` | scans: start time (minutes), mass resolving power, filter string, preset scan configuration, injection time, ion mobility value and type, instrument configuration, scan windows |
| `spectra_metadata_precursors.parquet` | precursors: `precursor_index`/`precursor_id`, isolation window, activation |
| `spectra_metadata_selected_ions.parquet` | selected ions: m/z, charge, intensity, ion mobility |
| `spectra_metadata_products.parquet` | product isolation windows, when any spectrum has products |
| `chromatograms_*` | the same for chromatograms; time arrays in minutes as the specification requires |

Parameters with their own column are written there and not in `parameters` (the
specification forbids both). Everything else stays in the `parameters` lists in order, user
parameters with accession `null`. Every column is a spec column or an `opt_` column with a
column mapping. Parquet files have column statistics and the page index, zstd level 3, delta
encoding for the index column and byte-stream-split for the array columns.

Data arrays go to point columns when they fit: m/z and intensity (time and intensity for
chromatograms) first, with only their type cvParam, no data processing of their own and equal
lengths. Anything else is stored, unchanged, as an auxiliary array in the metadata row: other
array types, integer arrays, and arrays with extra parameters. Auxiliary arrays are held in
memory until the end of the run, so a file whose spectra all fall back would need memory for
all its data; mzML input from pwiz-style readers and the vendor readers here use point columns.

Arrays are stored in their original order. The specification asks writers to re-sort
unsorted ranked arrays; this writer instead declares the m/z (time) column with sorting rank 1
only when every entry in the file is ascending, and with no rank otherwise ("arrays without a
rank impose no order"). Real data needs this: Thermo profile spectra from the RAW reader have
a few descending steps at segment boundaries, and combined ion mobility spectra come scan by
scan. Both then round-trip unchanged.

## Round trip (what is kept)

The test `crates/formats/src/mzpeak/tests.rs` writes and reads back, and compares with msc-diff in strict
mode (parity tier A), at 64-bit and at msconvert's default precision:

- the 5 mini-parity inputs (`crates/app/tests/data/mini-parity/inputs`, Thermo and Waters
  mzML from the pwiz corpus): **5/5 tier A**;
- pwiz's `tiny` example document (param groups on spectra, contacts, scan settings): tier A;
- a document built to hit every fallback (unsorted m/z, ion mobility and charge arrays, integer
  arrays, arrays in the wrong order, empty and array-less spectra, `defaultArrayLength` that
  differs from the arrays, chromatograms in seconds, SRM precursor and product, two precursors
  per spectrum, user parameter types, unusual parameter order and units): tier A.

mzML has a few things mzPeak has no slot for. They are kept in `opt_` columns and metadata keys,
which other readers ignore:

| mzML | kept as |
| --- | --- |
| cvParam order when promoted columns are not first | `opt_param_order` (only when it differs from the usual order) |
| userParam `type` | `opt_user_param_types`; `opt_xsd_type` in JSON parameters |
| `referenceableParamGroup` and references | `opt_referenceable_param_group_list`; `opt_param_group_refs` (the group's parameters are also written inline, so other readers see them) |
| string instrument configuration ids (mzPeak ids are integers) | `opt_id` |
| `spotID`, `sourceFileRef`, `externalSpectrumID` | `opt_spot_id`, `opt_source_file_id`, `opt_external_spectrum_id` |
| `scanList` parameters other than the combination term | `opt_scan_list_parameters` |
| which precursor a selected ion belongs to when one spectrum has several | `opt_precursor_ordinal` |
| chromatogram time unit when it was seconds | `opt_time_unit` |
| `defaultArrayLength` that differs from the stored arrays | `opt_default_array_length` |
| the mzML version, the chromatogram list's data processing, the run's sample | `opt_mzml_version`, `run.opt_chromatogram_data_processing_id`, `run.opt_sample_id` |

Text differences that tier A does not see:

- A cvParam value comes back in shortest form (`35.0` becomes `35`, `1.66755e07` becomes
  `16675500`), as values are typed numbers in mzPeak. userParam values are kept as text unless
  they round-trip exactly.
- Scan window limits are 32-bit floats (the specification's type) and print in shortest 32-bit
  form.
- Chromatogram times in seconds are stored in minutes and converted back (`t / 60 * 60`, last bit).
- A param group referenced from a spectrum is re-attached by matching term and unit, so its
  parameters move to the reference.

## Not implemented

- Reading the chunked layout, array transforms (null marking `MS:1003902`, zero-run stripping
  `MS:1003901`), numpress and compressed auxiliary arrays: the reader fails closed and names the
  layout or transform. Archives from the reference writer that use them (its `small.mzpeak`)
  therefore do not open; its `diaPASEF.ref.mzpeak` (point layout) does.
- Writing the chunked layout, null marking, zero-run stripping, the parallel `spectrum_time`
  column, wavelength spectra, the imaging profile, provenance/signing and encryption.
- `run.default_source_file_id` and `run.default_instrument_configuration_id` are required by
  the schema but are `null` when the input has none.
- `--continueOnError` skips spectra that fail to load without the per-spectrum stderr line the
  mzML writer prints.
- Memory: metadata rows are kept until the end of the run; signal data streams through
  temporary Parquet files in `$TMPDIR` (as much space as the output).

## Interoperability checks (2026-12-17)

- The reference Python reader (`mzpeak` 0.2.0 from HUPO-PSI/mzPeak `python/`, its
  `pyproject.toml` says Apache-2.0) opens the five mini-parity inputs converted here. For 4 of
  the 6 spectra the ids, m/z and intensity arrays equal the source mzML (read with pyteomics);
  `opt_` columns show up under their column mapping names. The other 2 (FT-HCD-MSX, IT-HCD-SPS:
  4 and 5 precursors whose precursor scan is not in the file) raise in that reader: with
  `precursor_index` null, as the specification requires, it gives every precursor the
  spectrum's whole selected-ion list. This reader keeps them apart with `opt_precursor_ordinal`.
- This reader opens the reference writer's `diaPASEF.ref.mzpeak` and converts it to mzML.

## Size and speed against mzML

Release build, `ajs` exclusive runs, page cache warm, 2 runs each (2026-12-17). Output on disk:

| Input | Flags | zlib mzML | mzPeak | Wall time mzML / mzPeak |
| --- | --- | --- | --- | --- |
| timsTOF `rapidms1/20260508_2h_100_B_1_S5-C10_1_2794_dnoise.d` (576 MB `tdf_bin`, 6469 spectra) | `--combineIonMobilitySpectra` | 1,669,034,769 B | 1,541,988,775 B (-8%) | 125-127 s / 23-37 s (3.4-5.5x faster) |

The mzPeak spectra carry m/z, intensity and mean inverse reduced ion mobility as point
columns; the reference Python reader returns the same arrays as the mzML for spectra 0, 3234
and 6468. The machine throttled thermally during these runs (package at 100 C), so treat the
times as indicative. Most of the mzML time is zlib compression on one thread (124 s user).

Thermo: not measured. The 930 MB `PXD001468/b1931` RAW is truncated (the reader fails at
offset 0xb5d5cb44), and the full 3.4 GB `b1906` run with the first writer kept unsorted
profile spectra as in-memory auxiliary arrays (54 GB RSS) and was stopped; that cause is fixed
(sorting rank decided per file, arrays always point rows), but the rerun was cut for time.
