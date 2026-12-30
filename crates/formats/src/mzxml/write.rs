// Ported from ProteoWizard pwiz/data/msdata/Serializer_mzXML.cpp (write path) at ed8dc8a
// (Apache-2.0). See NOTICE.

//! mzXML 3.2 writer. pwiz: `Serializer_mzXML::Impl::write`.
//!
//! Layout, attribute order and number formatting follow pwiz. Spectra are pulled one at a
//! time in index order with binary data. Scans are flat (pwiz never nests them).
//!
//! Peaks are the interleaved m/z-intensity pairs, big-endian ("network"), encoded with the
//! GLOBAL precision and compression of the binary encoder config: per-array overrides do not
//! apply to mzXML, as in pwiz. Zstd compressions and numpress cannot be represented in
//! mzXML (pwiz would mislabel them as "none"), so they fail closed here.

use crate::mzml::write::xml::{
    Attributes, EmptyElementTag, STYLE_ATTRIBUTES_ON_MULTIPLE_LINES, STYLE_INLINE_INNER, XmlWriter,
    XmlWriterConfig,
};
use crate::mzxml::common::{
    canonical_software, instrument_analyzer, instrument_detector, instrument_ionisation,
    instrument_manufacturer, instrument_model, join, software_name, software_type,
    translate_source_file_type_to_run_id,
};
use rawbridge_cv::*;
use rawbridge_msdata::io::{Error, Format, Progress, Result, WriteConfig, Writer};
use rawbridge_msdata::model::lexical::{RealConvertPolicy, format_g_msvc, to_string_f64};
use rawbridge_msdata::model::{
    MSData, MZIntensityPair, ProcessingMethod, Scan, SoftwarePtr, Spectrum, SpectrumList,
    SpectrumListPtr, id,
};
use std::collections::HashMap;
use std::sync::Arc;

/// pwiz `map<InstrumentConfigurationPtr, int> instrumentIndexByPtr`: keyed by object identity.
type InstrumentIndex = HashMap<*const rawbridge_msdata::model::InstrumentConfiguration, i32>;

const EMPTY: EmptyElementTag = EmptyElementTag::Empty;
const NOT_EMPTY: EmptyElementTag = EmptyElementTag::NotEmpty;

/// pwiz `Serializer_mzXML::Config`.
#[derive(Clone, Debug)]
pub struct SerializerConfig {
    /// Binary encoding. Only the global precision and compression are used; the byte order
    /// is forced to big-endian.
    pub binary_encoder: rawbridge_msdata::numcodec::Config,
    /// Write `<index>` and `<indexOffset>` (the `<sha1>` is always written).
    pub indexed: bool,
    /// pwiz `continueOnError`: skip spectra whose retrieval fails.
    pub continue_on_error: bool,
    /// Worker threads spectra are read ahead with (1: none); speed only.
    pub threads: usize,
}

impl Default for SerializerConfig {
    fn default() -> Self {
        SerializerConfig {
            binary_encoder: rawbridge_msdata::numcodec::Config::default(),
            indexed: true,
            continue_on_error: false,
            threads: 1,
        }
    }
}

impl From<&WriteConfig> for SerializerConfig {
    fn from(c: &WriteConfig) -> Self {
        SerializerConfig {
            binary_encoder: c.binary_encoder.clone(),
            indexed: c.indexed,
            continue_on_error: c.continue_on_error,
            threads: c.worker_threads,
        }
    }
}

/// The mzXML writer. pwiz: `Serializer_mzXML` as used by `MSDataFile::write`.
#[derive(Clone, Copy, Debug, Default)]
pub struct MzXMLWriter;

impl Writer for MzXMLWriter {
    fn format(&self) -> Format {
        Format::MzXML
    }

    fn write(
        &self,
        msd: &MSData,
        out: &mut dyn std::io::Write,
        config: &WriteConfig,
        progress: &mut dyn Progress,
    ) -> Result<()> {
        if config.format != Format::MzXML {
            return Err(Error::Unsupported(format!(
                "[MzXMLWriter] cannot write format {}",
                config.format
            )));
        }
        let mut buffered = std::io::BufWriter::with_capacity(1 << 20, out);
        write_mzxml(msd, &mut buffered, &config.into(), progress)?;
        std::io::Write::flush(&mut buffered)?;
        Ok(())
    }
}

/// [`write_mzxml_with_log`] with skip and warning messages going to stderr, as in pwiz.
pub fn write_mzxml(
    msd: &MSData,
    out: &mut dyn std::io::Write,
    config: &SerializerConfig,
    progress: &mut dyn Progress,
) -> Result<()> {
    write_mzxml_with_log(msd, out, config, progress, &mut |m| eprintln!("{m}"))
}

/// The peaks encoder config pwiz uses: the global settings, big-endian, base64.
fn peaks_encoder_config(
    config: &rawbridge_msdata::numcodec::Config,
) -> Result<rawbridge_msdata::numcodec::Config> {
    use rawbridge_msdata::numcodec::{Compression, Numpress};
    match config.compression {
        Compression::None | Compression::Zlib => {}
        other => {
            return Err(Error::Unsupported(format!(
                "[Serializer_mzXML] mzXML <peaks> cannot represent {other:?} compression \
                 (only zlib or none)"
            )));
        }
    }
    if config.numpress != Numpress::None {
        return Err(Error::Unsupported(
            "[Serializer_mzXML] mzXML <peaks> cannot represent numpress compression".into(),
        ));
    }
    let mut c = config.clone();
    c.byte_order = rawbridge_msdata::numcodec::ByteOrder::BigEndian; // mzXML always big endian
    c.format = rawbridge_msdata::numcodec::Format::MzML; // base64 text
    Ok(c)
}

/// pwiz `Serializer_mzXML::Impl::write`. Cancelling through `progress` stops writing scans;
/// the document is then closed (index and sha1 included) as pwiz does. `log` receives the
/// "Skipping spectrum ..." lines and warnings pwiz prints to stderr.
pub fn write_mzxml_with_log(
    msd: &MSData,
    out: &mut dyn std::io::Write,
    config: &SerializerConfig,
    progress: &mut dyn Progress,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    let bde = peaks_encoder_config(&config.binary_encoder)?;
    let mut w = XmlWriter::new(
        out,
        XmlWriterConfig {
            sha1_observer: true,
            ..XmlWriterConfig::default()
        },
    );

    w.processing_instruction("xml", "version=\"1.0\" encoding=\"ISO-8859-1\"")?;
    start_mzxml(&mut w)?;

    let mut instrument_index: InstrumentIndex = HashMap::new();
    start_ms_run(&mut w, msd, config.continue_on_error, log)?;
    write_parent_file(&mut w, msd)?;
    write_ms_instruments(&mut w, msd, &mut instrument_index)?;
    write_data_processing(&mut w, msd)?;
    let mut index = Vec::new();
    write_scans(
        &mut w,
        msd,
        &bde,
        &mut index,
        progress,
        &instrument_index,
        config.continue_on_error,
        config.threads,
        log,
    )?;
    w.end_element()?; // msRun

    let index_offset = w.position_next();
    let sl_size = msd.run.spectrum_list_ptr.as_ref().map_or(0, |l| l.size());
    if config.indexed && sl_size > 0 {
        write_index(&mut w, &index)?;
        w.push_style(STYLE_INLINE_INNER);
        w.start("indexOffset")?;
        w.characters(&index_offset.to_string(), false)?;
        w.end_element()?;
        w.pop_style();
    }

    w.push_style(STYLE_INLINE_INNER);
    w.start("sha1")?;
    let hash = w.sha1_hex().expect("sha1 observer enabled");
    w.characters(&hash, false)?;
    w.end_element()?;
    w.pop_style();

    w.end_element()?; // mzXML
    w.flush()?;
    Ok(())
}

fn start_mzxml(w: &mut XmlWriter) -> Result<()> {
    let mut a = Attributes::new();
    a.add(
        "xmlns",
        "http://sashimi.sourceforge.net/schema_revision/mzXML_3.2",
    );
    a.add("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance");
    a.add(
        "xsi:schemaLocation",
        "http://sashimi.sourceforge.net/schema_revision/mzXML_3.2 http://sashimi.sourceforge.net/schema_revision/mzXML_3.2/mzXML_idx_3.2.xsd",
    );
    w.push_style(STYLE_ATTRIBUTES_ON_MULTIPLE_LINES);
    w.start_element("mzXML", &a, NOT_EMPTY)?;
    w.pop_style();
    Ok(())
}

/// pwiz `getRetentionTime`: `"PT" << timeInSeconds() << "S"` (ostream default precision 6).
fn get_retention_time(scan: &Scan) -> Result<String> {
    let t = scan.cv_param(MS_scan_start_time).time_in_seconds()?;
    Ok(format!("PT{}S", format_g_msvc(t, 6)))
}

fn start_ms_run(
    w: &mut XmlWriter,
    msd: &MSData,
    continue_on_error: bool,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    let mut scan_count = String::new();
    let mut start_time = String::new();
    let mut end_time = String::new();

    if let Some(sl) = &msd.run.spectrum_list_ptr {
        scan_count = sl.size().to_string();
        if sl.size() > 0 {
            let first = sl.spectrum(0, false).map_err(Error::from).and_then(|s| {
                s.scan_list
                    .scans
                    .first()
                    .map(get_retention_time)
                    .transpose()
            });
            match first {
                Ok(t) => start_time = t.unwrap_or_default(),
                Err(e) if continue_on_error => warn_once(
                    sl.as_ref(),
                    log,
                    &format!("error getting run start time: {e}"),
                ),
                Err(e) => return Err(e),
            }
            if start_time.is_empty() {
                start_time = "PT0".into();
            }
            let last = sl
                .spectrum(sl.size() - 1, false)
                .map_err(Error::from)
                .and_then(|s| {
                    s.scan_list
                        .scans
                        .first()
                        .map(get_retention_time)
                        .transpose()
                });
            match last {
                Ok(t) => end_time = t.unwrap_or_default(),
                Err(e) if continue_on_error => warn_once(
                    sl.as_ref(),
                    log,
                    &format!("error getting run end time: {e}"),
                ),
                Err(e) => return Err(e),
            }
        }
    }

    let mut a = Attributes::new();
    a.add("scanCount", scan_count);
    a.add("startTime", start_time);
    if !end_time.is_empty() {
        a.add("endTime", end_time);
    }
    w.start_element("msRun", &a, NOT_EMPTY)?;
    Ok(())
}

/// `SpectrumList::warn_once`, routed through `log` (pwiz prints these to stderr once per list).
fn warn_once(_sl: &dyn SpectrumList, log: &mut dyn FnMut(&str), msg: &str) {
    // at most two messages per document (start and end time), so "once" needs no bookkeeping
    log(msg);
}

fn write_parent_file(w: &mut XmlWriter, msd: &MSData) -> Result<()> {
    for sf in &msd.file_description.source_file_ptrs {
        // skip files with unknown source file type
        let source_file_type = sf.cv_param_child(MS_mass_spectrometer_file_format).cvid;
        if source_file_type == CVID_Unknown {
            continue;
        }
        // skip files with no nativeID format (like acquisition settings)
        let native_id_format = sf.cv_param_child(MS_nativeID_format).cvid;
        if native_id_format == MS_no_nativeID_format {
            continue;
        }
        // if we can't translate the file to a run ID, skip it as a parentFile
        if translate_source_file_type_to_run_id(sf, source_file_type).is_empty() {
            continue;
        }
        let file_name = join(&sf.location, &sf.name);
        let file_type = if native_id_format == MS_scan_number_only_nativeID_format
            || native_id_format == MS_spectrum_identifier_nativeID_format
            || native_id_format == MS_multiple_peak_list_nativeID_format
            || native_id_format == MS_single_peak_list_nativeID_format
        {
            "processedData" // nativeID formats from processed data file types
        } else {
            "RAWData"
        };
        let file_sha1 = sf.cv_param(MS_SHA_1).value;

        let mut a = Attributes::new();
        a.add("fileName", file_name);
        a.add("fileType", file_type);
        a.add("fileSha1", file_sha1);
        w.push_style(STYLE_ATTRIBUTES_ON_MULTIPLE_LINES);
        w.start_element("parentFile", &a, EMPTY)?;
        w.pop_style();
    }
    Ok(())
}

fn write_category_value(w: &mut XmlWriter, category: &'static str, value: &str) -> Result<()> {
    let mut a = Attributes::new();
    a.add("category", category);
    a.add("value", value);
    w.start_element(category, &a, EMPTY)?;
    Ok(())
}

fn write_software(
    w: &mut XmlWriter,
    software: &SoftwarePtr,
    msd: &MSData,
    type_: Option<&str>,
) -> Result<()> {
    let held = software;
    let software = canonical_software(msd, held);
    let mut a = Attributes::new();
    match type_ {
        Some(t) if !t.is_empty() => a.add("type", t),
        _ => a.add("type", software_type(held, msd)),
    }
    a.add("name", software_name(held, &software, msd));
    a.add("version", &software.version);
    w.start_element("software", &a, EMPTY)?;
    Ok(())
}

fn write_ms_instruments(
    w: &mut XmlWriter,
    msd: &MSData,
    instrument_index: &mut InstrumentIndex,
) -> Result<()> {
    for ic in &msd.instrument_configuration_ptrs {
        let index = instrument_index.len() as i32 + 1;
        instrument_index.insert(Arc::as_ptr(ic), index);

        let mut a = Attributes::new();
        a.add("msInstrumentID", index);
        w.start_element("msInstrument", &a, NOT_EMPTY)?;
        write_category_value(w, "msManufacturer", &instrument_manufacturer(ic)?)?;
        write_category_value(w, "msModel", &instrument_model(ic))?;
        write_category_value(w, "msIonisation", &instrument_ionisation(ic))?;
        write_category_value(w, "msMassAnalyzer", &instrument_analyzer(ic))?;
        write_category_value(w, "msDetector", &instrument_detector(ic))?;
        if let Some(sw) = &ic.software_ptr {
            write_software(w, sw, msd, Some("acquisition"))?;
        }
        w.end_element()?; // msInstrument
    }
    Ok(())
}

fn write_processing_operation(
    w: &mut XmlWriter,
    pm: &ProcessingMethod,
    action: CVID,
) -> Result<()> {
    for p in pm.cv_param_children(action) {
        let mut a = Attributes::new();
        a.add("name", p.name());
        w.start_element("processingOperation", &a, EMPTY)?;
    }
    Ok(())
}

fn write_data_processing(w: &mut XmlWriter, msd: &MSData) -> Result<()> {
    for dp in msd.all_data_processing_ptrs() {
        for pm in &dp.processing_methods {
            let mut a = Attributes::new();
            if pm.has_cv_param_child(MS_peak_picking) {
                a.add("centroided", "1");
            }
            if pm.has_cv_param_child(MS_deisotoping) {
                a.add("deisotoped", "1");
            }
            if pm.has_cv_param_child(MS_charge_deconvolution) {
                a.add("chargeDeconvoluted", "1");
            }
            if pm.has_cv_param_child(MS_thresholding) {
                let threshold = pm.cv_param(MS_low_intensity_threshold);
                if !threshold.empty() {
                    a.add("intensityCutoff", threshold.value);
                }
            }
            w.start_element("dataProcessing", &a, NOT_EMPTY)?;

            let file_format_conversion = pm.cv_param_child(MS_file_format_conversion);
            let software_type = if file_format_conversion.empty() {
                "processing"
            } else {
                "conversion"
            };
            if let Some(sw) = &pm.software_ptr {
                write_software(w, sw, msd, Some(software_type))?;
            }

            write_processing_operation(w, pm, MS_data_transformation)?;

            w.push_style(STYLE_INLINE_INNER);
            for u in &pm.user_params {
                w.start("comment")?;
                let text = if u.value.is_empty() {
                    u.name.clone()
                } else {
                    format!("{}: {}", u.name, u.value)
                };
                w.characters(&text, true)?;
                w.end_element()?;
            }
            w.pop_style();
            w.end_element()?; // dataProcessing
        }
    }
    Ok(())
}

struct IndexEntry {
    scan_number: i32,
    offset: u64,
}

/// pwiz `getPolarity`.
fn get_polarity(spectrum: &Spectrum) -> &'static str {
    let mut p = spectrum.cv_param_child(MS_scan_polarity);
    if p.empty() {
        p = spectrum.cv_param_child(MS_polarity_OBSOLETE);
    }
    if p.cvid == MS_positive_scan {
        "+"
    } else if p.cvid == MS_negative_scan {
        "-"
    } else {
        ""
    }
}

/// pwiz `PrecursorInfo` (Serializer_mzXML.cpp).
#[derive(Default)]
struct PrecursorInfo {
    scan_num: String,
    mz: String,
    intensity: String,
    charge: String,
    collision_energy: String,
    activation: String,
    ccs: String,
    window_wideness: f64,
}

impl PrecursorInfo {
    fn empty(&self) -> bool {
        self.scan_num.is_empty()
            && self.mz.is_empty()
            && self.intensity.is_empty()
            && self.charge.is_empty()
            && self.collision_energy.is_empty()
            && self.activation.is_empty()
            && self.ccs.is_empty()
            && self.window_wideness == 0.0
    }
}

fn get_precursor_info(spectrum: &Spectrum, native_id_format: CVID) -> Result<Vec<PrecursorInfo>> {
    let mut result = Vec::new();
    for p in &spectrum.precursors {
        let mut info = PrecursorInfo::default();
        if !p.spectrum_id.is_empty() {
            // mzXML scanNumber takes a different form depending on the source's nativeID format
            info.scan_num =
                id::translate_native_id_to_scan_number(native_id_format, &p.spectrum_id)?;
        }
        if let Some(si) = p.selected_ions.first() {
            info.mz = si.cv_param(MS_selected_ion_m_z).value;
            info.intensity = si.cv_param(MS_peak_intensity).value;
            info.charge = si.cv_param(MS_charge_state).value;
            info.ccs = si.cv_param(MS_collisional_cross_sectional_area).value;
        }
        let act = &p.activation;
        if !act.empty() {
            if act.has_cv_param(MS_ETD) {
                info.activation = "ETD".into();
                if act.has_cv_param(MS_CID) {
                    info.activation.push_str("+SA");
                }
            } else if act.has_cv_param(MS_ECD) {
                info.activation = "ECD".into();
            } else if act.has_cv_param(MS_CID) {
                info.activation = "CID".into();
            } else if act.has_cv_param(MS_HCD) {
                info.activation = "HCD".into();
            }
            if act.has_cv_param(MS_CID) || act.has_cv_param(MS_HCD) {
                info.collision_energy = act.cv_param(MS_collision_energy).value;
            }
        }
        if !p.isolation_window.empty() {
            let lower = p
                .isolation_window
                .cv_param(MS_isolation_window_lower_offset);
            let upper = p
                .isolation_window
                .cv_param(MS_isolation_window_upper_offset);
            if !lower.empty() && !upper.empty() {
                info.window_wideness = lower.value_as::<f64>()?.abs() + upper.value_as::<f64>()?;
            }
        }
        if !info.empty() {
            result.push(info);
        }
    }
    Ok(result)
}

fn write_precursors(w: &mut XmlWriter, info: &[PrecursorInfo]) -> Result<()> {
    w.push_style(STYLE_INLINE_INNER);
    for p in info {
        let mut a = Attributes::new();
        if !p.scan_num.is_empty() {
            a.add("precursorScanNum", &p.scan_num);
        }
        if p.intensity.is_empty() {
            a.add("precursorIntensity", "0"); // required attribute
        } else {
            a.add("precursorIntensity", &p.intensity);
        }
        if !p.charge.is_empty() {
            a.add("precursorCharge", &p.charge);
        }
        if !p.activation.is_empty() {
            a.add("activationMethod", &p.activation);
        }
        if p.window_wideness != 0.0 {
            // XMLWriter::Attributes::add(double): karma, 12 fractional digits
            a.add(
                "windowWideness",
                to_string_f64(p.window_wideness, RealConvertPolicy::AutoNotation),
            );
        }
        if !p.ccs.is_empty() {
            a.add("CCS", &p.ccs);
        }
        w.start_element("precursorMz", &a, NOT_EMPTY)?;
        w.characters(&p.mz, false)?;
        w.end_element()?;
    }
    w.pop_style();
    Ok(())
}

fn write_peaks(
    w: &mut XmlWriter,
    pairs: &[MZIntensityPair],
    bde: &rawbridge_msdata::numcodec::Config,
) -> Result<()> {
    let mut a = Attributes::new();
    let (encoded, binary_byte_count) = if pairs.is_empty() {
        a.add("xsi:nil", "true");
        (String::new(), 0usize)
    } else {
        let flat: Vec<f64> = pairs.iter().flat_map(|p| [p.mz, p.intensity]).collect();
        let (payload, n, _used) =
            rawbridge_msdata::numcodec::Encoder::new(bde.clone()).encode(&flat)?;
        let text = String::from_utf8(payload)
            .map_err(|_| Error::Malformed("[Serializer_mzXML] base64 is not ASCII".into()))?;
        (text, n)
    };

    let precision = match bde.precision {
        rawbridge_msdata::numcodec::Precision::Bits32 => "32",
        rawbridge_msdata::numcodec::Precision::Bits64 => "64",
    };
    if bde.compression == rawbridge_msdata::numcodec::Compression::Zlib {
        a.add("compressionType", "zlib");
        a.add("compressedLen", binary_byte_count);
    } else {
        a.add("compressionType", "none");
        a.add("compressedLen", "0");
    }
    a.add("precision", precision);
    a.add("byteOrder", "network");
    a.add("contentType", "m/z-int");

    w.push_style(STYLE_INLINE_INNER | STYLE_ATTRIBUTES_ON_MULTIPLE_LINES);
    w.start_element("peaks", &a, NOT_EMPTY)?;
    w.characters(&encoded, false)?;
    w.end_element()?;
    w.pop_style();
    Ok(())
}

fn write_scan(
    w: &mut XmlWriter,
    native_id_format: CVID,
    spectrum: &Spectrum,
    bde: &rawbridge_msdata::numcodec::Config,
    instrument_index: &InstrumentIndex,
) -> Result<IndexEntry> {
    let offset = w.position_next();
    let index = spectrum.identity.index;

    // mzXML scanNumber takes a different form depending on the source's nativeID format
    let scan_number: i32 = if native_id_format == MS_multiple_peak_list_nativeID_format {
        index as i32 + 1 // 0-based nativeID, mzXML is 1-based
    } else {
        let s = id::translate_native_id_to_scan_number(native_id_format, &spectrum.identity.id)?;
        if s.is_empty() {
            index as i32 + 1 // scanNumber is a 1-based index for some nativeID formats
        } else {
            s.parse::<i32>().map_err(|_| {
                Error::Malformed(format!(
                    "bad lexical cast: scan number \"{s}\" of spectrum \"{}\" is not an int",
                    spectrum.identity.id
                ))
            })?
        }
    };

    let dummy = Scan::default();
    let scan = spectrum.scan_list.scans.first().unwrap_or(&dummy);

    let spectrum_type = spectrum.cv_param_child(MS_spectrum_type).cvid;
    let scan_type = if spectrum_type == MS_MSn_spectrum || spectrum_type == MS_MS1_spectrum {
        "Full"
    } else if spectrum_type == MS_CRM_spectrum {
        "CRM"
    } else if spectrum_type == MS_SIM_spectrum {
        "SIM"
    } else if spectrum_type == MS_SRM_spectrum {
        "SRM"
    } else if spectrum_type == MS_precursor_ion_spectrum {
        "Q1"
    } else if spectrum_type == MS_constant_neutral_gain_spectrum
        || spectrum_type == MS_constant_neutral_loss_spectrum
    {
        "Q3"
    } else {
        ""
    };

    let ms_level = spectrum.cv_param(MS_ms_level).value;
    let polarity = get_polarity(spectrum);
    let retention_time = get_retention_time(scan)?;
    let low_mz = spectrum.cv_param(MS_lowest_observed_m_z).value;
    let high_mz = spectrum.cv_param(MS_highest_observed_m_z).value;
    let (start_mz, end_mz) = match scan.scan_windows.first() {
        Some(sw) => (
            sw.cv_param(MS_scan_window_lower_limit).value,
            sw.cv_param(MS_scan_window_upper_limit).value,
        ),
        None => (String::new(), String::new()),
    };
    let base_peak_mz = spectrum.cv_param(MS_base_peak_m_z).value;
    let base_peak_intensity = spectrum.cv_param(MS_base_peak_intensity).value;
    let tot_ion_current = spectrum.cv_param(MS_total_ion_current).value;
    let filter_line = spectrum.cv_param(MS_filter_string).value;
    let compensation_voltage = if spectrum.has_cv_param(MS_FAIMS_compensation_voltage) {
        spectrum.cv_param(MS_FAIMS_compensation_voltage).value
    } else {
        String::new()
    };
    let is_centroided = spectrum.has_cv_param(MS_centroid_spectrum);

    let precursor_info = get_precursor_info(spectrum, native_id_format)?;

    let mut pairs = Vec::new();
    spectrum.get_mz_intensity_pairs(&mut pairs)?;

    let mut a = Attributes::new();
    a.add("num", scan_number);
    if !scan_type.is_empty() {
        a.add("scanType", scan_type);
    }
    if !filter_line.is_empty() {
        a.add("filterLine", filter_line);
    }
    // TODO (pwiz): write this attribute only when SpectrumList_PeakPicker has processed the spectrum
    a.add("centroided", if is_centroided { "1" } else { "0" });
    a.add("msLevel", ms_level);
    a.add("peaksCount", pairs.len());
    if !polarity.is_empty() {
        a.add("polarity", polarity);
    }
    a.add("retentionTime", retention_time);
    if let Some(first) = precursor_info.first()
        && !first.collision_energy.is_empty()
    {
        a.add("collisionEnergy", &first.collision_energy);
    }
    for (name, v) in [
        ("lowMz", &low_mz),
        ("highMz", &high_mz),
        ("startMz", &start_mz),
        ("endMz", &end_mz),
        ("basePeakMz", &base_peak_mz),
        ("basePeakIntensity", &base_peak_intensity),
        ("totIonCurrent", &tot_ion_current),
        ("compensationVoltage", &compensation_voltage),
    ] {
        if !v.is_empty() {
            a.add(name, v);
        }
    }
    if let Some(ic) = &scan.instrument_configuration_ptr {
        // pwiz map<InstrumentConfigurationPtr, int>::operator[] gives 0 for an object not in
        // msd.instrumentConfigurationPtrs, even an equal copy with the same id
        a.add(
            "msInstrumentID",
            instrument_index.get(&Arc::as_ptr(ic)).copied().unwrap_or(0),
        );
    }

    w.push_style(STYLE_ATTRIBUTES_ON_MULTIPLE_LINES);
    w.start_element("scan", &a, NOT_EMPTY)?;
    w.pop_style();

    write_precursors(w, &precursor_info)?;
    write_peaks(w, &pairs, bde)?;

    // write userParams as arbitrary nameValue elements
    for u in &spectrum.user_params {
        let mut a = Attributes::new();
        a.add("name", &u.name);
        a.add("value", &u.value);
        w.start_element("nameValue", &a, EMPTY)?;
    }

    w.end_element()?; // scan
    Ok(IndexEntry {
        scan_number,
        offset,
    })
}

#[allow(clippy::too_many_arguments)]
fn write_scans(
    w: &mut XmlWriter,
    msd: &MSData,
    bde: &rawbridge_msdata::numcodec::Config,
    index: &mut Vec<IndexEntry>,
    progress: &mut dyn Progress,
    instrument_index: &InstrumentIndex,
    continue_on_error: bool,
    threads: usize,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    let Some(sl) = &msd.run.spectrum_list_ptr else {
        return Ok(());
    };
    let sl: &SpectrumListPtr = sl;
    let default_native_id_format = id::get_default_native_id_format(msd);
    let size = sl.size();

    rawbridge_msdata::model::workers::with_spectra(
        sl.as_ref(),
        threads,
        |s| s,
        |get| -> Result<()> {
            for i in 0..size {
                // send progress updates, handling cancel
                if !progress.update(i, size, "") {
                    break;
                }

                let spectrum = match get(i) {
                    Ok(s) => s,
                    Err(e) if continue_on_error => {
                        let sid = sl
                            .make_spectrum_identity(i)
                            .map(|s| s.id)
                            .unwrap_or_default();
                        log(&format!("Skipping spectrum {i} \"{sid}\": {e}"));
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };

                // Thermo spectra not from "controllerType=0 controllerNumber=1" are ignored
                if default_native_id_format == MS_Thermo_nativeID_format
                    && !spectrum
                        .identity
                        .id
                        .starts_with("controllerType=0 controllerNumber=1")
                {
                    continue;
                }

                // scans from a source file other than the default are ignored; multiple parentFile
                // elements in mzXML represent the processing history of a single source file.
                // pwiz compares pointers.
                if let Some(sf) = &spectrum.source_file_ptr {
                    let is_default = msd
                        .run
                        .default_source_file_ptr
                        .as_ref()
                        .is_some_and(|d| Arc::ptr_eq(d, sf));
                    if !is_default {
                        continue;
                    }
                }

                index.push(write_scan(
                    w,
                    default_native_id_format,
                    &spectrum,
                    bde,
                    instrument_index,
                )?);
                sl.written(i);
            }
            Ok(())
        },
    )
}

fn write_index(w: &mut XmlWriter, index: &[IndexEntry]) -> Result<()> {
    let mut a = Attributes::new();
    a.add("name", "scan");
    w.start_element("index", &a, NOT_EMPTY)?;
    w.push_style(STYLE_INLINE_INNER);
    for e in index {
        let mut a = Attributes::new();
        a.add("id", e.scan_number);
        w.start_element("offset", &a, NOT_EMPTY)?;
        w.characters(&e.offset.to_string(), false)?;
        w.end_element()?;
    }
    w.pop_style();
    w.end_element()?; // index
    Ok(())
}
