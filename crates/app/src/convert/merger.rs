// Ported from ProteoWizard pwiz/data/msdata/MSDataMerger.cpp, the metadata parts of
// pwiz/data/msdata/Diff.cpp and pwiz/data/common/diff_std.cpp, pwiz/utility/misc/String.hpp
// (longestCommonPrefix) and pwiz/utility/misc/DateTime.hpp (xml datetime) at ed8dc8a
// (Apache-2.0). See NOTICE.

//! `MSDataMerger`: several runs combined into one `MSData` for `--merge`.
//!
//! As in pwiz, only the spectrum list is merged; the merged run has no chromatogram list,
//! no default instrument configuration and no default source file.

use rawbridge_msdata::model::{
    CV, CVParam, Component, Contact, DataProcessing, DataProcessingPtr, InstrumentConfiguration,
    MSData, ParamContainer, ProcessingMethod, Referents, Resolve, Result, Sample, Software,
    SourceFile, SourceFilePtr, SpectrumIdentity, SpectrumList, SpectrumListBase, SpectrumListPtr,
    SpectrumPtr,
};
use std::collections::HashMap;
use std::sync::Arc;

/// `!Diff<ParamContainer>(a, b)`: rawbridge_msdata::model's `ParamContainer` equality is pwiz's diff
/// (set comparison, 1e-6 numeric tolerance, deep param groups).
fn pc_same(a: &ParamContainer, b: &ParamContainer) -> bool {
    a == b
}

fn cv_same(a: &CV, b: &CV) -> bool {
    a.uri == b.uri && a.id == b.id && a.full_name == b.full_name && a.version == b.version
}

/// `!Diff<CVParam>(a, b)`, through single-element containers.
fn cv_param_same(a: &CVParam, b: &CVParam) -> bool {
    let wrap = |p: &CVParam| ParamContainer {
        cv_params: vec![p.clone()],
        ..ParamContainer::default()
    };
    wrap(a) == wrap(b)
}

fn contact_same(a: &Contact, b: &Contact) -> bool {
    pc_same(&a.params, &b.params)
}

fn sample_same(a: &Sample, b: &Sample) -> bool {
    pc_same(&a.params, &b.params) && a.id == b.id && a.name == b.name
}

fn software_same(a: &Software, b: &Software) -> bool {
    pc_same(&a.params, &b.params) && a.id == b.id && a.version == b.version
}

/// pwiz `ptr_diff`: a missing pointer compares as a default-constructed object.
fn software_ptr_same(a: Option<&Arc<Software>>, b: Option<&Arc<Software>>) -> bool {
    match (a, b) {
        (None, None) => true,
        _ => {
            let empty = Software::new("");
            software_same(
                a.map(|x| &**x).unwrap_or(&empty),
                b.map(|x| &**x).unwrap_or(&empty),
            )
        }
    }
}

fn component_same(a: &Component, b: &Component) -> bool {
    pc_same(&a.params, &b.params) && a.order == b.order && a.type_ == b.type_
}

/// pwiz `vector_diff_diff` / `vector_diff_deep` emptiness (set comparison).
fn sets_same<T>(x: &[T], y: &[T], same: impl Fn(&T, &T) -> bool) -> bool {
    x.iter().all(|i| y.iter().any(|j| same(i, j))) && y.iter().all(|j| x.iter().any(|i| same(j, i)))
}

fn instrument_configuration_same(a: &InstrumentConfiguration, b: &InstrumentConfiguration) -> bool {
    a.id == b.id
        && sets_same(&a.component_list.0, &b.component_list.0, component_same)
        && software_ptr_same(a.software_ptr.as_ref(), b.software_ptr.as_ref())
        && pc_same(&a.params, &b.params)
}

fn processing_method_same(a: &ProcessingMethod, b: &ProcessingMethod) -> bool {
    pc_same(&a.params, &b.params)
        && a.order == b.order
        && software_ptr_same(a.software_ptr.as_ref(), b.software_ptr.as_ref())
}

fn data_processing_same(a: &DataProcessing, b: &DataProcessing) -> bool {
    a.id == b.id
        && sets_same(
            &a.processing_methods,
            &b.processing_methods,
            processing_method_same,
        )
}

/// `b_a` of a set diff: elements of `b` with no same element in `a`.
fn b_minus_a<T: Clone>(a: &[T], b: &[T], same: impl Fn(&T, &T) -> bool) -> Vec<T> {
    b.iter()
        .filter(|j| !a.iter().any(|i| same(i, j)))
        .cloned()
        .collect()
}

/// `mergeParamContainers(target, source)`: append what `source` has and `target` lacks.
fn merge_param_containers(target: &mut ParamContainer, source: &ParamContainer) {
    let cv = b_minus_a(&target.cv_params, &source.cv_params, cv_param_same);
    let user = b_minus_a(&target.user_params, &source.user_params, |x, y| x == y);
    let groups = b_minus_a(
        &target.param_group_ptrs,
        &source.param_group_ptrs,
        |x, y| x == y,
    );
    target.cv_params.extend(cv);
    target.user_params.extend(user);
    target.param_group_ptrs.extend(groups);
}

/// `pwiz::util::longestCommonPrefix`, including its quirk: a later string that is a strict
/// prefix of the running result does not shorten it. pwiz compares bytes; a cut inside a
/// UTF-8 sequence is moved back to the previous character boundary (DIFFERENCES.md).
pub fn longest_common_prefix(strings: &[&str]) -> String {
    let Some((first, rest)) = strings.split_first() else {
        return String::new();
    };
    let mut result: Vec<u8> = first.as_bytes().to_vec();
    for target in rest {
        if result.is_empty() {
            return String::new();
        }
        let t = target.as_bytes();
        if let Some(j) = (0..t.len().min(result.len())).find(|&j| t[j] != result[j]) {
            result.truncate(j);
        }
    }
    let mut end = result.len();
    while std::str::from_utf8(&result[..end]).is_err() {
        end -= 1;
    }
    String::from_utf8(result[..end].to_vec()).expect("checked boundary")
}

/// `decode_xml_datetime` for the forms the clone accepts: `YYYY-MM-DDTHH:MM:SS` optionally
/// followed by fractional seconds and/or `Z`. Returns a sortable key (the normalized text).
fn decode_xml_datetime(t: &str) -> Option<String> {
    let b = t.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    let ok = digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && b[10] == b'T'
        && digits(11..13)
        && b[13] == b':'
        && digits(14..16)
        && b[16] == b':'
        && digits(17..19);
    if !ok {
        return None;
    }
    let mut rest = &t[19..];
    if let Some(frac) = rest.strip_prefix('.') {
        let n = frac.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        rest = &frac[n..];
    }
    if !(rest.is_empty() || rest == "Z") {
        return None;
    }
    Some(t[..19].to_string())
}

struct IndexEntry {
    identity: SpectrumIdentity,
    list: SpectrumListPtr,
    source_file_ptr: Option<SourceFilePtr>,
    original_index: usize,
}

/// pwiz `SpectrumListMerger` (anonymous class in MSDataMerger.cpp).
pub struct SpectrumListMerger {
    base: SpectrumListBase,
    referents: Referents,
    index: Vec<IndexEntry>,
    id_to_indexes: HashMap<String, Vec<usize>>,
}

impl SpectrumListMerger {
    fn new(referents: Referents, inputs: &[MSData]) -> Result<Self> {
        let mut index: Vec<IndexEntry> = Vec::new();
        let mut id_to_indexes: HashMap<String, Vec<usize>> = HashMap::new();
        for input in inputs {
            let Some(list) = &input.run.spectrum_list_ptr else {
                continue;
            };
            for i in 0..list.size() {
                let s = list.spectrum(i, false)?;
                id_to_indexes
                    .entry(s.identity.id.clone())
                    .or_default()
                    .push(index.len());
                // because of the high chance of duplicate ids, sourceFilePtrs are always explicit
                let old = s
                    .source_file_ptr
                    .clone()
                    .or_else(|| input.run.default_source_file_ptr.clone());
                let source_file_ptr = old.map(|sf| {
                    Arc::new(SourceFile::new(
                        format!("{}_{}", input.run.id, sf.id),
                        "",
                        "",
                    ))
                });
                index.push(IndexEntry {
                    identity: SpectrumIdentity {
                        index: index.len(),
                        id: s.identity.id.clone(),
                        ..SpectrumIdentity::default()
                    },
                    list: list.clone(),
                    source_file_ptr,
                    original_index: i,
                });
            }
        }
        Ok(SpectrumListMerger {
            base: SpectrumListBase::default(),
            referents,
            index,
            id_to_indexes,
        })
    }
}

impl SpectrumList for SpectrumListMerger {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            rawbridge_msdata::model::Error::runtime(format!(
                "[SpectrumListMerger::spectrumIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        self.id_to_indexes
            .get(id)
            .map(|v| v[0])
            .unwrap_or(self.index.len())
    }

    fn open_peak_picking_refusal(&self) -> Option<String> {
        // each input list once (the index holds one entry per spectrum)
        let mut seen: Vec<&SpectrumListPtr> = Vec::new();
        for e in &self.index {
            if !seen.iter().any(|l| Arc::ptr_eq(l, &e.list)) {
                seen.push(&e.list);
                if let Some(why) = e.list.open_peak_picking_refusal() {
                    return Some(why);
                }
            }
        }
        None
    }

    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        let e = self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::runtime(format!(
                "[SpectrumListMerger::spectrum()] Bad index: {index}"
            ))
        })?;
        let mut s = e.list.spectrum(e.original_index, get_binary_data)?;
        let m = Arc::make_mut(&mut s);
        m.identity.index = e.identity.index;
        m.source_file_ptr = e.source_file_ptr.clone();
        // resolve references into MSData::*Ptrs that may be invalidated after merging
        m.resolve(&self.referents)?;
        Ok(s)
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }
}

/// `MSDataMerger(inputs)`: the merged document. Errors only if reading an input spectrum or a
/// run start time stamp fails.
pub fn merge(inputs: Vec<MSData>) -> rawbridge_msdata::io::Result<MSData> {
    let mut merged = MSData::new();
    let mut run_ids: Vec<String> = Vec::new();
    let mut timestamps: Vec<String> = Vec::new();

    for msd in &inputs {
        // merge fileDescription/sourceFilePtrs (prepend each source file with its source run id)
        for sf in &msd.file_description.source_file_ptrs {
            let mut copy = (**sf).clone();
            copy.id = format!("{}_{}", msd.run.id, copy.id);
            merged
                .file_description
                .source_file_ptrs
                .push(Arc::new(copy));
        }
        run_ids.push(msd.run.id.clone());
        if !msd.run.start_time_stamp.is_empty() {
            let key = decode_xml_datetime(&msd.run.start_time_stamp).ok_or_else(|| {
                rawbridge_msdata::io::Error::Unsupported(format!(
                    "[MSDataMerger] unsupported run startTimeStamp \"{}\" in run {}",
                    msd.run.start_time_stamp, msd.run.id
                ))
            })?;
            timestamps.push(key);
        }

        // Diff<MSData>(merged, msd) with spectra and chromatograms ignored: take b_a
        let cvs = b_minus_a(&merged.cvs, &msd.cvs, cv_same);
        merged.cvs.extend(cvs);
        let fc = msd.file_description.file_content.params.clone();
        merge_param_containers(&mut merged.file_description.file_content.params, &fc);
        let contacts = b_minus_a(
            &merged.file_description.contacts,
            &msd.file_description.contacts,
            contact_same,
        );
        merged.file_description.contacts.extend(contacts);
        let groups = b_minus_a(&merged.param_group_ptrs, &msd.param_group_ptrs, |x, y| {
            x == y
        });
        merged.param_group_ptrs.extend(groups);
        let samples = b_minus_a(&merged.sample_ptrs, &msd.sample_ptrs, |x, y| {
            sample_same(x, y)
        });
        merged.sample_ptrs.extend(samples);
        let software = b_minus_a(&merged.software_ptrs, &msd.software_ptrs, |x, y| {
            software_same(x, y)
        });
        merged.software_ptrs.extend(software);
        let ics = b_minus_a(
            &merged.instrument_configuration_ptrs,
            &msd.instrument_configuration_ptrs,
            |x, y| instrument_configuration_same(x, y),
        );
        merged.instrument_configuration_ptrs.extend(ics);
        // the full DataProcessing list, including the lists' own
        let dps = b_minus_a(
            &merged.all_data_processing_ptrs(),
            &msd.all_data_processing_ptrs(),
            |x, y| data_processing_same(x, y),
        );
        merged.data_processing_ptrs.extend(dps);
    }

    let refs: Vec<&str> = run_ids.iter().map(String::as_str).collect();
    let lcp = longest_common_prefix(&refs);
    // trim typical separator characters from the end of the LCP
    let lcp = lcp.trim_end_matches([' ', '_', '-', '.']);
    let id = if lcp.is_empty() {
        "merged-spectra".to_string()
    } else {
        lcp.to_string()
    };
    merged.id = id.clone();
    merged.run.id = id;

    if let Some(min) = timestamps.iter().min() {
        merged.run.start_time_stamp = format!("{min}Z");
    }

    let list = SpectrumListMerger::new(merged.referents(), &inputs)?;
    merged.run.spectrum_list_ptr = Some(Arc::new(list));
    Ok(merged)
}
