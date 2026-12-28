//! Spectrum and chromatogram filters (`--filter`, `--chromatogramFilter`).
//!
//! Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp and
//! pwiz/analysis/chromatogram_processing/ChromatogramListFactory.cpp at ed8dc8a (Apache-2.0).
//!
//! | pwiz | here |
//! | --- | --- |
//! | `SpectrumListFactory::wrap(msd, filter)` / `wrap(msd, filters)` | [`wrap`], [`wrap_all`], [`wrap_list`] |
//! | `SpectrumListFactory::usage(...)` | [`usage`], [`usage_for`] |
//! | `ChromatogramListFactory::wrap/usage` | [`wrap_chromatogram`], [`wrap_chromatogram_all`], [`chromatogram_usage`] |
//! | jump table (pre-seeded with all 39 + 2 filters, `None` = not ported) | [`registry::SPECTRUM_FILTERS`], [`registry::CHROMATOGRAM_FILTERS`] |
//! | `user_error` vs other exceptions | [`FilterError::User`] vs [`FilterError::Runtime`] |
//! | `SpectrumList_Filter` + `Predicate` | [`SpectrumListFilter`], [`Predicate`] |
//! | `SpectrumList_Sorter` (MSVC `std::sort`) | [`SpectrumListSorter`], [`msvc_sort`] |
//! | filter creator parameters `(msd, arg, ilr)` | [`FilterContext`], [`IterationListener`] |
//! | `SpectrumList_PeakFilter` + `SpectrumDataFilter` | [`SpectrumListPeakFilter`], [`SpectrumDataFilter`] |
//! | `ChromatogramList_Filter` | [`ChromatogramListFilter`] |
//! | `IntegerSet` (int_set) | [`IntegerSet`] |
//! | `MZTolerance` | [`MzTolerance`] |
//! | `parseKeyValuePair` | [`args::parse_key_value_pair`] |
//!
//! To add a filter: write its module with an `ENTRY` and list that in [`registry`].

#![warn(missing_docs)]

pub mod args;
pub mod chromatogram;
pub mod chromatogram_list_filter;
pub mod error;
pub mod factory;
pub mod integer_set;
pub mod istream;
pub mod msvc_sort;
pub mod mz_tolerance;
pub mod peak_filter;
pub mod registry;
pub mod spectrum;
pub mod spectrum_list_filter;
pub mod spectrum_list_sorter;

pub use args::FilterMode;
pub use chromatogram_list_filter::{ChromatogramListFilter, ChromatogramPredicate};
pub use error::{FilterError, Result};
pub use factory::{
    ChromatogramFilterEntry, FilterContext, FilterInfo, IterationListener, IterationStatus,
    SpectrumFilterEntry, chromatogram_usage, usage, usage_for, wrap, wrap_all, wrap_all_with,
    wrap_chromatogram, wrap_chromatogram_all, wrap_chromatogram_all_with, wrap_chromatogram_list,
    wrap_chromatogram_with, wrap_list, wrap_with,
};
pub use integer_set::IntegerSet;
pub use mz_tolerance::{MzTolerance, MzUnits};
pub use peak_filter::{SpectrumDataFilter, SpectrumListPeakFilter, append_processing_method};
pub use spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
pub use spectrum_list_sorter::{SorterPredicate, SpectrumListSorter};

#[cfg(test)]
mod tests;
