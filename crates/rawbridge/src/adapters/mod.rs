//! The msconvert vendor reader adapters: pwiz `Reader_*` semantics (spectrum IDs, CV terms,
//! instrument and scan metadata, msconvert options, fail-closed checks) over the rawbridge
//! decoder crates.
//!
//! Public only so `rawbridge-cli` (msconvert) and the workspace tests can use them: hidden from
//! the docs and not covered by semver. Use [`crate::open`] instead.

#[cfg(feature = "agilent")]
pub mod agilent;
#[cfg(feature = "bruker")]
pub mod bruker;
#[cfg(feature = "bruker")]
pub mod bruker_baf;
#[cfg(any(feature = "agilent", feature = "thermo-msconvert", feature = "waters"))]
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

/// The conversion every pwiz reader records: its software entry, added to `msd`, and the
/// `pwiz_<reader>_conversion` data processing.
#[cfg(any(
    feature = "agilent",
    feature = "bruker",
    feature = "mobilion",
    feature = "sciex",
    feature = "shimadzu",
    feature = "thermo-msconvert",
    feature = "uimf",
    feature = "waters"
))]
fn pwiz_conversion(
    msd: &mut rawbridge_msdata::model::MSData,
    software_id: &str,
    reader: &str,
) -> rawbridge_msdata::model::DataProcessingPtr {
    use rawbridge_msdata::model::*;
    let mut pwiz = Software::new(software_id);
    pwiz.set_cv(MS_pwiz);
    pwiz.version = PWIZ_VERSION.into();
    let pwiz = std::sync::Arc::new(pwiz);
    msd.software_ptrs.push(pwiz.clone());
    let mut method = ProcessingMethod {
        software_ptr: Some(pwiz),
        ..Default::default()
    };
    method.set_cv(MS_Conversion_to_mzML);
    let mut dp = DataProcessing::new(format!("pwiz_{reader}_conversion"));
    dp.processing_methods.push(method);
    std::sync::Arc::new(dp)
}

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
