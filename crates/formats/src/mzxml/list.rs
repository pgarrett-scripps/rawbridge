// Ported from ProteoWizard pwiz/data/msdata/SpectrumList_mzXML.cpp and SpectrumList_mzXML.hpp at
// ed8dc8a (Apache-2.0). See NOTICE.

//! Lazy spectrum list over an mzXML document. pwiz: `SpectrumList_mzXML`.
//!
//! The index (scan offsets) is read from `<indexOffset>` or built by scanning the document;
//! each spectrum is parsed from its `<scan>` start tag when requested. pwiz's quirks are
//! kept: parsing stops at the end of `<peaks>` when binary data is read (so `<nameValue>`
//! after the peaks is only seen without binary data), at a nested `<scan>`, and an MSn
//! scan without `precursorScanNum` gets the nearest preceding scan of MS level n-1 as its
//! precursor.

use crate::mzxml::sax::{Ev, Source, Tag, Walker, text_utf8};
use rawbridge_cv::*;
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::model::{
    DataProcessingPtr, DetailLevel, InstrumentConfiguration, MSData, MZIntensityPair, Precursor,
    Referents, Resolve, Scan, ScanWindow, SelectedIon, Spectrum, SpectrumIdentity, SpectrumList,
    SpectrumListBase, SpectrumPtr, UserParam, id,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

fn malformed(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

fn model_err(e: Error) -> rawbridge_msdata::model::Error {
    rawbridge_msdata::model::Error::Runtime(e.to_string())
}

/// What spectra need from the `MSData` (pwiz holds `const MSData&`).
#[derive(Clone, Debug)]
struct ScanContext {
    native_id_format: CVID,
    has_centroid_data_processing: bool,
    first_instrument_configuration_id: Option<String>,
    referents: Referents,
}

impl ScanContext {
    fn new(msd: &MSData) -> Self {
        // TODO (pwiz): make this more robust
        let has_centroid_data_processing = msd
            .data_processing_ptrs
            .first()
            .and_then(|dp| dp.processing_methods.first())
            .is_none_or(|pm| pm.has_cv_param(MS_peak_picking));
        ScanContext {
            native_id_format: id::get_default_native_id_format(msd),
            has_centroid_data_processing,
            first_instrument_configuration_id: msd
                .instrument_configuration_ptrs
                .first()
                .map(|ic| ic.id.clone()),
            referents: msd.referents(),
        }
    }
}

/// Spectrum list backed by an mzXML document. pwiz: `SpectrumList_mzXML`.
pub struct SpectrumListMzXML {
    base: SpectrumListBase,
    src: Arc<Source>,
    index: Vec<SpectrumIdentity>,
    id_to_index: HashMap<String, usize>,
    ms_level_cache: Mutex<Vec<i32>>,
    ctx: ScanContext,
}

impl std::fmt::Debug for SpectrumListMzXML {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SpectrumListMzXML(size={})", self.index.len())
    }
}

impl SpectrumListMzXML {
    /// pwiz `SpectrumList_mzXML::create(is, msd, indexed)`: reads the index (or builds it when
    /// `indexed` is false or no usable index is found) using `msd`'s nativeID format.
    pub fn create(src: Arc<Source>, msd: &MSData, indexed: bool) -> Result<Self> {
        let index = build_index(&src, id::get_default_native_id_format(msd), indexed)?;
        Self::from_index(src, index, msd)
    }

    /// The list over an already built index; spectra are read in the context of `msd`.
    pub(crate) fn from_index(
        src: Arc<Source>,
        index: Vec<SpectrumIdentity>,
        msd: &MSData,
    ) -> Result<Self> {
        let ctx = ScanContext::new(msd);
        let mut id_to_index = HashMap::with_capacity(index.len() * 2);
        for (i, si) in index.iter().enumerate() {
            id_to_index.insert(si.id.clone(), i);
        }
        // for mzXML where the nativeID has been interpreted, map raw scan numbers too
        if let Some(first) = index.first()
            && !first.id.starts_with("scan=")
        {
            for (i, si) in index.iter().enumerate() {
                let n = id::translate_native_id_to_scan_number(ctx.native_id_format, &si.id)?;
                id_to_index.insert(format!("scan={n}"), i);
            }
        }
        Ok(SpectrumListMzXML {
            base: SpectrumListBase::default(),
            src,
            ms_level_cache: Mutex::new(vec![0; index.len()]),
            index,
            id_to_index,
            ctx,
        })
    }

    /// pwiz `SpectrumListBase::setDataProcessingPtr`.
    pub fn set_data_processing_ptr(&mut self, dp: Option<DataProcessingPtr>) {
        self.base.set_data_processing_ptr(dp);
    }

    fn cached_ms_level(&self, index: usize) -> i32 {
        self.ms_level_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())[index]
    }

    fn set_cached_ms_level(&self, index: usize, level: i32) {
        self.ms_level_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())[index] = level;
    }

    /// pwiz `spectrum(index, binaryDataFlag, detailLevel, defaults, isRecursiveCall)`.
    fn read_spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
        detail: DetailLevel,
    ) -> Result<Spectrum> {
        let Some(si) = self.index.get(index) else {
            return Err(malformed(
                "[SpectrumList_mzXML::spectrum()] Index out of bounds.",
            ));
        };
        let mut s = Spectrum::default();
        s.identity.index = index;
        parse_scan(
            &self.src,
            si.source_file_position,
            &mut s,
            get_binary_data,
            &self.ctx,
            &self.base,
        )?;

        let ms_level = s.cv_param(MS_ms_level).value_as::<i32>()?;
        self.set_cached_ms_level(index, ms_level);

        if detail >= DetailLevel::FullMetadata
            && ms_level > 1
            && s.precursors
                .first()
                .is_some_and(|p| p.spectrum_id.is_empty())
        {
            // hack to get the parent scan when precursorScanNum is absent: precursorScanNum
            // is optional and the precursor scan is not necessarily in the mzXML
            s.precursors[0].spectrum_id = self.get_precursor_id(ms_level - 1, index)?;
        }

        s.resolve(&self.ctx.referents)?;
        Ok(s)
    }

    /// pwiz `getPrecursorID`: the id of the nearest preceding scan with MS level
    /// `precursor_ms_level`, or "".
    fn get_precursor_id(&self, precursor_ms_level: i32, mut index: usize) -> Result<String> {
        while index > 0 {
            index -= 1;
            let mut cached = self.cached_ms_level(index);
            if index != 0 && cached == 0 {
                // populate the missing MS level (fast metadata avoids excessive recursion)
                let s = self.read_spectrum(index, false, DetailLevel::FastMetadata)?;
                cached = s.cv_param(MS_ms_level).value_as::<i32>()?;
                self.set_cached_ms_level(index, cached);
            }
            if cached == precursor_ms_level {
                let s = self.read_spectrum(index, false, DetailLevel::FastMetadata)?;
                return Ok(s.identity.id);
            }
        }
        Ok(String::new())
    }
}

impl SpectrumList for SpectrumListMzXML {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::Runtime(
                "[SpectrumList_mzXML::spectrumIdentity()] Index out of bounds.".into(),
            )
        })
    }

    fn find(&self, id: &str) -> usize {
        match self.id_to_index.get(id) {
            Some(&i) => i,
            None => self.base.check_native_id_find_result(self, self.size(), id),
        }
    }

    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let detail = if get_binary_data {
            DetailLevel::FullData
        } else {
            DetailLevel::FullMetadata
        };
        self.read_spectrum(index, get_binary_data, detail)
            .map(Arc::new)
            .map_err(model_err)
    }

    fn spectrum_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        self.read_spectrum(index, detail_level == DetailLevel::FullData, detail_level)
            .map(Arc::new)
            .map_err(model_err)
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }
}

// ---------------------------------------------------------------------------
// index
// ---------------------------------------------------------------------------

/// pwiz's `index_not_found` and the errors `readIndex` catches: the index is unusable.
enum IndexError {
    NotFound,
    Failed(Error),
}

impl From<Error> for IndexError {
    fn from(e: Error) -> Self {
        IndexError::Failed(e)
    }
}

/// The scan index: read from `<indexOffset>` when `indexed` (pwiz `readIndex`), else, or
/// when that fails, built by scanning the document (pwiz `createIndex`).
///
/// pwiz keeps entries a failed `readIndex` had already added and appends the scanned ones;
/// here a failed read is discarded entirely before scanning.
pub(crate) fn build_index(
    src: &Source,
    native_id_format: CVID,
    indexed: bool,
) -> Result<Vec<SpectrumIdentity>> {
    if indexed {
        match read_index(src, native_id_format) {
            Ok(Some(index)) => return Ok(index),
            Ok(None) | Err(IndexError::NotFound) => {}
            Err(IndexError::Failed(e)) => eprintln!("{e}"), // pwiz: cerr << e.what()
        }
    }
    create_index(src, native_id_format)
}

/// pwiz `SpectrumList_mzXMLImpl::readIndex`. `Ok(None)`: no `<indexOffset>` in the last 512
/// bytes. `NotFound`: the file is shorter than 512 bytes (pwiz cannot seek there).
fn read_index(
    src: &Source,
    native_id_format: CVID,
) -> std::result::Result<Option<Vec<SpectrumIdentity>>, IndexError> {
    const BUFFER_SIZE: u64 = 512;
    if src.len() < BUFFER_SIZE {
        return Err(IndexError::NotFound);
    }
    let tail_start = src.len() - BUFFER_SIZE;
    let mut buffer = vec![0u8; BUFFER_SIZE as usize];
    let n = src.read_at(tail_start, &mut buffer)?;
    buffer.truncate(n);
    let Some(found) = buffer.windows(13).position(|w| w == b"<indexOffset>") else {
        return Ok(None); // no index present
    };

    // read <indexOffset>
    let mut index_offset: i64 = 0;
    let mut w = Walker::new(src, tail_start + found as u64, 512);
    loop {
        match w.next()? {
            Ev::Start(t) if t.name != "indexOffset" => {
                return Err(malformed(format!(
                    "[SpectrumList_mzXML::HandlerIndexOffset] Unexpected element name: {}",
                    t.name
                ))
                .into());
            }
            Ev::Text(t) => index_offset = lexical_i64(&t)?,
            Ev::Finished => break,
            _ => {}
        }
    }
    if index_offset <= 0 {
        return Err(
            malformed("[SpectrumList_mzXML::readIndex()] Error parsing <indexOffset>.").into(),
        );
    }

    // read <index>
    let mut index: Vec<SpectrumIdentity> = Vec::new();
    let mut w = Walker::new(src, index_offset as u64, 1 << 16);
    let mut in_offset = false;
    loop {
        match w.next()? {
            Ev::Start(t) => match t.name.as_str() {
                "index" if !in_offset => {}
                "offset" if !in_offset => {
                    // HandlerOffset::startElement
                    let scan_number = t.string("id")?;
                    let mut id =
                        id::translate_scan_number_to_native_id(native_id_format, &scan_number);
                    if id.is_empty() {
                        id = format!("scan={scan_number}");
                    }
                    index.push(SpectrumIdentity {
                        index: index.len(),
                        id,
                        ..Default::default()
                    });
                    in_offset = !t.empty;
                }
                name if in_offset => {
                    return Err(malformed(format!(
                        "[SpectrumList_mzXML::HandlerOffset] Unexpected element name: {name}"
                    ))
                    .into());
                }
                name => {
                    return Err(malformed(format!(
                        "[SpectrumList_mzXML::HandlerIndex] Unexpected element name: {name}"
                    ))
                    .into());
                }
            },
            Ev::End(name) => {
                if name == "offset" {
                    in_offset = false;
                }
            }
            Ev::Text(t) => {
                if !in_offset {
                    return Err(
                        malformed("[SpectrumList_mzXML::HandlerIndex] <index> not found.").into(),
                    );
                }
                index.last_mut().expect("offset entry").source_file_position = lexical_i64(&t)?;
            }
            Ev::Finished => break,
        }
    }
    if index.is_empty() {
        return Err(malformed("[SpectrumList_mzXML::readIndex()] <index> is empty.").into());
    }
    Ok(Some(index))
}

/// `boost::lexical_cast<stream_offset>(text)`: the whole text must be an integer.
fn lexical_i64(t: &[u8]) -> Result<i64> {
    let s = text_utf8(t)?;
    let body = s.strip_prefix('+').unwrap_or(s);
    if body.is_empty() || body.starts_with(['+', '-']) && body.len() == 1 {
        return Err(malformed(format!(
            "bad lexical cast: \"{s}\" is not an integer"
        )));
    }
    s.parse::<i64>()
        .map_err(|_| malformed(format!("bad lexical cast: \"{s}\" is not an integer")))
}

/// pwiz `createIndex` / `HandlerIndexCreator`: one entry per `<scan>` start tag (nested
/// scans included) up to the end of `<msRun>`.
fn create_index(src: &Source, native_id_format: CVID) -> Result<Vec<SpectrumIdentity>> {
    let mut index: Vec<SpectrumIdentity> = Vec::new();
    let mut w = Walker::new(src, 0, 1 << 16);
    loop {
        match w.next()? {
            Ev::Start(t) if t.name == "scan" => {
                let scan_number = t.string("num")?;
                let i = index.len();
                let mut id = id::translate_scan_number_to_native_id(native_id_format, &scan_number);
                if id.is_empty() {
                    id = format!("scan={}", i + 1);
                }
                index.push(SpectrumIdentity {
                    index: i,
                    id,
                    spot_id: String::new(),
                    source_file_position: t.pos as i64,
                });
            }
            Ev::End(name) if name == "msRun" => break,
            Ev::Finished => break,
            _ => {}
        }
    }
    Ok(index)
}

// ---------------------------------------------------------------------------
// scan parsing (pwiz HandlerScan, HandlerPrecursor, HandlerPeaks)
// ---------------------------------------------------------------------------

/// State of pwiz `HandlerScan` across events.
struct ScanState<'c> {
    ctx: &'c ScanContext,
    get_binary_data: bool,
    scan_number: String,
    collision_energy: String,
    peaks_count: u32,
}

/// pwiz `HandlerScan`: parses the `<scan>` at `offset` into `s`.
fn parse_scan(
    src: &Source,
    offset: i64,
    s: &mut Spectrum,
    get_binary_data: bool,
    ctx: &ScanContext,
    base: &SpectrumListBase,
) -> Result<()> {
    if offset < 0 {
        return Err(malformed(
            "[SpectrumList_mzXML::spectrum()] Error seeking to <scan>.",
        ));
    }
    let mut st = ScanState {
        ctx,
        get_binary_data,
        scan_number: String::new(),
        collision_energy: String::new(),
        peaks_count: 0,
    };
    let capacity = if get_binary_data { 1 << 16 } else { 8192 };
    let mut w = Walker::new(src, offset as u64, capacity);
    loop {
        let t = match w.next()? {
            Ev::Start(t) => t,
            Ev::Finished => return Ok(()),
            Ev::End(_) | Ev::Text(..) => continue, // HandlerScan does not parse characters
        };
        match t.name.as_str() {
            "scan" => {
                if !st.scan_number.is_empty() {
                    return Ok(()); // a nested scan declaration: we can quit
                }
                scan_start(&t, s, &mut st, base)?;
            }
            "precursorMz" => {
                let mut p = Precursor::default();
                if !st.collision_energy.is_empty() {
                    p.activation.set(
                        MS_collision_energy,
                        st.collision_energy.as_str(),
                        UO_electronvolt,
                    );
                }
                s.precursors.push(p);
                parse_precursor(&mut w, &t, s, ctx.native_id_format)?;
            }
            "peaks" => {
                if !st.get_binary_data || st.peaks_count == 0 {
                    s.set_mz_intensity_arrays(&[], &[], MS_number_of_detector_counts)?;
                    s.default_array_length = st.peaks_count as usize;
                    continue;
                }
                // HandlerPeaks; its endElement("peaks") ends the whole parse
                parse_peaks(&mut w, &t, s, st.peaks_count)?;
                return Ok(());
            }
            "nameValue" => {
                // arbitrary name value pairs are converted to UserParams
                s.user_params.push(UserParam::new(
                    t.string("name")?,
                    t.string("value")?,
                    "xsd:string",
                    CVID_Unknown,
                ));
            }
            // scanOrigin; mzXML 3.0 beta nativeScanRef and coordinate; comment: just ignore
            "scanOrigin" | "nativeScanRef" | "coordinate" | "comment" => {}
            other => {
                return Err(malformed(format!(
                    "[SpectrumList_mzXML::HandlerScan] Unexpected element name \"{other}\" in scan {}",
                    st.scan_number
                )));
            }
        }
    }
}

/// HandlerScan::startElement for `<scan>`.
fn scan_start(
    t: &Tag,
    s: &mut Spectrum,
    st: &mut ScanState,
    base: &SpectrumListBase,
) -> Result<()> {
    st.scan_number = t.string("num")?;
    let ms_level = t.string("msLevel")?;
    let peaks_count = t.u32("peaksCount")?;
    let polarity = t.string("polarity")?;
    st.collision_energy = t.string("collisionEnergy")?;
    let retention_time = t.string("retentionTime")?;
    let low_mz = t.string("lowMz")?;
    let high_mz = t.string("highMz")?;
    let base_peak_mz = t.string("basePeakMz")?;
    let base_peak_intensity = t.string("basePeakIntensity")?;
    let tot_ion_current = t.string("totIonCurrent")?;
    let mut ms_instrument_id = t.string("msInstrumentID")?;
    let centroided = t.string("centroided")?;
    let scan_type = t.string("scanType")?.to_lowercase();
    let mut start_mz = t.f64("startMz")?;
    let mut end_mz = t.f64("endMz")?;

    s.identity.id =
        id::translate_scan_number_to_native_id(st.ctx.native_id_format, &st.scan_number);
    if s.identity.id.is_empty() {
        s.identity.id = format!("scan={}", s.identity.index + 1);
    }
    s.identity.source_file_position = t.pos as i64;

    let mut ms_level = ms_level.trim().to_string();
    if ms_level.is_empty() {
        ms_level = "1".into();
    }
    s.set_value(MS_ms_level, ms_level.as_str());

    st.peaks_count = peaks_count;

    s.scan_list.set_cv(MS_no_combination);
    let mut scan = Scan::default();

    if polarity == "+" {
        s.set_cv(MS_positive_scan);
    } else if polarity == "-" {
        s.set_cv(MS_negative_scan);
    }

    // set spectrum and scan type by scanType attribute (assume MSn/Full if absent)
    let full = if ms_level == "1" {
        MS_MS1_spectrum
    } else {
        MS_MSn_spectrum
    };
    match scan_type.as_str() {
        "" | "full" => s.set_cv(full),
        "zoom" => {
            s.set_cv(MS_MSn_spectrum);
            scan.set_cv(MS_zoom_scan);
        }
        "sim" => {
            s.set_cv(MS_SIM_spectrum);
            scan.set_cv(MS_SIM);
        }
        // mrm: mzWiff (ABI) and wolf-mrm (Waters); multiplereaction: Trapper (Agilent);
        // srm_ionprep: Bruker
        "srm" | "mrm" | "multiplereaction" | "srm_ionprep" => {
            s.set_cv(MS_SRM_spectrum);
            scan.set_cv(MS_SRM);
        }
        "crm" => {
            s.set_cv(MS_CRM_spectrum);
            scan.set_cv(MS_CRM_OBSOLETE);
        }
        "q1" => {
            s.set_cv(MS_precursor_ion_spectrum);
            scan.set_cv(MS_precursor_ion_spectrum);
        }
        "q3" => {
            s.set_cv(MS_product_ion_spectrum);
            scan.set_cv(MS_product_ion_spectrum);
        }
        other => {
            base.warn_once(&format!(
                "invalid scanType attribute '{other}'; assuming full scan"
            ));
            s.set_cv(full);
        }
    }

    if centroided.is_empty() {
        s.set_cv(if st.ctx.has_centroid_data_processing {
            MS_centroid_spectrum
        } else {
            MS_profile_spectrum
        });
    } else if centroided == "1" {
        s.set_cv(MS_centroid_spectrum);
    } else {
        s.set_cv(MS_profile_spectrum);
    }

    if ms_instrument_id.is_empty()
        && let Some(first) = &st.ctx.first_instrument_configuration_id
    {
        ms_instrument_id = first.clone();
    }
    if !ms_instrument_id.is_empty() {
        // placeholder, resolved against the MSData
        scan.instrument_configuration_ptr =
            Some(Arc::new(InstrumentConfiguration::new(ms_instrument_id)));
    }

    if !retention_time.is_empty() {
        let rt = if retention_time.len() > 3
            && retention_time.starts_with("PT")
            && retention_time.ends_with('S')
        {
            &retention_time[2..retention_time.len() - 1]
        } else {
            return Err(malformed(format!(
                "[SpectrumList_mzXML::HandlerScan] Invalid retention time in scan {}",
                st.scan_number
            )));
        };
        scan.set(MS_scan_start_time, rt, UO_second);
    }

    if end_mz <= 0.0 {
        // if instrument settings are omitted, note the observed m/z range instead
        start_mz = t.f64("lowMz")?;
        end_mz = t.f64("highMz")?;
    }
    if end_mz > 0.0 {
        scan.scan_windows
            .push(ScanWindow::new(start_mz, end_mz, MS_m_z));
    }

    if !base_peak_mz.is_empty() {
        s.set(MS_base_peak_m_z, base_peak_mz.as_str(), MS_m_z);
    }
    if !base_peak_intensity.is_empty() {
        s.set(
            MS_base_peak_intensity,
            base_peak_intensity.as_str(),
            MS_number_of_detector_counts,
        );
    }
    if !tot_ion_current.is_empty() {
        s.set_value(MS_total_ion_current, tot_ion_current.as_str());
    }
    if !low_mz.is_empty() {
        s.set(MS_lowest_observed_m_z, low_mz.as_str(), MS_m_z);
    }
    if !high_mz.is_empty() {
        s.set(MS_highest_observed_m_z, high_mz.as_str(), MS_m_z);
    }
    s.scan_list.scans.push(scan);
    Ok(())
}

/// pwiz `HandlerPrecursor`, delegated the `<precursorMz>` element `t` (the precursor is the
/// spectrum's last).
fn parse_precursor(
    w: &mut Walker,
    t: &Tag,
    s: &mut Spectrum,
    native_id_format: CVID,
) -> Result<()> {
    let depth = w.depth() - usize::from(!t.empty);
    precursor_start(t, s, native_id_format)?;
    loop {
        match w.next()? {
            Ev::Start(t) => {
                return Err(malformed(format!(
                    "[SpectrumList_mzXML::HandlerPrecursor] Unexpected element name: {}",
                    t.name
                )));
            }
            Ev::Text(text) => {
                let mz = text_utf8(&text)?;
                let p = s.precursors.last_mut().expect("precursor pushed");
                let si = p.selected_ions.last_mut().expect("selected ion pushed");
                si.cv_params.insert(
                    0,
                    rawbridge_msdata::model::CVParam::with_units(MS_selected_ion_m_z, mz, MS_m_z),
                );
                p.isolation_window.cv_params.insert(
                    0,
                    rawbridge_msdata::model::CVParam::with_units(
                        MS_isolation_window_target_m_z,
                        mz,
                        MS_m_z,
                    ),
                );
            }
            Ev::End(_) => {
                if w.depth() <= depth {
                    return Ok(());
                }
            }
            Ev::Finished => return Ok(()),
        }
    }
}

fn precursor_start(t: &Tag, s: &mut Spectrum, native_id_format: CVID) -> Result<()> {
    let precursor_scan_num = t.string("precursorScanNum")?;
    let precursor_intensity = t.string("precursorIntensity")?;
    let precursor_charge = t.string("precursorCharge")?;
    let possible_charges = t.string("possibleCharges")?;
    let activation_method = t.string("activationMethod")?;
    let window_wideness = t.string("windowWideness")?;
    let drift_time = t.string("DT")?;
    let collisional_cross_section = t.string("CCS")?;
    let inv_k0 = t.string("invK0")?;

    if s.scan_list.scans.is_empty() {
        return Err(malformed(
            "[SpectrumList_mzXML::HandlerPrecursor] Null scan.",
        ));
    }
    let p = s.precursors.last_mut().expect("precursor pushed");

    if !precursor_scan_num.is_empty() {
        // precursorScanNum is optional
        p.spectrum_id =
            id::translate_scan_number_to_native_id(native_id_format, &precursor_scan_num);
    }

    let mut si = SelectedIon::default();
    if !precursor_intensity.is_empty() && precursor_intensity != "0" {
        si.set(
            MS_peak_intensity,
            precursor_intensity.as_str(),
            MS_number_of_detector_counts,
        );
    }
    if !precursor_charge.is_empty() {
        si.set_value(MS_charge_state, precursor_charge.as_str());
    }
    if !possible_charges.is_empty() {
        for charge in possible_charges.split(',') {
            let c = charge.parse::<i32>().map_err(|_| {
                malformed(format!(
                    "bad lexical cast: possible charge \"{charge}\" is not an int"
                ))
            })?;
            si.set_value(MS_possible_charge_state, c);
        }
    }
    if !collisional_cross_section.is_empty() {
        si.set(
            MS_collisional_cross_sectional_area,
            collisional_cross_section.as_str(),
            UO_square_angstrom,
        );
    }
    p.selected_ions.push(si);

    let act = &mut p.activation.cv_params;
    match activation_method.as_str() {
        // TODO (pwiz): is it reasonable to assume CID if unspecified (i.e. older mzXMLs)?
        "" | "CID" => act.insert(0, MS_CID.into()),
        "ETD" => act.insert(0, MS_ETD.into()),
        "ETD+SA" => {
            act.insert(0, MS_ETD.into());
            act.insert(0, MS_CID.into());
        }
        "ECD" => act.insert(0, MS_ECD.into()),
        "HCD" => act.insert(0, MS_HCD.into()),
        _ => {} // TODO (pwiz): log about invalid attribute value
    }

    if !window_wideness.is_empty() {
        let width = lexical_f64(&window_wideness)? / 2.0;
        p.isolation_window
            .set(MS_isolation_window_lower_offset, width, MS_m_z);
        p.isolation_window
            .set(MS_isolation_window_upper_offset, width, MS_m_z);
    }

    let scan = &mut s.scan_list.scans[0];
    if !drift_time.is_empty() {
        scan.set(
            MS_ion_mobility_drift_time,
            drift_time.as_str(),
            UO_millisecond,
        );
    } else if !inv_k0.is_empty() {
        scan.set(MS_inverse_reduced_ion_mobility, inv_k0.as_str(), MS_Vs_cm_2);
    }
    Ok(())
}

/// `boost::lexical_cast<double>(s)`: the whole string must be a number.
fn lexical_f64(s: &str) -> Result<f64> {
    let (v, n) = rawbridge_msdata::model::lexical::strtod(s);
    if n == 0 || n != s.len() {
        return Err(malformed(format!(
            "bad lexical cast: \"{s}\" is not a number"
        )));
    }
    Ok(v)
}

/// pwiz `HandlerPeaks`, delegated the `<peaks>` element `t`.
fn parse_peaks(w: &mut Walker, t: &Tag, s: &mut Spectrum, peaks_count: u32) -> Result<()> {
    let mut config = rawbridge_msdata::numcodec::Config::default();
    match t.string("precision")?.as_str() {
        "32" => config.precision = rawbridge_msdata::numcodec::Precision::Bits32,
        "64" => config.precision = rawbridge_msdata::numcodec::Precision::Bits64,
        _ => {
            return Err(malformed(
                "[SpectrumList_mzXML::HandlerPeaks] Invalid precision.",
            ));
        }
    }
    let compression_type = t.string("compressionType")?;
    if !compression_type.is_empty() {
        config.compression = match compression_type.as_str() {
            "zlib" => rawbridge_msdata::numcodec::Compression::Zlib,
            "none" => rawbridge_msdata::numcodec::Compression::None,
            _ => {
                return Err(malformed(
                    "[SpectrumList_mzXML::HandlerPeaks] Invalid compression type.",
                ));
            }
        };
    }
    let byte_order = t.string("byteOrder")?;
    if byte_order == "network" || byte_order.is_empty() {
        // may be empty for older mzXML
        config.byte_order = rawbridge_msdata::numcodec::ByteOrder::BigEndian;
    } else {
        return Err(malformed(
            "[SpectrumList_mzXML::HandlerPeaks] Invalid byte order.",
        ));
    }
    let pair_order = t.string("pairOrder")?;
    if !pair_order.is_empty() && pair_order != "m/z-int" {
        return Err(malformed(
            "[SpectrumList_mzXML::HandlerPeaks] Invalid pair order.",
        ));
    }

    let depth = w.depth() - usize::from(!t.empty);
    loop {
        match w.next()? {
            Ev::Start(t) => {
                return Err(malformed(format!(
                    "[SpectrumList_mzXML::HandlerPeaks] Unexpected element name: {}",
                    t.name
                )));
            }
            Ev::Text(text) => {
                if peaks_count == 0 {
                    s.set_mz_intensity_arrays(&[], &[], MS_number_of_detector_counts)?;
                    continue;
                }
                let decoded = rawbridge_msdata::numcodec::Encoder::new(config.clone())
                    .decode(&text, Some(peaks_count as usize * 2))
                    .map_err(|e| match e {
                        rawbridge_msdata::numcodec::Error::Malformed(_) => {
                            malformed("[SpectrumList_mzXML::HandlerPeaks] Invalid peak count.")
                        }
                        other => other.into(),
                    })?;
                if decoded.len() % 2 != 0 || decoded.len() / 2 != peaks_count as usize {
                    return Err(malformed(
                        "[SpectrumList_mzXML::HandlerPeaks] Invalid peak count.",
                    ));
                }
                let pairs: Vec<MZIntensityPair> = decoded
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[mz, intensity]| MZIntensityPair::new(mz, intensity))
                    .collect();
                s.set_mz_intensity_pairs(&pairs, MS_number_of_detector_counts);
            }
            Ev::End(_) => {
                // HandlerPeaks::endElement("peaks") returns Done: nothing after the peaks is
                // read (this also copes with wolf-mrm files lacking </scan>)
                if w.depth() <= depth {
                    return Ok(());
                }
            }
            Ev::Finished => return Ok(()),
        }
    }
}
