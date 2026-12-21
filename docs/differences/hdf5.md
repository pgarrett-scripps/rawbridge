# mzMLb and mz5 (S5-hdf5, crate `rawbridge_formats::hdf5fmt`)

Port of pwiz `pwiz/data/msdata/mzmlb/*`, `pwiz/data/msdata/mz5/*`, `Serializer_mz5`,
`SpectrumList_mz5`, `ChromatogramList_mz5`, `Reader_mzMLb`, `Reader_mz5` and the mzMLb
branches of `Serializer_mzML`, `IO` and `Index_mzML` at ed8dc8a.

## Parity

Comparator: semantic only (the harness has no mzMLb/mz5 comparator). The test
`crates/formats/tests/hdf5fmt/oracle_parity.rs` covers 4 pwiz corpus mzML inputs (BSA-FT-ETD,
DDA_IsolationWindow, Enolase SRM, Hela PASEF 6 frames) × 9 flag sets:
`--mzMLb`, `--mzMLb --mzMLbCompressionLevel 0 --mzMLbChunkSize 4096`, `--mzMLb --32 -z`,
`--mzMLb --mzTruncation 7 --intenTruncation 3 --mzLinear --intenDelta`,
`--mzMLb --zlib=off --mzMLbCompressionLevel 0`, `--mzMLb --numpressAll`, `--mz5`,
`--mz5 --32 -z`, `--mz5 --zlib=off`. Oracle outputs: `~/.cache/msconvert-rs/oracle-hdf5/`
(scripts in `scripts/`).

Per cell, with source file locations, SHA-1s and the MS:1001885 value masked:

1. oracle file and candidate file (written through the msconvert driver), both read with
   this crate's reader: strict msc-diff equal. **36/36 tier A.**
2. this crate's reading of the oracle file versus pwiz's reading of it (`wine msconvert x.mzMLb
   --mzML`): strict msc-diff equal. **36/36.**
3. pwiz's reading of the candidate file versus pwiz's reading of the oracle file (both
   converted to mzML by the oracle, `scripts/candidate_back.sh` through ajs): strict msc-diff
   equal. **36/36 with feature `hdf5-c-write` (both formats written by libhdf5). Without it
   there is no mz5 writer, and pwiz cannot open the 24 mzMLb cells** ("don't know how to read"): see "pwiz and the default build's mzMLb" below.
4. mzMLb: the embedded `mzML` XML text is byte-identical to the oracle's for every
   non-numpress cell (18/18), and so are all HDF5 datasets' values.

HDF5 file bytes are not compared (see "HDF5 libraries and file bytes" below).

## HDF5 libraries and file bytes

Since branch `rb/hdf5-pure`, reading (mzMLb and mz5) uses `hdf5-pure` 0.48.0 (pure Rust) in
every build. Writing depends on the build:

- **Release binaries (feature `hdf5-c-write`):** mz5 and mzMLb are written by the HDF5 C
  library in the HDF5 1.8 format (superblock version 2, version 1 B-tree chunk indexes; pwiz
  writes version 0). pwiz reads both.
- **Default build:** mzMLb is written by hdf5-pure in the HDF5 1.10 format, which pwiz cannot
  read; one note per run on stderr says so ("mzMLb written in HDF5 1.10 format; pwiz 3.0
  (HDF5 1.8) cannot read it; build with --features hdf5-c-write for pwiz-readable output").
  `--mz5` fails, naming the feature.

Values are what
the tests check: the round-trip guard (`crates/formats/src/hdf5fmt/verify.rs`) reads every dataset,
attribute and variable-length member of every file the writers produce, and of every pwiz
oracle file, with hdf5-pure, and with the C library when `hdf5-c-write` is on, and the two
readings must be equal value for value. The bytes differ from pwiz's in these ways, none of
which changes a value:

| What | pwiz (HDF5 1.8.7, libhdf5 defaults) | here, default build: mzMLb (hdf5-pure) | here, `hdf5-c-write`: mzMLb and mz5 (libhdf5) |
| --- | --- | --- | --- |
| superblock | version 0 | version 3 (needs HDF5 1.10 or newer; pwiz cannot open it, see below) | version 2 (HDF5 1.8) |
| object headers, links | version 1 headers, symbol-table root group | version 2 headers, link messages | libhdf5 default |
| chunk index of the growing datasets | version 1 B-tree | extensible array | version 1 B-tree |
| deflate stream | zlib 1.x | miniz_oxide or zlib-rs (whichever flate2 backend the build unifies on; C zlib with `pwiz-zlib-bytes`) | C zlib |
| `version` attribute of `mzML` | 10-byte string, NUL-terminated padding | 10-byte string, NUL padding | as pwiz |
| file layout | written as the arrays arrive, chunks interleaved across datasets | each dataset's chunks contiguous: arrays are spooled to `$TMPDIR` while the XML is written, then each dataset is appended in turn | as pwiz |
| size | | 0.1% to about 50% smaller than pwiz's (smaller files gain most) | about the same |

Writing mzMLb with hdf5-pure therefore needs temporary space in `$TMPDIR` about the size of the arrays, on top
of the temporary copy of the whole file that the stream interface already makes (below);
memory stays at a few chunks per dataset.

### pwiz and the default build's mzMLb

pwiz 3.0.26121 links HDF5 1.8.7 (`HDF5 library version: 1.8.7` in its msconvert.exe), which
opens only superblocks up to version 2 and chunk indexes up to the version 1 B-tree.
`hdf5-pure` 0.48 writes chunked, filtered or resizable datasets only in the HDF5 1.10 format:
with `with_libver_bounds(_, LibVer::V18)` it refuses them (`LibverTooOldForContent: a
chunked, filtered, or resizable dataset needs v1.10`), and `repack` to 1.8 refuses them too.
So pwiz (msconvert, Skyline, any tool on HDF5 1.8) reports "don't know how to read" for the
mzMLb a default build writes (24 of 24 oracle cells). Readers on HDF5 1.10 or newer (h5py,
mzdata, libhdf5 1.10-2.x, this crate) read them value-equal. The fix taken: with feature
`hdf5-c-write` (release binaries) mzMLb is written by libhdf5, and pwiz reads all 36 oracle
candidates (24 mzMLb, 12 mz5). Other ways out, not taken: contiguous unfiltered datasets (1.8
format, but no compression and the whole file in memory), or a version 1 B-tree chunk index
writer in hdf5-pure.

Reading third-party mzMLb: datasets compressed with Blosc (HDF5 filter 32001, which mzdata
can write; pwiz never does) are read chunk by chunk with `blosc-decode` (Blosc 1.x: blosclz,
LZ4, zlib, zstd, shuffle, bitshuffle). pwiz's own build has no Blosc plugin and fails on such
files. Other third-party filters stay unsupported (error naming the filter).

## Deliberate or inherited differences

| What | pwiz | here | Why |
| --- | --- | --- | --- |
| numpress payload bytes in mzMLb | zlib stream from zlib 1.x | zlib stream from `rawbridge_msdata::numcodec` (flate2/zlib-rs) | Same decompressed bytes and decoded values; the encoded length (`encodedLength`, external offsets) can differ by a few bytes. Owned by `rawbridge_msdata::numcodec`; tier A unaffected. |
| mz5 `FileInformation.deltaMZ/translateInten` without zlib | `doTranslating_` is uninitialised in `Configuration_mz5::init` when compression is off; the reference build writes 26 (true) | 1 | Both mean "translated"; readers test for non-zero. Data are written translated in both. |
| mz5 writer, m/z and intensity arrays of different lengths | writes them, giving a corrupt index | fails with an error naming the spectrum | Fail closed. |
| mz5 nested param groups | a group referenced from inside another group gets the same index as its parent (index collision) | the parent's slot is reserved first | pwiz bug; not reachable from mzML inputs without nested `referenceableParamGroupRef`. |
| mz5 file names with non-ASCII characters | Windows build: 8.3 short-name workaround or "MZ5 does not support Unicode in filepaths" | accepted | No such limit in this build. |
| mzMLb reader index | `mzML_spectrumIndex` / `mzML_chromatogramIndex` datasets (the XML has no `<indexList>`) | offsets from a scan of the XML (rawbridge_formats::mzml's reader) | Same elements for files written by pwiz or this crate. pwiz's `mzML_spectrumIndex_spotID` handling assigns every spot ID to the last index entry (bug); not reproduced, spot IDs come from the spectra. |
| mzMLb reader, integer array with prediction or numpress | undefined (pwiz's `predict()` dereferences the float array) | error | Fail closed; pwiz never writes such files. |
| `rawbridge_msdata::io::Writer::write` (stream) for mzMLb/mz5 | pwiz writes to the file path only | writes to a temporary file in `$TMPDIR`, then copies it to the stream | The stream interface cannot seek into HDF5; see the proposed extension below. |
| mzMLb from a build without feature `hdf5-c-write` | HDF5 1.8 format | HDF5 1.10 format, a note on stderr | hdf5-pure cannot write chunked datasets in the 1.8 format (above). |
| `--mz5` in a build without feature `hdf5-c-write` | writes mz5 | error naming the feature, nothing written | hdf5-pure cannot write compound types with variable-length members (and writes dangling heap references if made to); mz5 writing needs the HDF5 C library. |
| reading a damaged HDF5 file | libhdf5 error (or crash on some inputs) | error; a dataset whose declared storage exceeds what the file can hold is refused before it is read, and a variable-length reference that names no global heap object is an error, not an empty value | Bounded memory on untrusted input (`crates/rawbridge-robustness`, HDF5 cases). |

What pwiz's mz5 format itself loses (reproduced, not a difference): arrays other than m/z +
intensity (spectra) and time + intensity (chromatograms); cvParam values past 127 bytes and
userParam name/value/type past 255/127/63 bytes; scanSettings params; product params other
than the isolation window; unreferenced param groups; `spectrumRef`s to later spectra; terms
whose accession is not `PREFIX:` + 7 digits. On reading, contacts appear twice and components
come back grouped as sources, analyzers, detectors.

## Proposed rawbridge_msdata::io extension (coordinator)

```rust
/// Write directly to `path` (formats that cannot stream, such as mz5 and mzMLb).
/// `None`: not supported, use `write`.
fn write_path(
    &self,
    msd: &MSData,
    path: &std::path::Path,
    config: &WriteConfig,
    progress: &mut dyn Progress,
) -> Option<Result<()>> {
    let _ = (msd, path, config, progress);
    None
}
```

`rawbridge_cli::convert`'s `write_file` would call it with its sibling temporary path before falling back
to the stream (keeping its write-then-rename behaviour). `MzMLbWriter` and `Mz5Writer` would
return `Some(rawbridge_formats::hdf5fmt::write_to_path(...))`.
