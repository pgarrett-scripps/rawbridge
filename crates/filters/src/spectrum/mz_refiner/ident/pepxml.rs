// Ported from ProteoWizard pwiz/data/identdata/Serializer_pepXML.cpp (AnalysisSoftwareTranslator,
// Handler_pepXML, HandlerSearchSummary::translateSearchEngine and mass type checks,
// HandlerSearchResults, ModLessThan, PeptideLessThan, stripChargeFromConventionalSpectrumId,
// NativeIdTranslator) and IdentData.cpp (snapModificationsToUnimod's throw conditions)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! pepXML reader for the fields mzRefiner uses.

use super::super::peptide::residue_mono_mass;
use super::xml::{Event, Reader, attr};
use super::{
    IdentData, Modification, Peptide, SpectrumIdentificationItem, SpectrumIdentificationResult,
    pepxml_score_name_to_cvid,
};
use crate::error::{FilterError, Result};
use rawbridge_msdata::model::id::translate_scan_number_to_native_id;
use rawbridge_msdata::model::{
    CVID, CVID_Unknown, CVParam, LexicalCast, MS_Comet, MS_MS_GF_, MS_Mascot, MS_MyriMatch,
    MS_OMSSA, MS_Pepitome, MS_Percolator, MS_Phenyx, MS_ProteinLynx_Global_Server,
    MS_ProteinPilot_Software, MS_Proteios, MS_ProteoWizard_software, MS_SEQUEST,
    MS_Spectrum_Mill_for_MassHunter_Workstation, MS_TagRecon, MS_X_Tandem, MS_analysis_software,
    MS_custom_unreleased_software_tool, MS_greylag, MS_native_spectrum_identifier_format,
    MS_scan_number_only_nativeID_format, MS_scan_start_time, UO_second, UserParam, cv_is_a,
    cv_term_info, cvids,
};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

/// pwiz `chemistry::Proton`.
const PROTON: f64 = 1.00727646688;
/// Monoisotopic mass of pwiz `Formula("H1")` (`_nTerm`).
const N_TERM_MASS: f64 = 1.0078250321;
/// Monoisotopic mass of pwiz `Formula("O1H1")` (`_cTerm`), summed in parse order.
const C_TERM_MASS: f64 = 15.9949146221 + 1.0078250321;

/// pwiz `analysisSoftwareTranslationTable`.
const ANALYSIS_SOFTWARE_TABLE: &[(CVID, &str)] = &[
    (
        MS_ProteoWizard_software,
        "ProteoWizard software;ProteoWizard",
    ),
    (MS_SEQUEST, "Sequest"),
    (MS_Mascot, "Mascot"),
    (MS_OMSSA, "OMSSA"),
    (MS_Phenyx, "Phenyx"),
    (MS_greylag, "greylag"),
    (MS_ProteinPilot_Software, "ProteinPilot;Protein Pilot"),
    (
        MS_ProteinLynx_Global_Server,
        "ProteinLynx;Protein Lynx;PLGS",
    ),
    (MS_MyriMatch, "MyriMatch"),
    (MS_TagRecon, "TagRecon"),
    (MS_Pepitome, "Pepitome"),
    (
        MS_X_Tandem,
        "X! Tandem;X!Tandem;xtandem;X! Tandem (k-score)",
    ),
    (
        MS_Spectrum_Mill_for_MassHunter_Workstation,
        "Spectrum Mill;SpectrumMill",
    ),
    (MS_Proteios, "Proteios"),
    (MS_MS_GF_, "MS-GF+"),
    (MS_Comet, "Comet"),
    (MS_Percolator, "Percolator"),
];

/// pwiz `AnalysisSoftwareTranslator::translate(name)` (case-insensitive; later rows win).
fn software_name_to_cvid(name: &str) -> CVID {
    let mut result = CVID_Unknown;
    for &(cvid, names) in ANALYSIS_SOFTWARE_TABLE {
        if names
            .split(';')
            .any(|n| n.len() == name.len() && n.eq_ignore_ascii_case(name))
        {
            result = cvid;
        }
    }
    result
}

/// pwiz `AnalysisSoftwareTranslator::translate(cvid)`: the preferred name.
fn software_preferred_name(cvid: CVID) -> &'static str {
    ANALYSIS_SOFTWARE_TABLE
        .iter()
        .find(|(c, _)| *c == cvid)
        .map_or("", |(_, n)| n.split(';').next().unwrap_or(""))
}

/// (preferred name, softwareName cvParam) for a pepXML software name.
fn translate_software(name: &str) -> (String, CVParam) {
    let cvid = software_name_to_cvid(name);
    if cvid == CVID_Unknown {
        (
            name.to_string(),
            CVParam::with_value(MS_custom_unreleased_software_tool, name),
        )
    } else {
        (
            software_preferred_name(cvid).to_string(),
            CVParam::new(cvid),
        )
    }
}

/// pwiz `stripChargeFromConventionalSpectrumId`.
pub(crate) fn strip_charge_from_conventional_spectrum_id(id: &str) -> String {
    let Some(last_dot) = id.rfind('.') else {
        return id.to_string();
    };
    if id.len() >= 6 && id[..6].eq_ignore_ascii_case("Locus:") {
        return id[..last_dot].to_string();
    }
    let Some(next_to_last) = id[..last_dot].rfind('.') else {
        return id.to_string();
    };
    let Some(next_to_next) = id[..next_to_last].rfind('.') else {
        return id.to_string();
    };
    if id[next_to_next + 1..next_to_last] == id[next_to_last + 1..last_dot] {
        return id[..last_dot].to_string();
    }
    id.to_string()
}

/// One pwiz `NativeIdTranslator` entry: a nativeID format's `name=value` term
/// pattern (from the CV definition) as (name, value kind) pairs.
struct NativeIdPattern {
    terms: Vec<(String, bool)>, // (name, digits only)
    cvid: CVID,
}

/// pwiz `NativeIdTranslator`: patterns from every nativeID format whose CV
/// definition contains `xsd`, e.g. `controllerType=xsd:nonNegativeInteger ...`.
fn native_id_patterns() -> &'static [NativeIdPattern] {
    static P: OnceLock<Vec<NativeIdPattern>> = OnceLock::new();
    P.get_or_init(|| {
        let mut out = Vec::new();
        for &cvid in cvids() {
            if !cv_is_a(cvid, MS_native_spectrum_identifier_format) {
                continue;
            }
            let def = cv_term_info(cvid).def;
            if !def.to_ascii_lowercase().contains("xsd") {
                continue;
            }
            // regex ".*?(\S+=\S+( \S+=\S+)*)\.?" (full match): the first run of
            // space-separated name=value tokens that reaches the end (optional trailing '.')
            let def = def.strip_suffix('.').unwrap_or(def);
            let tokens: Vec<&str> = def.split(' ').collect();
            let mut start = tokens.len();
            while start > 0 && tokens[start - 1].contains('=') && !tokens[start - 1].is_empty() {
                start -= 1;
            }
            if start == tokens.len() {
                continue;
            }
            let mut terms = Vec::new();
            let mut ok = true;
            for t in &tokens[start..] {
                let t = t.trim_end_matches('.');
                let Some((name, value)) = t.split_once('=') else {
                    ok = false;
                    break;
                };
                let lv = value.to_ascii_lowercase();
                let digits = lv == "xsd:nonnegativeinteger"
                    || lv == "xsd:positiveinteger"
                    || lv == "xsd:long";
                let string = lv == "xsd:string" || lv == "xsd:idref";
                if !digits && !string {
                    ok = false;
                    break;
                }
                terms.push((name.to_string(), digits));
            }
            if ok {
                out.push(NativeIdPattern { terms, cvid });
            }
        }
        out
    })
}

/// pwiz `nativeIdStringToCVID` (`NativeIdTranslator::translate`).
fn native_id_format(id: &str) -> CVID {
    'pattern: for p in native_id_patterns() {
        let parts: Vec<&str> = id.split(' ').collect();
        if parts.len() != p.terms.len() {
            continue;
        }
        for (part, (name, digits)) in parts.iter().zip(&p.terms) {
            let Some(value) = part
                .strip_prefix(name.as_str())
                .and_then(|r| r.strip_prefix('='))
            else {
                continue 'pattern;
            };
            if value.is_empty() {
                continue 'pattern;
            }
            if *digits && !value.bytes().all(|b| b.is_ascii_digit()) {
                continue 'pattern;
            }
            if !*digits && value.bytes().any(|b| b.is_ascii_whitespace()) {
                continue 'pattern;
            }
        }
        return p.cvid;
    }
    CVID_Unknown
}

/// pwiz `ModLessThan`.
fn mod_cmp(l: &Modification, r: &Modification) -> Ordering {
    if l.location != r.location {
        return l.location.cmp(&r.location);
    }
    if l.avg_mass_delta != r.avg_mass_delta {
        return l
            .avg_mass_delta
            .partial_cmp(&r.avg_mass_delta)
            .unwrap_or(Ordering::Equal);
    }
    l.monoisotopic_mass_delta
        .partial_cmp(&r.monoisotopic_mass_delta)
        .unwrap_or(Ordering::Equal)
}

/// Key with pwiz `PeptideLessThan` equivalence: sequence and exact mod values.
/// Peptide sequence and (location, average delta bits, monoisotopic delta bits) per modification.
type PeptideKey = (String, Vec<(i32, u64, u64)>);

fn peptide_key(p: &Peptide) -> PeptideKey {
    (
        p.peptide_sequence.clone(),
        p.modification
            .iter()
            .map(|m| {
                (
                    m.location,
                    m.avg_mass_delta.to_bits(),
                    m.monoisotopic_mass_delta.to_bits(),
                )
            })
            .collect(),
    )
}

fn get_attr<T: LexicalCast>(attrs: &[(&str, String)], name: &str, target: &mut T) -> Result<()> {
    if let Some(v) = attr(attrs, name) {
        *target = T::lexical_cast(v)?;
    }
    Ok(())
}

/// Required numeric attribute: pwiz reads it into an uninitialised double,
/// so a missing value is undefined behaviour there; fail closed here.
fn required_f64(attrs: &[(&str, String)], name: &str, element: &str, display: &str) -> Result<f64> {
    match attr(attrs, name) {
        Some(v) => Ok(f64::lexical_cast(v)?),
        None => Err(FilterError::runtime(format!(
            "[mzRefiner] pepXML \"{display}\": <{element}> has no {name} attribute (pwiz reads an uninitialised value)"
        ))),
    }
}

/// pwiz `Ion::mz(neutralMass, charge)`.
fn ion_mz(neutral: f64, charge: i32) -> Result<f64> {
    if charge == 0 {
        return Err(FilterError::runtime(
            "[Ion::mz()] m/z with protonDelta=electronDelta is impossible",
        ));
    }
    Ok((neutral + PROTON * charge as f64) / charge as f64)
}

/// Reads a pepXML document.
pub(super) fn read(text: &str, display: &str) -> Result<IdentData> {
    let mut reader = Reader::new(text, display);
    let mut data = IdentData::default();
    // analysisSoftwareList names (AnalysisSoftware::name), parallel to data.analysis_software_names
    let mut software_names: Vec<String> = Vec::new();
    // the search engine CVID (softwareName.cvParamChild(MS_analysis_software)) once search_summary is read
    let mut search_engine: Option<CVID> = None;

    let mut results: Vec<SpectrumIdentificationResult> = Vec::new();
    let mut result_map: HashMap<String, usize> = HashMap::new();
    let mut current_sir: Option<usize> = None;
    // _sil->spectrumIdentificationResult: results in the order they got their first item
    let mut sil_order: Vec<usize> = Vec::new();
    // pwiz _sii template
    let mut template_charge = 0i32;
    let mut template_exp_mz = 0.0f64;
    let mut sii_count = 0usize;

    let mut peptides: BTreeMap<PeptideKey, Arc<Peptide>> = BTreeMap::new();
    // current peptide under construction (None after it was interned by the first search_score)
    let mut current_peptide: Option<Peptide> = None;
    let mut current_interned: Option<Arc<Peptide>> = None;
    let mut in_search_summary = false;
    let mut depth_in_query = 0usize;

    while let Some(event) = reader.next_event()? {
        match event {
            Event::Start { name, attrs } => {
                if depth_in_query > 0 {
                    depth_in_query += 1;
                }
                if name == "analysis_summary" && depth_in_query == 0 && !in_search_summary {
                    let analysis = attr(&attrs, "analysis").unwrap_or("");
                    let (preferred, param) = translate_software(analysis);
                    software_names.push(preferred);
                    data.analysis_software_names.push(vec![param]);
                } else if name == "search_summary" && depth_in_query == 0 {
                    in_search_summary = true;
                    let engine = attr(&attrs, "search_engine").unwrap_or("");
                    let idx = match software_names.iter().position(|n| n == engine) {
                        Some(i) => i,
                        None => {
                            let (preferred, param) = translate_software(engine);
                            software_names.push(preferred);
                            data.analysis_software_names.push(vec![param]);
                            software_names.len() - 1
                        }
                    };
                    let params = &data.analysis_software_names[idx];
                    search_engine = Some(
                        params
                            .iter()
                            .find(|p| cv_is_a(p.cvid, MS_analysis_software))
                            .map_or(CVID_Unknown, |p| p.cvid),
                    );
                    let pmt = attr(&attrs, "precursor_mass_type").unwrap_or("");
                    let lp = pmt.to_ascii_lowercase();
                    if !(lp.starts_with("mono") || lp.starts_with("av")) {
                        return Err(FilterError::runtime(format!(
                            "[HandlerSearchSummary] Invalid precursor_mass_type: {pmt}"
                        )));
                    }
                    let fmt = attr(&attrs, "fragment_mass_type").unwrap_or("");
                    let lf = fmt.to_ascii_lowercase();
                    if !(lf.starts_with("mono") || lf.starts_with("av")) {
                        return Err(FilterError::runtime(format!(
                            "[HandlerSearchSummary] Invalid fragment_mass_type: {fmt}"
                        )));
                    }
                } else if name == "spectrum_query" && depth_in_query == 0 && !in_search_summary {
                    depth_in_query = 1;
                    // Handler_pepXML: nativeID format from this query
                    let mut nid = attr(&attrs, "spectrumNativeID").unwrap_or("");
                    if nid.is_empty() {
                        nid = attr(&attrs, "native_id").unwrap_or("");
                        if nid.is_empty() {
                            nid = attr(&attrs, "spectrum").unwrap_or("");
                        }
                    }
                    let mut native_id_fmt = native_id_format(nid);
                    if native_id_fmt == CVID_Unknown {
                        native_id_fmt = MS_scan_number_only_nativeID_format;
                    }

                    // HandlerSearchResults "spectrum_query"
                    let spectrum = attr(&attrs, "spectrum").unwrap_or("").to_string();
                    let without_charge = strip_charge_from_conventional_spectrum_id(&spectrum);
                    let idx = match result_map.get(&without_charge) {
                        Some(&i) => i,
                        None => {
                            let mut native_id =
                                attr(&attrs, "spectrumNativeID").unwrap_or("").to_string();
                            if native_id.is_empty() {
                                native_id = attr(&attrs, "native_id").unwrap_or("").to_string();
                                if native_id.is_empty() {
                                    if native_id_fmt != MS_scan_number_only_nativeID_format {
                                        native_id = spectrum.clone();
                                    } else {
                                        let start_scan = attr(&attrs, "start_scan").unwrap_or("");
                                        native_id = translate_scan_number_to_native_id(
                                            native_id_fmt,
                                            start_scan,
                                        );
                                        if native_id.is_empty() {
                                            native_id = format!("scan={start_scan}");
                                        }
                                    }
                                }
                            }
                            let mut sir = SpectrumIdentificationResult {
                                spectrum_id: native_id,
                                ..Default::default()
                            };
                            // retention_time_sec: pwiz reads it into an uninitialised
                            // double; a missing attribute is treated as absent here.
                            if let Some(rt) = attr(&attrs, "retention_time_sec") {
                                let rt = f64::lexical_cast(rt)?;
                                if rt > 0.0 {
                                    sir.cv_params.push(CVParam::with_units(
                                        MS_scan_start_time,
                                        rt,
                                        UO_second,
                                    ));
                                }
                            }
                            results.push(sir);
                            result_map.insert(without_charge, results.len() - 1);
                            results.len() - 1
                        }
                    };
                    current_sir = Some(idx);
                    let precursor_neutral_mass =
                        required_f64(&attrs, "precursor_neutral_mass", "spectrum_query", display)?;
                    get_attr(&attrs, "assumed_charge", &mut template_charge)?;
                    template_exp_mz = ion_mz(precursor_neutral_mass, template_charge)?;
                } else if depth_in_query > 0 {
                    let Some(sir_idx) = current_sir else {
                        continue;
                    };
                    match name {
                        "search_result" => {
                            for (n, v) in &attrs {
                                results[sir_idx].user_params.push(UserParam::new(
                                    *n,
                                    v.clone(),
                                    "",
                                    CVID_Unknown,
                                ));
                            }
                        }
                        "search_hit" => {
                            let mut sii = SpectrumIdentificationItem {
                                charge_state: template_charge,
                                experimental_mass_to_charge: template_exp_mz,
                                ..Default::default()
                            };
                            sii_count += 1;
                            sii.id = format!("SII_{sii_count}");
                            get_attr(&attrs, "hit_rank", &mut sii.rank)?;
                            get_attr(
                                &attrs,
                                "calc_neutral_pep_mass",
                                &mut sii.calculated_mass_to_charge,
                            )?;
                            sii.calculated_mass_to_charge =
                                ion_mz(sii.calculated_mass_to_charge, sii.charge_state)?;
                            // num_matched_ions / tot_num_ions become cvParams mzRefiner never reads
                            if let Some(m) =
                                attr(&attrs, "num_matched_ions").filter(|m| !m.is_empty())
                                && let Some(t) =
                                    attr(&attrs, "tot_num_ions").filter(|t| !t.is_empty())
                            {
                                i32::lexical_cast(t)?;
                                i32::lexical_cast(m)?;
                            }
                            if results[sir_idx].items.is_empty() {
                                sil_order.push(sir_idx);
                            }
                            results[sir_idx].items.push(sii);
                            current_peptide = Some(Peptide {
                                peptide_sequence: attr(&attrs, "peptide").unwrap_or("").to_string(),
                                ..Peptide::default()
                            });
                            current_interned = None;
                        }
                        "modification_info" => {
                            let Some(p) = current_peptide.as_mut() else {
                                continue;
                            };
                            // pwiz reads these into uninitialised doubles; missing means no terminal mod here
                            let mut n_term = 0.0f64;
                            let mut c_term = 0.0f64;
                            get_attr(&attrs, "mod_nterm_mass", &mut n_term)?;
                            get_attr(&attrs, "mod_cterm_mass", &mut c_term)?;
                            if n_term > 0.0 {
                                let d = n_term - N_TERM_MASS;
                                p.modification.push(Modification {
                                    location: 0,
                                    residues: Vec::new(),
                                    avg_mass_delta: d,
                                    monoisotopic_mass_delta: d,
                                });
                            }
                            if c_term > 0.0 {
                                let d = c_term - C_TERM_MASS;
                                let location = p.peptide_sequence.len() as i32 + 1;
                                p.modification.push(Modification {
                                    location,
                                    residues: Vec::new(),
                                    avg_mass_delta: d,
                                    monoisotopic_mass_delta: d,
                                });
                            }
                        }
                        "mod_aminoacid_mass" => {
                            let Some(p) = current_peptide.as_mut() else {
                                continue;
                            };
                            let mut location = 0i32;
                            get_attr(&attrs, "position", &mut location)?;
                            let Some(&residue) = usize::try_from(location - 1)
                                .ok()
                                .and_then(|i| p.peptide_sequence.as_bytes().get(i))
                            else {
                                return Err(FilterError::runtime(format!(
                                    "[mzRefiner] pepXML \"{display}\": mod_aminoacid_mass position {location} is outside peptide {}",
                                    p.peptide_sequence
                                )));
                            };
                            let mass = required_f64(&attrs, "mass", "mod_aminoacid_mass", display)?;
                            let d = mass - residue_mono_mass(residue)?;
                            p.modification.push(Modification {
                                location,
                                residues: vec![residue],
                                avg_mass_delta: d,
                                monoisotopic_mass_delta: d,
                            });
                        }
                        "search_score" => {
                            if current_interned.is_none() {
                                let Some(mut p) = current_peptide.take() else {
                                    continue;
                                };
                                // sort(modification, ModLessThan()): std::sort; equal
                                // elements are identical, so a stable sort gives the same list
                                p.modification.sort_by(mod_cmp);
                                let key = peptide_key(&p);
                                let next_id = peptides.len() + 1;
                                let interned = peptides
                                    .entry(key)
                                    .or_insert_with(|| {
                                        p.id = format!("PEP_{next_id}");
                                        Arc::new(p)
                                    })
                                    .clone();
                                current_interned = Some(interned);
                            }
                            let Some(engine) = search_engine else {
                                return Err(FilterError::runtime(format!(
                                    "[mzRefiner] pepXML \"{display}\": search_score before any search_summary (pwiz dereferences a null search engine)"
                                )));
                            };
                            let sii = results[sir_idx]
                                .items
                                .last_mut()
                                .ok_or_else(|| {
                                    FilterError::runtime(format!(
                                        "[mzRefiner] pepXML \"{display}\": search_score outside a search_hit"
                                    ))
                                })?;
                            sii.peptide = current_interned.clone();
                            let score_name = attr(&attrs, "name").unwrap_or("").to_string();
                            let value = attr(&attrs, "value").unwrap_or("").to_string();
                            let controlled = pepxml_score_name_to_cvid(engine, &score_name);
                            if controlled == CVID_Unknown {
                                sii.user_params.push(UserParam::new(
                                    score_name,
                                    value,
                                    "xsd:float",
                                    CVID_Unknown,
                                ));
                            } else {
                                let mut p = CVParam::new(controlled);
                                p.value = value;
                                sii.cv_params.push(p);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::End { name } => {
                if depth_in_query > 0 {
                    depth_in_query -= 1;
                    if depth_in_query == 0 {
                        current_sir = None;
                    }
                } else if name == "search_summary" {
                    in_search_summary = false;
                }
            }
            Event::Text(_) => {}
        }
    }

    // "only add the SpectrumIdentificationResult if there is at least one SpectrumIdentificationItem"
    let mut slots: Vec<Option<SpectrumIdentificationResult>> =
        results.into_iter().map(Some).collect();
    let results: Vec<SpectrumIdentificationResult> = sil_order
        .into_iter()
        .filter_map(|i| slots[i].take())
        .collect();

    // snapModificationsToUnimod: throws for an item without a peptide, and for
    // a non-terminal modification without residues (never produced above).
    for r in &results {
        for sii in &r.items {
            if sii.peptide.is_none() {
                return Err(FilterError::runtime(format!(
                    "[identdata::snapModificationsToUnimod] NULL PeptidePtr in {}",
                    sii.id
                )));
            }
        }
    }
    data.spectrum_identification_lists.push(results);
    Ok(data)
}
