# filters

- **sortByScanTime fetches each spectrum once.** pwiz compares by re-fetching both spectra inside every sort comparison; rawbridge-filters reduces each spectrum to its key once and runs MSVC's `std::sort` (ported, including its tie order) on the keys. Effect: none on output for deterministic readers; far fewer reads. Cause: performance.
- **`--help` lists only ported filters.** Every pwiz filter has a pre-seeded registry slot, but `usage()` lists only those whose `ENTRY` is set. Unported filters fail as `[SpectrumListFactory] Unknown wrapper: ...` (exit 1) instead of running. Cause: work in progress.

## Spectra that msconvert loses without a message

Each was seen in msconvert 3.0.26121 (exit 0, no message) or, where noted, in its source only.

- **`chargeState` on vendor files.** pwiz decides from `InstantMetadata`, where a vendor list has no precursors yet,
  and rejects every spectrum: 0 of 631 for PXD001353 Sample8_AspN.RAW with `chargeState 2-`, 0 for the timsTOF run
  Hela_QC_PASEF first-6-frames with `chargeState 1-`.
  rawbridge reads the full metadata first. As in msconvert, a 0 in the list keeps every MS2 spectrum that has a
  precursor, also one with a charge that is not in the list (`chargeState 0`: all 631, from mzML too).
- **`demultiplex` on vendor files.** For the same reason pwiz writes one window of each MS2 spectrum: 22 spectra for
  22 scans of PXD000023 (windows at m/z 355.07 and 357.07, two demultiplexed windows each). rawbridge writes 44.
- **`demultiplex` with isolation targets that differ in the fourth decimal.** pwiz compares each scan with the outer
  edges of the first cycle and leaves out the edge window of a scan that lies beyond them, also without
  `removeNonOverlappingEdges`: 41 of 44 spectra for the same scans after `peakPicking vendor`. rawbridge writes 44.
- **`demultiplex` on a run with one isolation window.** pwiz writes no MS2 spectrum. rawbridge leaves the
  spectra as they are and gives a warning.

## Combined ion mobility frames

The peaks of a combined frame are in the order of the mobility scans, and each has an ion mobility value.

- **Each peak keeps its values.** `threshold`, `zeroSamples removeExtra`, `MS2Denoise`, `MS2Deisotope` and
  `ETDFilter` cut every array with a value per peak to the peaks that stay. pwiz cuts m/z and intensity only
  (`threshold`: see filters-f1.md), so its mobilities belong to other peaks. `zeroSamples addMissing` stops when it
  would add a point to such a spectrum, because the point has no mobility.
- **Filters that need m/z order refuse the frame:** `MS2Denoise`, `MS2Deisotope hi_res` and `Poisson`, `ETDFilter`,
  `zeroSamples addMissing`, `demultiplex`, `turbocharger`, `precursorRefine`, `precursorRecalculation`, `diaUmpire`
  and `mzRefiner`. pwiz searches the unsorted m/z values and picks wrong peaks (`MS2Denoise` keeps 1 of 123 peaks of
  the first Hela frame, 6 when it is sorted). `mzWindow [0,100000]` before the filter sorts the peaks.
  Without an ion mobility array only a fall of more than 1.0 m/z is refused: good Astral scans have neighbours out of
  order by up to 0.057 (PXD066701), and these are filtered as in msconvert.
