// Ported from ProteoWizard pwiz/data/identdata/IO.cpp (HandlerIdentData version detection,
// HandlerCVParam, HandlerUserParam, HandlerAnalysisSoftware/SoftwareName, HandlerPeptide,
// HandlerModification, HandlerSpectrumIdentificationList/Result/Item) and References.cpp
// (peptide_ref resolution) at ed8dc8a (Apache-2.0). See NOTICE.

//! mzIdentML 1.0/1.1 reader for the fields mzRefiner uses. Everything else
//! in the document is skipped.

use super::SpectrumIdentificationResult;
use super::xml::{Event, Reader, attr};
use super::{IdentData, Modification, Peptide, SpectrumIdentificationItem};
use crate::error::{FilterError, Result};
use rawbridge_msdata::model::{CVParam, LexicalCast, UserParam, cv_term_info_by_id};
use std::collections::HashMap;
use std::sync::Arc;

/// pwiz `getAttribute(attributes, name, T&)`: lexical_cast of the value if present.
fn get_attr<T: LexicalCast>(attrs: &[(&str, String)], name: &str, target: &mut T) -> Result<()> {
    if let Some(v) = attr(attrs, name) {
        *target = T::lexical_cast(v)?;
    }
    Ok(())
}

/// pwiz `HandlerCVParam::startElement`.
pub(super) fn read_cv_param(attrs: &[(&str, String)]) -> Result<CVParam> {
    let mut p = CVParam::default();
    if let Some(acc) = attr(attrs, "accession").filter(|a| !a.is_empty()) {
        p.cvid = cv_term_info_by_id(acc)
            .map_err(|e| FilterError::runtime(e.to_string()))?
            .cvid;
    }
    if let Some(v) = attr(attrs, "value") {
        p.value = v.to_string();
    }
    if let Some(u) = attr(attrs, "unitAccession").filter(|a| !a.is_empty()) {
        p.units = cv_term_info_by_id(u)
            .map_err(|e| FilterError::runtime(e.to_string()))?
            .cvid;
    }
    Ok(p)
}

/// pwiz `HandlerUserParam::startElement`.
pub(super) fn read_user_param(attrs: &[(&str, String)]) -> Result<UserParam> {
    let mut p = UserParam::named(attr(attrs, "name").unwrap_or(""));
    if let Some(v) = attr(attrs, "value") {
        p.value = v.to_string();
    }
    if let Some(t) = attr(attrs, "type") {
        p.type_ = t.to_string();
    }
    if let Some(u) = attr(attrs, "unitAccession").filter(|a| !a.is_empty()) {
        p.units = cv_term_info_by_id(u)
            .map_err(|e| FilterError::runtime(e.to_string()))?
            .cvid;
    }
    Ok(p)
}

/// Item whose `peptide_ref` is resolved after the whole document is read
/// (pwiz resolves through its SequenceIndex, or References::resolve).
struct PendingItem {
    list: usize,
    result: usize,
    item: usize,
    peptide_ref: String,
}

/// Reads an mzIdentML document.
pub(super) fn read(text: &str, display: &str) -> Result<IdentData> {
    let mut reader = Reader::new(text, display);
    let mut data = IdentData::default();
    let mut v1_0 = false;
    let mut stack: Vec<&str> = Vec::new();

    let mut peptides: HashMap<String, Peptide> = HashMap::new();
    let mut current_peptide: Option<Peptide> = None;
    let mut in_peptide_sequence = false;
    let mut pending: Vec<PendingItem> = Vec::new();

    while let Some(event) = reader.next_event()? {
        match event {
            Event::Start { name, attrs } => {
                let parent = stack.last().copied().unwrap_or("");
                if name.eq_ignore_ascii_case("MzIdentML") && stack.is_empty() {
                    // version: from the xsd name in xsi:schemaLocation, else the version attribute
                    let version = match attr(&attrs, "xsi:schemaLocation") {
                        Some(loc) => {
                            let loc = match loc.find(' ') {
                                Some(p) => &loc[p + 1..],
                                None => loc,
                            };
                            let file = loc.rsplit(['/', '\\']).next().unwrap_or(loc);
                            if file.len() >= 13 {
                                file.get(9..file.len() - 4).unwrap_or("").to_string()
                            } else {
                                String::new()
                            }
                        }
                        None => attr(&attrs, "version").unwrap_or("").to_string(),
                    };
                    v1_0 = version.starts_with("1.0.0");
                } else if name == "AnalysisSoftware" && parent == "AnalysisSoftwareList" {
                    data.analysis_software_names.push(Vec::new());
                } else if name == "cvParam" && parent == "SoftwareName" {
                    if let Some(sw) = data.analysis_software_names.last_mut() {
                        sw.push(read_cv_param(&attrs)?);
                    }
                } else if name == "Peptide" && parent == "SequenceCollection" {
                    current_peptide = Some(Peptide {
                        id: attr(&attrs, "id").unwrap_or("").to_string(),
                        ..Peptide::default()
                    });
                } else if parent == "Peptide" && current_peptide.is_some() {
                    let seq_element = if v1_0 {
                        "peptideSequence"
                    } else {
                        "PeptideSequence"
                    };
                    if name == seq_element {
                        in_peptide_sequence = true;
                    } else if name == "Modification" {
                        let mut m = Modification::default();
                        if let Some(r) = attr(&attrs, "residues") {
                            // parseDelimitedListString: space-delimited single characters
                            m.residues = r.split(' ').filter_map(|t| t.bytes().next()).collect();
                        }
                        get_attr(&attrs, "location", &mut m.location)?;
                        get_attr(&attrs, "avgMassDelta", &mut m.avg_mass_delta)?;
                        get_attr(
                            &attrs,
                            "monoisotopicMassDelta",
                            &mut m.monoisotopic_mass_delta,
                        )?;
                        if let Some(p) = current_peptide.as_mut() {
                            p.modification.push(m);
                        }
                    }
                } else if name == "SpectrumIdentificationList" && parent == "AnalysisData" {
                    data.spectrum_identification_lists.push(Vec::new());
                } else if name == "SpectrumIdentificationResult"
                    && parent == "SpectrumIdentificationList"
                {
                    let sir = SpectrumIdentificationResult {
                        spectrum_id: attr(&attrs, "spectrumID").unwrap_or("").to_string(),
                        ..Default::default()
                    };
                    if let Some(list) = data.spectrum_identification_lists.last_mut() {
                        list.push(sir);
                    }
                } else if name == "SpectrumIdentificationItem"
                    && parent == "SpectrumIdentificationResult"
                {
                    let mut sii = SpectrumIdentificationItem {
                        id: attr(&attrs, "id").unwrap_or("").to_string(),
                        ..Default::default()
                    };
                    get_attr(&attrs, "chargeState", &mut sii.charge_state)?;
                    get_attr(
                        &attrs,
                        "experimentalMassToCharge",
                        &mut sii.experimental_mass_to_charge,
                    )?;
                    get_attr(
                        &attrs,
                        "calculatedMassToCharge",
                        &mut sii.calculated_mass_to_charge,
                    )?;
                    get_attr(&attrs, "rank", &mut sii.rank)?;
                    let pep_ref_name = if v1_0 { "Peptide_ref" } else { "peptide_ref" };
                    let peptide_ref = attr(&attrs, pep_ref_name).unwrap_or("").to_string();
                    let li = data.spectrum_identification_lists.len().wrapping_sub(1);
                    if let Some(list) = data.spectrum_identification_lists.last_mut()
                        && let ri = list.len().wrapping_sub(1)
                        && let Some(sir) = list.last_mut()
                    {
                        if !peptide_ref.is_empty() {
                            pending.push(PendingItem {
                                list: li,
                                result: ri,
                                item: sir.items.len(),
                                peptide_ref,
                            });
                        }
                        sir.items.push(sii);
                    }
                } else if (name == "cvParam" || name == "userParam")
                    && (parent == "SpectrumIdentificationResult"
                        || parent == "SpectrumIdentificationItem")
                {
                    let in_item = parent == "SpectrumIdentificationItem";
                    if let Some(sir) = data
                        .spectrum_identification_lists
                        .last_mut()
                        .and_then(|l| l.last_mut())
                    {
                        if in_item {
                            if let Some(sii) = sir.items.last_mut() {
                                if name == "cvParam" {
                                    sii.cv_params.push(read_cv_param(&attrs)?);
                                } else {
                                    sii.user_params.push(read_user_param(&attrs)?);
                                }
                            }
                        } else if name == "cvParam" {
                            sir.cv_params.push(read_cv_param(&attrs)?);
                        } else {
                            sir.user_params.push(read_user_param(&attrs)?);
                        }
                    }
                }
                stack.push(name);
            }
            Event::End { name } => {
                if stack.pop() != Some(name) {
                    return Err(FilterError::runtime(format!(
                        "[mzRefiner] malformed XML in \"{display}\": unexpected end tag </{name}>"
                    )));
                }
                if name == "Peptide" && stack.last() == Some(&"SequenceCollection") {
                    if let Some(p) = current_peptide.take() {
                        peptides.insert(p.id.clone(), p);
                    }
                    in_peptide_sequence = false;
                } else if name == "PeptideSequence" || name == "peptideSequence" {
                    in_peptide_sequence = false;
                }
            }
            Event::Text(t) => {
                if in_peptide_sequence && !t.trim().is_empty() {
                    // HandlerPeptide: autoUnescapeCharacters = false
                    if let Some(p) = current_peptide.as_mut() {
                        p.peptide_sequence = t.to_string();
                    }
                }
            }
        }
    }
    if !stack.is_empty() {
        return Err(FilterError::runtime(format!(
            "[mzRefiner] malformed XML in \"{display}\": unclosed element <{}>",
            stack.last().copied().unwrap_or("")
        )));
    }

    // resolve peptide_ref (an unresolved reference leaves a peptide with only an id)
    let peptides: HashMap<String, Arc<Peptide>> = peptides
        .into_iter()
        .map(|(k, v)| (k, Arc::new(v)))
        .collect();
    for p in pending {
        let pep = peptides.get(&p.peptide_ref).cloned().unwrap_or_else(|| {
            Arc::new(Peptide {
                id: p.peptide_ref.clone(),
                ..Peptide::default()
            })
        });
        data.spectrum_identification_lists[p.list][p.result].items[p.item].peptide = Some(pep);
    }
    Ok(data)
}
