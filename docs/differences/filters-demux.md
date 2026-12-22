# filters-demux (`demultiplex`)

Port: `crates/filters/src/spectrum/demultiplex.rs` and `crates/filters/src/spectrum/demultiplex/`.

## Parity

Cells: the 12 `filter-demultiplex` cells of the main manifest (all oracle exit 1) plus 47 cells on the pwiz
test data `SpectrumList_DemuxTest.data/{MsxTest,OverlapTest}.mzML`, listed in
`~/.cache/msconvert-rs/s5-demux/manifest.toml` (to be merged into `parity/fixtures.toml` by S0-parity).
They cover the defaults, every keyword, `peakPicking` before demultiplexing, `--64`, `--32 --zlib`, MGF output
and five argument errors.

- 41 of 47 test-data cells and all 12 main-manifest cells reach tier A or better (B or C, or E for errors with
  the same message).
- The `--64` cells are tier B, so every demultiplexed intensity is **bit-identical** to the oracle's.
- The intensities of `SpectrumList_DemuxTest.cpp` (spectrum 105 of MsxTest and spectrum 128 of OverlapTest
  with `optimization=overlap_only`, both after `peakPicking`) are reproduced within its 0.1 tolerance.

### Cells below tier A

- **`optimization=overlap_only` on MSX data** (4 cells: `pwiz-demux-msx::demux-overlap-only`,
  `demux-centroid-overlap` and their `-64` variants). The oracle exits 0; the clone fails with
  `[demultiplex] demux window lies below the overlap block`. Cause: with 5 precursors per spectrum the
  demultiplexing windows of a spectrum do not fit the 7-window overlap block. pwiz then computes
  `size_t(demuxIndex - lowerMZBound)` (wraps) and reads `solution->row()` outside the 7-row solution matrix, so
  its intensities come from neighbouring columns and from heap memory before the buffer. That output cannot be
  reproduced, so the clone fails closed.
- **`variableFill=true` without `MultiFillTime` user params** (2 cells: `demux-variablefill`). Both exit 1 with
  the same message. The oracle also writes a truncated mzML (header and an open `<spectrumList>`) and prints
  `[SpectrumWorkerThreads::ctor] <message>` first, because pwiz's `SpectrumWorkerThreads` constructor fetches
  spectrum 0, prints the error and continues. The clone writes no file. Cause: writer/driver behaviour outside
  this unit (reported to the coordinator), not the filter.

## Numerics

pwiz solves each block with Eigen's `NNLS` (Lawson–Hanson with incremental Householder QR) compiled for x64
with SSE2 and no FMA. `demultiplex/nnls.rs` reproduces Eigen 3.4.0's operation order for that build: two-lane
packet reductions for dot products and squared norms, the row-major GEMV for `Aᵀb`, the column-major GEMV with
column blocking for the gradient and the triangular solve (panel width 8), and the gebp GEMM for `AᵀA`
(including the split even/odd accumulators of its one-packet row path) or the lazy product below Eigen's
size threshold of 20. With this order the solutions are bit-identical to the oracle on both test files.

## Licence of the NNLS solver

`libraries/Eigen/nnls.h` and the Eigen kernels it relies on are MPL-2.0, not Apache-2.0. With the
coordinator's approval, all MPL-derived code is confined to `demultiplex/nnls.rs`, which carries the
MPL-2.0 header, Hannes Matuschek's copyright and a "ported from" line, and exposes only `NnlsSolver::new`,
`solve` and `x`. The coordinator adds the NOTICE entry.

A test-only textbook Lawson–Hanson solver (`demultiplex/nnls_textbook.rs`, normal equations, written from
Lawson & Hanson 1974) is compared with the port on 200 random weighted design matrices
(`nnls_matches_textbook_lawson_hanson`). Measured: the least-squares residuals agree to 6.0e-13 (relative),
but the solutions differ by up to 0.49 of the largest signal value. These cases are rank-deficient design
matrices, where the non-negative optimum is not unique and each solver returns a different vertex. Replacing
`nnls.rs` with a clean-room solver would therefore lose tier A wherever a block's design matrix is
rank-deficient, and would differ at the 1e-16 level everywhere else.

`demultiplex/spline.rs` takes no code from pwiz's `libraries/CSpline` (James Bremner, modified BSD with an
attribution clause). Its input check is written from the behaviour: the same inputs are refused with the same
message. The spline coefficients and the evaluation are written from the textbook natural cubic spline (Burden
& Faires, Algorithm 3.4), not from CSpline's constructor, which came from a Stack Overflow answer under
cc-wiki (CC BY-SA). Two expressions use an operation order matched to the reference output for bit-identity: the
right-hand side `3·Δa/h` (the textbook writes `3/h·Δa`) and `d = Δc/3/h` (the textbook writes `Δc/(3h)`).
With the textbook order, 5 OverlapTest cells with `optimization=overlap_only` and RT interpolation fell below
tier A: up to 1.0 relative error at near-zero points, where a value lands on the other side of `max(0, y)`.
With the matched order, all cells are bit-identical again.

## Undefined behaviour in pwiz, handled fail-closed

- `IdentifyOverlap()` increments a `std::set` iterator past `end()` when the two highest isolation window
  boundaries are closer than `minWindowSize`. The clone fails with a message naming both boundaries.
- `OverlapDemultiplexer` with fewer than 7 demultiplexing windows or fewer than 7 spectra per block
  (`size_t` wrap and a 32-bit `long` cast, then reads past the vector). The clone fails with a message.
- Design-matrix columns past `GetDemuxBlockSize()` (overlapping data with the default MSX demultiplexer has one
  more window than block columns). pwiz writes them past the end of the Eigen row. For the masks matrix the
  write is lost; for the overlap `VectorXd` it is read back through `segment()`. The clone drops the first case
  and extends the vector in the second. These cells match the oracle bit for bit.
- `TryGetMSLevel` returns `1` (true) for non-mass spectra without setting the level. The clone keeps
  the caller's 0, which is what pwiz's callers then read. Spectra without any spectrum-type term are dropped
  from the output, as in pwiz.
- `noSumNormalize` is parsed but has no effect (pwiz never reads `regularizeSums`).
