# mzXML reader and writer (crates/formats/src/mzxml, unit S2-mzxml)

Port of pwiz `Serializer_mzXML.cpp`, `SpectrumList_mzXML.cpp` and `Reader_mzXML` at ed8dc8a.

## Parity measured

- **Writer, oracle cells** (`crates/formats/tests/mzxml/oracle_parity.rs`, `oracle_mzxml_writer_parity`):
  every cached `--mzXML` cell whose mzML input is on disk (12 cells, 2326 scans). The input
  mzML is parsed with the test-only parser of `crates/formats/tests/mzml/write_oracle.rs`, given what
  pwiz's `Reader_mzML` adds (`fillInCommonMetadata`, references resolved), and written with
  msconvert's defaults. Result: 2 byte-identical (tier C), 10 identical after masking only the
  `<peaks>` text, `compressedLen`, `<offset>` values, `<indexOffset>` and `<sha1>`, with equal
  decoded peaks and a valid index and SHA-1 of our own (tier A).
- **Reader round trip** (`oracle_mzxml_reader_round_trip`): each oracle mzXML read with this
  reader and written back matches the oracle scan by scan. The only differences allowed are
  ones pwiz's own reader produces (counts from the 12 files): 151 `precursorScanNum` added by
  `getPrecursorID`; 1 file's `nameValue` after `<peaks>` dropped (HandlerPeaks ends the parse);
  6 parentFile `fileType` RAWData read back as processedData (pwiz maps WIFF/Waters/FID/T2D/PKL/
  mzML parents to the scan-number-only nativeID format); `dataProcessing` rebuilt from
  LegacyAdapter user params (only software name and version are compared); an extra parentFile
  for the mzXML input itself; 598 `compressedLen` values (zlib bytes, below).
- pwiz `Serializer_mzXML_Test` and `SpectrumList_mzXML_Test` are ported in `tests/pwiz_tests.rs`.

## Differences

- **zlib payload bytes.** Peaks compressed by `rawbridge_msdata::numcodec` (zlib-rs) can differ byte for byte
  from pwiz's zlib, so `<peaks>` text and `compressedLen` differ (10 of 12 oracle cells). Decoded
  values are identical. Cause and the C-zlib note: see [numcodec](numcodec.md), [mzml-write](mzml-write.md).
- **parentFile `fileName` separator.** pwiz joins `location` and `name` with the platform
  separator (`\` in the Windows oracle, `/` in a POSIX build). Here `\` is used for a Windows
  location (one containing `\` or a drive letter, e.g. `file:///C:/...`), which reproduces the
  oracle, and `/` for a POSIX location, as a Linux pwiz build writes it.
- **Zstd and numpress fail closed.** pwiz labels zstd-compressed peaks `compressionType="none"`
  and would numpress-encode with a global numpress mode; neither is readable mzXML. The writer
  returns `Unsupported` naming the compression. (msconvert never sets a global numpress mode;
  per-array precision, numpress and compression overrides are ignored for mzXML, as in pwiz.)
- **Pointer comparisons.** pwiz compares `InstrumentConfigurationPtr`, `SoftwarePtr` and
  `SourceFilePtr` by pointer (`msInstrumentID` lookup, software name and type lookups, the
  "other source file" scan skip). The writer does the same with `Arc::ptr_eq` / `Arc::as_ptr`,
  with no id fallback, so an equal copy of an instrument configuration (diaUmpire pseudo-spectra)
  gets `msInstrumentID="0"` as in pwiz. Software content (e.g. a version stripped by
  `--stripVersionFromSoftware`, which replaces the list entry copy-on-write) is still taken from
  the `MSData` list by id; only the identity lookups use the held pointer. Not a difference.
- **Failed `<index>` read.** pwiz keeps the entries a failed `readIndex` had already added and
  appends the scanned ones (duplicates). Here a failed read is discarded before scanning. pwiz
  also reads `index_[size]` for `spectrum(size)` (its bound check is `index > size`); here that
  is an out-of-bounds error.
- **Input handling.** A gzip input is decompressed into memory (pwiz seeks in the compressed
  stream); offsets and output are the same. The XML tokenizer is stricter than pwiz's (attribute
  syntax, a tag left open at end of input, and text that is neither UTF-8 nor in the ISO-8859-1 or
  windows-1252 the XML declaration names are errors).

## pwiz behaviour kept on purpose

These look like bugs but are what msconvert 3.0.26121 does, so they are reproduced:

- With binary data, parsing a scan stops at `</peaks>`: `nameValue` elements after the peaks are
  read only when binary data is not requested.
- `possibleCharges="2,3"` keeps only the last charge (pwiz uses `set`, which replaces).
- Without `precursorScanNum`, an MSn scan's precursor is the nearest preceding MS(n-1) scan; the
  scan at index 0 is only found if its MS level was already cached.
- A scanned (non-indexed) document with no nativeID format numbers ids `scan=<index+1>` in the
  index while spectra use `scan=<num>`; a document shorter than 512 bytes never uses its index.
- `HandlerScanFileContent` checks every indexed offset at open time and treats a missing
  `msLevel` as MSn (`HandlerScan` treats it as MS1).
- An unknown parentFile extension adds a `CVID_Unknown` cvParam to that source file
  (`ParamContainer::set(CVID_Unknown)`), and two versions of one software get the same id
  (`<name> software`).
