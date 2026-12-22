# filters: lockmassRefiner (S5-lockmass)

Source: `crates/filters/src/spectrum/lockmass_refiner.rs`, ported from pwiz `SpectrumList_LockmassRefiner.cpp` and `filterCreator_lockmassRefiner` at ed8dc8a.

## Non-Waters input: same as pwiz

For every list that is not a Waters raw reader list, pwiz (and the clone) prints `Warning: lockmass refinement for spectrum data was requested, but is unavailable for non-Waters input data. ` to stderr, adds no processing method, and returns the inner spectra with binary data and the wrapper's data processing. In mzML each spectrum then carries `dataProcessingRef` (the default processing id). This is the only output change. The parity cells `pwiz-mzml-*::filter-lockmassRefiner` (Waters-derived mzML included) take this path.

## Waters raw input: not implemented yet

No Waters raw reader exists in this build. The Waters reader unit (S4-waters) connects through a hook in the filter module:

1. Implement `rawbridge-filters::spectrum::lockmass_refiner::WatersLockmassSpectrumList` for the Waters spectrum list type. This is pwiz's `SpectrumList_Waters::spectrum(index, detailLevel, mzPos, mzNeg, tolerance, msLevelsToCentroid)`.
2. Register the downcast once at start-up with `register_waters_lockmass_downcast` (pwiz's `dynamic_cast`), for example `|l| l.downcast_ref::<SpectrumListWaters>().map(|w| w as _)`.

Once a list is registered as Waters, the filter records `MS:1001485 m/z calibration` plus the userParam `Waters lockmass correction`. It also routes spectra through the hook, including the case where `peakPicking vendor` sits directly below it (the MS levels are passed for vendor centroiding).

Until the trait method is implemented, its default fails closed with the runtime error `[SpectrumList_LockmassRefiner] Waters lockmass correction is not implemented by this Waters reader`. The pwiz test `SpectrumList_LockmassRefinerTest.cpp` needs Waters raw data and the vendor library, so it is deferred to S4-waters.

`peakPicking` vendor mode 8 (vendor centroiding after lockmass) is not supported: there `peakPicking vendor` runs the local maximum picker ([DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking)). `spectrum_centroided` on the refiner is no longer called by the peak picker.
