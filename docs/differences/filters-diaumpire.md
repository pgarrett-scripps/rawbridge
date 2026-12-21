# diaUmpire filter (S5-diaumpire)

Port of `diaUmpire params=<file>`: pwiz `SpectrumList_DiaUmpire` and `pwiz/analysis/dia_umpire/*` at
`ed8dc8a`, in `crates/filters/src/spectrum/dia_umpire.rs` and `crates/filters/src/spectrum/dia_umpire/`.

## Licence check

Every file of `pwiz/analysis/dia_umpire/` and `SpectrumList_DiaUmpire*` carries an Apache-2.0 header
(Java original by Chih-Chiang Tsou, University of Michigan; C++ port by Matt Chambers), except
`DiaUmpireMath.hpp`, `InstrumentParameter.hpp` and the generated table `IsotopePatternRange.ipp`, which
have no header and fall under the pwiz repository's Apache-2.0 `LICENSE`. The chi-squared CDF
(boost `math::cdf(chi_squared)`, Boost licence) is not ported: it is the regularised incomplete gamma
function written from its series and continued-fraction definitions.

## Parity

Fixtures: pwiz `SpectrumList_DiaUmpireTest.data` (the inputs of pwiz's own `SpectrumList_DiaUmpireTest`):
a SWATH 5600 fixed-window mzXML with `diaumpire_se_5600_32fix.params` and a 6600 variable-window mzXML with
`diaumpire_se_6600_64var.params`. Manifest, oracle commands and outputs:
`~/.cache/msconvert-rs/oracle-diaumpire/` (`manifest.toml`, `run_oracle.sh`, `run_harness.sh`,
`results/summary.md`). The oracle is deterministic (two runs byte-identical) and agrees with the pwiz
test's reference outputs on spectrum count and content.

| Cells | Result |
| --- | --- |
| default mzML, `--64`, quoted path, `diaUmpire` then `index`, variable windows default and `--32 --zlib --noindex` | tier A |
| 5600 `--32 --zlib --noindex` | tier B |
| `--mgf` (both fixtures) | tier C (byte-identical) |
| missing params file, no `params=`, leftover text | E (same error class and exit code) |
| `--mzXML` | fail: `msInstrumentID` (see below) |

All 228 + 471 pseudo spectra match the oracle exactly: same order, native IDs, precursors, charge,
quality level and bit-identical peak arrays. Full tier A was reached without floating-point deltas
because the port keeps pwiz's float/double mix expression by expression.

## Known differences

- **mzXML `msInstrumentID`.** pwiz reads the pseudo spectra back from its spill file, so their
  `instrumentConfigurationPtr` is a different object from the document's; pwiz's mzXML writer maps
  configurations by pointer and writes `msInstrumentID="0"`. The port gives each scan an equal copy
  (a distinct `Arc`), but `crates/formats/src/mzxml` maps by id and writes `1`. Fix belongs in the mzXML writer
  (map by `Arc::ptr_eq`); reported to the coordinator.
- **Determinism.** pwiz collects smoothed curves and per-window results in thread completion order and
  sorts with `std::sort`, so ties (equal target m/z and apex RT, or equal scan time, m/z and charge)
  could in principle order differently between pwiz runs. The port processes windows in parallel but
  merges in window order and sorts with MSVC `std::sort`, so its output is identical for any `Thread`
  value (checked with Thread = 1, 3, 16). The R-tree candidate query is replaced by a scan of the
  m/z-sorted curve list with the same strict box bounds; only the order of curves with identical
  target m/z could differ.
- **Fail closed** (pwiz behaviour undefined, hangs or writes side files):
  `ExportPrecursorPeak`/`ExportFragmentPeak` (CSV export into the working directory); a params file
  without `WindowType` (uninitialised scheme in pwiz); fixed windows without isolation offsets and no
  `WindowSize`; `MaxNoPeakCluster` outside 3..10 or a minimum above the maximum (out-of-bounds
  indexing); a DIA window with no peak curves (pwiz never finishes); spectra without a scan list
  ahead of others (pwiz's scan table goes out of step).
- **Progress and cancellation.** pwiz reports progress through the iteration listener and can be
  cancelled; the port does not report DIA-Umpire progress.
- **Memory.** pwiz spills pseudo spectra to temporary MZ5 files; the port keeps them in memory (a few
  hundred bytes per pseudo spectrum).
