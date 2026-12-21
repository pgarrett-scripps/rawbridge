# filters

- **sortByScanTime fetches each spectrum once.** pwiz compares by re-fetching both spectra inside every sort comparison; rawbridge-filters reduces each spectrum to its key once and runs MSVC's `std::sort` (ported, including its tie order) on the keys. Effect: none on output for deterministic readers; far fewer reads. Cause: performance.
- **`--help` lists only ported filters.** Every pwiz filter has a pre-seeded registry slot, but `usage()` lists only those whose `ENTRY` is set (see docs/clone/FILTERS-HOWTO.md). Unported filters fail as `[SpectrumListFactory] Unknown wrapper: ...` (exit 1) instead of running. Cause: work in progress.
