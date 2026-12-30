# mgf

Crate `rawbridge_formats::mgf` (`crates/formats/src/mgf`): port of `Serializer_MGF.cpp`, `SpectrumList_MGF.cpp` and `Reader_MGF` at ed8dc8a.

## Parity evidence

- **Writer, mzML input to MGF (12 oracle `--mgf` cells):** a scratch run that combines this crate with the mzML reader from `clone/s1-mzml-read-roundtrip` writes all 12 files byte-identical to the oracle (tier C), including the 2 empty outputs. This includes the Bruker PASEF file (CCS in the title, `ION_MOBILITY`), negative-mode charges, and Thermo DTA titles. The test is not committed, because the mzML reader is not yet on `clone/integration`. Once it is, add `rawbridge_formats::mzml` as a dev-dependency and turn the scratch test into a committed one.
- **Reader plus writer (`tests/oracle_roundtrip.rs`):** each of the 12 cached oracle MGF files is read with `MgfReader` and written again with `MgfWriter`. All 12 come out byte-identical. The test skips when `~/.cache/msconvert-rs/oracle` is absent.
- **Ported pwiz tests:** `Serializer_MGF_Test` (write, read, `Diff` with ignoreIdentity) and `SpectrumList_MGF_Test` (find, scan= hack, findSpotID, per-spectrum values) both pass.

## Differences and choices

- **`%.10g` rounding follows MSVC, not Rust or glibc.** On an exact decimal tie, the oracle's MSVC runtime rounds half away from zero: `340.00390625` gives `340.0039063`. Rust's formatter (and `rawbridge_msdata::model::lexical::format_g`) rounds half to even and gives `340.0039062`. Float32 m/z values widened to double hit this often: 6 of the 12 cells differed before the fix. `rawbridge_msdata::model::lexical::format_g_msvc` reproduces MSVC. It is shared with `lexical_cast<string>`, `--text`, MS1/MS2 and msdiff; see [model](model.md).
- **Non-UTF-8 bytes in MGF text** (TITLE, SCANS, PEPMASS and so on) are converted to UTF-8 lossily when stored in cvParams. pwiz keeps the raw bytes. Effect: such titles would not round-trip byte for byte. No oracle cell contains any.
- **Malformed in-memory spectra fail closed in the writer.** If `defaultArrayLength` is greater than 0 but the m/z or intensity array is missing or shorter, the writer returns an error. pwiz reads out of bounds (undefined behaviour).
- **A tab in `PEPMASS`** between m/z and intensity: pwiz splits at a space only and writes both numbers as the selected ion m/z, and so does `rawbridge convert`. The library gives both.
- **An absent spectrum list** (`run.spectrumListPtr` null) is written as empty output with the "spectrum list is empty" warning. pwiz would dereference null.
- **`SpectrumList_MGF::spectrum(size())`** returns an index error. pwiz checks `index > size()` and then reads past the index (undefined behaviour).
- **gzip input** is decompressed into memory. pwiz seeks in a `random_access_compressed_ifstream`. Plain files are read lazily through a seekable file handle, as in pwiz. Both versions identify files by extension only: `x.mgf.gz` has extension `.gz` and is not accepted by `Reader_MGF`.
- **Worker threads and progress:** the writer pulls spectra sequentially and reports every index to `rawbridge_msdata::io::Progress`. Output and order are unchanged.
- **Faithfully kept pwiz quirks**, listed here so nobody "fixes" them:
  - The empty line after `PEPMASS` for spectra without 1/K0.
  - `getRetentionTimeFromTitle` tries only `Elution:` and `RT:` (`rt=` is never tried). The `to ` search for format 0 runs even when `Elution:` is absent.
  - `FindEndTag` returns the first end tag *type* found, not the earliest position. `getCCSFromTitle` starts that search 4 bytes into the value.
  - `removeCCSFromTitle` keeps the whole head when `ccs=` is in the first two bytes.
  - SCANS and RAWSCANS values are not trimmed.
  - A final `BEGIN IONS` line with no newline is indexed but cannot be read (pwiz `tellg() == -1`).
  - Peak-line parse errors propagate as `bad_lexical_cast`, not as the offset message.
