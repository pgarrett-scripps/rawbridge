// Ported from ProteoWizard pwiz/data/identdata/IdentData.hpp (subset), IdentDataFile.cpp,
// DefaultReaderList.cpp (Reader_mzid, Reader_pepXML, fillInCommonMetadata) and
// Serializer_pepXML.cpp (ScoreTranslator, pepXMLScoreNameToCVID) at ed8dc8a (Apache-2.0).
// See NOTICE.

//! The part of pwiz `IdentDataFile` that mzRefiner reads: analysis software
//! names and the spectrum identification lists (results, items, peptides with
//! modifications), from mzIdentML or pepXML.

mod mzid;
mod pepxml;
pub(crate) mod xml;

#[cfg(test)]
pub(crate) use pepxml::strip_charge_from_conventional_spectrum_id as pepxml_strip_charge;

use crate::error::{FilterError, Result};
use rawbridge_msdata::model::{
    CVID, CVID_Unknown, CVParam, MS_Comet, MS_Comet_deltacn, MS_Comet_deltacnstar,
    MS_Comet_expectation_value, MS_Comet_sprank, MS_Comet_spscore, MS_Comet_xcorr, MS_MS_GF,
    MS_MS_GF_, MS_MS_GF_DeNovoScore, MS_MS_GF_EValue, MS_MS_GF_Energy, MS_MS_GF_PEP,
    MS_MS_GF_PepQValue, MS_MS_GF_QValue, MS_MS_GF_RawScore, MS_MS_GF_SpecEValue, MS_Mascot,
    MS_Mascot_expectation_value, MS_Mascot_homology_threshold, MS_Mascot_identity_threshold,
    MS_Mascot_score, MS_MyriMatch, MS_MyriMatch_MVH, MS_MyriMatch_mzFidelity, MS_OMSSA,
    MS_OMSSA_evalue, MS_OMSSA_pvalue, MS_Pepitome, MS_Percolator, MS_Phenyx, MS_Phenyx_PepPvalue,
    MS_Phenyx_Pepzscore, MS_SEQUEST, MS_SEQUEST_deltacn, MS_SEQUEST_xcorr, MS_TagRecon,
    MS_X_Tandem, MS_X_Tandem_expect, MS_X_Tandem_hyperscore, MS_percolator_PEP,
    MS_percolator_Q_value, MS_percolator_score, MS_pwiz, UserParam,
};
use std::path::Path;
use std::sync::Arc;

/// pwiz `Modification` (subset).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Modification {
    pub location: i32,
    pub residues: Vec<u8>,
    pub avg_mass_delta: f64,
    pub monoisotopic_mass_delta: f64,
}

/// pwiz `Peptide` (subset).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Peptide {
    pub id: String,
    pub peptide_sequence: String,
    pub modification: Vec<Modification>,
}

/// pwiz `SpectrumIdentificationItem` (subset).
#[derive(Clone, Debug, Default)]
pub(crate) struct SpectrumIdentificationItem {
    pub id: String,
    pub charge_state: i32,
    pub experimental_mass_to_charge: f64,
    pub calculated_mass_to_charge: f64,
    pub rank: i32,
    /// pwiz `peptidePtr` (null when the item names no peptide).
    pub peptide: Option<Arc<Peptide>>,
    pub cv_params: Vec<CVParam>,
    pub user_params: Vec<UserParam>,
}

/// pwiz `SpectrumIdentificationResult` (subset).
#[derive(Clone, Debug, Default)]
pub(crate) struct SpectrumIdentificationResult {
    pub spectrum_id: String,
    pub cv_params: Vec<CVParam>,
    pub user_params: Vec<UserParam>,
    pub items: Vec<SpectrumIdentificationItem>,
}

impl SpectrumIdentificationResult {
    /// pwiz `ParamContainer::cvParam(cvid)` (empty param if absent).
    pub(crate) fn cv_param(&self, cvid: CVID) -> CVParam {
        self.cv_params
            .iter()
            .find(|p| p.cvid == cvid)
            .cloned()
            .unwrap_or_default()
    }
}

/// pwiz `IdentData` (subset).
#[derive(Clone, Debug, Default)]
pub(crate) struct IdentData {
    /// For each `analysisSoftwareList` entry, its `softwareName.cvParams`.
    pub analysis_software_names: Vec<Vec<CVParam>>,
    /// `dataCollection.analysisData.spectrumIdentificationList`, each a list of results.
    pub spectrum_identification_lists: Vec<Vec<SpectrumIdentificationResult>>,
}

/// Identification file formats pwiz's default reader list can read for mzRefiner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    MzIdentML,
    PepXml,
}

/// pwiz `IdentDataFile(filename)`: identifies the format from the first 512
/// bytes and reads the file. `display` is the path as pwiz spells it (for
/// messages).
pub(crate) fn read_ident_data_file(path: &Path, display: &str) -> Result<IdentData> {
    // pwiz read_file_header
    if display.is_empty() || !path.exists() {
        return Err(FilterError::runtime(format!(
            "[read_file_header()] Unable to open file {display} (file does not exist)"
        )));
    }
    if path.is_dir() {
        return Err(FilterError::runtime(
            "[IdentDataFile::readFile()] Unsupported file format.",
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| {
        FilterError::runtime(format!(
            "[read_file_header()] Unable to open file {display} ({e})"
        ))
    })?;
    if bytes.starts_with(&[0x1f, 0x8b]) {
        // pwiz reads gzip transparently (random_access_compressed_ifstream)
        return Err(FilterError::runtime(format!(
            "[mzRefiner] gzip-compressed identification file \"{display}\" is not supported; decompress it first"
        )));
    }
    let head = &bytes[..bytes.len().min(512)];
    let format = match xml::xml_root_element(head) {
        Some(root) if root.eq_ignore_ascii_case("MzIdentML") => Format::MzIdentML,
        Some(root) if root == "msms_pipeline_analysis" => Format::PepXml,
        Some(root) if root == "protein_summary" => {
            return Err(FilterError::runtime(format!(
                "[mzRefiner] protXML identification file \"{display}\" is not supported"
            )));
        }
        _ => {
            return Err(FilterError::runtime(
                "[IdentDataFile::readFile()] Unsupported file format.",
            ));
        }
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut data = match format {
        Format::MzIdentML => mzid::read(&text, display)?,
        Format::PepXml => pepxml::read(&text, display)?,
    };
    // fillInCommonMetadata: getPwizSoftware appends a ProteoWizard software
    // entry unless one with the same version is present.
    data.analysis_software_names
        .push(vec![CVParam::new(MS_pwiz)]);
    Ok(data)
}

/// pwiz Serializer_pepXML `scoreTranslationTable`.
const SCORE_TRANSLATION_TABLE: &[(CVID, CVID, &str)] = &[
    (MS_SEQUEST, MS_SEQUEST_xcorr, "xcorr"),
    (MS_SEQUEST, MS_SEQUEST_deltacn, "deltacn;deltcn"),
    (MS_Mascot, MS_Mascot_score, "ionscore;score"),
    (MS_Mascot, MS_Mascot_identity_threshold, "identityscore"),
    (MS_Mascot, MS_Mascot_homology_threshold, "homologyscore"),
    (MS_Mascot, MS_Mascot_expectation_value, "expect"),
    (MS_OMSSA, MS_OMSSA_pvalue, "pvalue"),
    (MS_OMSSA, MS_OMSSA_evalue, "expect"),
    (MS_Phenyx, MS_Phenyx_Pepzscore, "zscore"),
    (MS_Phenyx, MS_Phenyx_PepPvalue, "zvalue"),
    (MS_MyriMatch, MS_MyriMatch_MVH, "mvh"),
    (MS_TagRecon, MS_MyriMatch_MVH, "mvh"),
    (MS_Pepitome, MS_MyriMatch_MVH, "mvh"),
    (MS_MyriMatch, MS_MyriMatch_mzFidelity, "mzFidelity"),
    (MS_TagRecon, MS_MyriMatch_mzFidelity, "mzFidelity"),
    (MS_Pepitome, MS_MyriMatch_mzFidelity, "mzFidelity"),
    (MS_X_Tandem, MS_X_Tandem_hyperscore, "hyperscore"),
    (MS_X_Tandem, MS_X_Tandem_expect, "expect"),
    (MS_MS_GF, MS_MS_GF_RawScore, "raw"),
    (MS_MS_GF, MS_MS_GF_DeNovoScore, "denovo"),
    (MS_MS_GF, MS_MS_GF_Energy, "energy"),
    (MS_MS_GF, MS_MS_GF_EValue, "EValue"),
    (MS_MS_GF, MS_MS_GF_QValue, "QValue"),
    (MS_MS_GF, MS_MS_GF_SpecEValue, "SpecEValue"),
    (MS_MS_GF, MS_MS_GF_PepQValue, "PepQValue"),
    (MS_MS_GF, MS_MS_GF_PEP, "PEP"),
    (MS_MS_GF_, MS_MS_GF_RawScore, "raw"),
    (MS_MS_GF_, MS_MS_GF_DeNovoScore, "denovo"),
    (MS_MS_GF_, MS_MS_GF_Energy, "energy"),
    (MS_MS_GF_, MS_MS_GF_EValue, "EValue"),
    (MS_MS_GF_, MS_MS_GF_QValue, "QValue"),
    (MS_MS_GF_, MS_MS_GF_SpecEValue, "SpecEValue"),
    (MS_MS_GF_, MS_MS_GF_PepQValue, "PepQValue"),
    (MS_MS_GF_, MS_MS_GF_PEP, "PEP"),
    (MS_Comet, MS_Comet_xcorr, "xcorr"),
    (MS_Comet, MS_Comet_deltacn, "deltacn"),
    (MS_Comet, MS_Comet_deltacnstar, "deltacnstar"),
    (MS_Comet, MS_Comet_sprank, "sprank"),
    (MS_Comet, MS_Comet_spscore, "spscore"),
    (MS_Comet, MS_Comet_expectation_value, "expect"),
    (MS_Percolator, MS_percolator_score, "percolator_score"),
    (
        MS_Percolator,
        MS_percolator_Q_value,
        "qvalue;percolator_qvalue",
    ),
    (MS_Percolator, MS_percolator_PEP, "PEP;percolator_PEP"),
];

/// pwiz `pepXMLScoreNameToCVID(softwareCVID, scoreName)`: case-insensitive
/// lookup in the score translation table; later table rows win for a repeated
/// (software, name) pair, as in pwiz's map assignment.
pub(crate) fn pepxml_score_name_to_cvid(software: CVID, score_name: &str) -> CVID {
    let mut result = CVID_Unknown;
    for &(sw, score, names) in SCORE_TRANSLATION_TABLE {
        if sw != software {
            continue;
        }
        if names
            .split(';')
            .any(|n| n.len() == score_name.len() && n.eq_ignore_ascii_case(score_name))
        {
            result = score;
        }
    }
    result
}
