# How to port one filter in msc-filters

Crate: `crates/filters` (package `rawbridge-msc-filters`). Reference: ProteoWizard 3.0.26121 at `ed8dc8a`, sources in `~/.cache/msconvert-rs/pwiz/pwiz/analysis/spectrum_processing/` (and `chromatogram_processing/`). Read `docs/clone/CONVENTIONS.md` first.

**Every pwiz filter already has its module, `mod` line and registry line.** Unported filters are stubs with `pub const ENTRY: Option<...> = None;`. The registry skips `None`, so the name is still an unknown filter. To port a filter you edit exactly one file, the filter's module: `crates/filters/src/spectrum/<snake_name>.rs` (chromatogram filters: `src/chromatogram/<snake_name>.rs`). Do not touch `registry.rs`, `spectrum/mod.rs`, `chromatogram/mod.rs` or this HOWTO. The coordinator keeps the status list.

Module names: `threshold`, `mz_window`, `mz_shift`, `title_maker`, `zero_samples`, `mz_present`, `scan_summing`, `ms2_denoise`, `ms2_deisotope`, `etd_filter`, `charge_state_predictor`, `peak_picking`, `precursor_recalculation`, `precursor_refine`, `turbocharger`, `mz_refiner`, `lockmass_refiner`, `demultiplex`, `dia_umpire`, and `chromatogram/lockmass_refiner`.

If your filter needs a new shared helper (a new `SpectrumDataFilter` base, a model change), ask the coordinator. Do not edit shared files.

## 1. The module file

The stub already holds `INFO`: the name and pwiz's help text, verbatim. A test checks every `INFO` against `crates/filters/tests/fixtures/pwiz_usage.json`, extracted from pwiz by `tools/pwiz_usage.py --json`. Never edit `INFO`.

1. Add the provenance header at the top: `// Ported from ProteoWizard pwiz/analysis/spectrum_processing/<File>.cpp (...) at ed8dc8a (Apache-2.0). See NOTICE.`
2. Port the pwiz `filterCreator_<name>` from `SpectrumListFactory.cpp` as `create`, and port the class it builds.
3. Switch the entry on:

```rust
fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> { ... }

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });
```

- `inner` is pwiz's `msd.run.spectrumListPtr`.
- `ctx.msd` is pwiz's `msd`. Use it only where pwiz does (e.g. `precursorRecalculation`, `mzRefiner`, `peakPicking`'s `msd.countFiltersApplied()`).
- `ctx.progress()` is pwiz's `ilr`. Pass it wherever pwiz passes `ilr`, e.g. `SpectrumListFilter::create_with_progress(ctx.progress(), inner, predicate)`. Classes that keep `ilr` can clone `ctx.progress` (an `Option<Arc<dyn IterationListener>>`).
- `arg` is everything after the name, including the leading space, exactly as pwiz passes it.

Templates to copy:

- selection filter (keeps or drops whole spectra): `spectrum/ms_level.rs`, or `spectrum/mz_precursors.rs` for `key=value` arguments;
- data filter (rewrites peaks): `SpectrumListPeakFilter::new(inner, Box::new(f))` with a `SpectrumDataFilter` (see `peak_filter.rs`);
- custom wrapper (rewrites metadata, reorders): `spectrum/metadata_fixer.rs`, `spectrum/sort_by_scan_time.rs`.

## 2. Errors: user error or runtime error

msconvert treats the two kinds differently, so match pwiz's exception type exactly:

| pwiz throws | return | msconvert effect |
| --- | --- | --- |
| `user_error(...)` | `FilterError::user(msg)` | all errors are printed, run exits 1 |
| `runtime_error`, `bad_lexical_cast`, anything else | `FilterError::runtime(msg)` or `?` on a model error | current file fails, others continue |

Keep pwiz's message text. `IntegerSet::parsed` and the `parse_key_value_pair*` helpers already return runtime errors with pwiz's text.

## 3. Shared helpers (do not reimplement)

| pwiz | msc-filters |
| --- | --- |
| `IntegerSet` (`int_set`), `IntegerSet::positive` | `IntegerSet::parsed(arg)?`, `IntegerSet::positive()`; `Display` prints pwiz's form |
| SpectrumListFactory `parseKeyValuePair<T>(args, "key=", default)` | `args::parse_key_value_pair(&mut arg, "key=", default)?` |
| `parseKeyValuePair<MZTolerance, 2>` | `args::parse_key_value_pair_n(&mut arg, "mzTol=", default, 2)?` |
| ChromatogramListFactory `parseKeyValuePair` (older: one token, no quotes) | `args::parse_key_value_pair_chromatogram(&mut arg, "mz=", default)?` |
| `LocaleBool`, `FilterMode` | `args::LocaleBool`, `args::FilterMode` |
| `istringstream >> x`, `peek`, `getlinePortable` | `istream::IStream` (same fail/eof rules) |
| `MZTolerance`, `isWithinTolerance` | `MzTolerance` |
| `SpectrumList_Filter` + `Predicate` | `SpectrumListFilter::create[_with_progress]` + `Predicate` |
| `SpectrumList_Sorter`, `std::sort` | `SpectrumListSorter` + `SorterPredicate`; `msvc_sort::msvc_sort` (MSVC tie order) |
| `SpectrumList_PeakFilter` + `SpectrumDataFilter` | `SpectrumListPeakFilter` + `SpectrumDataFilter` |
| processing-method append (`order`, describe, `softwarePtr`) | `append_processing_method(base.dp_mut(), |m| ...)` |
| `IterationListenerRegistry` | `IterationListener`, `IterationStatus` |
| `bal::trim`, `bal::to_upper` | `args::trim`, `args::to_upper` |
| boost/pwiz `lexical_cast<T>` of text | `msc_model::LexicalCast` (pwiz's prefix-parsing overrides) |

Wrappers embed `msc_model::SpectrumListWrapper` and return it from `wrapper()` (see "Writing a decorator" in `crates/model/src/lists.rs`). A filter that changes spectra calls `Arc::make_mut` on the spectrum and on each array it edits, so it never mutates the inner list's data. A processing filter appends its method in its constructor. Selection filters, the sorter, titleMaker and metadataFixer add none.

Wherever pwiz relies on `std::sort` (unstable) ordering of equal elements, use `msvc_sort` so ties match the Windows oracle.

## 4. Tests

- Port the filter's pwiz tests: its `*Test.cpp` if one exists, plus its `testWrap*` function in `SpectrumListFactoryTest.cpp`. Put them in a `#[cfg(test)] mod tests` in your module, or in `src/spectrum/<snake_name>/tests.rs` if large, and name the source in a comment.
- Helpers:
  - `crate::tests::tiny()`: pwiz's `examples::initializeTiny`.
  - `crate::tests::edit_tiny_spectrum`: pwiz tests mutate shared spectra in place.
  - `crate::spectrum_list_filter::test_support::{create_spectrum_list, ids}`: the 11-spectrum list from `SpectrumList_FilterTest.cpp`.
- Test both error kinds for bad arguments.
- Run through ajs only:

  ```
  ajs submit --cpu 4 --mem 4G -t 20m -T "msc-filters tests" -d "<filter> tests" --meta est=4m -- bash -lc 'cargo test -p rawbridge-msc-filters'
  ajs submit --cpu 4 --mem 4G -t 20m -T "msc-filters clippy" -d "<filter> lint" --meta est=3m -- bash -lc 'cargo fmt -p rawbridge-msc-filters --check && cargo clippy -p rawbridge-msc-filters --all-targets -- -D warnings'
  ```

  Then `ajs wait <id>; ajs logs <id>`.

## 5. Parity cells

Add the filter's cells to the parity manifest (`parity/`): mzML-input fixtures × your filter strings × mzML output. Cover at least one cell per argument form: defaults, each keyword, `mode=exclude`, and an error case. A cell that cannot reach tier A gets an entry in `docs/differences/filters.md` with the measured difference and its cause.
