// Ported from ProteoWizard pwiz/data/msdata/Serializer_mzML.cpp (Impl::write, mzMLb branch),
// pwiz/data/msdata/IO.cpp (writeBinaryDataArray, writeMzMLbExtra, write(Spectrum),
// write(Chromatogram), write(SpectrumList), write(ChromatogramList), write(Run),
// write(MSData)) and pwiz/data/msdata/MSDataFile.cpp (write, Format_mzMLb) at ed8dc8a
// (Apache-2.0). See NOTICE.

//! mzMLb writer.
//!
//! The XML is pwiz's non-indexed mzML, produced with `rawbridge_formats::mzml`'s element writers
//! (`crate::mzml::write::io`), except for what the mzMLb branch of pwiz's serializer changes:
//! no `<indexedmzML>` wrapper, index, or checksum; each `<binaryDataArray>` points into an
//! HDF5 dataset (MS:1002841 external HDF5 dataset, MS:1002843 external array length,
//! MS:1002842 external offset) with an empty `<binary/>`; non-primary arrays get
//! `arrayLength="0"`; chromatograms get `defaultArrayLength="0"`; and the spectrum and chromatogram offsets (plus one trailing entry, the
//! position of the list's end tag minus 2) go to `mzML_spectrumIndex` and
//! `mzML_chromatogramIndex`, with the ids NUL-separated in `..._idRef`.

use super::connection::{Backend, ConnectionMzMLb};
use crate::mzml::write::io as mio;
use crate::mzml::write::xml::{
    Attributes, EmptyElementTag, XmlWriter, XmlWriterConfig, encode_xml_id,
};
use rawbridge_msdata::io::{Error, Progress, Result, WriteConfig};
use rawbridge_msdata::model::cv::{
    CVID_Unknown, MS_binary_data_array, MS_external_HDF5_dataset, MS_external_array_length,
    MS_external_offset, MS_instrument_model, MS_intensity_array, MS_m_z_array, MS_time_array,
    cv_term_info, cv_term_info_by_id,
};
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::mzmlb::{TypedArray, truncate_and_predict};
use rawbridge_msdata::numcodec::{Config as CodecConfig, Numpress};
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;
use std::sync::Arc;

const EMPTY: EmptyElementTag = EmptyElementTag::Empty;
const NOT_EMPTY: EmptyElementTag = EmptyElementTag::NotEmpty;

type Conn = Rc<RefCell<ConnectionMzMLb>>;

fn id(s: &str) -> Result<String> {
    encode_xml_id(s).map_err(Error::Malformed)
}

/// pwiz `boost::iostreams::stream<Connection_mzMLb>(con, chunk_size)`: a buffered stream
/// into the `mzML` dataset.
struct MzMLSink {
    conn: Conn,
    buf: Vec<u8>,
    cap: usize,
}

impl Write for MzMLSink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(b);
        if self.buf.len() >= self.cap {
            self.flush()?;
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            self.conn
                .borrow_mut()
                .write_mzml(&self.buf)
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            self.buf.clear();
        }
        Ok(())
    }
}

/// Which list an array belongs to (pwiz `BinaryDataEncoder::Type`).
#[derive(Clone, Copy)]
enum ArrayOwner {
    Spectrum,
    Chromatogram,
}

/// Array payload: float (`BinaryDataArray`) or integer (`IntegerDataArray`).
enum Payload<'a> {
    Float(&'a [f64]),
    Integer(&'a [i64]),
}

/// `writeBinaryDataArray` + `writeMzMLbExtra` for one array.
fn write_binary_data_array(
    w: &mut XmlWriter,
    conn: &Conn,
    pc: &ParamContainer,
    dp: Option<&DataProcessingPtr>,
    data: Payload,
    config: &CodecConfig,
    owner: ArrayOwner,
) -> Result<()> {
    let array_cvid = pc.cv_param_child(MS_binary_data_array).cvid;
    let array_type = if array_cvid == CVID_Unknown {
        ""
    } else {
        cv_term_info(array_cvid).id
    };
    let mut cfg = config.clone();
    cfg.format = rawbridge_msdata::numcodec::Format::MzMLb;
    let (encoded, len) = match data {
        Payload::Float(d) => (
            rawbridge_msdata::numcodec::encode(d, &cfg, array_type)?,
            d.len(),
        ),
        Payload::Integer(d) => (
            rawbridge_msdata::numcodec::encode_integers(d, &cfg, array_type)?,
            d.len(),
        ),
    };
    let used = &encoded.config;

    // dataset name: "spectrum_" or "chromatogram_" + accession with ':' -> '_'
    let mut dataset = match owner {
        ArrayOwner::Spectrum => "spectrum_",
        ArrayOwner::Chromatogram => "chromatogram_",
    }
    .to_string();
    dataset.push_str(&cv_term_info(array_cvid).id.replace(':', "_"));

    let offset;
    {
        let mut c = conn.borrow_mut();
        if used.numpress != Numpress::None {
            dataset.push_str(match used.numpress {
                Numpress::Linear => "_numpress_linear",
                Numpress::Pic => "_numpress_pic",
                _ => "_numpress_slof",
            });
            offset = c.tell(&dataset);
            if !encoded.data.is_empty() {
                c.write_opaque(&dataset, &encoded.data)?;
            }
        } else {
            match data {
                Payload::Float(d) => {
                    match truncate_and_predict(d, used.precision, used.truncation, used.prediction)?
                    {
                        TypedArray::Float(v) => {
                            dataset.push_str("_float");
                            offset = c.tell(&dataset);
                            if !v.is_empty() {
                                c.write_f32(&dataset, &v)?;
                            }
                        }
                        TypedArray::Double(v) => {
                            dataset.push_str("_double");
                            offset = c.tell(&dataset);
                            if !v.is_empty() {
                                c.write_f64(&dataset, &v)?;
                            }
                        }
                    }
                }
                Payload::Integer(d) => {
                    dataset.push_str("_int64");
                    offset = c.tell(&dataset);
                    if !d.is_empty() {
                        c.write_i64(&dataset, d)?;
                    }
                }
            }
        }
    }

    let mut a = Attributes::new();
    // primary array types can never override the default array length
    if !pc.has_cv_param(MS_m_z_array)
        && !pc.has_cv_param(MS_time_array)
        && !pc.has_cv_param(MS_intensity_array)
    {
        a.add("arrayLength", 0);
    }
    a.add("encodedLength", encoded.encoded_length());
    if let Some(dp) = dp {
        a.add("dataProcessingRef", id(&dp.id)?);
    }
    w.start_element("binaryDataArray", &a, NOT_EMPTY)?;
    for t in &encoded.cv_terms {
        let info = cv_term_info_by_id(t.accession).map_err(|e| {
            Error::Unsupported(format!(
                "[IO::write()] encoding term {} is not in the CV: {e}",
                t.accession
            ))
        })?;
        mio::write_cv_param(w, &CVParam::new(info.cvid))?;
    }
    mio::write_cv_param(w, &CVParam::with_value(MS_external_HDF5_dataset, dataset))?;
    mio::write_cv_param(
        w,
        &CVParam::with_value(MS_external_array_length, len.to_string()),
    )?;
    mio::write_cv_param(
        w,
        &CVParam::with_value(MS_external_offset, offset.to_string()),
    )?;
    mio::write_param_container(w, pc)?;
    w.start_element("binary", &Attributes::new(), EMPTY)?;
    w.end_element()?;
    Ok(())
}

fn write_binary_data_array_list(
    w: &mut XmlWriter,
    conn: &Conn,
    floats: &[BinaryDataArrayPtr],
    integers: &[IntegerDataArrayPtr],
    config: &CodecConfig,
    owner: ArrayOwner,
) -> Result<()> {
    if floats.len() + integers.len() == 0 {
        return Ok(());
    }
    let mut a = Attributes::new();
    a.add("count", floats.len() + integers.len());
    w.start_element("binaryDataArrayList", &a, NOT_EMPTY)?;
    for b in floats {
        write_binary_data_array(
            w,
            conn,
            &b.params,
            b.data_processing_ptr.as_ref(),
            Payload::Float(&b.data),
            config,
            owner,
        )?;
    }
    for b in integers {
        write_binary_data_array(
            w,
            conn,
            &b.params,
            b.data_processing_ptr.as_ref(),
            Payload::Integer(&b.data),
            config,
            owner,
        )?;
    }
    w.end_element()?;
    Ok(())
}

/// `write(Spectrum, MSData, config)`.
fn write_spectrum(
    w: &mut XmlWriter,
    conn: &Conn,
    s: &Spectrum,
    index: usize,
    msd: &MSData,
    config: &CodecConfig,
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
    mio::write_param_container(w, &s.params)?;
    mio::write_scan_list(w, &s.scan_list, msd)?;
    if !s.precursors.is_empty() {
        let mut a = Attributes::new();
        a.add("count", s.precursors.len());
        w.start_element("precursorList", &a, NOT_EMPTY)?;
        for p in &s.precursors {
            mio::write_precursor(w, p)?;
        }
        w.end_element()?;
    }
    if !s.products.is_empty() {
        let mut a = Attributes::new();
        a.add("count", s.products.len());
        w.start_element("productList", &a, NOT_EMPTY)?;
        for p in &s.products {
            mio::write_product(w, p)?;
        }
        w.end_element()?;
    }
    write_binary_data_array_list(
        w,
        conn,
        &s.binary_data_array_ptrs,
        &s.integer_data_array_ptrs,
        config,
        ArrayOwner::Spectrum,
    )?;
    w.end_element()?;
    Ok(())
}

/// `write(Chromatogram, config)`.
fn write_chromatogram(
    w: &mut XmlWriter,
    conn: &Conn,
    c: &Chromatogram,
    index: usize,
    config: &CodecConfig,
) -> Result<()> {
    let mut a = Attributes::new();
    a.add("index", index);
    a.add("id", &c.identity.id); // not an XML:ID
    // pwiz writes 0 for chromatograms in mzMLb; readers take it from the external length
    a.add("defaultArrayLength", 0);
    if let Some(dp) = &c.data_processing_ptr {
        a.add("dataProcessingRef", id(&dp.id)?);
    }
    w.start_element("chromatogram", &a, NOT_EMPTY)?;
    mio::write_param_container(w, &c.params)?;
    if !c.precursor.empty() {
        mio::write_precursor(w, &c.precursor)?;
    }
    if !c.product.empty() {
        mio::write_product(w, &c.product)?;
    }
    write_binary_data_array_list(
        w,
        conn,
        &c.binary_data_array_ptrs,
        &c.integer_data_array_ptrs,
        config,
        ArrayOwner::Chromatogram,
    )?;
    w.end_element()?;
    Ok(())
}

struct ListState<'p> {
    progress: &'p mut dyn Progress,
    continue_on_error: bool,
    log: &'p mut dyn FnMut(&str),
    threads: usize,
}

/// `write(SpectrumList, ...)` with the mzMLb trailing position.
fn write_spectrum_list(
    w: &mut XmlWriter,
    conn: &Conn,
    list: &dyn SpectrumList,
    msd: &MSData,
    config: &CodecConfig,
    positions: &mut Vec<i64>,
    st: &mut ListState,
) -> Result<()> {
    let size = list.size();
    let mut a = Attributes::new();
    a.add("count", size);
    if let Some(dp) = list.data_processing_ptr() {
        a.add("defaultDataProcessingRef", &dp.id);
    }
    w.start_element("spectrumList", &a, NOT_EMPTY)?;
    let mut skipped = 0usize;
    let threads = st.threads;
    rawbridge_msdata::model::workers::with_spectra(
        list,
        threads,
        |s| s,
        |get| -> Result<()> {
            for i in 0..size {
                if !st.progress.update(i, size, "writing spectra") {
                    break;
                }
                let spectrum = match get(i) {
                    Ok(s) => s,
                    Err(e) if st.continue_on_error => {
                        let sid = list
                            .spectrum_identity(i)
                            .map(|s| s.id.clone())
                            .unwrap_or_default();
                        (st.log)(&format!("Skipping spectrum {i} \"{sid}\": {e}"));
                        skipped += 1;
                        positions.push(-1);
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                positions.push(w.position_next() as i64);
                if spectrum.identity.index != i {
                    return Err(Error::Malformed(
                        "[IO::write(SpectrumList)] Bad index.".into(),
                    ));
                }
                write_spectrum(w, conn, &spectrum, i - skipped, msd, config)?;
            }
            Ok(())
        },
    )?;
    positions.push(w.position_next() as i64 - 2);
    w.end_element()?;
    Ok(())
}

/// `write(ChromatogramList, ...)` with the mzMLb trailing position.
fn write_chromatogram_list(
    w: &mut XmlWriter,
    conn: &Conn,
    list: &dyn ChromatogramList,
    config: &CodecConfig,
    positions: &mut Vec<i64>,
    st: &mut ListState,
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
        if !st.progress.update(i, size, "writing chromatograms") {
            break;
        }
        let chromatogram = match list.chromatogram(i, true) {
            Ok(c) => c,
            Err(e) if st.continue_on_error => {
                let cid = list
                    .chromatogram_identity(i)
                    .map(|c| c.id.clone())
                    .unwrap_or_default();
                (st.log)(&format!("Skipping chromatogram {i} \"{cid}\": {e}"));
                skipped += 1;
                positions.push(-1);
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        positions.push(w.position_next() as i64);
        if chromatogram.identity.index != i {
            return Err(Error::Malformed(
                "[IO::write(ChromatogramList)] Bad index.".into(),
            ));
        }
        write_chromatogram(w, conn, &chromatogram, i - skipped, config)?;
    }
    positions.push(w.position_next() as i64 - 2);
    w.end_element()?;
    Ok(())
}

/// `writeList`.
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

/// `write(MSData, ...)`: the `<mzML>` element, with run and lists.
fn write_msdata(
    w: &mut XmlWriter,
    conn: &Conn,
    msd: &MSData,
    config: &CodecConfig,
    spectrum_positions: &mut Vec<i64>,
    chromatogram_positions: &mut Vec<i64>,
    st: &mut ListState,
) -> Result<()> {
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
            mio::write_cv(w, cv)?;
        }
        w.end_element()?;
    }
    mio::write_file_description(w, &msd.file_description)?;
    write_list(
        w,
        &msd.param_group_ptrs,
        "referenceableParamGroupList",
        mio::write_param_group,
    )?;
    write_list(w, &msd.sample_ptrs, "sampleList", mio::write_sample)?;
    write_list(w, &msd.software_ptrs, "softwareList", mio::write_software)?;
    write_list(
        w,
        &msd.scan_settings_ptrs,
        "scanSettingsList",
        mio::write_scan_settings,
    )?;
    if msd.instrument_configuration_ptrs.is_empty() {
        let mut ic = InstrumentConfiguration::new("IC");
        ic.set_cv(MS_instrument_model);
        write_list(
            w,
            &[Arc::new(ic)],
            "instrumentConfigurationList",
            mio::write_instrument_configuration,
        )?;
    } else {
        write_list(
            w,
            &msd.instrument_configuration_ptrs,
            "instrumentConfigurationList",
            mio::write_instrument_configuration,
        )?;
    }
    write_list(
        w,
        &msd.all_data_processing_ptrs(),
        "dataProcessingList",
        mio::write_data_processing,
    )?;

    // write(Run)
    let run = &msd.run;
    let mut a = Attributes::new();
    a.add("id", id(&run.id)?);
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
    mio::write_param_container(w, &run.params)?;
    if let Some(sl) = run.spectrum_list_ptr.as_ref().filter(|l| l.size() > 0) {
        write_spectrum_list(w, conn, sl.as_ref(), msd, config, spectrum_positions, st)?;
    }
    if let Some(cl) = run.chromatogram_list_ptr.as_ref().filter(|l| l.size() > 0) {
        write_chromatogram_list(w, conn, cl.as_ref(), config, chromatogram_positions, st)?;
    }
    w.end_element()?;
    w.end_element()?;
    Ok(())
}

/// Writes `msd` as mzMLb to `path` (pwiz `MSDataFile::write` with `Format_mzMLb`).
///
/// `--mzMLbCompressionLevel 0` with zlib array compression becomes level 4, as in pwiz.
pub fn write_mzmlb(
    msd: &MSData,
    path: &str,
    config: &WriteConfig,
    progress: &mut dyn Progress,
) -> Result<()> {
    write_mzmlb_with_log(msd, path, config, progress, &mut |m| eprintln!("{m}"))
}

/// The note printed (once per process) after mzMLb is written by hdf5-pure.
pub const PURE_FORMAT_NOTE: &str = "mzMLb written in HDF5 1.10 format; pwiz 3.0 (HDF5 1.8) cannot read it; build with --features hdf5-c-write for pwiz-readable output";

/// [`write_mzmlb`] with a sink for the "Skipping ..." lines of `--continueOnError`.
pub fn write_mzmlb_with_log(
    msd: &MSData,
    path: &str,
    config: &WriteConfig,
    progress: &mut dyn Progress,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    let backend = Backend::default_for_build();
    write_mzmlb_with_backend(msd, path, config, progress, log, backend)?;
    if backend == Backend::Pure {
        static NOTE: std::sync::Once = std::sync::Once::new();
        NOTE.call_once(|| eprintln!("{PURE_FORMAT_NOTE}"));
    }
    Ok(())
}

/// [`write_mzmlb_with_log`] with an explicit [`Backend`] (no note).
pub fn write_mzmlb_with_backend(
    msd: &MSData,
    path: &str,
    config: &WriteConfig,
    progress: &mut dyn Progress,
    log: &mut dyn FnMut(&str),
    backend: Backend,
) -> Result<()> {
    let mut level = config.mzmlb_compression_level;
    if config.binary_encoder.compression == rawbridge_msdata::numcodec::Compression::Zlib
        && level == 0
    {
        level = 4;
    }
    let conn: Conn = Rc::new(RefCell::new(ConnectionMzMLb::create_with(
        path,
        config.mzmlb_chunk_size,
        level,
        backend,
    )?));
    let mut sink = MzMLSink {
        conn: conn.clone(),
        buf: Vec::with_capacity(config.mzmlb_chunk_size.max(1) as usize),
        cap: config.mzmlb_chunk_size.max(1) as usize,
    };

    let mut bde = config.binary_encoder.clone();
    bde.byte_order = rawbridge_msdata::numcodec::ByteOrder::LittleEndian; // mzML always little endian

    let mut spectrum_positions = Vec::new();
    let mut chromatogram_positions = Vec::new();
    let cancelled;
    {
        let mut w = XmlWriter::new(&mut sink, XmlWriterConfig::default());
        w.processing_instruction("xml", "version=\"1.0\" encoding=\"utf-8\"")?;
        let mut st = ListState {
            progress,
            continue_on_error: config.continue_on_error,
            log,
            threads: config.worker_threads,
        };
        write_msdata(
            &mut w,
            &conn,
            msd,
            &bde,
            &mut spectrum_positions,
            &mut chromatogram_positions,
            &mut st,
        )?;
        w.flush()?;
        cancelled = !st.progress.update(0, 0, "writing indexes");
    }
    sink.flush()?;
    drop(sink);

    if !cancelled {
        let mut c = conn.borrow_mut();
        if !spectrum_positions.is_empty() {
            c.write_i64("mzML_spectrumIndex", &spectrum_positions)?;
            let list = msd
                .run
                .spectrum_list_ptr
                .as_ref()
                .expect("positions imply a spectrum list");
            let mut id_refs = Vec::new();
            let mut spot_ids = Vec::new();
            let mut has_spot_ids = false;
            for i in 0..spectrum_positions.len() - 1 {
                let si = list.spectrum_identity(i)?;
                id_refs.extend_from_slice(si.id.as_bytes());
                id_refs.push(0);
                if !si.spot_id.is_empty() {
                    spot_ids.extend_from_slice(si.spot_id.as_bytes());
                    spot_ids.push(0);
                    has_spot_ids = true;
                }
            }
            c.write_chars("mzML_spectrumIndex_idRef", &id_refs)?;
            if has_spot_ids {
                c.write_chars("mzML_spectrumIndex_spotID", &spot_ids)?;
            }
        }
        if !chromatogram_positions.is_empty() {
            c.write_i64("mzML_chromatogramIndex", &chromatogram_positions)?;
            let list = msd
                .run
                .chromatogram_list_ptr
                .as_ref()
                .expect("positions imply a chromatogram list");
            let mut id_refs = Vec::new();
            for i in 0..chromatogram_positions.len() - 1 {
                let ci = list.chromatogram_identity(i)?;
                id_refs.extend_from_slice(ci.id.as_bytes());
                id_refs.push(0);
            }
            c.write_chars("mzML_chromatogramIndex_idRef", &id_refs)?;
        }
    }
    let conn = Rc::try_unwrap(conn)
        .map_err(|_| Error::Malformed("[mzMLb] connection still shared".into()))?
        .into_inner();
    conn.close()
}
