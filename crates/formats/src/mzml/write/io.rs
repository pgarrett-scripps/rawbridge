// Ported from ProteoWizard pwiz/data/msdata/IO.cpp (write functions) at ed8dc8a (Apache-2.0).
// See NOTICE.

//! Element writers for mzML. pwiz: the `IO::write` overloads in `IO.cpp`.
//!
//! Each function writes one element exactly as pwiz does: attribute order, optional
//! attributes, which ids go through `encode_xml_id` (and which, like
//! `defaultDataProcessingRef` and `referenceableParamGroupRef/@ref`, do not), and which
//! empty children are omitted.
//!
//! References held by spectra and other objects (`Arc`s) are used only for their ids; the
//! referenced content is written once, from the `MSData` lists (model invariant: lists are
//! canonical). The scan's `instrumentConfigurationRef` is omitted only when it is the run's
//! default instrument configuration object: pwiz compares pointers, not ids, so an equal
//! copy (as SpectrumList_DiaUmpire's spectra carry) is still written.

use super::xml::{Attributes, EmptyElementTag, XmlWriter, encode_xml_id};
use rawbridge_msdata::io::{Error, Progress, Result};
use rawbridge_msdata::model::cv::{
    CVID, CVID_Unknown, MS_binary_data_array, MS_instrument_model, MS_intensity_array,
    MS_m_z_array, MS_time_array, cv_term_info, cv_term_info_by_id, try_cv_term_info,
};
use rawbridge_msdata::model::{
    BinaryDataArray, CV, CVParam, Chromatogram, ChromatogramList, Component, ComponentList,
    ComponentType, Contact, DataProcessing, FileContent, FileDescription, InstrumentConfiguration,
    IntegerDataArray, MSData, ParamContainer, ParamGroup, Precursor, ProcessingMethod, Product,
    Sample, Scan, ScanList, ScanSettings, ScanWindow, Software, SourceFile, Spectrum, SpectrumList,
    SpectrumPtr, Target, UserParam,
};
use rawbridge_msdata::numcodec::{ArrayKind, Config as CodecConfig, EncodedArray};
use std::sync::Arc;

const EMPTY: EmptyElementTag = EmptyElementTag::Empty;
const NOT_EMPTY: EmptyElementTag = EmptyElementTag::NotEmpty;

fn id(s: &str) -> Result<String> {
    encode_xml_id(s).map_err(Error::Malformed)
}

fn malformed(msg: &str) -> Error {
    Error::Malformed(msg.to_string())
}

/// `writeList`: `<label count="n">` + each object, omitted when empty.
fn write_list<T>(
    w: &mut XmlWriter,
    objects: &[Arc<T>],
    label: &str,
    f: impl Fn(&mut XmlWriter, &T) -> Result<()>,
) -> Result<()> {
    if objects.is_empty() {
        return Ok(());
    }
    let mut a = Attributes::new();
    a.add("count", objects.len());
    w.start_element(label, &a, NOT_EMPTY)?;
    for o in objects {
        f(w, o)?;
    }
    w.end_element()?;
    Ok(())
}

/// `write(CV)`.
pub fn write_cv(w: &mut XmlWriter, cv: &CV) -> Result<()> {
    let mut a = Attributes::new();
    a.add("id", id(&cv.id)?);
    a.add("fullName", &cv.full_name);
    a.add("version", &cv.version);
    a.add("URI", &cv.uri);
    w.start_element("cv", &a, EMPTY)?;
    Ok(())
}

/// `write(UserParam)`. pwiz writes no `unitCvRef` on userParams.
pub fn write_user_param(w: &mut XmlWriter, p: &UserParam) -> Result<()> {
    let mut a = Attributes::new();
    a.add("name", &p.name);
    if !p.value.is_empty() {
        a.add("value", &p.value);
    }
    if !p.type_.is_empty() {
        a.add("type", &p.type_);
    }
    if p.units != CVID_Unknown {
        let u = cv_term_info(p.units);
        a.add("unitAccession", u.id);
        a.add("unitName", u.name);
    }
    w.start_element("userParam", &a, EMPTY)?;
    Ok(())
}

/// `write(CVParam)`.
pub fn write_cv_param(w: &mut XmlWriter, p: &CVParam) -> Result<()> {
    let t = cv_term_info(p.cvid);
    let mut a = Attributes::new();
    a.add("cvRef", t.prefix());
    a.add("accession", t.id);
    a.add("name", t.name);
    a.add("value", &p.value);
    if p.units != CVID_Unknown {
        let u = cv_term_info(p.units);
        a.add("unitCvRef", u.prefix());
        a.add("unitAccession", u.id);
        a.add("unitName", u.name);
    }
    w.start_element("cvParam", &a, EMPTY)?;
    Ok(())
}

fn write_cvid(w: &mut XmlWriter, cvid: CVID) -> Result<()> {
    write_cv_param(w, &CVParam::new(cvid))
}

/// `writeParamContainer`: paramGroup refs (ids not encoded), cvParams, userParams.
pub fn write_param_container(w: &mut XmlWriter, pc: &ParamContainer) -> Result<()> {
    for g in &pc.param_group_ptrs {
        let mut a = Attributes::new();
        a.add("ref", &g.id);
        w.start_element("referenceableParamGroupRef", &a, EMPTY)?;
    }
    for p in &pc.cv_params {
        write_cv_param(w, p)?;
    }
    for p in &pc.user_params {
        write_user_param(w, p)?;
    }
    Ok(())
}

/// `<name>` + params + `</name>`.
fn write_named_param_container(w: &mut XmlWriter, name: &str, pc: &ParamContainer) -> Result<()> {
    w.start(name)?;
    write_param_container(w, pc)?;
    w.end_element()?;
    Ok(())
}

/// `write(ParamGroup)`.
pub fn write_param_group(w: &mut XmlWriter, g: &ParamGroup) -> Result<()> {
    let mut a = Attributes::new();
    a.add("id", id(&g.id)?);
    w.start_element("referenceableParamGroup", &a, NOT_EMPTY)?;
    write_param_container(w, &g.params)?;
    w.end_element()?;
    Ok(())
}

/// `write(FileContent)`.
pub fn write_file_content(w: &mut XmlWriter, fc: &FileContent) -> Result<()> {
    write_named_param_container(w, "fileContent", &fc.params)
}

/// `write(SourceFile)`.
pub fn write_source_file(w: &mut XmlWriter, sf: &SourceFile) -> Result<()> {
    let mut a = Attributes::new();
    a.add("id", id(&sf.id)?);
    a.add("name", &sf.name);
    a.add("location", &sf.location);
    w.start_element("sourceFile", &a, NOT_EMPTY)?;
    write_param_container(w, &sf.params)?;
    w.end_element()?;
    Ok(())
}

/// `writeSourceFileRef`.
fn write_source_file_ref(w: &mut XmlWriter, sf: &SourceFile) -> Result<()> {
    let mut a = Attributes::new();
    a.add("ref", id(&sf.id)?);
    w.start_element("sourceFileRef", &a, EMPTY)?;
    Ok(())
}

/// `write(Contact)`.
pub fn write_contact(w: &mut XmlWriter, c: &Contact) -> Result<()> {
    write_named_param_container(w, "contact", &c.params)
}

/// `write(FileDescription)`.
pub fn write_file_description(w: &mut XmlWriter, fd: &FileDescription) -> Result<()> {
    w.start("fileDescription")?;
    write_file_content(w, &fd.file_content)?;
    write_list(w, &fd.source_file_ptrs, "sourceFileList", write_source_file)?;
    for c in &fd.contacts {
        write_contact(w, c)?;
    }
    w.end_element()?;
    Ok(())
}

/// `write(Sample)`.
pub fn write_sample(w: &mut XmlWriter, s: &Sample) -> Result<()> {
    let mut a = Attributes::new();
    a.add("id", id(&s.id)?);
    a.add("name", &s.name);
    w.start_element("sample", &a, NOT_EMPTY)?;
    write_param_container(w, &s.params)?;
    w.end_element()?;
    Ok(())
}

/// `write(Component)`.
pub fn write_component(w: &mut XmlWriter, c: &Component) -> Result<()> {
    let mut a = Attributes::new();
    a.add("order", c.order);
    let name = match c.type_ {
        ComponentType::Source => "source",
        ComponentType::Analyzer => "analyzer",
        ComponentType::Detector => "detector",
        ComponentType::Unknown => return Err(malformed("[IO::write] Unknown component type.")),
    };
    w.start_element(name, &a, NOT_EMPTY)?;
    write_param_container(w, &c.params)?;
    w.end_element()?;
    Ok(())
}

/// `write(ComponentList)`; omitted when empty.
pub fn write_component_list(w: &mut XmlWriter, cl: &ComponentList) -> Result<()> {
    if cl.is_empty() {
        return Ok(());
    }
    let mut a = Attributes::new();
    a.add("count", cl.len());
    w.start_element("componentList", &a, NOT_EMPTY)?;
    for c in cl.iter() {
        write_component(w, c)?;
    }
    w.end_element()?;
    Ok(())
}

/// `write(Software)`.
pub fn write_software(w: &mut XmlWriter, s: &Software) -> Result<()> {
    let mut a = Attributes::new();
    a.add("id", id(&s.id)?);
    a.add("version", &s.version);
    w.start_element("software", &a, NOT_EMPTY)?;
    write_param_container(w, &s.params)?;
    w.end_element()?;
    Ok(())
}

/// `write(InstrumentConfiguration)`.
pub fn write_instrument_configuration(
    w: &mut XmlWriter,
    ic: &InstrumentConfiguration,
) -> Result<()> {
    let mut a = Attributes::new();
    a.add("id", id(&ic.id)?);
    w.start_element("instrumentConfiguration", &a, NOT_EMPTY)?;
    write_param_container(w, &ic.params)?;
    write_component_list(w, &ic.component_list)?;
    if let Some(sw) = &ic.software_ptr {
        let mut a = Attributes::new();
        a.add("ref", id(&sw.id)?);
        w.start_element("softwareRef", &a, EMPTY)?;
    }
    w.end_element()?;
    Ok(())
}

/// `write(ProcessingMethod)`.
pub fn write_processing_method(w: &mut XmlWriter, pm: &ProcessingMethod) -> Result<()> {
    let mut a = Attributes::new();
    a.add("order", pm.order);
    if let Some(sw) = &pm.software_ptr {
        a.add("softwareRef", id(&sw.id)?);
    }
    w.start_element("processingMethod", &a, NOT_EMPTY)?;
    write_param_container(w, &pm.params)?;
    w.end_element()?;
    Ok(())
}

/// `write(DataProcessing)`.
pub fn write_data_processing(w: &mut XmlWriter, dp: &DataProcessing) -> Result<()> {
    let mut a = Attributes::new();
    a.add("id", id(&dp.id)?);
    w.start_element("dataProcessing", &a, NOT_EMPTY)?;
    for pm in &dp.processing_methods {
        write_processing_method(w, pm)?;
    }
    w.end_element()?;
    Ok(())
}

/// `write(Target)`.
pub fn write_target(w: &mut XmlWriter, t: &Target) -> Result<()> {
    write_named_param_container(w, "target", &t.params)
}

/// `write(ScanSettings)`.
pub fn write_scan_settings(w: &mut XmlWriter, ss: &ScanSettings) -> Result<()> {
    let mut a = Attributes::new();
    a.add("id", id(&ss.id)?);
    w.start_element("scanSettings", &a, NOT_EMPTY)?;
    if !ss.source_file_ptrs.is_empty() {
        let mut a = Attributes::new();
        a.add("count", ss.source_file_ptrs.len());
        w.start_element("sourceFileRefList", &a, NOT_EMPTY)?;
        for sf in &ss.source_file_ptrs {
            write_source_file_ref(w, sf)?;
        }
        w.end_element()?;
    }
    if !ss.targets.is_empty() {
        let mut a = Attributes::new();
        a.add("count", ss.targets.len());
        w.start_element("targetList", &a, NOT_EMPTY)?;
        for t in &ss.targets {
            write_target(w, t)?;
        }
        w.end_element()?;
    }
    w.end_element()?;
    Ok(())
}

/// `spectrumRef`, or `sourceFileRef` + `externalSpectrumID` (shared by precursor and scan).
fn add_spectrum_reference(
    a: &mut Attributes,
    spectrum_id: &str,
    external_spectrum_id: &str,
    source_file: Option<&Arc<SourceFile>>,
) -> Result<()> {
    if spectrum_id.is_empty() {
        if !external_spectrum_id.is_empty() {
            let sf = source_file.ok_or_else(|| {
                malformed("[IO::write] External spectrum references must refer to a source file")
            })?;
            a.add("sourceFileRef", id(&sf.id)?);
            a.add("externalSpectrumID", external_spectrum_id);
        }
    } else {
        a.add("spectrumRef", spectrum_id); // not an XML:IDREF
    }
    Ok(())
}

/// `write(Precursor)`.
pub fn write_precursor(w: &mut XmlWriter, p: &Precursor) -> Result<()> {
    let mut a = Attributes::new();
    add_spectrum_reference(
        &mut a,
        &p.spectrum_id,
        &p.external_spectrum_id,
        p.source_file_ptr.as_ref(),
    )?;
    w.start_element("precursor", &a, NOT_EMPTY)?;
    write_param_container(w, &p.params)?;
    if !p.isolation_window.params.empty() {
        write_named_param_container(w, "isolationWindow", &p.isolation_window.params)?;
    }
    if !p.selected_ions.is_empty() {
        let mut a = Attributes::new();
        a.add("count", p.selected_ions.len());
        w.start_element("selectedIonList", &a, NOT_EMPTY)?;
        for si in &p.selected_ions {
            write_named_param_container(w, "selectedIon", &si.params)?;
        }
        w.end_element()?;
    }
    write_named_param_container(w, "activation", &p.activation.params)?;
    w.end_element()?;
    Ok(())
}

/// `write(Product)`.
pub fn write_product(w: &mut XmlWriter, p: &Product) -> Result<()> {
    w.start("product")?;
    if !p.isolation_window.params.empty() {
        write_named_param_container(w, "isolationWindow", &p.isolation_window.params)?;
    }
    w.end_element()?;
    Ok(())
}

/// `write(ScanWindow)`.
pub fn write_scan_window(w: &mut XmlWriter, sw: &ScanWindow) -> Result<()> {
    write_named_param_container(w, "scanWindow", &sw.params)
}

/// `write(Scan, MSData)`.
pub fn write_scan(w: &mut XmlWriter, scan: &Scan, msd: &MSData) -> Result<()> {
    let mut a = Attributes::new();
    add_spectrum_reference(
        &mut a,
        &scan.spectrum_id,
        &scan.external_spectrum_id,
        scan.source_file_ptr.as_ref(),
    )?;
    // don't write the instrumentConfigurationRef if it's set to the default
    if let Some(ic) = &scan.instrument_configuration_ptr {
        let is_default = msd
            .run
            .default_instrument_configuration_ptr
            .as_ref()
            .is_some_and(|d| Arc::ptr_eq(d, ic));
        if !is_default {
            a.add("instrumentConfigurationRef", id(&ic.id)?);
        }
    }
    w.start_element("scan", &a, NOT_EMPTY)?;
    write_param_container(w, &scan.params)?;
    if !scan.scan_windows.is_empty() {
        let mut a = Attributes::new();
        a.add("count", scan.scan_windows.len());
        w.start_element("scanWindowList", &a, NOT_EMPTY)?;
        for sw in &scan.scan_windows {
            write_scan_window(w, sw)?;
        }
        w.end_element()?;
    }
    w.end_element()?;
    Ok(())
}

/// `write(ScanList, MSData)`; always written, even when empty.
pub fn write_scan_list(w: &mut XmlWriter, sl: &ScanList, msd: &MSData) -> Result<()> {
    let mut a = Attributes::new();
    a.add("count", sl.scans.len());
    w.start_element("scanList", &a, NOT_EMPTY)?;
    write_param_container(w, &sl.params)?;
    for s in &sl.scans {
        write_scan(w, s, msd)?;
    }
    w.end_element()?;
    Ok(())
}

/// The array type accession pwiz keys overrides on: `cvParamChild(MS_binary_data_array)`.
fn array_type(pc: &ParamContainer) -> &'static str {
    let cvid = pc.cv_param_child(MS_binary_data_array).cvid;
    if cvid == CVID_Unknown {
        return "";
    }
    try_cv_term_info(cvid).map(|t| t.id).unwrap_or("")
}

/// `writeBinaryDataArray` for one encoded array (mzML only; mzMLb is a separate writer).
fn write_encoded_array(
    w: &mut XmlWriter,
    pc: &ParamContainer,
    data_processing_id: Option<&str>,
    len: usize,
    encoded: &EncodedArray,
) -> Result<()> {
    let mut a = Attributes::new();
    // primary array types can never override the default array length
    if !pc.has_cv_param(MS_m_z_array)
        && !pc.has_cv_param(MS_time_array)
        && !pc.has_cv_param(MS_intensity_array)
    {
        a.add("arrayLength", len);
    }
    a.add("encodedLength", encoded.encoded_length());
    if let Some(dp) = data_processing_id {
        a.add("dataProcessingRef", id(dp)?);
    }
    w.start_element("binaryDataArray", &a, NOT_EMPTY)?;
    for t in &encoded.cv_terms {
        let info = cv_term_info_by_id(t.accession).map_err(|e| {
            Error::Unsupported(format!(
                "[IO::write()] encoding term {} is not in the CV: {e}",
                t.accession
            ))
        })?;
        write_cvid(w, info.cvid)?;
    }
    write_param_container(w, pc)?;
    let text = encoded
        .text()
        .ok_or_else(|| malformed("[IO::write()] mzML binary payload is not base64 text"))?;
    w.push_style(super::xml::STYLE_INLINE_INNER);
    w.start("binary")?;
    w.characters(text, false)?; // base64 doesn't use any reserved characters
    w.end_element()?;
    w.pop_style();
    w.end_element()?;
    Ok(())
}

/// `write(BinaryDataArray, config)`.
pub fn write_binary_data_array(
    w: &mut XmlWriter,
    bda: &BinaryDataArray,
    config: &CodecConfig,
) -> Result<()> {
    let encoded = rawbridge_msdata::numcodec::encode(&bda.data, config, array_type(&bda.params))?;
    debug_assert_eq!(
        encoded.cv_terms,
        rawbridge_msdata::numcodec::cv_terms(&encoded.config, ArrayKind::Float)
    );
    write_encoded_array(
        w,
        &bda.params,
        bda.data_processing_ptr.as_deref().map(|d| d.id.as_str()),
        bda.data.len(),
        &encoded,
    )
}

/// `write(IntegerDataArray, config)`.
pub fn write_integer_data_array(
    w: &mut XmlWriter,
    ida: &IntegerDataArray,
    config: &CodecConfig,
) -> Result<()> {
    let encoded =
        rawbridge_msdata::numcodec::encode_integers(&ida.data, config, array_type(&ida.params))?;
    write_encoded_array(
        w,
        &ida.params,
        ida.data_processing_ptr.as_deref().map(|d| d.id.as_str()),
        ida.data.len(),
        &encoded,
    )
}

/// A spectrum's binary arrays encoded ahead of writing (on a worker thread): floats, then
/// integers, each exactly what [`write_binary_data_array`] / [`write_integer_data_array`] would
/// encode, errors included.
pub type PreEncoded = Vec<Result<EncodedArray>>;

/// Encodes `s`'s arrays as the writer would, for [`write_spectrum_pre_encoded`].
pub fn pre_encode(s: &Spectrum, config: &CodecConfig) -> PreEncoded {
    let floats = s.binary_data_array_ptrs.iter().map(|b| {
        rawbridge_msdata::numcodec::encode(&b.data, config, array_type(&b.params))
            .map_err(Into::into)
    });
    let integers = s.integer_data_array_ptrs.iter().map(|b| {
        rawbridge_msdata::numcodec::encode_integers(&b.data, config, array_type(&b.params))
            .map_err(Into::into)
    });
    floats.chain(integers).collect()
}

fn write_binary_data_array_list(
    w: &mut XmlWriter,
    floats: &[Arc<BinaryDataArray>],
    integers: &[Arc<IntegerDataArray>],
    config: &CodecConfig,
    pre: Option<PreEncoded>,
) -> Result<()> {
    if floats.len() + integers.len() == 0 {
        return Ok(());
    }
    let mut a = Attributes::new();
    a.add("count", floats.len() + integers.len());
    w.start_element("binaryDataArrayList", &a, NOT_EMPTY)?;
    match pre {
        None => {
            for b in floats {
                write_binary_data_array(w, b, config)?;
            }
            for b in integers {
                write_integer_data_array(w, b, config)?;
            }
        }
        Some(pre) => {
            let mut pre = pre.into_iter();
            let mut next = || {
                pre.next()
                    .unwrap_or_else(|| Err(malformed("[IO::write()] pre-encoded array missing")))
            };
            for b in floats {
                let encoded = next()?;
                write_encoded_array(
                    w,
                    &b.params,
                    b.data_processing_ptr.as_deref().map(|d| d.id.as_str()),
                    b.data.len(),
                    &encoded,
                )?;
            }
            for b in integers {
                let encoded = next()?;
                write_encoded_array(
                    w,
                    &b.params,
                    b.data_processing_ptr.as_deref().map(|d| d.id.as_str()),
                    b.data.len(),
                    &encoded,
                )?;
            }
        }
    }
    w.end_element()?;
    Ok(())
}

/// `write(Spectrum, MSData, config)`. `index` is the index written (pwiz writes
/// `spectrum.index - skipped` under `--continueOnError`).
pub fn write_spectrum(
    w: &mut XmlWriter,
    s: &Spectrum,
    index: usize,
    msd: &MSData,
    config: &CodecConfig,
) -> Result<()> {
    write_spectrum_pre_encoded(w, s, index, msd, config, None)
}

/// [`write_spectrum`] with the binary arrays already encoded by [`pre_encode`] (same bytes).
pub fn write_spectrum_pre_encoded(
    w: &mut XmlWriter,
    s: &Spectrum,
    index: usize,
    msd: &MSData,
    config: &CodecConfig,
    pre: Option<PreEncoded>,
) -> Result<()> {
    let mut a = Attributes::new();
    a.add("index", index);
    a.add("id", &s.identity.id); // not an XML:ID
    if !s.identity.spot_id.is_empty() {
        a.add("spotID", &s.identity.spot_id);
    }
    a.add("defaultArrayLength", s.default_array_length);
    if let Some(dp) = &s.data_processing_ptr {
        a.add("dataProcessingRef", id(&dp.id)?);
    }
    if let Some(sf) = &s.source_file_ptr {
        a.add("sourceFileRef", id(&sf.id)?);
    }
    w.start_element("spectrum", &a, NOT_EMPTY)?;
    write_param_container(w, &s.params)?;
    write_scan_list(w, &s.scan_list, msd)?;
    if !s.precursors.is_empty() {
        let mut a = Attributes::new();
        a.add("count", s.precursors.len());
        w.start_element("precursorList", &a, NOT_EMPTY)?;
        for p in &s.precursors {
            write_precursor(w, p)?;
        }
        w.end_element()?;
    }
    if !s.products.is_empty() {
        let mut a = Attributes::new();
        a.add("count", s.products.len());
        w.start_element("productList", &a, NOT_EMPTY)?;
        for p in &s.products {
            write_product(w, p)?;
        }
        w.end_element()?;
    }
    write_binary_data_array_list(
        w,
        &s.binary_data_array_ptrs,
        &s.integer_data_array_ptrs,
        config,
        pre,
    )?;
    w.end_element()?;
    Ok(())
}

/// `write(Chromatogram, config)`. `index` as for [`write_spectrum`].
pub fn write_chromatogram(
    w: &mut XmlWriter,
    c: &Chromatogram,
    index: usize,
    config: &CodecConfig,
) -> Result<()> {
    let mut a = Attributes::new();
    a.add("index", index);
    a.add("id", &c.identity.id); // not an XML:ID
    a.add("defaultArrayLength", c.default_array_length);
    if let Some(dp) = &c.data_processing_ptr {
        a.add("dataProcessingRef", id(&dp.id)?);
    }
    w.start_element("chromatogram", &a, NOT_EMPTY)?;
    write_param_container(w, &c.params)?;
    if !c.precursor.empty() {
        write_precursor(w, &c.precursor)?;
    }
    if !c.product.empty() {
        write_product(w, &c.product)?;
    }
    write_binary_data_array_list(
        w,
        &c.binary_data_array_ptrs,
        &c.integer_data_array_ptrs,
        config,
        None,
    )?;
    w.end_element()?;
    Ok(())
}

/// Options shared by the spectrum and chromatogram list writers.
pub struct ListWriteOptions<'p> {
    /// Progress sink; returning `false` cancels (pwiz `IterationListener::Status_Cancel`).
    pub progress: &'p mut dyn Progress,
    /// pwiz `continueOnError`: skip items whose retrieval fails.
    pub continue_on_error: bool,
    /// Diagnostic sink for the per-item "Skipping spectrum ..." lines pwiz prints to
    /// `cerr` under `continueOnError`.
    pub log: &'p mut dyn FnMut(&str),
    /// Worker threads spectra are read ahead with ([`rawbridge_msdata::model::workers`]); 1 for none.
    /// The output does not depend on it.
    pub threads: usize,
}

/// A spectrum as it comes to the writing thread.
enum Ready {
    /// Its element, and how writing that ended.
    Written(Vec<u8>, Result<()>),
    /// The spectrum, with its arrays encoded if a worker thread read it.
    Read(SpectrumPtr, Option<PreEncoded>),
}

/// `write(SpectrumList, ...)`. Spectra are pulled one at a time, with binary data, in index
/// order. `positions` receives the byte offset of each `<spectrum`, or -1 for a skipped one.
pub fn write_spectrum_list(
    w: &mut XmlWriter,
    list: &dyn SpectrumList,
    msd: &MSData,
    config: &CodecConfig,
    mut positions: Option<&mut Vec<i64>>,
    opts: &mut ListWriteOptions,
) -> Result<()> {
    let size = list.size();
    let mut a = Attributes::new();
    a.add("count", size);
    if let Some(dp) = list.data_processing_ptr() {
        a.add("defaultDataProcessingRef", &dp.id);
    }
    w.start_element("spectrumList", &a, NOT_EMPTY)?;
    let mut skipped = 0usize;
    let threads = opts.threads;
    let context = w.context();
    // With worker threads the worker writes the whole element (same bytes), unless spectra may be
    // skipped: then its index depends on those before it, and only the arrays are encoded there.
    let whole = threads > 1 && !opts.continue_on_error;
    rawbridge_msdata::model::workers::with_spectra(
        list,
        threads,
        |s| {
            let index = s.identity.index;
            if whole {
                let mut xml = Vec::new();
                let mut fragment = XmlWriter::fragment(&mut xml, &context);
                let written = write_spectrum(&mut fragment, &s, index, msd, config);
                return (index, Ready::Written(xml, written));
            }
            let pre = (threads > 1).then(|| pre_encode(&s, config));
            (index, Ready::Read(s, pre))
        },
        |get| -> Result<()> {
            for i in 0..size {
                if !opts.progress.update(i, size, "writing spectra") {
                    break;
                }
                let (index, ready) = match get(i) {
                    Ok(s) => s,
                    Err(e) if opts.continue_on_error => {
                        let sid = list
                            .make_spectrum_identity(i)
                            .map(|s| s.id)
                            .unwrap_or_default();
                        (opts.log)(&format!("Skipping spectrum {i} \"{sid}\": {e}"));
                        skipped += 1;
                        if let Some(p) = positions.as_deref_mut() {
                            p.push(-1);
                        }
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                if let Some(p) = positions.as_deref_mut() {
                    p.push(w.position_next() as i64);
                }
                if index != i {
                    return Err(malformed("[IO::write(SpectrumList)] Bad index."));
                }
                match ready {
                    Ready::Written(xml, written) => {
                        w.write_fragment(&xml)?; // up to the error, if there is one
                        written?;
                    }
                    Ready::Read(spectrum, pre) => {
                        write_spectrum_pre_encoded(w, &spectrum, i - skipped, msd, config, pre)?;
                    }
                }
                list.written(i);
            }
            Ok(())
        },
    )?;
    w.end_element()?;
    Ok(())
}

/// `write(ChromatogramList, ...)`; nothing is written for an empty list.
pub fn write_chromatogram_list(
    w: &mut XmlWriter,
    list: &dyn ChromatogramList,
    config: &CodecConfig,
    mut positions: Option<&mut Vec<i64>>,
    opts: &mut ListWriteOptions,
) -> Result<()> {
    if list.empty() {
        return Ok(());
    }
    let size = list.size();
    let mut a = Attributes::new();
    a.add("count", size);
    if let Some(dp) = list.data_processing_ptr() {
        a.add("defaultDataProcessingRef", &dp.id);
    }
    w.start_element("chromatogramList", &a, NOT_EMPTY)?;
    let mut skipped = 0usize;
    for i in 0..size {
        if !opts.progress.update(i, size, "writing chromatograms") {
            break;
        }
        let chromatogram = match list.chromatogram(i, true) {
            Ok(c) => c,
            Err(e) if opts.continue_on_error => {
                let cid = list
                    .chromatogram_identity(i)
                    .map(|c| c.id.clone())
                    .unwrap_or_default();
                (opts.log)(&format!("Skipping chromatogram {i} \"{cid}\": {e}"));
                skipped += 1;
                if let Some(p) = positions.as_deref_mut() {
                    p.push(-1);
                }
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        if let Some(p) = positions.as_deref_mut() {
            p.push(w.position_next() as i64);
        }
        if chromatogram.identity.index != i {
            return Err(malformed("[IO::write(ChromatogramList)] Bad index."));
        }
        write_chromatogram(w, &chromatogram, i - skipped, config)?;
    }
    w.end_element()?;
    Ok(())
}

/// The start tag and parameters of `write(Run, ...)`.
pub(crate) fn start_run(w: &mut XmlWriter, msd: &MSData) -> Result<()> {
    let run = &msd.run;
    let mut a = Attributes::new();
    a.add("id", id(&run.id)?);
    // defaultInstrumentConfigurationRef is mandatory for schematic validity
    if let Some(ic) = &run.default_instrument_configuration_ptr {
        a.add("defaultInstrumentConfigurationRef", id(&ic.id)?);
    } else if let Some(ic) = msd.instrument_configuration_ptrs.first() {
        a.add("defaultInstrumentConfigurationRef", id(&ic.id)?);
    } else {
        a.add("defaultInstrumentConfigurationRef", "IC");
    }
    if let Some(s) = &run.sample_ptr {
        a.add("sampleRef", id(&s.id)?);
    }
    if !run.start_time_stamp.is_empty() {
        a.add("startTimeStamp", &run.start_time_stamp);
    }
    if let Some(sf) = &run.default_source_file_ptr {
        a.add("defaultSourceFileRef", id(&sf.id)?);
    }
    w.start_element("run", &a, NOT_EMPTY)?;
    write_param_container(w, &run.params)
}

/// `write(Run, ...)`.
pub fn write_run(
    w: &mut XmlWriter,
    msd: &MSData,
    config: &CodecConfig,
    spectrum_positions: Option<&mut Vec<i64>>,
    chromatogram_positions: Option<&mut Vec<i64>>,
    opts: &mut ListWriteOptions,
) -> Result<()> {
    start_run(w, msd)?;
    let run = &msd.run;
    if let Some(sl) = run.spectrum_list_ptr.as_ref().filter(|l| l.size() > 0) {
        write_spectrum_list(w, sl.as_ref(), msd, config, spectrum_positions, opts)?;
    }
    if let Some(cl) = run.chromatogram_list_ptr.as_ref().filter(|l| l.size() > 0) {
        write_chromatogram_list(w, cl.as_ref(), config, chromatogram_positions, opts)?;
    }
    w.end_element()?;
    Ok(())
}

/// `write(MSData, ...)` up to the run: the `<mzML>` start tag and the lists before it.
pub(crate) fn start_msdata(w: &mut XmlWriter, msd: &MSData) -> Result<()> {
    let mut a = Attributes::new();
    a.add("xmlns", "http://psi.hupo.org/ms/mzml");
    a.add("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance");
    a.add(
        "xsi:schemaLocation",
        format!(
            "http://psi.hupo.org/ms/mzml http://psidev.info/files/ms/mzML/xsd/mzML{}.xsd",
            msd.version()
        ),
    );
    if !msd.accession.is_empty() {
        a.add("accession", &msd.accession);
    }
    a.add("id", &msd.id); // not an XML:ID
    a.add("version", msd.version());
    w.start_element("mzML", &a, NOT_EMPTY)?;

    if !msd.cvs.is_empty() {
        let mut a = Attributes::new();
        a.add("count", msd.cvs.len());
        w.start_element("cvList", &a, NOT_EMPTY)?;
        for cv in &msd.cvs {
            write_cv(w, cv)?;
        }
        w.end_element()?;
    }

    write_file_description(w, &msd.file_description)?;
    write_list(
        w,
        &msd.param_group_ptrs,
        "referenceableParamGroupList",
        write_param_group,
    )?;
    write_list(w, &msd.sample_ptrs, "sampleList", write_sample)?;
    write_list(w, &msd.software_ptrs, "softwareList", write_software)?;
    write_list(
        w,
        &msd.scan_settings_ptrs,
        "scanSettingsList",
        write_scan_settings,
    )?;

    // instrumentConfigurationList and at least one instrumentConfiguration is mandatory
    if msd.instrument_configuration_ptrs.is_empty() {
        // the base term "instrument model" indicates the instrument is unknown
        let mut ic = InstrumentConfiguration::new("IC");
        ic.set_cv(MS_instrument_model);
        write_list(
            w,
            &[Arc::new(ic)],
            "instrumentConfigurationList",
            write_instrument_configuration,
        )?;
    } else {
        write_list(
            w,
            &msd.instrument_configuration_ptrs,
            "instrumentConfigurationList",
            write_instrument_configuration,
        )?;
    }

    write_list(
        w,
        &msd.all_data_processing_ptrs(),
        "dataProcessingList",
        write_data_processing,
    )
}

/// `write(MSData, ...)`: the `<mzML>` element.
pub fn write_msdata(
    w: &mut XmlWriter,
    msd: &MSData,
    config: &CodecConfig,
    spectrum_positions: Option<&mut Vec<i64>>,
    chromatogram_positions: Option<&mut Vec<i64>>,
    opts: &mut ListWriteOptions,
) -> Result<()> {
    start_msdata(w, msd)?;
    write_run(
        w,
        msd,
        config,
        spectrum_positions,
        chromatogram_positions,
        opts,
    )?;
    w.end_element()?;
    Ok(())
}
