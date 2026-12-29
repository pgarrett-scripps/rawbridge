//! The msconvert vendor reader adapters: pwiz `Reader_*` semantics (spectrum IDs, CV terms,
//! instrument and scan metadata, msconvert options, fail-closed checks) over the rawbridge
//! decoder crates. Formerly the crates `rawbridge-msc-reader-*`.
//!
//! Public only so `rawbridge-cli` (msconvert) and the workspace tests can use them: hidden from
//! the docs and not covered by semver. Use [`crate::open`] instead.

#[cfg(feature = "agilent")]
pub mod agilent;
#[cfg(feature = "bruker")]
pub mod bruker;
#[cfg(feature = "bruker")]
pub mod bruker_baf;
#[cfg(any(feature = "agilent", feature = "waters"))]
mod identities;
#[cfg(feature = "mobilion")]
pub mod mobilion;
#[cfg(feature = "sciex")]
pub mod sciex;
#[cfg(feature = "shimadzu")]
pub mod shimadzu;
#[cfg(feature = "thermo-msconvert")]
pub mod thermo;
#[cfg(feature = "uimf")]
pub mod uimf;
#[cfg(feature = "waters")]
pub mod waters;

/// Registers the reader lists whose files store centroids with `peakPicking vendor`: Thermo,
/// Bruker TDF/TSF, Shimadzu and Agilent. Call once at start-up; later calls change nothing.
#[cfg(all(
    feature = "agilent",
    feature = "bruker",
    feature = "shimadzu",
    feature = "thermo-msconvert"
))]
pub fn register_stored_centroids() {
    use rawbridge_filters::spectrum::peak_picking::register_stored_centroids as register;
    register::<agilent::SpectrumListAgilent>();
    register::<bruker::SpectrumListBruker>();
    register::<shimadzu::SpectrumListShimadzu>();
    register::<thermo::SpectrumListThermo>();
}
