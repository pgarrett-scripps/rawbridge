// Ported from ProteoWizard pwiz/data/vendor_readers/Waters/Reader_Waters_Detail.cpp
// (translateFunctionType, translate(PolarityType)) at ed8dc8a (Apache-2.0). See NOTICE.
//
// pwiz switches on the vendor API's function type enum. The numeric codes of that enum are
// not taken from the vendor API: the table below holds only the `_FUNCTNS.INF` codes observed on
// corpus fixtures together with the spectrum type msconvert gives them (provenance in
// docs/differences/reader-waters.md). Other codes fail closed.

//! Function type and polarity translation.

use crate::adapters::waters::raw::unsupported;
use rawbridge_msdata::io::Result;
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
pub(crate) fn translate_function_type(code: u16, function_number: u32) -> Result<(i32, CVID)> {
    Ok(match code {
        0 | 18 => (1, MS_MS1_spectrum),
        1 => (1, MS_SIM_spectrum),
        6 | 11 | 16 => (2, MS_MSn_spectrum),
        9 => (2, MS_SRM_spectrum),
        12 => (0, MS_EMR_spectrum),
        other => {
            return Err(unsupported(format!(
                "[Reader_Waters] function {function_number}: function type {other} has no verified translation"
            )));
        }
    })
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

    #[test]
    fn verified_codes_only() {
        assert_eq!(
            translate_function_type(18, 1).unwrap(),
            (1, MS_MS1_spectrum)
        );
        assert_eq!(
            translate_function_type(16, 2).unwrap(),
            (2, MS_MSn_spectrum)
        );
        assert_eq!(translate_function_type(9, 1).unwrap(), (2, MS_SRM_spectrum));
        assert_eq!(
            translate_function_type(12, 3).unwrap(),
            (0, MS_EMR_spectrum)
        );
        assert_eq!(translate_function_type(1, 1).unwrap(), (1, MS_SIM_spectrum));
        assert_eq!(
            translate_function_type(11, 10).unwrap(),
            (2, MS_MSn_spectrum)
        );
        assert!(translate_function_type(19, 1).is_err());
        assert!(translate_function_type(2, 1).is_err());
    }
}
