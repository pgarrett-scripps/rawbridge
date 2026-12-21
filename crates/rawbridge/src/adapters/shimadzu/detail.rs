// Ported from ProteoWizard pwiz/data/vendor_readers/Shimadzu/Reader_Shimadzu_Detail.cpp and
// Reader_Shimadzu_Detail.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Instrument model lookup by LabSolutions system name (pwiz `detail::Shimadzu`).

use rawbridge_msdata::model::*;

/// pwiz `MatchType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchType {
    /// The normalized names must be equal.
    Exact,
    /// The normalized system name must contain the normalized mapping name.
    Contains,
}

/// pwiz `InstrumentNameToModelMapping`.
#[derive(Clone, Copy, Debug)]
pub struct InstrumentNameToModelMapping {
    /// Name as pwiz lists it (normalized before matching).
    pub name: &'static str,
    /// Instrument model term.
    pub model_type: CVID,
    /// How the name is matched.
    pub match_type: MatchType,
}

const fn m(
    name: &'static str,
    model_type: CVID,
    match_type: MatchType,
) -> InstrumentNameToModelMapping {
    InstrumentNameToModelMapping {
        name,
        model_type,
        match_type,
    }
}

use MatchType::{Contains, Exact};

/// pwiz `nameToModelMapping`. Names are normalized to uppercase with spaces and dashes removed
/// for matching. Order mostly isn't important: the longest match wins, and on a length tie the
/// first match wins.
pub const NAME_TO_MODEL_MAPPING: &[InstrumentNameToModelMapping] = &[
    m("2010E", MS_LCMS_2010EV, Contains), // predicted
    m("2010A", MS_LCMS_2010A, Contains),  // predicted
    m("2010", MS_LCMS_2010, Contains),    // predicted
    m("2020", MS_LCMS_2020, Contains),
    m("2050", MS_LCMS_2050, Contains),
    m("7090", MS_Shimadzu_MALDI_7090, Contains), // predicted
    m("8030 PLUS", MS_LCMS_8030_Plus, Contains), // predicted
    m("8030", MS_LCMS_8030, Contains),           // predicted
    m("8040", MS_LCMS_8040, Contains),
    m("8045RX", MS_LCMS_8045RX, Contains), // predicted
    m("8045", MS_LCMS_8045, Contains),
    m("8050RX", MS_LCMS_8050RX, Contains), // predicted
    m("8050", MS_LCMS_8050, Contains),
    m("8060NX", MS_LCMS_8060NX, Contains), // predicted
    m("8060RX", MS_LCMS_8060RX, Contains),
    m("8060", MS_LCMS_8060, Contains),
    m("8065XE", MS_LCMS_8065XE, Contains), // predicted
    m("9030", MS_LCMS_9030, Contains),
    m("9050", MS_LCMS_9050, Contains),
    m("AXIMA-CFR PLUS", MS_AXIMA_CFR_plus, Contains), // predicted
    m("AXIMA CFR", MS_AXIMA_CFR_MALDI_TOF, Contains), // predicted
    m("AXIMA-QIT", MS_AXIMA_QIT, Contains),           // predicted
    m("AXIMA-LNR", MS_AXIMA_LNR, Contains),           // predicted
    m("AXIMA-TOF", MS_AXIMA_TOF__sq__, Contains),     // predicted
    m("AXIMA RESONANCE", MS_AXIMA_Resonance, Contains), // predicted
    m(
        "AXIMA PERFORMANCE",
        MS_AXIMA_Performance_MALDI_TOF_TOF,
        Contains,
    ), // predicted
    m("AXIMA CONFIDENCE", MS_AXIMA_Confidence_MALDI_TOF, Contains), // predicted
    m(
        "AXIMA ASSURANCE",
        MS_AXIMA_Assurance_Linear_MALDI_TOF,
        Contains,
    ), // predicted
    m("GCMS-QP2010 PLUS", MS_GCMS_QP2010_Plus, Contains), // predicted
    m("GCMS-QP2010 ULTRA", MS_GCMS_QP2010_Ultra, Contains), // predicted
    m("GCMS-QP2010SE", MS_GCMS_QP2010SE, Contains),   // predicted
    m("GCMS-QP2010S", MS_GCMS_QP2010S, Contains),     // predicted
    m("GCMS-QP2010", MS_GCMS_QP2010, Contains),       // predicted
    m("GCMS-QP2020NX", MS_GCMS_QP2020NX, Contains),   // predicted
    m("GCMS-QP2020", MS_GCMS_QP2020, Contains),       // predicted
    m("GCMS-QP2050", MS_GCMS_QP2050, Contains),       // predicted
    m("GCMS-QP5000", MS_GCMS_QP5000, Contains),       // predicted
    m("GCMS-QP5050A", MS_GCMS_QP5050A, Contains),     // predicted
    m("GCMS-TQ8040NX", MS_GCMS_TQ8040NX, Contains),   // predicted
    m("GCMS-TQ8040", MS_GCMS_TQ8040, Contains),       // predicted
    m("GCMS-TQ8050NX", MS_GCMS_TQ8050NX, Contains),   // predicted
    m("GCMS-TQ 8030", MS_GCMS_TQ_8030, Contains),     // predicted
    m("GCMS-TQ 8050", MS_GCMS_TQ_8050, Contains),     // predicted
    m("IT-TOF", MS_LCMS_IT_TOF, Contains),            // predicted
    m("MALDI-8020 EASYCARE", MS_MALDI_8020_EasyCare, Contains), // predicted
    m("MALDI-8020", MS_MALDI_8020, Contains),         // predicted
    m("MALDI-8030 EASYCARE", MS_MALDI_8030_EasyCare, Contains), // predicted
    m("MALDI-8030", MS_MALDI_8030, Contains),         // predicted
    // instrument model not specified, use different fallback type to avoid error
    m(
        "LCMS",
        MS_Shimadzu_Scientific_Instruments_instrument_model,
        Exact,
    ),
];

/// pwiz `normalizeInstrumentName`: uppercase, spaces and dashes removed.
fn normalize_instrument_name(name: &str) -> String {
    name.to_ascii_uppercase().replace([' ', '-'], "")
}

/// pwiz `parseInstrumentModelType`.
fn parse_instrument_model_type(instrument_model: &str) -> CVID {
    let normalized_instrument_model = normalize_instrument_name(instrument_model);
    let mut best_match = MS_Shimadzu_instrument_model;
    let mut best_length = 0;
    for mapping in NAME_TO_MODEL_MAPPING {
        let normalized_mapping = normalize_instrument_name(mapping.name);
        if mapping.match_type == Exact {
            if normalized_mapping == normalized_instrument_model {
                return mapping.model_type;
            }
            continue;
        }
        if normalized_instrument_model.contains(&normalized_mapping)
            && normalized_mapping.len() > best_length
        {
            best_match = mapping.model_type;
            best_length = normalized_mapping.len();
        }
    }
    best_match
}

/// pwiz `translateAsInstrumentModel(systemName)`.
pub fn translate_as_instrument_model(system_name: &str) -> CVID {
    parse_instrument_model_type(system_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawbridge_cv::{cv_is_a, cv_term_info, cvids};

    // Reader_Shimadzu_Test.cpp: "test that all Shimidzu instruments have a mapping"
    #[test]
    fn all_shimadzu_instruments_have_a_mapping() {
        let brands = [
            MS_Shimadzu_instrument_model,
            MS_Shimadzu_MALDI_TOF_instrument_model,
            MS_Shimadzu_Scientific_Instruments_instrument_model,
        ];
        let is_child_of_brand = |cvid: CVID| brands.iter().any(|&b| cv_is_a(cvid, b));
        let all_instruments: Vec<CVID> = cvids()
            .iter()
            .copied()
            .filter(|&c| is_child_of_brand(c))
            .collect();
        let mapped_instruments: Vec<CVID> = NAME_TO_MODEL_MAPPING
            .iter()
            .map(|m| translate_as_instrument_model(m.name))
            .collect();
        // pwiz diff_impl::vector_diff: elements of each side missing from the other
        let unmapped: Vec<&str> = all_instruments
            .iter()
            .filter(|c| !mapped_instruments.contains(c) && !brands.contains(c))
            .map(|&c| cv_term_info(c).name)
            .collect();
        let mapped_but_not_in_hierarchy: Vec<&str> = mapped_instruments
            .iter()
            .filter(|c| !all_instruments.contains(c))
            .map(|&c| cv_term_info(c).name)
            .collect();
        assert!(unmapped.is_empty(), "unmapped: {unmapped:?}");
        assert!(
            mapped_but_not_in_hierarchy.is_empty(),
            "mapped but not in CV hierarchy: {mapped_but_not_in_hierarchy:?}"
        );
    }

    #[test]
    fn longest_match_wins_and_exact_lcms() {
        assert_eq!(translate_as_instrument_model("LCMS-9030"), MS_LCMS_9030);
        assert_eq!(translate_as_instrument_model("LCMS-8060RX"), MS_LCMS_8060RX);
        assert_eq!(translate_as_instrument_model("lcms 8060"), MS_LCMS_8060);
        assert_eq!(
            translate_as_instrument_model("LCMS"),
            MS_Shimadzu_Scientific_Instruments_instrument_model
        );
        assert_eq!(
            translate_as_instrument_model("something else"),
            MS_Shimadzu_instrument_model
        );
        assert_eq!(
            translate_as_instrument_model("GCMS-QP2010 Ultra"),
            MS_GCMS_QP2010_Ultra
        );
    }
}
