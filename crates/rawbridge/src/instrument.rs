//! The instrument part of [`crate::RunInfo`]: model, ion source, analyzers and detectors as PSI-MS
//! terms, from the description msconvert writes.
//!
//! msconvert fills what it does not know: a manufacturer's general term, electrospray for the ion
//! source, a Q-TOF for a single quadrupole. Such values are left out or corrected here.

use crate::{CvTerm, InstrumentConfiguration};
use rawbridge_cv::{
    CVID, CVID_Unknown, MS_detector_type, MS_ionization_type, MS_mass_analyzer_type, cv_is_a,
    cv_term_info,
};

/// The accession and name of `cvid`.
pub(crate) fn term(cvid: CVID) -> CvTerm {
    let info = cv_term_info(cvid);
    CvTerm::new(info.id, info.name)
}

/// The term of an instrument model, without the term "instrument model" itself and a manufacturer's
/// ("Waters instrument model"), which name no model.
pub(crate) fn model_term(cvid: CVID) -> Option<CvTerm> {
    let named = cvid != CVID_Unknown && !cv_term_info(cvid).name.ends_with("instrument model");
    named.then(|| term(cvid))
}

/// The configuration with these parts, in order. `None` when no part is known.
pub(crate) fn configuration(
    parts: impl IntoIterator<Item = CVID>,
) -> Option<InstrumentConfiguration> {
    let mut out = InstrumentConfiguration::default();
    for part in parts {
        // `ionization type` itself says that the source is not known
        if part == CVID_Unknown || part == MS_ionization_type {
            continue;
        } else if cv_is_a(part, MS_ionization_type) {
            out.ion_source = Some(term(part));
        } else if cv_is_a(part, MS_mass_analyzer_type) {
            out.analyzers.push(term(part));
        } else if cv_is_a(part, MS_detector_type) {
            out.detectors.push(term(part));
        }
    }
    (out != InstrumentConfiguration::default()).then_some(out)
}

#[cfg(feature = "msc")]
pub(crate) use from_msdata::fill;

#[cfg(feature = "msc")]
mod from_msdata {
    use super::{configuration, model_term, term};
    use crate::{Format, InstrumentConfiguration, RunInfo};
    use rawbridge_msdata::model::*;

    /// Add the terms and the sample id msconvert writes for a run, `msd`, to `info`.
    pub(crate) fn fill(info: &mut RunInfo, format: Format, msd: &MSData, list: &dyn SpectrumList) {
        let configurations = &msd.instrument_configuration_ptrs;
        let default = msd.run.default_instrument_configuration_ptr.as_ref();
        let model = default.or_else(|| configurations.first());
        let model = model.and_then(|ic| ic.params.cv_param_child_ref(MS_instrument_model));
        info.instrument_model_term = model.and_then(|p| {
            let named = info.instrument_model.as_deref();
            model_term(corrected_model(format, p.cvid, named))
        });
        let sample = msd.run.sample_ptr.as_ref();
        let only = || {
            msd.sample_ptrs
                .first()
                .filter(|_| msd.sample_ptrs.len() == 1)
        };
        info.sample_id = sample
            .or_else(only)
            .map(|s| s.id.trim().to_string())
            .filter(|id| !id.is_empty());
        info.instrument_configurations = configurations
            .iter()
            .filter_map(|ic| configuration(parts(ic)))
            .collect();
        if source_is_assumed(format) {
            for ic in &mut info.instrument_configurations {
                ic.ion_source = None;
            }
        }
        #[cfg(feature = "agilent")]
        if let Some(agilent) = list
            .as_any()
            .downcast_ref::<crate::adapters::agilent::SpectrumListAgilent>()
        {
            let modes = agilent.configured_modes();
            for (ic, mode) in info.instrument_configurations.iter_mut().zip(modes) {
                if is_plain_electrospray(mode) {
                    ic.ion_source = Some(term(MS_electrospray_ionization));
                }
            }
        }
        #[cfg(feature = "shimadzu")]
        if let Some(shimadzu) = list
            .as_any()
            .downcast_ref::<crate::adapters::shimadzu::SpectrumListShimadzu>()
        {
            info.instrument_configurations = configuration(shimadzu.analyzers_and_detectors())
                .into_iter()
                .collect();
        }
        let known = |ic: &InstrumentConfiguration| *ic != InstrumentConfiguration::default();
        info.instrument_configurations.retain(known);
        info.ion_mobility_type = ion_mobility(format, list).map(term);
    }

    /// The terms of the parts of `ic`, in the order the ions pass them.
    fn parts(ic: &rawbridge_msdata::model::InstrumentConfiguration) -> Vec<CVID> {
        let mut components: Vec<&Component> = ic.component_list.iter().collect();
        components.sort_by_key(|c| c.order);
        let kind = |c: &Component| match c.type_ {
            ComponentType::Source => MS_ionization_type,
            ComponentType::Analyzer => MS_mass_analyzer_type,
            ComponentType::Detector => MS_detector_type,
            _ => CVID_Unknown,
        };
        components
            .into_iter()
            .filter_map(|c| Some(c.params.cv_param_child_ref(kind(c))?.cvid))
            .collect()
    }

    /// msconvert writes electrospray for every run of these vendors, whatever the source was.
    fn source_is_assumed(format: Format) -> bool {
        matches!(
            format,
            Format::SciexWiff | Format::SciexWiff2 | Format::Shimadzu | Format::Mobilion
        )
    }

    /// Whether an Agilent file states electrospray and no more: msconvert writes microelectrospray for
    /// every electrospray source, and nanoelectrospray for a Jet Stream source.
    #[cfg(feature = "agilent")]
    fn is_plain_electrospray(mode: crate::adapters::agilent::IonizationMode) -> bool {
        use crate::adapters::agilent::IonizationMode::{Esi, JetStream};
        matches!(mode, Esi | JetStream)
    }

    /// The term of the model the file names, `named`, where msconvert writes another model's:
    ///
    /// - "Bruker Daltonics maXis series" for impact and compact instruments,
    /// - "2000 QTRAP" for a 2500 QTRAP, "API 150EX" for an API 150MCA and "TripleTOF 5600" for the
    ///   NLXTOF.
    ///
    /// The term msconvert writes stays where it is the named model's or its series'.
    fn corrected_model(format: Format, written: CVID, named: Option<&str>) -> CVID {
        let key = |name: &str| name.replace([' ', '-'], "").to_ascii_uppercase();
        let Some(named) = named.map(key) else {
            return written;
        };
        let wrong = match format {
            Format::BrukerBaf => {
                written == MS_Bruker_Daltonics_maXis_series && !named.contains("MAXIS")
            }
            Format::SciexWiff => {
                named.contains("2500QTRAP") || named.contains("150MCA") || named.contains("NLXTOF")
            }
            _ => false,
        };
        if !wrong {
            return written;
        }
        let is_named = |t: &&CVTermInfo| {
            !t.is_obsolete && key(t.name) == named && cv_is_a(t.cvid, MS_instrument_model)
        };
        cv::all_terms()
            .iter()
            .find(is_named)
            .map_or(CVID_Unknown, |t| t.cvid)
    }

    /// The term of the ion mobility values msconvert writes for the spectra of `list`.
    fn ion_mobility(format: Format, list: &dyn SpectrumList) -> Option<CVID> {
        match format {
            Format::Mobilion | Format::Uimf => {
                return (list.size() > 0).then_some(MS_ion_mobility_drift_time);
            }
            _ => {}
        }
        // the bins of a SONAR run are quadrupole positions
        #[cfg(feature = "waters")]
        if let Some(waters) = list
            .as_any()
            .downcast_ref::<crate::adapters::waters::SpectrumListWaters>()
            && waters.has_sonar_functions()
        {
            return None;
        }
        let has_mobility = list.as_ion_mobility()?.has_ion_mobility();
        has_mobility.then_some(match format {
            Format::BrukerTdf => MS_inverse_reduced_ion_mobility,
            _ => MS_ion_mobility_drift_time,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn models_msconvert_gets_wrong() {
            let model = |format, written, named| {
                model_term(corrected_model(format, written, Some(named))).map(|t| t.name)
            };
            let maxis = MS_Bruker_Daltonics_maXis_series;
            let baf = |named| model(Format::BrukerBaf, maxis, named);
            assert_eq!(baf("impact II").as_deref(), Some("impact II"));
            assert_eq!(baf("compact").as_deref(), Some("compact"));
            assert_eq!(baf("impact of another kind"), None);
            let series = Some("Bruker Daltonics maXis series");
            assert_eq!(baf("maXis 4G").as_deref(), series);
            let sciex = |written, named| model(Format::SciexWiff, written, named);
            let qtrap = sciex(MS_2000_QTRAP, "2500 QTRAP");
            assert_eq!(qtrap.as_deref(), Some("2500 QTRAP"));
            assert_eq!(sciex(MS_API_150EX, "API 150MCA"), None);
            assert_eq!(sciex(MS_TripleTOF_5600, "NLXTOF"), None);
            let tof = sciex(MS_TripleTOF_5600, "TripleTOF 5600");
            assert_eq!(tof.as_deref(), Some("TripleTOF 5600"));
        }

        #[cfg(feature = "agilent")]
        #[test]
        fn agilent_electrospray_and_jet_stream_are_electrospray() {
            use crate::adapters::agilent::IonizationMode;
            let plain = |code| is_plain_electrospray(IonizationMode::from_code(code).unwrap());
            assert!(plain(64) && plain(2048));
            // multimode, electron ionization, APCI and nanoelectrospray keep msconvert's term
            assert!([1, 2, 32, 512].into_iter().all(|code| !plain(code)));
        }

        #[test]
        fn general_terms_name_no_model() {
            for general in [
                MS_instrument_model,
                MS_Waters_instrument_model,
                MS_Agilent_instrument_model,
                MS_Shimadzu_Scientific_Instruments_instrument_model,
                MS_Bruker_Daltonics_instrument_model,
                CVID_Unknown,
            ] {
                assert_eq!(model_term(general), None);
            }
        }
    }
}
