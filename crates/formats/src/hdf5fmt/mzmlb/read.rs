// Ported from ProteoWizard pwiz/data/msdata/DefaultReaderList.cpp (Reader_mzMLb),
// pwiz/data/msdata/IO.cpp (HandlerBinaryDataArray::readMzMLbBinaryDataArray, predict) and
// pwiz/data/msdata/Index_mzML.cpp (mzMLb index) at ed8dc8a (Apache-2.0). See NOTICE.

//! mzMLb reader.
//!
//! pwiz reads mzMLb by running its mzML parser over the `mzML` dataset and, at each
//! `<binary>`, reading the array from the external dataset. Here the `mzML` dataset is
//! copied to an anonymous temporary file and parsed with `rawbridge_formats::mzml`'s reader (header and
//! lazy spectrum/chromatogram lists); each spectrum or chromatogram it returns is then
//! completed from HDF5: the encoding and external-array cvParams of every
//! `<binaryDataArray>` are re-read from that element's XML (the mzML reader consumes the
//! encoding terms), the MS:1002841/MS:1002842/MS:1002843 params are removed as pwiz does,
//! the values are read (numpress arrays as opaque bytes, decoded), prediction is undone, and
//! a primary array's external length becomes the `defaultArrayLength`.
//!
//! The spectrum and chromatogram offsets come from a scan of the XML rather than from the
//! `mzML_spectrumIndex` datasets; both give the same elements for files pwiz writes (see
//! docs/differences/hdf5.md for pwiz's spotID index quirk, which is not reproduced).

use super::connection::ConnectionMzMLb;
use crate::hdf5fmt::pure::HDF5_SIGNATURE;
use crate::mzml::read::source::Source;
use rawbridge_msdata::io::{Error as IoError, Reader, ReaderConfig, Result as IoResult};
use rawbridge_msdata::model::cv::{
    CVID, MS_binary_data_compression_type, MS_binary_data_type, MS_external_HDF5_dataset,
    MS_external_array_length, MS_external_offset, MS_intensity_array, MS_m_z_array, MS_time_array,
    MS_wavelength_array, cv_is_a, cv_term_info_by_id,
};
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::{ArrayKind, Format, Numpress, TermClass};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

fn classify(accession: &str) -> TermClass {
    match cv_term_info_by_id(accession) {
        Ok(t) if t.cvid != rawbridge_msdata::model::cv::CVID_Unknown => {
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

fn rt(m: impl Into<String>) -> rawbridge_msdata::model::Error {
    rawbridge_msdata::model::Error::Runtime(m.into())
}

fn io_to_model(e: IoError) -> rawbridge_msdata::model::Error {
    rt(e.to_string())
}

/// pwiz `Reader_mzMLb`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderMzMLb;

impl Reader for ReaderMzMLb {
    fn type_name(&self) -> &'static str {
        "mzMLb"
    }

    /// The HDF5 signature, then an `mzML` dataset with a `version` attribute.
    fn identify(&self, path: &str, head: &[u8]) -> Option<&'static str> {
        if head.len() < HDF5_SIGNATURE.len() || head[..HDF5_SIGNATURE.len()] != HDF5_SIGNATURE {
            return None;
        }
        ConnectionMzMLb::open(path, true).ok().map(|_| "mzMLb")
    }

    fn read(
        &self,
        path: &str,
        _head: &[u8],
        run_index: usize,
        config: &ReaderConfig,
    ) -> IoResult<MSData> {
        if run_index != 0 {
            return Err(IoError::Unsupported(
                "[Reader_mzML::read] multiple runs not supported".into(),
            ));
        }
        read(Path::new(path), true, config.beyond_pwiz)
    }
}

/// One `<binaryDataArray>` as written in the XML.
#[derive(Debug, Default)]
struct ArrayXml {
    encoded_length: usize,
    /// cvParam accessions and values, own params first, then those of referenced groups.
    terms: Vec<(String, String)>,
    group_refs: Vec<String>,
}

impl ArrayXml {
    fn value(&self, cvid: CVID) -> Option<&str> {
        self.terms.iter().find_map(|(acc, v)| {
            cv_term_info_by_id(acc)
                .ok()
                .filter(|t| t.cvid == cvid)
                .map(|_| v.as_str())
        })
    }
}

/// Parses the `<binaryDataArray>` elements of the spectrum or chromatogram element starting
/// at `offset` in the XML.
fn parse_arrays(
    xml: &Source,
    offset: u64,
    element: &[u8],
) -> rawbridge_msdata::model::Result<Vec<ArrayXml>> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_reader(xml.reader_at(offset));
    let mut buf = Vec::new();
    let mut arrays = Vec::new();
    let mut current: Option<ArrayXml> = None;
    let mut depth = 0usize;
    let attr = |e: &quick_xml::events::BytesStart, name: &[u8]| -> Option<String> {
        e.attributes()
            .flatten()
            .find(|a| a.key.as_ref() == name)
            .map(|a| {
                a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).into_owned())
            })
    };
    loop {
        let ev = r
            .read_event_into(&mut buf)
            .map_err(|e| rt(format!("[mzMLb] XML error at offset {offset}: {e}")))?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                let name = e.name().as_ref().to_vec();
                if name == b"binaryDataArray" {
                    current = Some(ArrayXml {
                        encoded_length: attr(e, b"encodedLength")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0),
                        ..Default::default()
                    });
                } else if let Some(a) = current.as_mut() {
                    if name == b"cvParam" {
                        a.terms.push((
                            attr(e, b"accession").unwrap_or_default(),
                            attr(e, b"value").unwrap_or_default(),
                        ));
                    } else if name == b"referenceableParamGroupRef" {
                        a.group_refs.push(attr(e, b"ref").unwrap_or_default());
                    }
                }
                if !empty {
                    depth += 1;
                }
                if empty && name == b"binaryDataArray" {
                    arrays.extend(current.take());
                }
            }
            Event::End(ref e) => {
                let name = e.name().as_ref().to_vec();
                if name == b"binaryDataArray" {
                    arrays.extend(current.take());
                }
                depth = depth.saturating_sub(1);
                if name == element || depth == 0 {
                    break;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(arrays)
}

/// pwiz `extractCVParamValue` on the array's own params: removes the first own cvParam
/// with `cvid`.
fn remove_first(pc: &mut ParamContainer, cvid: CVID) {
    if let Some(i) = pc.cv_params.iter().position(|p| p.cvid == cvid) {
        pc.cv_params.remove(i);
    }
}

fn is_primary(pc: &ParamContainer) -> bool {
    pc.has_cv_param(MS_m_z_array)
        || pc.has_cv_param(MS_time_array)
        || pc.has_cv_param(MS_intensity_array)
        || pc.has_cv_param(MS_wavelength_array)
}

/// State shared by the lists of one mzMLb file.
struct Shared {
    conn: Mutex<ConnectionMzMLb>,
    /// Read at given positions, so that threads do not share a cursor.
    xml: Source,
    groups: Vec<ParamGroupPtr>,
}

impl Shared {
    /// `readMzMLbBinaryDataArray` for every array of one spectrum or chromatogram.
    fn fill(
        &self,
        offset: i64,
        element: &[u8],
        floats: &mut [BinaryDataArrayPtr],
        integers: &mut [IntegerDataArrayPtr],
        default_array_length: &mut usize,
    ) -> rawbridge_msdata::model::Result<()> {
        if floats.is_empty() && integers.is_empty() {
            return Ok(());
        }
        let offset = u64::try_from(offset).map_err(|_| rt("[mzMLb] element has no offset"))?;
        let arrays = parse_arrays(&self.xml, offset, element)?;
        let (mut fi, mut ii) = (0usize, 0usize);
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        for mut ax in arrays {
            // terms of referenced param groups count too (they are not removed)
            for r in &ax.group_refs {
                if let Some(g) = self.groups.iter().find(|g| g.id == *r) {
                    for p in &g.params.cv_params {
                        ax.terms.push((
                            rawbridge_msdata::model::cv::cv_term_info(p.cvid)
                                .id
                                .to_string(),
                            p.value.clone(),
                        ));
                    }
                }
            }
            let (config, kind) = rawbridge_msdata::numcodec::config_from_terms(
                ax.terms.iter().map(|(a, _)| a.as_str()),
                Format::MzMLb,
                classify,
            )
            .map_err(|e| rt(e.to_string()))?;
            let dataset = ax.value(MS_external_HDF5_dataset).map(str::to_string);
            let length = ax
                .value(MS_external_array_length)
                .map(|v| {
                    v.parse::<usize>()
                        .map_err(|_| rt(format!("[mzMLb] bad external array length \"{v}\"")))
                })
                .transpose()?;
            let ext_offset = ax
                .value(MS_external_offset)
                .map(|v| {
                    v.parse::<u64>()
                        .map_err(|_| rt(format!("[mzMLb] bad external offset \"{v}\"")))
                })
                .transpose()?
                .unwrap_or(0);
            let (pc, data) = match kind {
                ArrayKind::Float => {
                    let a = floats
                        .get_mut(fi)
                        .ok_or_else(|| rt("[mzMLb] array kinds of XML and reader disagree"))?;
                    fi += 1;
                    let a = Arc::make_mut(a);
                    (&mut a.params, Data::Float(&mut a.data))
                }
                ArrayKind::Integer => {
                    let a = integers
                        .get_mut(ii)
                        .ok_or_else(|| rt("[mzMLb] array kinds of XML and reader disagree"))?;
                    ii += 1;
                    let a = Arc::make_mut(a);
                    (&mut a.params, Data::Integer(&mut a.data))
                }
            };
            remove_first(pc, MS_external_HDF5_dataset);
            remove_first(pc, MS_external_array_length);
            remove_first(pc, MS_external_offset);
            let array_length = length.unwrap_or(0);
            if length.is_some() && is_primary(pc) {
                *default_array_length = array_length;
            }
            let Some(dataset) = dataset.filter(|d| !d.is_empty()) else {
                continue;
            };
            conn.seek(&dataset, ext_offset);
            match data {
                Data::Float(v) => {
                    if config.numpress != Numpress::None {
                        let bytes = if ax.encoded_length > 0 {
                            conn.read_opaque(&dataset, ax.encoded_length)
                                .map_err(io_to_model)?
                        } else {
                            Vec::new()
                        };
                        let mut cfg = config.clone();
                        cfg.format = Format::MzMLb;
                        *v = if bytes.is_empty() {
                            Vec::new()
                        } else {
                            rawbridge_msdata::numcodec::Encoder::new(cfg)
                                .decode(&bytes, None)
                                .map_err(|e| rt(e.to_string()))?
                        };
                    } else if array_length > 0 {
                        *v = conn.read_f64(&dataset, array_length).map_err(io_to_model)?;
                    } else {
                        v.clear();
                    }
                    rawbridge_msdata::numcodec::mzmlb::unpredict(
                        v,
                        config.precision,
                        config.prediction,
                    );
                }
                Data::Integer(v) => {
                    if config.prediction != rawbridge_msdata::numcodec::Prediction::None {
                        return Err(rt(
                            "[mzMLb] prediction on an integer array is not supported",
                        ));
                    }
                    if config.numpress != Numpress::None {
                        return Err(rt("[mzMLb] numpress on an integer array is not supported"));
                    }
                    *v = if array_length > 0 {
                        conn.read_i64(&dataset, array_length).map_err(io_to_model)?
                    } else {
                        Vec::new()
                    };
                }
            }
        }
        Ok(())
    }
}

enum Data<'a> {
    Float(&'a mut Vec<f64>),
    Integer(&'a mut Vec<i64>),
}

/// Spectrum list over an mzMLb file: the mzML reader's list completed from HDF5.
pub struct SpectrumListMzMLb {
    inner: SpectrumListPtr,
    shared: Arc<Shared>,
    dp: Option<DataProcessingPtr>,
}

impl SpectrumList for SpectrumListMzMLb {
    fn size(&self) -> usize {
        self.inner.size()
    }
    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.inner.spectrum_identity(index)
    }
    fn find(&self, id: &str) -> usize {
        self.inner.find(id)
    }
    fn find_spot_id(&self, spot_id: &str) -> IndexList {
        self.inner.find_spot_id(spot_id)
    }
    fn spectrum(
        &self,
        index: usize,
        _get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        // pwiz reads the external arrays whenever it parses <binary>, whatever was asked.
        let mut s = (*self.inner.spectrum(index, true)?).clone();
        let offset = self.inner.spectrum_identity(index)?.source_file_position;
        self.shared.fill(
            offset,
            b"spectrum",
            &mut s.binary_data_array_ptrs,
            &mut s.integer_data_array_ptrs,
            &mut s.default_array_length,
        )?;
        Ok(Arc::new(s))
    }
    fn spectrum_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        match detail_level {
            DetailLevel::FullData | DetailLevel::FullMetadata => self.spectrum(index, true),
            _ => self.inner.spectrum_with_detail(index, detail_level),
        }
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }
}

/// Chromatogram list over an mzMLb file.
pub struct ChromatogramListMzMLb {
    inner: ChromatogramListPtr,
    shared: Arc<Shared>,
    dp: Option<DataProcessingPtr>,
}

impl ChromatogramList for ChromatogramListMzMLb {
    fn size(&self) -> usize {
        self.inner.size()
    }
    fn chromatogram_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&ChromatogramIdentity> {
        self.inner.chromatogram_identity(index)
    }
    fn find(&self, id: &str) -> usize {
        self.inner.find(id)
    }
    fn chromatogram(
        &self,
        index: usize,
        _get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<ChromatogramPtr> {
        let mut c = (*self.inner.chromatogram(index, true)?).clone();
        let offset = self
            .inner
            .chromatogram_identity(index)?
            .source_file_position;
        self.shared.fill(
            offset,
            b"chromatogram",
            &mut c.binary_data_array_ptrs,
            &mut c.integer_data_array_ptrs,
            &mut c.default_array_length,
        )?;
        Ok(Arc::new(c))
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }
}

/// Copies the `mzML` dataset to an anonymous temporary file and opens it.
fn extract_xml(conn: &ConnectionMzMLb) -> IoResult<(tempfile::NamedTempFile, Source)> {
    let dir = match std::env::var_os("TMPDIR") {
        Some(d) if !d.is_empty() => std::path::PathBuf::from(d),
        _ => std::env::temp_dir(),
    };
    let mut tmp = tempfile::Builder::new()
        .prefix(".msc-mzmlb-")
        .suffix(".mzML")
        .tempfile_in(dir)?;
    let size = conn.mzml_size();
    let mut buf = vec![0u8; (16 << 20).min(size as usize).max(1)];
    let mut pos = 0u64;
    {
        let mut out = std::io::BufWriter::new(tmp.as_file_mut());
        while pos < size {
            let n = conn.read_mzml(pos, &mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            pos += n as u64;
        }
        out.flush()?;
    }
    let xml = Source::open(tmp.path())?;
    Ok((tmp, xml))
}

/// pwiz `Reader_mzMLb::read` (with `fillInCommonMetadata` when `common_metadata`).
pub fn read_mzmlb(path: &Path, common_metadata: bool) -> IoResult<MSData> {
    read(path, common_metadata, false)
}

/// `beyond_pwiz`: see [`ReaderConfig::beyond_pwiz`].
fn read(path: &Path, common_metadata: bool, beyond_pwiz: bool) -> IoResult<MSData> {
    let path_str = path.to_string_lossy().into_owned();
    let conn = ConnectionMzMLb::open(&path_str, false)?;
    let (tmp, xml) = extract_xml(&conn)?;
    // the root element decides indexed or not, as in pwiz (rawbridge_formats::mzml checks it the same way)
    {
        let mut head = Vec::with_capacity(512);
        xml.reader_at(0).take(512).read_to_end(&mut head)?;
        if crate::mzml::read::xml_root_element(&head).is_none() {
            return Err(IoError::Malformed(
                "[Reader_mzMLb::read] the mzML dataset is not mzML".into(),
            ));
        }
    }
    let mut msd = crate::mzml::read::open(tmp.path(), false, beyond_pwiz)
        .map_err(crate::mzml::read::io_error)?;
    let dp = if common_metadata {
        Some(crate::mzml::read::fill_in_common_metadata(
            &path_str, &mut msd,
        ))
    } else {
        None
    };
    // the mzML reader opened its own handle; the named file can go now
    drop(tmp);
    let shared = Arc::new(Shared {
        conn: Mutex::new(conn),
        xml,
        groups: msd.param_group_ptrs.clone(),
    });
    if let Some(inner) = msd.run.spectrum_list_ptr.take() {
        let dp = dp.clone().or_else(|| inner.data_processing_ptr());
        msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListMzMLb {
            inner,
            shared: shared.clone(),
            dp,
        }));
    }
    if let Some(inner) = msd.run.chromatogram_list_ptr.take() {
        let dp = dp.or_else(|| inner.data_processing_ptr());
        msd.run.chromatogram_list_ptr = Some(Arc::new(ChromatogramListMzMLb { inner, shared, dp }));
    }
    Ok(msd)
}
