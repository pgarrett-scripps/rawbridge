//! Promoted columns of each metadata table, and their column mappings for
//! `mzpeak_index.json`. Column names follow the specification (and the reference
//! implementation's files), so generic Parquet tooling sees the usual schema.

use crate::mzpeak::params::{Kind, Promo, term_name};
use rawbridge_cv::*;
use serde_json::{Value, json};

const MZ: &[(CVID, f64)] = &[(MS_m_z, 1.0), (CVID_Unknown, 1.0)];
const MZ_ONLY: &[(CVID, f64)] = &[(MS_m_z, 1.0)];
const COUNTS: &[(CVID, f64)] = &[(MS_number_of_detector_counts, 1.0), (CVID_Unknown, 1.0)];
const NO_UNIT_OR_COUNTS: &[(CVID, f64)] =
    &[(CVID_Unknown, 1.0), (MS_number_of_detector_counts, 1.0)];
const MINUTES: &[(CVID, f64)] = &[(UO_minute, 1.0), (UO_second, 1.0 / 60.0)];
const MILLISECONDS: &[(CVID, f64)] = &[(UO_millisecond, 1.0)];
const EV: &[(CVID, f64)] = &[(UO_electronvolt, 1.0), (CVID_Unknown, 1.0)];

const fn p(column: &'static str, term: CVID, kind: Kind, units: &'static [(CVID, f64)]) -> Promo {
    Promo {
        column,
        term,
        kind,
        units,
    }
}

/// `spectra_metadata.parquet`: spectrum cvParams.
pub const SPECTRUM: &[Promo] = &[
    // in the order pwiz writes them, so the common case needs no `opt_param_order`
    p("spectrum_type", MS_spectrum_type, Kind::Term, &[]),
    p("ms_level", MS_ms_level, Kind::Int(0, 255), &[]),
    p("scan_polarity", MS_scan_polarity, Kind::Polarity, &[]),
    p(
        "spectrum_representation",
        MS_spectrum_representation,
        Kind::Term,
        &[],
    ),
    p("base_peak_mz", MS_base_peak_m_z, Kind::Float, MZ),
    p(
        "base_peak_intensity",
        MS_base_peak_intensity,
        Kind::Float,
        COUNTS,
    ),
    p(
        "total_ion_current",
        MS_total_ion_current,
        Kind::Float,
        NO_UNIT_OR_COUNTS,
    ),
    p(
        "lowest_observed_mz",
        MS_lowest_observed_m_z,
        Kind::Float,
        MZ,
    ),
    p(
        "highest_observed_mz",
        MS_highest_observed_m_z,
        Kind::Float,
        MZ,
    ),
];

/// `spectra_metadata.parquet`: scan list cvParams.
pub const SCAN_LIST: &[Promo] = &[p(
    "spectra_combination",
    MS_spectra_combination,
    Kind::Term,
    &[],
)];

/// `spectra_metadata_scans.parquet`: scan cvParams.
pub const SCAN: &[Promo] = &[
    p("scan_start_time", MS_scan_start_time, Kind::Float, MINUTES),
    p(
        "mass_resolving_power",
        MS_mass_resolving_power,
        Kind::Float,
        &[],
    ),
    p(
        "preset_scan_configuration",
        MS_preset_scan_configuration,
        Kind::Int(0, u32::MAX as i64),
        &[],
    ),
    p("filter_string", MS_filter_string, Kind::Str, &[]),
    p(
        "ion_injection_time",
        MS_ion_injection_time,
        Kind::Float,
        MILLISECONDS,
    ),
    p("ion_mobility_value", CVID_Unknown, Kind::IonMobility, &[]),
];

/// `scan_windows` items.
pub const SCAN_WINDOW: &[Promo] = &[
    p(
        "scan_window_lower_limit",
        MS_scan_window_lower_limit,
        Kind::F32,
        MZ_ONLY,
    ),
    p(
        "scan_window_upper_limit",
        MS_scan_window_upper_limit,
        Kind::F32,
        MZ_ONLY,
    ),
];

/// `isolation_window` group (precursors and products).
pub const ISOLATION_WINDOW: &[Promo] = &[
    p(
        "isolation_window_target",
        MS_isolation_window_target_m_z,
        Kind::Float,
        MZ_ONLY,
    ),
    p(
        "isolation_window_lower_offset",
        MS_isolation_window_lower_offset,
        Kind::Float,
        MZ_ONLY,
    ),
    p(
        "isolation_window_upper_offset",
        MS_isolation_window_upper_offset,
        Kind::Float,
        MZ_ONLY,
    ),
];

/// `activation` group.
pub const ACTIVATION: &[Promo] = &[
    p(
        "dissociation_method",
        MS_dissociation_method,
        Kind::Term,
        &[],
    ),
    p("collision_energy", MS_collision_energy, Kind::Float, EV),
];

/// `*_selected_ions.parquet`.
pub const SELECTED_ION: &[Promo] = &[
    p("selected_ion_mz", MS_selected_ion_m_z, Kind::Float, MZ_ONLY),
    p(
        "charge_state",
        MS_charge_state,
        Kind::Int(i32::MIN as i64, i32::MAX as i64),
        &[],
    ),
    p("peak_intensity", MS_peak_intensity, Kind::Float, COUNTS),
    p("ion_mobility_value", CVID_Unknown, Kind::IonMobility, &[]),
];

/// `chromatograms_metadata.parquet`.
pub const CHROMATOGRAM: &[Promo] = &[
    p("scan_polarity", MS_scan_polarity, Kind::Polarity, &[]),
    p("chromatogram_type", MS_chromatogram_type, Kind::Term, &[]),
];

/// Column mappings for promoted columns under `prefix` (e.g. `"activation."`).
pub fn mappings(specs: &[Promo], prefix: &str) -> Vec<Value> {
    specs
        .iter()
        .filter(|s| !matches!(s.kind, Kind::IonMobility))
        .map(|s| {
            let unit = s
                .units
                .first()
                .filter(|(u, _)| *u != CVID_Unknown)
                .map(|(u, _)| cv_term_info(*u).id);
            let mut m = json!({
                "name": term_name(s.term),
                "path": format!("{prefix}{}", s.column),
                "accession": cv_term_info(s.term).id,
                "unit": unit,
            });
            if matches!(s.kind, Kind::Term) {
                m["term_marker"] = json!(true);
            }
            m
        })
        .collect()
}

/// Column mapping of a CV-mapped scalar column that is not a promoted parameter.
pub fn mapping(name_term: CVID, path: &str) -> Value {
    json!({
        "name": term_name(name_term),
        "path": path,
        "accession": cv_term_info(name_term).id,
        "unit": null,
    })
}

/// Column mapping of an msconvert-rs `opt_` column (no CV term).
pub fn opt_mapping(path: &str, description: &str) -> Value {
    json!({ "name": description, "path": path })
}

/// The `opt_` sidecar columns every metadata table carries.
pub fn sidecar_mappings(prefix: &str) -> Vec<Value> {
    vec![
        opt_mapping(
            &format!("{prefix}opt_param_order"),
            "msconvert-rs: position of promoted cvParams among each parameter container's cvParams",
        ),
        opt_mapping(
            &format!("{prefix}opt_user_param_types"),
            "msconvert-rs: xsd type of each userParam of the row, in order",
        ),
        opt_mapping(
            &format!("{prefix}opt_param_group_refs"),
            "msconvert-rs: referenceableParamGroup ids of each parameter container (their parameters are also written inline)",
        ),
    ]
}
