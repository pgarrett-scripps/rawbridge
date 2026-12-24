// Ported from ProteoWizard pwiz/data/vendor_readers/Waters/Reader_Waters_Detail.cpp
// (translateFunctionType, translate(PolarityType)) at ed8dc8a (Apache-2.0). See NOTICE.
//
// pwiz switches on the vendor API's function type enum. The numeric codes of that enum are
// not taken from the vendor API: the table below holds the `_FUNCTNS.INF` codes together with the
// spectrum type msconvert gives them, on corpus fixtures or on copies of 091204_NFDM_008.raw with
// the code of one function changed (provenance in docs/differences/reader-waters.md).

//! Function type and polarity translation.

use rawbridge_msdata::model::*;

/// pwiz `translateFunctionType`: (ms level, spectrum type) of a function type code.
///
/// | code | pwiz function type | ms level, spectrum type | fixture |
/// | --- | --- | --- | --- |
/// | 0 | Scan | 1, MS1 | QC_LCMS2-2_23_268-1-1 |
/// | 1 | SIR | 1, SIM | public MTBLS209 QC10 (functions 1-4) |
/// | 6 | Daughters | 2, MSn | 160109_Mix1_calcurve_070 |
/// | 9 | MRM | 2, SRM | 160109_Mix1_calcurve_070 |
/// | 11 | MS2 | 2, MSn | public MTBLS209 QC10 (function 10) |
/// | 12 | Diode_Array | 0, EMR | QC_LCMS2-2_23_268-1-1 |
/// | 16 | TOF_Daughter | 2, MSn | DDA_IsolationWindow, 091204_NFDM_008 |
/// | 18 | TOF_MS | 1, MS1 | MSe_Short, HDMSe_Short_noLM, 091204_NFDM_008 |
/// | 5, 10, 13, 15, 17, 19 | Parents, Q1F, TOF, TOF_Survey, MALDI_TOF, TOF_Parent | 1, MS1 | changed code |
/// | 24 | Auto_Daughters | 2, MSn | changed code |
/// | 7, 8 | Neutral_Loss, Neutral_Gain | 2, no spectra listed | changed code |
/// | 28, 29, 31 | AutoSpec MRM types | 2, SRM | changed code |
/// | 4, 20-23 | Off, voltage and magnetic scans | 0, none | changed code |
///
/// `None` for the types pwiz does not translate (2 DLY, 3 CAT, 14 PSD, 25 ASP BE, 26 ASP B2E,
/// 27 ASP CNL, 30 ASP NRMS): it skips such a function with a message.
pub(crate) fn translate_function_type(code: u16) -> Option<(i32, CVID)> {
    Some(match code {
        0 | 5 | 10 | 13 | 15 | 17 | 18 | 19 => (1, MS_MS1_spectrum),
        1 => (1, MS_SIM_spectrum),
        6 | 11 | 16 | 24 => (2, MS_MSn_spectrum),
        7 => (2, MS_constant_neutral_loss_spectrum),
        8 => (2, MS_constant_neutral_gain_spectrum),
        9 | 28 | 29 | 31 => (2, MS_SRM_spectrum),
        12 => (0, MS_EMR_spectrum),
        4 | 20..=23 => (0, CVID_Unknown),
        _ => return None,
    })
}

/// The vendor library's name of a function type pwiz does not translate.
pub(crate) fn untranslated_name(code: u16) -> &'static str {
    match code {
        2 => "DLY",
        3 => "CAT",
        14 => "PSD",
        25 => "ASP BE",
        26 => "ASP B2E",
        27 => "ASP CNL",
        30 => "ASP NRMS",
        _ => "unknown",
    }
}

/// pwiz `translate(PolarityType)` for the two polarities the code bit distinguishes.
pub(crate) fn translate_polarity(negative: bool) -> CVID {
    if negative {
        MS_negative_scan
    } else {
        MS_positive_scan
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// msconvert 3.0.26121 on copies of 091204_NFDM_008.raw with function 3's code changed.
    #[test]
    fn function_types_as_msconvert() {
        let codes = |want: Option<(i32, CVID)>| -> Vec<u16> {
            (0..32)
                .filter(|&c| translate_function_type(c) == want)
                .collect()
        };
        assert_eq!(
            codes(Some((1, MS_MS1_spectrum))),
            [0, 5, 10, 13, 15, 17, 18, 19]
        );
        assert_eq!(codes(Some((2, MS_MSn_spectrum))), [6, 11, 16, 24]);
        assert_eq!(codes(Some((2, MS_SRM_spectrum))), [9, 28, 29, 31]);
        assert_eq!(codes(Some((1, MS_SIM_spectrum))), [1]);
        assert_eq!(codes(Some((0, MS_EMR_spectrum))), [12]);
        assert_eq!(codes(Some((0, CVID_Unknown))), [4, 20, 21, 22, 23]);
        assert_eq!(codes(None), [2, 3, 14, 25, 26, 27, 30]);
        assert!(
            codes(None)
                .iter()
                .all(|&c| untranslated_name(c) != "unknown")
        );
    }
}
