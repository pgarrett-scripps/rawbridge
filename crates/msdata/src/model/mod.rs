// Ported from ProteoWizard pwiz/data/msdata (MSData, References, SpectrumListBase, SpectrumListWrapper,
// SpectrumInfo) and pwiz/data/common/ParamTypes at ed8dc8a (Apache-2.0). See NOTICE.

//! pwiz-shaped `MSData` model, f64 throughout.
//!
//! A faithful Rust port of ProteoWizard's `pwiz::msdata` data model at commit
//! `ed8dc8a` (msconvert 3.0.26121), so pwiz readers, filters and writers can be
//! ported with minimal translation. Every public item names its pwiz
//! counterpart in its docs.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `pwiz/data/common/cv.hpp` | [`rawbridge_cv`] (re-exported: `MS_ms_level`, `cv_term_info`, ...) |
//! | `pwiz/data/common/ParamTypes.hpp` | [`params`]: [`CVParam`], [`UserParam`], [`ParamContainer`], [`ParamGroup`] |
//! | `pwiz/data/msdata/MSData.hpp` | [`msdata`]: [`MSData`], [`Run`], [`Spectrum`], [`Chromatogram`], ... |
//! | `SpectrumList`, `ChromatogramList` (+ `Simple`, `Base`, `Wrapper`) | [`lists`] |
//! | `pwiz::msdata::id` | [`id`] |
//! | `pwiz/data/msdata/References.hpp` | [`references`] |
//! | `pwiz/data/msdata/SpectrumInfo.hpp` | [`spectrum_info`] |
//! | `optimized_lexical_cast.hpp`, `pwiz::util::toString` | [`lexical`] |
//!
//! `ParamContainer`'s `==` follows pwiz's `Diff`-based `operator==` through a
//! private helper; the msdiff-style `Diff` report is a separate crate.
//!
//! # Design choices
//!
//! **References are `Arc`-shared, mirroring pwiz `shared_ptr`.** A
//! `Scan::instrument_configuration_ptr` is an `Option<Arc<InstrumentConfiguration>>`
//! just like pwiz's `InstrumentConfigurationPtr`, so ported code can follow
//! the pointer without an `MSData` in hand (readers, filters and writers all
//! do this in pwiz). The alternative, id-based references, would force every
//! ported call site to look objects up through the owning `MSData`, which
//! lazily produced spectra do not carry. Parsing works as in pwiz: create a
//! placeholder `Arc::new(Software::new("id"))`, then call
//! [`references::resolve_msdata`] (or [`Resolve::resolve`] on one spectrum)
//! to swap in the real object by id, failing with pwiz's message if absent.
//! The one semantic difference: shared objects are immutable, and mutation
//! goes through `Arc::make_mut` (copy-on-write). pwiz code that edits an
//! object in place and relies on every holder seeing the edit must instead
//! edit the `MSData` list and re-resolve.
//!
//! **Invariant: lists are canonical, held `Arc`s are id carriers.** Writers
//! serialize referenced content (dataProcessing, sourceFile, software,
//! instrumentConfiguration, paramGroup) only from the `MSData` lists and
//! [`MSData::all_data_processing_ptrs`], looking objects up by the id of the
//! `Arc` a spectrum holds. msconvert edits those list entries after building
//! the filter chain (e.g. adding its own processing method), through
//! [`MSData::data_processing_mut`], [`MSData::source_file_mut`],
//! [`MSData::software_mut`] and [`MSData::instrument_configuration_mut`]
//! (copy-on-write), so spectra may still hold pre-edit copies. Filters must
//! therefore not read reference *content* that msconvert edits after
//! `wrap()`; they may read ids and the content of objects nobody edits.
//! [`MSData::reference_inconsistencies`] /
//! [`MSData::debug_assert_references_consistent`] check a spectrum's held
//! references against the lists in tests and debug builds. Lazy lists resolve
//! against a [`Referents`] snapshot ([`MSData::referents`]) rather than
//! borrowing the `MSData`.
//!
//! **Spectra are returned as `Arc<Spectrum>` ([`SpectrumPtr`]).** This mirrors
//! pwiz's `SpectrumPtr`: in-memory lists hand out their stored pointer, file
//! readers hand out a fresh one. A filter that changes a spectrum calls
//! `Arc::make_mut(&mut s)`, which is free for a fresh spectrum and copies a
//! shared one (so, unlike pwiz, filtering never mutates a `SpectrumListSimple`'s
//! stored spectrum behind its back). Binary data arrays are `Arc` too
//! (`BinaryDataArrayPtr`), so copying a spectrum does not copy its data until
//! an array is changed.
//!
//! **Inheritance.** pwiz types deriving from `ParamContainer` embed it as
//! `params` and implement `Deref<Target = ParamContainer>`, so
//! `spectrum.cv_param(MS_ms_level)` and `scan.set(...)` read as in pwiz.
//! `Spectrum`/`Chromatogram` embed their identity as `identity` so lists can
//! return `&SpectrumIdentity`.
//!
//! **Values stay text.** cvParam values are `String`s as in pwiz; numbers are
//! converted with pwiz's exact rules (`CVParam::with_value` uses
//! `lexical_cast<string>` = 17 significant digits; `ParamContainer::set` uses
//! `toString` = karma with 12 fractional digits; [`CVParam::value_as`] uses
//! `strtod`/`strtol` prefix parsing). See [`lexical`].
//!
//! **Errors.** Where pwiz throws, functions return [`Result`] with pwiz's
//! exception text; nothing here panics on data, only on misuse that pwiz
//! treats as a programming error (an invalid raw CVID).
//!
//! **Lists** are `Send + Sync` trait objects shared as `Arc<dyn SpectrumList>`
//! ([`SpectrumListPtr`]); decorators embed a [`SpectrumListWrapper`]. See [`lists`].

#![warn(missing_docs)]

mod diff;
pub mod error;
pub mod examples;
pub mod id;
pub mod lexical;
pub mod lists;
pub mod msdata;
pub mod params;
pub mod references;
pub mod spectrum_info;
pub mod workers;

pub use error::{Error, Result};
pub use lexical::{LexicalCast, RealConvertPolicy, to_string_f32, to_string_f64};
pub use lists::*;
pub use msdata::*;
pub use params::*;
pub use rawbridge_cv as cv;
pub use rawbridge_cv::*;
pub use references::{Referents, Resolve, resolve_msdata};
pub use spectrum_info::{PrecursorInfo, SpectrumInfo};

/// `pwiz::msdata::Version::str()` of the reference build: the version readers record in the
/// pwiz software element and writers print. Re-exported as `rawbridge_formats::mzml::write::PWIZ_VERSION`
/// and `rawbridge_formats::mgf::PWIZ_VERSION`.
pub const PWIZ_VERSION: &str = "3.0.26121";

#[cfg(test)]
mod tests;
