// Ported from ProteoWizard pwiz/data/msdata/Serializer_mzXML.cpp (read path),
// pwiz/data/msdata/LegacyAdapter.cpp (setters used by the reader) and
// pwiz/data/msdata/DefaultReaderList.cpp (Reader_mzXML, fillInCommonMetadata) at ed8dc8a
// (Apache-2.0). See NOTICE.

//! mzXML reader. pwiz: `Reader_mzXML` + `Serializer_mzXML::read`.
//!
//! The header (`parentFile`, `msInstrument`, `dataProcessing`) is parsed up to the first
//! `<scan>`, `<index>` or `<sha1>`; then the scan index is read from `<indexOffset>` (or
//! built by scanning the document), every indexed offset is checked to point at a `<scan>`
//! (which also fills in the file content), and the spectra are served lazily by
//! [`crate::mzxml::SpectrumListMzXML`].
//!
//! pwiz builds the header by mutating shared pointers (software registered while parsing is
//! later renamed in place). Here the header is built in a `HeaderBuilder` that refers to
//! software by index, and turned into `Arc`s once complete.

use crate::mzml::read::xml_root_element;
use crate::mzxml::common::{
    cv_translator, filename, longest_common_prefix, parent_path,
    translate_parent_filename_to_source_file_type, translate_source_file_type_to_native_id_format,
    translate_source_file_type_to_run_id,
};
use crate::mzxml::list::SpectrumListMzXML;
use crate::mzxml::sax::{Ev, Source, Tag, Walker};
use rawbridge_cv::*;
use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::{
    Component, ComponentType, DataProcessing, DataProcessingPtr, InstrumentConfiguration, MSData,
    ParamContainer, ProcessingMethod, Software, SourceFile, SpectrumIdentity, SpectrumListPtr,
    UserParam, default_cv_list,
};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

fn malformed(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

// ---------------------------------------------------------------------------
// header builder (pwiz MSData under construction)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct PmB {
    pm: ProcessingMethod,
    software: Option<usize>,
}

#[derive(Default)]
struct DpB {
    id: String,
    methods: Vec<PmB>,
}

struct IcB {
    ic: InstrumentConfiguration,
    software: Option<usize>,
}

/// The file-level metadata being read, with pointers replaced by indices.
#[derive(Default)]
pub(crate) struct HeaderBuilder {
    id: String,
    run_id: String,
    source_files: Vec<SourceFile>,
    softwares: Vec<Software>,
    ics: Vec<IcB>,
    dps: Vec<DpB>,
}

fn remove_cv_children(pc: &mut ParamContainer, cvid: CVID) {
    pc.cv_params.retain(|p| !cv_is_a(p.cvid, cvid));
}

fn remove_user_params(pc: &mut ParamContainer, name: &str) {
    pc.user_params.retain(|u| u.name != name);
}

/// pwiz `LegacyAdapter_Instrument::Impl::set`.
fn legacy_set(pc: &mut ParamContainer, cvid: CVID, user_param_name: &str, value: &str) {
    remove_cv_children(pc, cvid);
    remove_user_params(pc, user_param_name);
    let result = cv_translator().translate(value);
    if cv_is_a(result, cvid) {
        pc.cv_params.push(result.into());
        return;
    }
    pc.user_params
        .push(UserParam::new(user_param_name, value, "", CVID_Unknown));
}

/// pwiz `LegacyAdapter_Instrument::manufacturerAndModel`.
fn legacy_set_manufacturer_and_model(
    ic: &mut InstrumentConfiguration,
    manufacturer: &str,
    model: &str,
) {
    remove_cv_children(ic, MS_instrument_model);
    remove_user_params(ic, "msManufacturer");
    remove_user_params(ic, "msModel");
    let cvid = cv_translator().translate(model);
    if cv_is_a(cvid, MS_instrument_model) {
        ic.cv_params.push(cvid.into());
        return;
    }
    for (name, value) in [("msManufacturer", manufacturer), ("msModel", model)] {
        ic.user_params
            .push(UserParam::new(name, value, "", CVID_Unknown));
    }
}

impl HeaderBuilder {
    /// pwiz `process_parentFile`.
    fn process_parent_file(
        &mut self,
        file_name: &str,
        file_type: &str,
        file_sha1: &str,
    ) -> Result<()> {
        // pwiz splitFilename: split at the last '/' or '\' (none, or a trailing one: all name)
        let (location, name) = match file_name.rfind(['/', '\\']) {
            Some(i) if i != file_name.len() - 1 => (&file_name[..i], &file_name[i + 1..]),
            _ => ("", file_name),
        };
        let mut sf = SourceFile::new(name, name, location);
        if file_type != "RAWData" && file_type != "processedData" {
            return Err(malformed(
                "[Serializer_mzXML::process_parentFile] invalid value for fileType attribute",
            ));
        }
        sf.set_value(MS_SHA_1, file_sha1);
        self.source_files.push(sf);
        Ok(())
    }

    /// pwiz `getProcessingMethod` (LegacyAdapter.cpp): the processing method using software
    /// `sw`, or a new `<software id> processing` data processing holding one.
    fn processing_method(&mut self, sw: usize) -> Result<&mut ProcessingMethod> {
        let found = self.dps.iter().enumerate().find_map(|(d, dp)| {
            dp.methods
                .iter()
                .position(|m| m.software == Some(sw))
                .map(|m| (d, m))
        });
        let (d, m) = match found {
            Some(x) => x,
            None => {
                let software_id = &self.softwares[sw].id;
                if software_id.is_empty() {
                    return Err(malformed(
                        "[LegacyAdapter_Software::getProcessingMethod()] Software::id not set.",
                    ));
                }
                self.dps.push(DpB {
                    id: format!("{software_id} processing"),
                    methods: vec![PmB {
                        pm: ProcessingMethod::default(),
                        software: Some(sw),
                    }],
                });
                (self.dps.len() - 1, 0)
            }
        };
        Ok(&mut self.dps[d].methods[m].pm)
    }

    /// pwiz `registerSoftware`.
    fn register_software(&mut self, type_: &str, name: &str, version: &str) -> Result<usize> {
        let translated = cv_translator().translate(name);
        let mut result = None;
        for (i, s) in self.softwares.iter().enumerate() {
            let p = s.cv_param_child(MS_software);
            if p.cvid == translated && s.version == version {
                result = Some(i); // pwiz keeps the last match
            }
        }
        let sw = match result {
            Some(i) => i,
            None => {
                self.softwares.push(Software::default());
                self.softwares.len() - 1
            }
        };
        self.softwares[sw].id = format!("{name} software");

        // LegacyAdapter_Software::name(name)
        self.softwares[sw].params.clear();
        if translated != CVID_Unknown {
            self.softwares[sw].params.cv_params.push(translated.into());
        } else {
            let pm = self.processing_method(sw)?;
            remove_user_params(pm, "name");
            pm.user_params
                .push(UserParam::new("name", name, "", CVID_Unknown));
        }
        // LegacyAdapter_Software::version(version)
        self.softwares[sw].version = version.to_string();
        // LegacyAdapter_Software::type(type): acquisition software gets no processing method
        if type_ != "acquisition" {
            let pm = self.processing_method(sw)?;
            remove_user_params(pm, "type");
            pm.user_params
                .push(UserParam::new("type", type_, "", CVID_Unknown));
        }
        Ok(sw)
    }

    /// pwiz `fillInMetadata`.
    fn fill_in_metadata(&mut self) -> Result<()> {
        // (Mass)Wolf-MRM metadata: multiple parentFiles with the same .raw URI
        let mut unique_uris = HashSet::new();
        for sf in &self.source_files {
            let uri = if sf.location.is_empty() {
                sf.name.clone()
            } else {
                format!("{}/{}", sf.location, sf.name)
            };
            if !unique_uris.insert(uri) {
                // found duplicate URI: remove all the .raw sourceFiles (leave only the mzXML)
                self.source_files.truncate(1);
                break;
            }
        }

        // add nativeID type and source file type to the remaining source files
        let mut unique_ids = BTreeSet::new();
        for sf in &mut self.source_files {
            let source_file_type = translate_parent_filename_to_source_file_type(&sf.name);
            sf.set_cv(source_file_type);
            sf.set_cv(translate_source_file_type_to_native_id_format(
                source_file_type,
            )?);

            if source_file_type == MS_Bruker_FID_format
                || source_file_type == MS_SCIEX_TOF_TOF_T2D_format
            {
                // each source file gives a candidate run id; their common prefix is the id
                let run_id = translate_source_file_type_to_run_id(sf, source_file_type);
                if !run_id.is_empty() {
                    unique_ids.insert(run_id);
                }
            } else if self.id.is_empty() {
                let run_id = translate_source_file_type_to_run_id(sf, source_file_type);
                self.id = run_id.clone();
                self.run_id = run_id;
            }
        }

        let lcp = longest_common_prefix(&unique_ids);
        if !lcp.is_empty() {
            // path/to/source/1A/1/1SRef/fid, path/to/source/1B/1/1SRef/fid: lcp path/to/source/1
            let id = if lcp.ends_with('/') {
                filename(&lcp).to_string()
            } else {
                filename(parent_path(&lcp)).to_string()
            };
            self.id = id.clone();
            self.run_id = id;
        }
        Ok(())
    }

    /// The `MSData` header (pointers resolved), without a spectrum list.
    fn build(self, file_content: ParamContainer) -> MSData {
        let softwares: Vec<Arc<Software>> = self.softwares.into_iter().map(Arc::new).collect();
        let mut msd = MSData::new();
        msd.id = self.id;
        msd.run.id = self.run_id;
        msd.file_description.file_content.params = file_content;
        msd.file_description.source_file_ptrs =
            self.source_files.into_iter().map(Arc::new).collect();
        msd.software_ptrs = softwares.clone();
        msd.instrument_configuration_ptrs = self
            .ics
            .into_iter()
            .map(|b| {
                let mut ic = b.ic;
                ic.software_ptr = b.software.map(|i| softwares[i].clone());
                Arc::new(ic)
            })
            .collect();
        msd.data_processing_ptrs = self
            .dps
            .into_iter()
            .map(|d| {
                let mut dp = DataProcessing::new(d.id);
                dp.processing_methods = d
                    .methods
                    .into_iter()
                    .map(|m| {
                        let mut pm = m.pm;
                        if let Some(i) = m.software {
                            pm.software_ptr = Some(softwares[i].clone());
                        }
                        pm
                    })
                    .collect();
                Arc::new(dp)
            })
            .collect();
        msd
    }
}

/// pwiz `id::getDefaultNativeIDFormat` for the header so far (no default source file is
/// set while reading mzXML, so the first source file decides).
fn native_id_format_of(source_files: &[SourceFile]) -> CVID {
    source_files.first().map_or(CVID_Unknown, |sf| {
        sf.cv_param_child(MS_nativeID_format).cvid
    })
}

// ---------------------------------------------------------------------------
// header handlers
// ---------------------------------------------------------------------------

#[derive(Default)]
struct InstrumentFields {
    manufacturer: String,
    model: String,
    ionisation: String,
    analyzer: String,
    detector: String,
}

/// pwiz `Handler_msInstrument::startElement`.
fn ms_instrument_start(
    t: &Tag,
    b: &mut HeaderBuilder,
    ic: usize,
    f: &mut InstrumentFields,
) -> Result<()> {
    let value = t.string("value")?;
    match t.name.as_str() {
        "msInstrument" => *f = InstrumentFields::default(),
        "instrument" => {
            // older mzXML
            *f = InstrumentFields::default();
            f.manufacturer = t.string("manufacturer")?;
            f.model = t.string("model")?;
            f.ionisation = t.string("ionisation")?;
            f.analyzer = t.string("msType")?;
        }
        "msManufacturer" => f.manufacturer = value,
        "msModel" => f.model = value,
        "msIonisation" => f.ionisation = value,
        "msMassAnalyzer" => f.analyzer = value,
        "msDetector" => f.detector = value,
        "software" => {
            let sw = b.register_software(
                &t.string("type")?,
                &t.string("name")?,
                &t.string("version")?,
            )?;
            b.ics[ic].software = Some(sw);
        }
        // TODO (pwiz): msResolution, operator, nameValue and comment are not used
        "msResolution" | "operator" | "nameValue" | "comment" => {}
        other => {
            return Err(malformed(format!(
                "[SpectrumList_mzXML::Handler_msInstrument] Unexpected element name: {other}"
            )));
        }
    }
    Ok(())
}

/// pwiz `Handler_msInstrument::endElement` for msInstrument/instrument.
fn ms_instrument_end(ic: &mut InstrumentConfiguration, f: &mut InstrumentFields) -> Result<()> {
    ic.component_list
        .push(Component::new(ComponentType::Source, 1));
    ic.component_list
        .push(Component::new(ComponentType::Analyzer, 1));
    ic.component_list
        .push(Component::new(ComponentType::Detector, 1));

    legacy_set_manufacturer_and_model(ic, &f.manufacturer, &f.model);
    if crate::mzxml::common::instrument_model(ic) == "LTQ Orbitrap XL" && f.analyzer == "FTMS" {
        f.analyzer = "orbitrap".into(); // pwiz hack to set the LTQ Orbitrap XL analyzer
    }
    legacy_set(
        ic.component_list.source_mut(0)?,
        MS_ionization_type,
        "msIonisation",
        &f.ionisation,
    );
    legacy_set(
        ic.component_list.analyzer_mut(0)?,
        MS_mass_analyzer_type,
        "msMassAnalyzer",
        &f.analyzer,
    );
    legacy_set(
        ic.component_list.detector_mut(0)?,
        MS_detector_type,
        "msDetector",
        &f.detector,
    );
    Ok(())
}

/// pwiz `Handler_msInstrument`, delegated the element `tag` (msInstrument or instrument).
fn parse_ms_instrument(w: &mut Walker, tag: &Tag, b: &mut HeaderBuilder, ic: usize) -> Result<()> {
    let depth = w.depth() - usize::from(!tag.empty);
    let mut f = InstrumentFields::default();
    ms_instrument_start(tag, b, ic, &mut f)?;
    loop {
        match w.next()? {
            Ev::Start(t) => ms_instrument_start(&t, b, ic, &mut f)?,
            Ev::End(name) => {
                if name == "msInstrument" || name == "instrument" {
                    ms_instrument_end(&mut b.ics[ic].ic, &mut f)?;
                }
                if w.depth() <= depth {
                    return Ok(());
                }
            }
            Ev::Text(..) => {}
            Ev::Finished => return Ok(()),
        }
    }
}

/// pwiz `Handler_dataProcessing::startElement`.
fn data_processing_start(t: &Tag, b: &mut HeaderBuilder, has_centroid: &mut bool) -> Result<()> {
    match t.name.as_str() {
        "dataProcessing" => {
            let centroided = t.string("centroided")?;
            let deisotoped = t.string("deisotoped")?;
            *has_centroid = centroided == "1";
            // TODO (pwiz): term for charge-deconvolution?
            if *has_centroid || deisotoped == "1" {
                let mut pm = ProcessingMethod::default();
                if *has_centroid {
                    pm.set_cv(MS_peak_picking);
                }
                if deisotoped == "1" {
                    pm.set_cv(MS_deisotoping);
                }
                b.dps.push(DpB {
                    id: "dataProcessing".into(),
                    methods: vec![PmB { pm, software: None }],
                });
            }
        }
        "software" => {
            b.register_software(
                &t.string("type")?,
                &t.string("name")?,
                &t.string("version")?,
            )?;
        }
        // processingOperation's only attribute is a comment; comments are ignored
        "processingOperation" | "comment" => {}
        other => {
            return Err(malformed(format!(
                "[Serializer_mzXML::Handler_dataProcessing] Unexpected element name: {other}"
            )));
        }
    }
    Ok(())
}

/// pwiz `Handler_dataProcessing` for one `dataProcessing` element. `has_centroid` persists
/// across elements, as the pwiz handler member does.
fn parse_data_processing(
    w: &mut Walker,
    tag: &Tag,
    b: &mut HeaderBuilder,
    has_centroid: &mut bool,
) -> Result<()> {
    let depth = w.depth() - usize::from(!tag.empty);
    data_processing_start(tag, b, has_centroid)?;
    loop {
        match w.next()? {
            Ev::Start(t) => data_processing_start(&t, b, has_centroid)?,
            Ev::End(_) => {
                if w.depth() <= depth {
                    return Ok(());
                }
            }
            Ev::Text(..) => {}
            Ev::Finished => return Ok(()),
        }
    }
}

/// pwiz `Handler_mzXML`: parses the header from the start of the document. Returns the
/// `hasCentroidDataProcessing` flag (false if no scan, index or sha1 was reached).
fn parse_header(src: &Source, b: &mut HeaderBuilder) -> Result<bool> {
    let mut w = Walker::new(src, 0, 1 << 16);
    let mut has_centroid_dp = false;
    loop {
        let tag = match w.next()? {
            Ev::Start(t) => t,
            Ev::Finished => return Ok(false),
            Ev::End(_) | Ev::Text(..) => continue,
        };
        match tag.name.as_str() {
            "mzXML" | "msRun" => {}
            "parentFile" => b.process_parent_file(
                &tag.string("fileName")?,
                &tag.string("fileType")?,
                &tag.string("fileSha1")?,
            )?,
            "msInstrument" | "instrument" => {
                let mut id = tag.string("msInstrumentID")?;
                if id.is_empty() {
                    id = tag.string("id")?;
                }
                if id.is_empty() {
                    id = tag.string("ID")?; // hack: id or ID
                }
                if id.is_empty() {
                    id = "IC1".into(); // xml:ID cannot be empty
                }
                b.ics.push(IcB {
                    ic: InstrumentConfiguration::new(id),
                    software: None,
                });
                let ic = b.ics.len() - 1;
                parse_ms_instrument(&mut w, &tag, b, ic)?;
            }
            "dataProcessing" => parse_data_processing(&mut w, &tag, b, &mut has_centroid_dp)?,
            "scan" | "index" | "sha1" => {
                // all file-level metadata has been parsed, but there are some gaps to fill
                b.fill_in_metadata()?;
                return Ok(has_centroid_dp);
            }
            other => {
                return Err(malformed(format!(
                    "[Serializer_mzXML::Handler_mzXML] Unexpected element name: {other}"
                )));
            }
        }
    }
}

/// pwiz `HandlerScanFileContent`: the spectrum types and representations in the file,
/// from the `<scan>` start tag at each indexed offset.
fn scan_file_content(
    src: &Source,
    index: &[SpectrumIdentity],
    has_centroid_dp: bool,
) -> Result<ParamContainer> {
    let mut fc = ParamContainer::default();
    let mut has_centroid_scan = false;
    let mut has_profile_scan = false;
    for si in index {
        let mut w = Walker::new(src, si.source_file_position.max(0) as u64, 4096);
        let tag = loop {
            match w.next()? {
                Ev::Start(t) => break Some(t),
                Ev::Finished => break None,
                _ => {}
            }
        };
        let Some(tag) = tag else { continue };
        if tag.name != "scan" {
            return Err(malformed(
                "[Serializer_mzXML::HandlerScanFileContent] Index offset does not point at <scan> element.",
            ));
        }
        let ms_level = tag.string("msLevel")?;
        let ms_level = ms_level.trim();
        let scan_type = tag.string("scanType")?.to_lowercase();
        let centroided = tag.string("centroided")?;

        // set spectrum type by scanType attribute (assume MSn/Full if absent)
        if scan_type.is_empty() || scan_type == "full" || scan_type == "zoom" {
            fc.set_cv(if ms_level == "1" {
                MS_MS1_spectrum
            } else {
                MS_MSn_spectrum
            });
        } else if scan_type == "q1" {
            fc.set_cv(MS_precursor_ion_spectrum);
        } else if scan_type == "q3" {
            fc.set_cv(MS_product_ion_spectrum);
        }
        // sim, srm, mrm, multiplereaction, crm: SIM/SRM spectra are accessed as chromatograms

        if !has_centroid_scan || !has_profile_scan {
            if centroided.is_empty() {
                // the global data processing decides the default representation
                if !has_centroid_scan && has_centroid_dp {
                    has_centroid_scan = true;
                    fc.set_cv(MS_centroid_spectrum);
                } else if !has_profile_scan && !has_centroid_dp {
                    has_profile_scan = true;
                    fc.set_cv(MS_profile_spectrum);
                }
            } else if !has_centroid_scan && centroided == "1" {
                has_centroid_scan = true;
                fc.set_cv(MS_centroid_spectrum);
            } else if !has_profile_scan && centroided == "0" {
                has_profile_scan = true;
                fc.set_cv(MS_profile_spectrum);
            }
        }
    }
    Ok(fc)
}

/// pwiz `Serializer_mzXML::read(is, msd)`: header, spectrum list (with the index read from
/// `<indexOffset>` when `indexed`, else built by scanning), and file content. The spectrum
/// list is bound to the returned header; readers that change the header afterwards (as
/// [`read_mzxml`] does) rebind it.
pub fn serializer_read(src: Arc<Source>, indexed: bool) -> Result<MSData> {
    let (mut msd, index) = serializer_read_parts(&src, indexed)?;
    let list = SpectrumListMzXML::from_index(src, index, &msd)?;
    msd.run.spectrum_list_ptr = Some(Arc::new(list));
    Ok(msd)
}

fn serializer_read_parts(src: &Source, indexed: bool) -> Result<(MSData, Vec<SpectrumIdentity>)> {
    let mut b = HeaderBuilder::default();
    let has_centroid_dp = parse_header(src, &mut b)?;
    let native_id_format = native_id_format_of(&b.source_files);
    let index = crate::mzxml::list::build_index(src, native_id_format, indexed)?;
    let fc = scan_file_content(src, &index, has_centroid_dp)?;
    Ok((b.build(fc), index))
}

// ---------------------------------------------------------------------------
// Reader_mzXML
// ---------------------------------------------------------------------------

/// pwiz `fillInCommonMetadata` (DefaultReaderList.cpp): appends the input as a source file,
/// resets the CV list, adds the ProteoWizard software, and returns the
/// `pwiz_Reader_conversion` data processing that becomes the spectrum list's default.
pub fn fill_in_common_metadata(filename: &str, msd: &mut MSData) -> DataProcessingPtr {
    let p = std::path::Path::new(filename);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = p.parent().unwrap_or(std::path::Path::new(""));
    let complete = if parent.as_os_str().is_empty() {
        std::env::current_dir().unwrap_or_default()
    } else {
        std::path::absolute(parent).unwrap_or_else(|_| parent.to_path_buf())
    };
    msd.file_description
        .source_file_ptrs
        .push(Arc::new(SourceFile::new(
            name.clone(),
            name,
            format!("file:///{}", complete.to_string_lossy()),
        )));
    msd.cvs = default_cv_list();
    let software = crate::mzml::write::get_software_pwiz(
        &mut msd.software_ptrs,
        crate::mzml::write::PWIZ_VERSION,
    );

    let mut dp = DataProcessing::new("pwiz_Reader_conversion");
    let mut pm = ProcessingMethod {
        software_ptr: Some(software),
        ..Default::default()
    };
    pm.cv_params.push(MS_Conversion_to_mzML.into());
    dp.processing_methods.push(pm);

    // the file-level ids can't be empty (bfs::basename: name without its last extension)
    if msd.id.is_empty() || msd.run.id.is_empty() {
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        msd.id = stem.clone();
        msd.run.id = stem;
    }
    Arc::new(dp)
}

/// pwiz `Reader_mzXML::read` on an opened source: the run of an mzXML document, with
/// `filename` recorded as its source file.
pub fn read_mzxml_source(src: Arc<Source>, filename: &str) -> Result<MSData> {
    let (mut msd, index) = serializer_read_parts(&src, true)?;
    let dp = fill_in_common_metadata(filename, &mut msd);
    {
        let sf = Arc::make_mut(
            msd.file_description
                .source_file_ptrs
                .last_mut()
                .expect("source file appended"),
        );
        sf.set_cv(MS_scan_number_only_nativeID_format);
        sf.set_cv(MS_ISB_mzXML_format);
    }
    // the pwiz list holds `const MSData&`, so spectra see the completed header
    let mut list = SpectrumListMzXML::from_index(src, index, &msd)?;
    list.set_data_processing_ptr(Some(dp));
    msd.run.spectrum_list_ptr = Some(Arc::new(list) as SpectrumListPtr);
    Ok(msd)
}

/// pwiz `Reader_mzXML::read(filename, head, result, runIndex)`.
pub fn read_mzxml(filename: &str, run_index: usize) -> Result<MSData> {
    if run_index != 0 {
        return Err(Error::Unsupported(
            "[Reader_mzXML::read] multiple runs not supported".into(),
        ));
    }
    let src = Arc::new(Source::open(filename)?);
    read_mzxml_source(src, filename)
}

/// The mzXML reader. pwiz: `Reader_mzXML`.
#[derive(Clone, Copy, Debug, Default)]
pub struct MzXMLReader;

impl Reader for MzXMLReader {
    fn type_name(&self) -> &'static str {
        "mzXML"
    }

    /// pwiz `Reader_mzXML::identify`: the root element is `mzXML` or `msRun`.
    fn identify(&self, _path: &str, head: &[u8]) -> Option<&'static str> {
        match xml_root_element(head).as_deref() {
            Some("mzXML") | Some("msRun") => Some("mzXML"),
            _ => None,
        }
    }

    fn read(
        &self,
        path: &str,
        _head: &[u8],
        run_index: usize,
        _config: &ReaderConfig,
    ) -> Result<MSData> {
        read_mzxml(path, run_index)
    }
}

#[cfg(test)]
mod tests {
    // Ported from ProteoWizard pwiz/data/msdata/LegacyAdapterTest.cpp at ed8dc8a (Apache-2.0).
    // See NOTICE.
    use super::*;
    use crate::mzxml::common::{
        instrument_analyzer, instrument_detector, instrument_ionisation, instrument_manufacturer,
        instrument_model, software_name, software_type,
    };

    #[test]
    fn model_and_manufacturer() {
        let mut ic = InstrumentConfiguration::default();
        assert!(ic.cv_params.is_empty() && ic.user_params.is_empty());
        // set, replace by an unknown model, and back: no parameter of the previous model stays
        for (manufacturer, model, counts, expected) in [
            ("dummy", "LTQ-FT", (1, 0), ("Thermo Scientific", "LTQ FT")),
            ("doobie", "420", (0, 2), ("doobie", "420")),
            ("dummy", "LTQ-FT", (1, 0), ("Thermo Scientific", "LTQ FT")),
        ] {
            legacy_set_manufacturer_and_model(&mut ic, manufacturer, model);
            assert_eq!((ic.cv_params.len(), ic.user_params.len()), counts);
            assert_eq!(instrument_manufacturer(&ic).unwrap(), expected.0);
            assert_eq!(instrument_model(&ic), expected.1);
        }
    }

    /// testIonisation, testAnalyzer and testDetector: one component type, its accessor and its
    /// (value, translated name or None) cases.
    fn check_component(
        kind: ComponentType,
        cvid: CVID,
        user_param: &str,
        get: fn(&InstrumentConfiguration) -> String,
        cases: &[(&str, Option<&str>)],
    ) {
        let mut ic = InstrumentConfiguration::default();
        assert_eq!(get(&ic), "Unknown"); // an empty component list is legal
        ic.component_list.push(Component::new(kind, 2));
        assert_eq!(get(&ic), "Unknown");
        for (value, translated) in cases {
            let component = &mut ic.component_list[0];
            legacy_set(component, cvid, user_param, value);
            let counts = (component.cv_params.len(), component.user_params.len());
            assert_eq!(counts, if translated.is_some() { (1, 0) } else { (0, 1) });
            assert_eq!(get(&ic), translated.unwrap_or(value));
        }
    }

    #[test]
    fn ionisation_analyzer_detector() {
        check_component(
            ComponentType::Source,
            MS_ionization_type,
            "msIonisation",
            instrument_ionisation,
            &[
                (" esi\t", Some("electrospray ionization")),
                ("goober", None),
                (" Electrospray-Ionization", Some("electrospray ionization")),
            ],
        );
        check_component(
            ComponentType::Analyzer,
            MS_mass_analyzer_type,
            "msMassAnalyzer",
            instrument_analyzer,
            &[
                ("IT", Some("ion trap")),
                ("goober", None),
                (" qit", Some("quadrupole ion trap")),
            ],
        );
        check_component(
            ComponentType::Detector,
            MS_detector_type,
            "msDetector",
            instrument_detector,
            &[
                ("emt", Some("electron multiplier tube")),
                ("goober", None),
                (" Electron   Multiplier ", Some("electron multiplier")),
            ],
        );
    }

    /// testSoftware, through the reader's `registerSoftware`, which calls the adapter's setters.
    #[test]
    fn software() {
        for (name, cvid, expected) in [
            (" XcaLibur  ", MS_Xcalibur, "Xcalibur"),
            ("goober", CVID_Unknown, "goober"),
        ] {
            let mut b = HeaderBuilder::default();
            b.register_software("analysis", name, "4.20").unwrap();
            let msd = b.build(ParamContainer::default());
            let software = &msd.software_ptrs[0];
            assert_eq!(software.cv_param_child(MS_software).cvid, cvid);
            assert_eq!(software_name(software, software, &msd), expected);
            assert_eq!(software.version, "4.20");
            assert_eq!(software_type(software, &msd), "analysis");
        }
    }
}
