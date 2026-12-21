# text

`--text` (crates/formats/src/text, `rawbridge_formats::text::TextSerializer`) is a literal port of pwiz `TextWriter.hpp`.

## Parity measured 2026-12-16

All 12 cached oracle `--text` cells with mzML inputs are byte-identical. Only the input file's sourceFile `location` line was normalised, because it holds the oracle's Windows path (`file:///Z:\in`). The cells were BSA-FT-ETD, BSA-FT-HCD, IT-HCD-SPS, FT-HCD-MSX, DDA_IsolationWindow, GFb_4Scan_TimeSegs, Hela_QC_PASEF first 6 frames, Enolase_repeats, timsTOF_autoMSMS_Urine, 10nmol_Negative_MS_ID_ON_055, 090701-LTQVelos-unittest-01 and MSe_Short, from 164 to 89,520 lines each.

How it was run: a scratch build of `clone/integration`, with `clone/s1-mzml-read` merged and the mzML reader and this writer added to the app registry. That build ran with the oracle's own argv (`in/<file> -o out --text`). The script is `~/.cache/msconvert-rs/scratch/s2-text-run/parity.sh` (not committed, because the app registry is not this unit's). Once the mzML reader is registered, rerun these cells through the parity harness.

## Rules a re-implementation must keep

- **Binary data values use MSVC rounding.** pwiz prints each value with `ostream << double` at `precision(12)`, which is `%.12g`. The Windows runtime rounds the exact binary value with ties away from zero. glibc and Rust round ties to even, so `26488.14453125` prints as `26488.1445313` in pwiz but `26488.1445312` with glibc. Exact ties are common for 32-bit float arrays widened to double: 4 to 298 lines per oracle file differed before this was fixed. See `rawbridge_msdata::model::lexical::format_g_msvc` ([model](model.md)).
- **NaN spellings are unverified.** NaN in a data array is printed with the UCRT spellings (`nan`, `-nan(ind)`, `nan(snan)`). No oracle file contains a NaN, so this has not been checked against pwiz.

## Differences

- **Progress is not reported.** This matches pwiz, which passes no iteration listener to `TextWriter`, so no progress callbacks are made during `--text` writing.
