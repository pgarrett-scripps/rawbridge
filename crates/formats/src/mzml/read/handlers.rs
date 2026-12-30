// Ported from ProteoWizard pwiz/data/msdata/IO.cpp (the read handlers) at ed8dc8a (Apache-2.0). See NOTICE.

//! mzML element handlers: pwiz `IO::Handler*` and `IO::read` for the header
//! (`IO::read(is, msd, IgnoreSpectrumList)`), one spectrum and one chromatogram.
//!
//! Each handler mirrors its pwiz counterpart: which elements it accepts, which it
//! passes through to its own children ("Ok" containers such as `precursorList`),
//! which it delegates, and the exact attribute handling (references are created as
//! id-only placeholders and resolved afterwards, as pwiz does).

use crate::mzml::read::sax::{Handler, Status, Tag, XmlReader, delegate};
use rawbridge_msdata::model::cv::{
    CVID, CVID_Unknown, MS_binary_data_compression_type, MS_binary_data_type,
    MS_truncation__delta_prediction_and_zlib_compression,
    MS_truncation__linear_prediction_and_zlib_compression, cv_is_a, cv_term_info,
    cv_term_info_by_id,
};
use rawbridge_msdata::model::references::{Resolve, resolve_refs};
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::{ArrayKind, DecodedArray, Format, TermClass};
use std::collections::HashMap;
use std::io::BufRead;
use std::sync::Arc;

fn rt(msg: impl Into<String>) -> Error {
    Error::Runtime(msg.into())
}

/// pwiz `cvTermInfo(accession).cvid`.
pub(crate) fn cvid_of(accession: &str) -> Result<CVID> {
    cv_term_info_by_id(accession)
        .map(|t| t.cvid)
        .map_err(|e| rt(e.0))
}

/// Placeholder reference holding only an id (pwiz `"note: placeholder"`).
fn placeholder<T>(id: String, make: impl FnOnce(String) -> T) -> Option<Arc<T>> {
    (!id.is_empty()).then(|| Arc::new(make(id)))
}

// ---------------------------------------------------------------------------
// params
// ---------------------------------------------------------------------------

struct HCVParam<'a>(&'a mut CVParam);

impl<R: BufRead> Handler<R> for HCVParam<'_> {
    fn start(&mut self, _x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name != "cvParam" {
            return Err(rt(format!(
                "[IO::HandlerCVParam] Unexpected element name: {}",
                tag.name
            )));
        }
        if let Some(acc) = tag.raw_string("accession")? {
            self.0.cvid = cvid_of(&acc)?;
        }
        self.0.value = tag.string("value")?;
        if let Some(acc) = tag.raw_string("unitAccession")? {
            self.0.units = cvid_of(&acc)?;
        }
        Ok(Status::Ok)
    }
}

struct HUserParam<'a>(&'a mut UserParam);

impl<R: BufRead> Handler<R> for HUserParam<'_> {
    fn start(&mut self, _x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name != "userParam" {
            return Err(rt(format!(
                "[IO::HandlerUserParam] Unexpected element name: {}",
                tag.name
            )));
        }
        self.0.name = tag.string("name")?;
        self.0.value = tag.string("value")?;
        self.0.type_ = tag.string("type")?;
        let unit = tag.string("unitAccession")?;
        if !unit.is_empty() {
            self.0.units = cvid_of(&unit)?;
        }
        Ok(Status::Ok)
    }
}

/// pwiz `HandlerParamContainer::startElement`.
fn pc_start<R: BufRead>(
    pc: &mut ParamContainer,
    x: &mut XmlReader<R>,
    tag: &Tag,
) -> Result<Status> {
    match tag.name.as_str() {
        "cvParam" => {
            pc.cv_params.push(CVParam::default());
            let p = pc.cv_params.last_mut().expect("just pushed");
            delegate(x, &mut HCVParam(p), tag)
        }
        "userParam" => {
            pc.user_params.push(UserParam::default());
            let p = pc.user_params.last_mut().expect("just pushed");
            delegate(x, &mut HUserParam(p), tag)
        }
        "referenceableParamGroupRef" => {
            let id = tag.xml_id("ref")?;
            if !id.is_empty() {
                pc.param_group_ptrs.push(Arc::new(ParamGroup::new(id)));
            }
            Ok(Status::Ok)
        }
        other => Err(rt(format!(
            "[IO::HandlerParamContainer] Unknown element {other}"
        ))),
    }
}

/// pwiz `HandlerNamedParamContainer`.
struct HNamed<'a> {
    name: &'static str,
    pc: &'a mut ParamContainer,
}

impl<R: BufRead> Handler<R> for HNamed<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name == self.name {
            return Ok(Status::Ok);
        }
        pc_start(self.pc, x, tag)
    }
}

fn named<R: BufRead>(
    name: &'static str,
    pc: &mut ParamContainer,
    x: &mut XmlReader<R>,
    tag: &Tag,
) -> Result<Status> {
    delegate(x, &mut HNamed { name, pc }, tag)
}

// ---------------------------------------------------------------------------
// header objects
// ---------------------------------------------------------------------------

struct HCv<'a>(&'a mut CV);

impl<R: BufRead> Handler<R> for HCv<'_> {
    fn start(&mut self, _x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name != "cv" {
            return Err(rt(format!(
                "[IO::HandlerCV] Unexpected element name: {}",
                tag.name
            )));
        }
        self.0.id = tag.xml_id("id")?;
        self.0.full_name = tag.string("fullName")?;
        self.0.version = tag.string("version")?;
        self.0.uri = tag.string("URI")?;
        Ok(Status::Ok)
    }
}

struct HSourceFile<'a>(&'a mut SourceFile);

impl<R: BufRead> Handler<R> for HSourceFile<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name == "sourceFile" {
            self.0.id = tag.xml_id("id")?;
            self.0.name = tag.string("name")?;
            self.0.location = tag.string("location")?;
            return Ok(Status::Ok);
        }
        pc_start(&mut self.0.params, x, tag)
    }
}

struct HFileDescription<'a>(&'a mut FileDescription);

impl<R: BufRead> Handler<R> for HFileDescription<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let fd = &mut *self.0;
        match tag.name.as_str() {
            "fileDescription" | "sourceFileList" => Ok(Status::Ok),
            "fileContent" => named("fileContent", &mut fd.file_content.params, x, tag),
            "sourceFile" => {
                let mut sf = SourceFile::default();
                let status = delegate(x, &mut HSourceFile(&mut sf), tag)?;
                fd.source_file_ptrs.push(Arc::new(sf));
                Ok(status)
            }
            "contact" => {
                fd.contacts.push(Contact::default());
                let c = fd.contacts.last_mut().expect("just pushed");
                named("contact", &mut c.params, x, tag)
            }
            other => Err(rt(format!(
                "[IO::HandlerFileDescription] Unknown element {other}"
            ))),
        }
    }
}

struct HParamGroup<'a>(&'a mut ParamGroup);

impl<R: BufRead> Handler<R> for HParamGroup<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name == "referenceableParamGroup" {
            self.0.id = tag.xml_id("id")?;
            return Ok(Status::Ok);
        }
        pc_start(&mut self.0.params, x, tag)
    }
}

struct HSample<'a>(&'a mut Sample);

impl<R: BufRead> Handler<R> for HSample<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name == "sample" {
            self.0.id = tag.xml_id("id")?;
            self.0.name = tag.string("name")?;
            return Ok(Status::Ok);
        }
        pc_start(&mut self.0.params, x, tag)
    }
}

struct HComponent<'a>(&'a mut Component);

impl<R: BufRead> Handler<R> for HComponent<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if matches!(tag.name.as_str(), "source" | "analyzer" | "detector") {
            self.0.order = tag.i32_or_zero("order")?;
            return Ok(Status::Ok);
        }
        pc_start(&mut self.0.params, x, tag)
    }
}

struct HComponentList<'a>(&'a mut ComponentList);

impl<R: BufRead> Handler<R> for HComponentList<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let t = match tag.name.as_str() {
            "componentList" => return Ok(Status::Ok),
            "source" => ComponentType::Source,
            "analyzer" => ComponentType::Analyzer,
            "detector" => ComponentType::Detector,
            other => {
                return Err(rt(format!(
                    "[IO::HandlerComponentList] Unexpected element name: {other}"
                )));
            }
        };
        self.0.push(Component::new(t, 1));
        let c = self.0.last_mut().expect("just pushed");
        delegate(x, &mut HComponent(c), tag)
    }
}

struct HSoftware<'a> {
    software: &'a mut Software,
    version: i32,
}

impl<R: BufRead> Handler<R> for HSoftware<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name == "software" {
            self.software.id = tag.xml_id("id")?;
            self.software.version = tag.string("version")?;
            return Ok(Status::Ok);
        }
        // mzML 1.0
        if self.version == 1 && tag.name == "softwareParam" {
            let acc = tag.string("accession")?;
            if !acc.is_empty() {
                self.software.params.set_cv(cvid_of(&acc)?);
            }
            self.software.version = tag.string("version")?;
            return Ok(Status::Ok);
        }
        pc_start(&mut self.software.params, x, tag)
    }
}

struct HInstrumentConfiguration<'a>(&'a mut InstrumentConfiguration);

impl<R: BufRead> Handler<R> for HInstrumentConfiguration<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let ic = &mut *self.0;
        match tag.name.as_str() {
            "instrumentConfiguration" => {
                ic.id = tag.xml_id("id")?;
                Ok(Status::Ok)
            }
            "componentList" => delegate(x, &mut HComponentList(&mut ic.component_list), tag),
            "softwareRef" => {
                if let Some(s) = placeholder(tag.xml_id("ref")?, Software::new) {
                    ic.software_ptr = Some(s);
                }
                Ok(Status::Ok)
            }
            _ => pc_start(&mut ic.params, x, tag),
        }
    }
}

struct HProcessingMethod<'a> {
    pm: &'a mut ProcessingMethod,
    default_software_ref: &'a str,
}

impl<R: BufRead> Handler<R> for HProcessingMethod<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name == "processingMethod" {
            self.pm.order = tag.i32_or_zero("order")?;
            let software_ref = tag.xml_id("softwareRef")?;
            if !software_ref.is_empty() {
                self.pm.software_ptr = Some(Arc::new(Software::new(software_ref)));
            } else if !self.default_software_ref.is_empty() {
                self.pm.software_ptr = Some(Arc::new(Software::new(self.default_software_ref)));
            }
            return Ok(Status::Ok);
        }
        pc_start(&mut self.pm.params, x, tag)
    }
}

struct HDataProcessing<'a> {
    dp: &'a mut DataProcessing,
    version: i32,
    default_software_ref: String,
}

impl<R: BufRead> Handler<R> for HDataProcessing<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        match tag.name.as_str() {
            "dataProcessing" => {
                self.dp.id = tag.xml_id("id")?;
                // mzML 1.0
                if self.version == 1 {
                    let software_ref = tag.string("softwareRef")?;
                    if !software_ref.is_empty() {
                        self.default_software_ref = software_ref;
                    }
                }
                Ok(Status::Ok)
            }
            "processingMethod" => {
                self.dp.processing_methods.push(ProcessingMethod::default());
                let pm = self.dp.processing_methods.last_mut().expect("just pushed");
                delegate(
                    x,
                    &mut HProcessingMethod {
                        pm,
                        default_software_ref: &self.default_software_ref,
                    },
                    tag,
                )
            }
            other => Err(rt(format!(
                "[IO::HandlerDataProcessing] Unexpected element name: {other}"
            ))),
        }
    }
}

struct HScanSettings<'a> {
    ss: &'a mut ScanSettings,
    version: i32,
}

impl<R: BufRead> Handler<R> for HScanSettings<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let name = tag.name.as_str();
        if (self.version == 1 && name == "acquisitionSettings") || name == "scanSettings" {
            self.ss.id = tag.xml_id("id")?;
            return Ok(Status::Ok);
        }
        match name {
            "sourceFileRefList" | "targetList" => Ok(Status::Ok),
            "sourceFileRef" => {
                let r = tag.xml_id("ref")?;
                if !r.is_empty() {
                    self.ss
                        .source_file_ptrs
                        .push(Arc::new(SourceFile::new(r, "", "")));
                }
                Ok(Status::Ok)
            }
            "target" => {
                self.ss.targets.push(Target::default());
                let t = self.ss.targets.last_mut().expect("just pushed");
                named("target", &mut t.params, x, tag)
            }
            other => Err(rt(format!(
                "[IO::HandlerScanSettings] Unexpected element name: {other}"
            ))),
        }
    }
}

// ---------------------------------------------------------------------------
// spectrum parts
// ---------------------------------------------------------------------------

struct HPrecursor<'a> {
    precursor: &'a mut Precursor,
    version: i32,
    legacy: Option<&'a HashMap<String, String>>,
}

impl<R: BufRead> Handler<R> for HPrecursor<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let p = &mut *self.precursor;
        match tag.name.as_str() {
            "precursor" => {
                p.spectrum_id = tag.string("spectrumRef")?; // not an XML:IDREF
                p.external_spectrum_id = tag.string("externalSpectrumID")?;
                // mzML 1.0
                if self.version == 1
                    && !p.spectrum_id.is_empty()
                    && let Some(native) = self.legacy.and_then(|m| m.get(&p.spectrum_id))
                {
                    p.spectrum_id = native.clone();
                }
                if let Some(sf) = placeholder(tag.xml_id("sourceFileRef")?, |id| {
                    SourceFile::new(id, "", "")
                }) {
                    p.source_file_ptr = Some(sf);
                }
                Ok(Status::Ok)
            }
            "isolationWindow" => named("isolationWindow", &mut p.isolation_window.params, x, tag),
            "selectedIon" => {
                p.selected_ions.push(SelectedIon::default());
                let si = p.selected_ions.last_mut().expect("just pushed");
                named("selectedIon", &mut si.params, x, tag)
            }
            "activation" => named("activation", &mut p.activation.params, x, tag),
            "selectedIonList" => Ok(Status::Ok),
            _ => pc_start(&mut p.params, x, tag),
        }
    }
}

struct HProduct<'a>(&'a mut Product);

impl<R: BufRead> Handler<R> for HProduct<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        match tag.name.as_str() {
            "product" => Ok(Status::Ok),
            "isolationWindow" => named(
                "isolationWindow",
                &mut self.0.isolation_window.params,
                x,
                tag,
            ),
            other => Err(rt(format!("[IO::HandlerProduct] Unknown element {other}"))),
        }
    }
}

struct HScan<'a> {
    scan: &'a mut Scan,
    version: i32,
}

impl<R: BufRead> Handler<R> for HScan<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let scan = &mut *self.scan;
        match tag.name.as_str() {
            "scan" => {
                scan.spectrum_id = tag.string("spectrumRef")?; // not an XML:IDREF
                scan.external_spectrum_id = tag.string("externalSpectrumID")?;
                if let Some(sf) = placeholder(tag.xml_id("sourceFileRef")?, |id| {
                    SourceFile::new(id, "", "")
                }) {
                    scan.source_file_ptr = Some(sf);
                }
                if let Some(ic) = placeholder(
                    tag.xml_id("instrumentConfigurationRef")?,
                    InstrumentConfiguration::new,
                ) {
                    scan.instrument_configuration_ptr = Some(ic);
                }
                Ok(Status::Ok)
            }
            "acquisition" if self.version == 1 => {
                // spectrumRef, externalNativeID and externalSpectrumID are mutually exclusive
                scan.spectrum_id = tag.string("spectrumRef")?;
                if scan.spectrum_id.is_empty() {
                    let external_native_id = tag.string("externalNativeID")?;
                    if external_native_id.is_empty() {
                        scan.external_spectrum_id = tag.string("externalSpectrumID")?;
                    } else if external_native_id.parse::<i32>().is_ok() {
                        scan.external_spectrum_id = format!("scan={external_native_id}");
                    } else {
                        scan.external_spectrum_id = external_native_id;
                    }
                }
                if let Some(sf) = placeholder(tag.xml_id("sourceFileRef")?, |id| {
                    SourceFile::new(id, "", "")
                }) {
                    scan.source_file_ptr = Some(sf);
                }
                Ok(Status::Ok)
            }
            "scanWindowList" => Ok(Status::Ok),
            "scanWindow" => {
                scan.scan_windows.push(ScanWindow::default());
                let w = scan.scan_windows.last_mut().expect("just pushed");
                named("scanWindow", &mut w.params, x, tag)
            }
            _ => pc_start(&mut scan.params, x, tag),
        }
    }
}

struct HScanList<'a> {
    scan_list: &'a mut ScanList,
    version: i32,
}

impl<R: BufRead> Handler<R> for HScanList<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        match tag.name.as_str() {
            "scanList" | "acquisitionList" => Ok(Status::Ok),
            "scan" | "acquisition" => {
                self.scan_list.scans.push(Scan::default());
                let scan = self.scan_list.scans.last_mut().expect("just pushed");
                delegate(
                    x,
                    &mut HScan {
                        scan,
                        version: self.version,
                    },
                    tag,
                )
            }
            _ => pc_start(&mut self.scan_list.params, x, tag),
        }
    }
}

// ---------------------------------------------------------------------------
// binary data arrays
// ---------------------------------------------------------------------------

/// pwiz `IO::BinaryDataFlag` (`ReadBinaryDataOnly` is handled by the list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinaryDataFlag {
    IgnoreBinaryData,
    ReadBinaryData,
}

/// CV-backed term classifier for [`rawbridge_msdata::numcodec::config_from_terms`]: children of
/// MS:1000518 (binary data type) and MS:1000572 (binary data compression type).
pub(crate) fn classify(accession: &str) -> TermClass {
    match cv_term_info_by_id(accession) {
        Ok(t) if t.cvid != CVID_Unknown => {
            if cv_is_a(t.cvid, MS_binary_data_type) {
                TermClass::DataType
            } else if cv_is_a(t.cvid, MS_binary_data_compression_type) {
                TermClass::Compression
            } else {
                TermClass::Other
            }
        }
        _ => TermClass::Other,
    }
}

/// pwiz `HandlerBinaryDataArray::getConfig` term extraction: removes the encoding
/// cvParams from the array's own params (the first truncation terms, the first
/// binary data type, every compression term) and returns all encoding accessions,
/// own first, then those found through param groups (which are not removed).
pub(crate) fn extract_encoding_terms(pc: &mut ParamContainer) -> Vec<&'static str> {
    let mut taken: Vec<CVID> = Vec::new();
    let take_first = |pc: &mut ParamContainer, parent: CVID| -> Option<CVID> {
        let i = pc.cv_params.iter().position(|p| cv_is_a(p.cvid, parent))?;
        Some(pc.cv_params.remove(i).cvid)
    };
    let mut terms: Vec<CVID> = Vec::new();
    for parent in [
        MS_truncation__linear_prediction_and_zlib_compression,
        MS_truncation__delta_prediction_and_zlib_compression,
        MS_binary_data_type,
    ] {
        match take_first(pc, parent) {
            Some(c) => taken.push(c),
            None => {
                let c = pc.cv_param_child(parent).cvid;
                if c != CVID_Unknown {
                    terms.push(c);
                }
            }
        }
    }
    let mut compression = Vec::new();
    while let Some(c) = take_first(pc, MS_binary_data_compression_type) {
        compression.push(c);
    }
    compression.extend(
        pc.cv_param_children(MS_binary_data_compression_type)
            .into_iter()
            .map(|p| p.cvid),
    );
    taken
        .into_iter()
        .chain(terms)
        .chain(compression)
        .map(|c| cv_term_info(c).id)
        .collect()
}

struct HBinaryDataArray<'a> {
    bdas: &'a mut Vec<BinaryDataArrayPtr>,
    idas: &'a mut Vec<IntegerDataArrayPtr>,
    /// Spectra resolve the array's param groups before reading the encoding
    /// (pwiz passes `msd` only for spectra).
    referents: Option<&'a Referents>,
    default_array_length: usize,
    flag: BinaryDataFlag,
    pc: ParamContainer,
    dp: Option<DataProcessingPtr>,
    array_length: usize,
    encoded_length: usize,
    terms: Vec<&'static str>,
    current: Option<ArrayKind>,
}

impl<R: BufRead> Handler<R> for HBinaryDataArray<'_> {
    fn parse_characters(&self) -> bool {
        true
    }

    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        match tag.name.as_str() {
            "binaryDataArray" => {
                self.pc.clear();
                self.dp = placeholder(tag.xml_id("dataProcessingRef")?, DataProcessing::new);
                self.encoded_length = tag.usize_or("encodedLength", 0, false)?;
                self.array_length =
                    tag.usize_or("arrayLength", self.default_array_length, false)?;
                Ok(Status::Ok)
            }
            "binary" => {
                if let Some(r) = self.referents {
                    resolve_refs(&mut self.pc.param_group_ptrs, &r.param_group_ptrs)?;
                }
                let mut pc = std::mem::take(&mut self.pc);
                self.terms = extract_encoding_terms(&mut pc);
                let (_, kind) = rawbridge_msdata::numcodec::config_from_terms(
                    self.terms.iter().copied(),
                    Format::MzML,
                    classify,
                )
                .map_err(|e| rt(e.to_string()))?;
                match kind {
                    ArrayKind::Float => self.bdas.push(Arc::new(BinaryDataArray {
                        data_processing_ptr: self.dp.clone(),
                        data: Vec::new(),
                        params: pc,
                    })),
                    ArrayKind::Integer => self.idas.push(Arc::new(IntegerDataArray {
                        data_processing_ptr: self.dp.clone(),
                        data: Vec::new(),
                        params: pc,
                    })),
                }
                self.current = Some(kind);
                Ok(Status::Ok)
            }
            _ => pc_start(&mut self.pc, x, tag),
        }
    }

    fn characters(&mut self, text: &[u8], pos: u64) -> Result<Status> {
        if self.flag == BinaryDataFlag::IgnoreBinaryData {
            return Ok(Status::Ok);
        }
        let Some(kind) = self.current else {
            return Err(rt(format!(
                "[IO::HandlerBinaryDataArray] At position {pos}: text outside <binary>."
            )));
        };
        let decoded = rawbridge_msdata::numcodec::decode(
            text,
            self.terms.iter().copied(),
            Format::MzML,
            classify,
            Some(self.array_length),
        )
        .map_err(|e| rt(format!("{e} (at position {pos})")))?;
        match (kind, decoded) {
            (ArrayKind::Float, DecodedArray::Float(v)) => {
                let a = self.bdas.last_mut().expect("array created at <binary>");
                Arc::get_mut(a).expect("unshared new array").data = v;
            }
            (ArrayKind::Integer, DecodedArray::Integer(v)) => {
                let a = self.idas.last_mut().expect("array created at <binary>");
                Arc::get_mut(a).expect("unshared new array").data = v;
            }
            _ => {
                return Err(rt("[IO::HandlerBinaryDataArray] Unknown binary data type."));
            }
        }
        if text.len() != self.encoded_length {
            return Err(rt(format!(
                "[IO::HandlerBinaryDataArray] At position {pos}: encoded lengths differ."
            )));
        }
        Ok(Status::Ok)
    }
}

fn binary_data_array<R: BufRead>(
    x: &mut XmlReader<R>,
    tag: &Tag,
    bdas: &mut Vec<BinaryDataArrayPtr>,
    idas: &mut Vec<IntegerDataArrayPtr>,
    referents: Option<&Referents>,
    default_array_length: usize,
    flag: BinaryDataFlag,
) -> Result<Status> {
    delegate(
        x,
        &mut HBinaryDataArray {
            bdas,
            idas,
            referents,
            default_array_length,
            flag,
            pc: ParamContainer::default(),
            dp: None,
            array_length: 0,
            encoded_length: 0,
            terms: Vec::new(),
            current: None,
        },
        tag,
    )
}

// ---------------------------------------------------------------------------
// spectrum and chromatogram
// ---------------------------------------------------------------------------

/// pwiz `HandlerSpectrum`.
pub(crate) struct HSpectrum<'a> {
    pub spectrum: &'a mut Spectrum,
    pub flag: BinaryDataFlag,
    pub version: i32,
    pub legacy: Option<&'a HashMap<String, String>>,
    pub referents: Option<&'a Referents>,
}

impl<R: BufRead> Handler<R> for HSpectrum<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let s = &mut *self.spectrum;
        let v1 = self.version == 1;
        match tag.name.as_str() {
            "cvParam" => pc_start(&mut s.params, x, tag),
            "spectrum" => {
                s.identity.source_file_position = tag.pos as i64;
                s.identity.index = tag.usize_or("index", 0, true)?;
                s.identity.spot_id = tag.string("spotID")?;
                s.default_array_length = tag.usize_or("defaultArrayLength", 0, true)?;
                s.identity.id = tag.string("id")?; // not an XML:ID
                // mzML 1.0
                if v1 && let Some(native) = self.legacy.and_then(|m| m.get(&s.identity.id)) {
                    s.identity.id = native.clone();
                }
                if let Some(dp) = placeholder(tag.xml_id("dataProcessingRef")?, DataProcessing::new)
                {
                    s.data_processing_ptr = Some(dp);
                }
                if let Some(sf) = placeholder(tag.xml_id("sourceFileRef")?, |id| {
                    SourceFile::new(id, "", "")
                }) {
                    s.source_file_ptr = Some(sf);
                }
                Ok(Status::Ok)
            }
            "scanList" => delegate(
                x,
                &mut HScanList {
                    scan_list: &mut s.scan_list,
                    version: self.version,
                },
                tag,
            ),
            "acquisitionList" if v1 => delegate(
                x,
                &mut HScanList {
                    scan_list: &mut s.scan_list,
                    version: self.version,
                },
                tag,
            ),
            "precursorList" | "productList" | "binaryDataArrayList" => Ok(Status::Ok),
            "precursor" => {
                s.precursors.push(Precursor::default());
                let precursor = s.precursors.last_mut().expect("just pushed");
                delegate(
                    x,
                    &mut HPrecursor {
                        precursor,
                        version: self.version,
                        legacy: self.legacy,
                    },
                    tag,
                )
            }
            "product" => {
                s.products.push(Product::default());
                let p = s.products.last_mut().expect("just pushed");
                delegate(x, &mut HProduct(p), tag)
            }
            "binaryDataArray" => binary_data_array(
                x,
                tag,
                &mut s.binary_data_array_ptrs,
                &mut s.integer_data_array_ptrs,
                self.referents,
                s.default_array_length,
                self.flag,
            ),
            // mzML 1.0: params in <spectrumDescription> belong to the spectrum
            "spectrumDescription" if v1 => Ok(Status::Ok),
            "scan" if v1 => {
                s.scan_list.scans.push(Scan::default());
                let scan = s.scan_list.scans.last_mut().expect("just pushed");
                delegate(
                    x,
                    &mut HScan {
                        scan,
                        version: self.version,
                    },
                    tag,
                )
            }
            _ => pc_start(&mut s.params, x, tag),
        }
    }
}

/// pwiz `HandlerChromatogram` (pwiz parses chromatograms with schema version 0 and
/// without resolving array param groups before decoding: `referents` is `None` then).
pub(crate) struct HChromatogram<'a> {
    pub chromatogram: &'a mut Chromatogram,
    pub flag: BinaryDataFlag,
    pub referents: Option<&'a Referents>,
}

impl<R: BufRead> Handler<R> for HChromatogram<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let c = &mut *self.chromatogram;
        match tag.name.as_str() {
            "chromatogram" => {
                c.identity.source_file_position = tag.pos as i64;
                c.identity.id = tag.string("id")?; // not an XML:ID
                c.identity.index = tag.usize_or("index", 0, true)?;
                c.default_array_length = tag.usize_or("defaultArrayLength", 0, true)?;
                if let Some(dp) = placeholder(tag.xml_id("dataProcessingRef")?, DataProcessing::new)
                {
                    c.data_processing_ptr = Some(dp);
                }
                Ok(Status::Ok)
            }
            "precursor" => delegate(
                x,
                &mut HPrecursor {
                    precursor: &mut c.precursor,
                    version: 0,
                    legacy: None,
                },
                tag,
            ),
            "product" => delegate(x, &mut HProduct(&mut c.product), tag),
            "binaryDataArray" => binary_data_array(
                x,
                tag,
                &mut c.binary_data_array_ptrs,
                &mut c.integer_data_array_ptrs,
                self.referents,
                c.default_array_length,
                self.flag,
            ),
            "binaryDataArrayList" => Ok(Status::Ok),
            _ => pc_start(&mut c.params, x, tag),
        }
    }
}

// ---------------------------------------------------------------------------
// run and MSData header
// ---------------------------------------------------------------------------

struct HRun<'a> {
    run: &'a mut Run,
    version: i32,
    stated_spectra: &'a mut Option<usize>,
}

impl<R: BufRead> Handler<R> for HRun<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let run = &mut *self.run;
        match tag.name.as_str() {
            "run" => {
                run.id = tag.xml_id("id")?;
                run.start_time_stamp = tag.string("startTimeStamp")?;
                if let Some(ic) = placeholder(
                    tag.xml_id("defaultInstrumentConfigurationRef")?,
                    InstrumentConfiguration::new,
                ) {
                    run.default_instrument_configuration_ptr = Some(ic);
                }
                if let Some(s) = placeholder(tag.xml_id("sampleRef")?, |id| Sample::new(id, "")) {
                    run.sample_ptr = Some(s);
                }
                if let Some(sf) = placeholder(tag.xml_id("defaultSourceFileRef")?, |id| {
                    SourceFile::new(id, "", "")
                }) {
                    run.default_source_file_ptr = Some(sf);
                }
                Ok(Status::Ok)
            }
            // IgnoreSpectrumList: the lists are read lazily through the index. pwiz stops at
            // <spectrumList> and would parse a <chromatogramList> preceding it into a list it
            // then replaces; stopping at either is equivalent.
            "spectrumList" => {
                *self.stated_spectra = tag.string("count")?.trim().parse().ok();
                Ok(Status::Done)
            }
            "chromatogramList" => Ok(Status::Done),
            "sourceFileRefList" if self.version == 1 => Ok(Status::Ok),
            "sourceFileRef" if self.version == 1 => {
                if let Some(sf) = placeholder(tag.xml_id("ref")?, |id| SourceFile::new(id, "", ""))
                {
                    run.default_source_file_ptr = Some(sf);
                }
                Ok(Status::Ok)
            }
            _ => pc_start(&mut run.params, x, tag),
        }
    }
}

/// pwiz `HandlerMSData` (with `IgnoreSpectrumList`).
pub(crate) struct HMSData<'a> {
    pub msd: &'a mut MSData,
    pub version: i32,
    /// The `count` of `<spectrumList>`.
    pub stated_spectra: &'a mut Option<usize>,
}

/// pwiz's schema version from `xsi:schemaLocation` (text between "mzML" and ".xsd"
/// of the second URI's file name).
fn version_from_schema_location(schema_location: &str) -> Result<String> {
    let after = match schema_location.find(' ') {
        Some(i) => &schema_location[i + 1..],
        None => schema_location,
    };
    let xsd = after.rsplit('/').next().unwrap_or(after);
    let n = xsd.len();
    if n < 4 || !xsd.is_char_boundary(4) {
        return Err(rt(format!(
            "[IO::HandlerMSData] cannot read the mzML version from xsi:schemaLocation \"{schema_location}\""
        )));
    }
    if n < 8 {
        return Ok(xsd[4..].to_string());
    }
    xsd.get(4..n - 4).map(str::to_string).ok_or_else(|| {
        rt(format!(
            "[IO::HandlerMSData] cannot read the mzML version from xsi:schemaLocation \"{schema_location}\""
        ))
    })
}

impl<R: BufRead> Handler<R> for HMSData<'_> {
    fn start(&mut self, x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        let msd = &mut *self.msd;
        let v1 = self.version == 1;
        match tag.name.as_str() {
            "mzML" => {
                msd.accession = tag.string("accession")?;
                msd.id = tag.string("id")?; // not an XML:ID
                let schema_location = tag.string("xsi:schemaLocation")?;
                let version = if schema_location.is_empty() {
                    tag.string("version")?
                } else {
                    version_from_schema_location(&schema_location)?
                };
                if version.starts_with("1.0") {
                    self.version = 1;
                }
                msd.set_version(version);
                Ok(Status::Ok)
            }
            "cvList"
            | "referenceableParamGroupList"
            | "sampleList"
            | "instrumentConfigurationList"
            | "softwareList"
            | "dataProcessingList"
            | "scanSettingsList" => Ok(Status::Ok),
            "acquisitionSettingsList" if v1 => Ok(Status::Ok),
            "cv" => {
                msd.cvs.push(CV::default());
                let cv = msd.cvs.last_mut().expect("just pushed");
                delegate(x, &mut HCv(cv), tag)
            }
            "fileDescription" => delegate(x, &mut HFileDescription(&mut msd.file_description), tag),
            "referenceableParamGroup" => {
                let mut pg = ParamGroup::default();
                let s = delegate(x, &mut HParamGroup(&mut pg), tag)?;
                msd.param_group_ptrs.push(Arc::new(pg));
                Ok(s)
            }
            "sample" => {
                let mut sample = Sample::default();
                let s = delegate(x, &mut HSample(&mut sample), tag)?;
                msd.sample_ptrs.push(Arc::new(sample));
                Ok(s)
            }
            "instrumentConfiguration" => {
                let mut ic = InstrumentConfiguration::default();
                let s = delegate(x, &mut HInstrumentConfiguration(&mut ic), tag)?;
                msd.instrument_configuration_ptrs.push(Arc::new(ic));
                Ok(s)
            }
            "software" => {
                let mut software = Software::default();
                let s = delegate(
                    x,
                    &mut HSoftware {
                        software: &mut software,
                        version: self.version,
                    },
                    tag,
                )?;
                msd.software_ptrs.push(Arc::new(software));
                Ok(s)
            }
            "dataProcessing" => {
                let mut dp = DataProcessing::default();
                let s = delegate(
                    x,
                    &mut HDataProcessing {
                        dp: &mut dp,
                        version: self.version,
                        default_software_ref: String::new(),
                    },
                    tag,
                )?;
                msd.data_processing_ptrs.push(Arc::new(dp));
                Ok(s)
            }
            name if name == "scanSettings" || (v1 && name == "acquisitionSettings") => {
                let mut ss = ScanSettings::default();
                let s = delegate(
                    x,
                    &mut HScanSettings {
                        ss: &mut ss,
                        version: self.version,
                    },
                    tag,
                )?;
                msd.scan_settings_ptrs.push(Arc::new(ss));
                Ok(s)
            }
            "run" => delegate(
                x,
                &mut HRun {
                    run: &mut msd.run,
                    version: self.version,
                    stated_spectra: self.stated_spectra,
                },
                tag,
            ),
            other => Err(rt(format!(
                "[IO::HandlerMSData] Unexpected element name: {other}"
            ))),
        }
    }
}

/// pwiz `HandlerIndexedMZML` (Serializer_mzML.cpp): consumes the `<indexedmzML>` start tag.
pub(crate) struct HIndexedMzML;

impl<R: BufRead> Handler<R> for HIndexedMzML {
    fn start(&mut self, _x: &mut XmlReader<R>, tag: &Tag) -> Result<Status> {
        if tag.name == "indexedmzML" {
            return Ok(Status::Done);
        }
        Err(rt(format!(
            "[SpectrumList_mzML::HandlerIndexedMZML] Unexpected element name: {}",
            tag.name
        )))
    }
}

/// Resolve a lazily read spectrum against the header (pwiz `References::resolve(*result, msd_)`).
pub(crate) fn resolve_spectrum(s: &mut Spectrum, r: &Referents) -> Result<()> {
    s.resolve(r)
}
