// Ported from ProteoWizard pwiz/data/msdata/SpectrumList_MGF.cpp, Serializer_MGF.cpp (read) and
// DefaultReaderList.cpp (Reader_MGF, appendSourceFile, getSoftwarePwiz, fillInCommonMetadata)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! MGF reader. pwiz: `Reader_MGF`, `Serializer_MGF::read`, `SpectrumList_MGF`.
//!
//! Lines are bytes, as in pwiz; text that ends up in a cvParam (TITLE, SCANS, PEPMASS, ...)
//! is converted to UTF-8 lossily (invalid bytes become U+FFFD).

use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::cv::*;
use rawbridge_msdata::model::lexical::LexicalCast;
use rawbridge_msdata::model::{
    CVParam, ChromatogramListSimple, DataProcessing, IndexList, MSData, Precursor,
    ProcessingMethod, Scan, SelectedIon, Software, SoftwarePtr, SourceFile, Spectrum,
    SpectrumIdentity, SpectrumList, SpectrumListBase, SpectrumPtr, default_cv_list,
};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

/// `pwiz::msdata::Version::str()` of the reference build.
pub use rawbridge_msdata::model::PWIZ_VERSION;

/// Seekable byte source behind the lazy spectrum list (pwiz `shared_ptr<istream>`).
pub trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

const START_TAG_CCS_IN_TITLE: &[u8] = b"ccs=";
const END_TAGS_CCS_IN_TITLE: [&[u8]; 4] = [b" ", b",", b";", b"\t"];

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > hay.len() {
        return None;
    }
    if needle.is_empty() {
        return Some(from);
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn starts_with(hay: &[u8], needle: &[u8]) -> bool {
    hay.starts_with(needle)
}

/// `std::isspace` in the C locale (what `bal::trim` uses).
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn trim_if(s: &[u8], pred: impl Fn(u8) -> bool) -> &[u8] {
    let start = s.iter().position(|&b| !pred(b)).unwrap_or(s.len());
    let end = s.iter().rposition(|&b| !pred(b)).map_or(start, |e| e + 1);
    &s[start..end.max(start)]
}

/// `bal::trim`.
fn trim(s: &[u8]) -> &[u8] {
    trim_if(s, is_space)
}

fn text(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

/// `boost::lexical_cast<T>(std::string)` on raw bytes.
fn lexical<T: LexicalCast>(s: &[u8]) -> rawbridge_msdata::model::Result<T> {
    T::lexical_cast(&String::from_utf8_lossy(s))
}

/// `FindEndTag`: the position of the first end tag type found (in tag order, not the earliest
/// position), or the title length.
fn find_end_tag(title: &[u8], start: usize) -> usize {
    END_TAGS_CCS_IN_TITLE
        .iter()
        .find_map(|t| find(title, t, start))
        .unwrap_or(title.len())
}

/// `getCCSFromTitle`: -1 if absent or unparsable.
fn get_ccs_from_title(title: &[u8]) -> f64 {
    let Some(start) = find(title, START_TAG_CCS_IN_TITLE, 0) else {
        return -1.0;
    };
    let start = start + START_TAG_CCS_IN_TITLE.len();
    // pwiz searches for the end tag from start + strlen("ccs=") (past the value's first bytes)
    let end = find_end_tag(title, start + START_TAG_CCS_IN_TITLE.len());
    lexical::<f64>(&title[start..end.max(start)]).unwrap_or(-1.0)
}

/// `removeCCSFromTitle`.
fn remove_ccs_from_title(title: &[u8]) -> Vec<u8> {
    let Some(start) = find(title, START_TAG_CCS_IN_TITLE, 0) else {
        return title.to_vec();
    };
    // `start - 2` wraps when "ccs=" is within the first two bytes: substr(0, npos) keeps all.
    let head = if start >= 2 {
        &title[..start - 2]
    } else {
        title
    };
    let mut out = head.to_vec();
    out.extend_from_slice(&title[find_end_tag(title, start)..]);
    out
}

/// `getTime`: the number between `start_tag` and `end_tag`, searching from `position`.
fn get_time(title: &[u8], start_tag: &[u8], end_tag: &[u8], position: &mut usize) -> f64 {
    let Some(start) = find(title, start_tag, *position) else {
        return 0.0;
    };
    let start = start + start_tag.len();
    let end = find(title, end_tag, start).unwrap_or(title.len());
    match lexical::<f64>(&title[start..end]) {
        Ok(t) => {
            *position = start;
            t
        }
        Err(_) => 0.0,
    }
}

/// `getRetentionTimeFromTitle`: minutes from "Elution:<t> min" (or "Elution:<a> to <b> min",
/// averaged) or "RT:<t>min". pwiz's third format ("rt=<t>,") is listed but never tried.
fn get_retention_time_from_title(title: &[u8]) -> f64 {
    let start_tags: [&[u8]; 3] = [b"Elution:", b"RT:", b"rt="];
    let second_start_tags: [Option<&[u8]>; 3] = [Some(b"to "), None, None];
    let end_tags: [&[u8]; 3] = [b"min", b"min", b","];

    let mut first_time = 0.0;
    let mut second_time = 0.0;
    for format_idx in 0..2 {
        let mut position = 0usize;
        first_time = get_time(
            title,
            start_tags[format_idx],
            end_tags[format_idx],
            &mut position,
        );
        if let Some(second) = second_start_tags[format_idx] {
            second_time = get_time(title, second, end_tags[format_idx], &mut position);
        }
        if first_time > 0.0 {
            break;
        }
    }
    if second_time != 0.0 {
        (first_time + second_time) / 2.0
    } else {
        first_time
    }
}

/// `std::getline` on bytes: the line without its `\n`, and whether a `\n` ended it.
/// `None` at end of input.
fn getline<R: BufRead + ?Sized>(r: &mut R, line: &mut Vec<u8>) -> std::io::Result<Option<bool>> {
    line.clear();
    let n = r.read_until(b'\n', line)?;
    if n == 0 {
        return Ok(None);
    }
    let terminated = line.last() == Some(&b'\n');
    if terminated {
        line.pop();
    }
    Ok(Some(terminated))
}

/// `SpectrumList_MGF`: a lazy spectrum list over an MGF stream, indexed at creation.
pub struct SpectrumListMgf {
    is: Mutex<Box<dyn ReadSeek>>,
    index: Vec<SpectrumIdentity>,
    id_to_index: HashMap<String, usize>,
    title_id_to_index_list: HashMap<String, IndexList>,
    base: SpectrumListBase,
}

impl std::fmt::Debug for SpectrumListMgf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpectrumListMgf")
            .field("size", &self.index.len())
            .finish()
    }
}

impl SpectrumListMgf {
    /// `SpectrumList_MGF::create(is, msd)`: indexes `BEGIN IONS` positions and `TITLE=` values.
    pub fn create(is: Box<dyn ReadSeek>) -> Result<Self> {
        let mut list = SpectrumListMgf {
            is: Mutex::new(is),
            index: Vec::new(),
            id_to_index: HashMap::new(),
            title_id_to_index_list: HashMap::new(),
            base: SpectrumListBase::default(),
        };
        list.create_index()?;
        Ok(list)
    }

    /// Sets the list's data processing (pwiz `SpectrumListBase::setDataProcessingPtr`).
    pub fn set_data_processing_ptr(
        &mut self,
        dp: Option<rawbridge_msdata::model::DataProcessingPtr>,
    ) {
        self.base.set_data_processing_ptr(dp);
    }

    /// `findNative`: the spectrum index for a numeric native ID.
    pub fn find_native(&self, native_id: &str) -> Result<usize> {
        let index = usize::lexical_cast(native_id).map_err(|_| {
            Error::Malformed(
                "[SpectrumList_MGF::findNative] invalid nativeID format (expected a positive integer)"
                    .into(),
            )
        })?;
        Ok(index.min(self.index.len()))
    }

    fn create_index(&mut self) -> Result<()> {
        let mut guard = self.is.lock().unwrap_or_else(|e| e.into_inner());
        let is: &mut dyn ReadSeek = &mut **guard;
        is.seek(SeekFrom::Start(0))?;
        let mut r = BufReader::new(is);
        let mut line = Vec::new();
        let mut line_count = 0usize;
        let mut in_begin_ions = false;
        let mut offset: u64 = 0;
        while let Some(terminated) = getline(&mut r, &mut line)? {
            line_count += 1;
            let line_start = offset;
            offset += line.len() as u64 + u64::from(terminated);
            if starts_with(&line, b"BEGIN IONS") {
                if in_begin_ions {
                    return Err(Error::Malformed(format!(
                        "[SpectrumList_MGF::createIndex] BEGIN IONS tag found without previous BEGIN IONS being closed at line {line_count}\n"
                    )));
                }
                let i = self.index.len();
                // tellg() is -1 after a final line without '\n', so pwiz records
                // size_t(-1) - length - 1; reading that spectrum then fails to seek.
                let position = if terminated {
                    line_start as i64
                } else {
                    -(line.len() as i64) - 2
                };
                let id = format!("index={i}");
                self.id_to_index.entry(id.clone()).or_insert(i);
                self.index.push(SpectrumIdentity {
                    index: i,
                    id,
                    spot_id: String::new(),
                    source_file_position: position,
                });
                in_begin_ions = true;
            } else if starts_with(&line, b"TITLE=") {
                let title = text(trim(&line[6..]));
                self.title_id_to_index_list
                    .entry(title)
                    .or_default()
                    .push(self.index.len().wrapping_sub(1));
            } else if starts_with(&line, b"END IONS") {
                if !in_begin_ions {
                    return Err(Error::Malformed(format!(
                        "[SpectrumList_MGF::createIndex] END IONS tag found without opening BEGIN IONS tag at line {line_count}\n"
                    )));
                }
                in_begin_ions = false;
            }
        }
        Ok(())
    }

    fn parse_spectrum(
        &self,
        r: &mut dyn BufRead,
        start_offset: u64,
        spectrum: &mut Spectrum,
        get_binary_data: bool,
    ) -> Result<()> {
        // Every MGF spectrum is assumed to be: MSn, MS level 2, from a single precursor, a
        // centroided peak list, not deisotoped.
        spectrum.identity.id = format!("index={}", spectrum.identity.index);
        spectrum.set_cv(MS_MSn_spectrum);
        spectrum.set_value(MS_ms_level, 2);
        spectrum.set_cv(MS_centroid_spectrum);

        spectrum.scan_list.set_cv(MS_no_combination);
        spectrum.scan_list.scans.push(Scan::default());
        spectrum.precursors.push(Precursor::default());
        spectrum.precursors[0]
            .selected_ions
            .push(SelectedIon::default());

        let mut scan = Scan::default();
        let mut selected_ion = SelectedIon::default();

        let mut in_begin_ions = false;
        let mut in_peak_list = false;
        let mut negative_polarity = false;
        let mut low_mz = f64::MAX;
        let mut high_mz = 0.0f64;
        let mut tic = 0.0f64;
        let mut base_peak_mz = 0.0f64;
        let mut base_peak_intensity = 0.0f64;
        let mut mz_array = Vec::new();
        let mut intensity_array = Vec::new();
        spectrum.default_array_length = 0;

        let mut raw = Vec::new();
        let mut offset = start_offset;
        while getline(r, &mut raw)?.is_some() {
            offset += raw.len() as u64 + 1;
            // getlinePortable: strip trailing '\r'
            let mut line: &[u8] = &raw;
            while line.last() == Some(&b'\r') {
                line = &line[..line.len() - 1];
            }
            let Some(line_begin) = line.iter().position(|&b| b != b' ' && b != b'\t') else {
                continue; // blank line
            };
            let line = &line[line_begin..];
            // pwiz: size_t(tellg()) - lineStr.length() - 1
            let line_offset = offset.wrapping_sub(line.len() as u64 + 1);

            if !in_begin_ions && matches!(line[0], b'#' | b';' | b'!' | b'/') {
                continue; // comment line outside BEGIN IONS
            }
            if starts_with(line, b"BEGIN IONS") {
                if in_begin_ions {
                    return Err(Error::Malformed(format!(
                        "[SpectrumList_MGF::parseSpectrum] BEGIN IONS tag found without previous BEGIN IONS being closed at offset {line_offset}\n"
                    )));
                }
                in_begin_ions = true;
                continue;
            }
            if starts_with(line, b"END IONS") {
                if !in_begin_ions {
                    return Err(Error::Malformed(format!(
                        "[SpectrumList_MGF::parseSpectrum] END IONS tag found without opening BEGIN IONS tag at offset {line_offset}\n"
                    )));
                }
                break;
            }

            if !in_peak_list {
                match line.iter().position(|&b| b == b'=') {
                    None => in_peak_list = true,
                    Some(delim) => {
                        let name = &line[..delim];
                        let value = &line[delim + 1..];
                        let parsed = self.parse_attribute(
                            name,
                            value,
                            spectrum,
                            &mut scan,
                            &mut selected_ion,
                            &mut negative_polarity,
                        );
                        match parsed {
                            Ok(()) => {}
                            Err(rawbridge_msdata::model::Error::BadLexicalCast(_)) => {
                                return Err(Error::Malformed(format!(
                                    "[SpectrumList_MGF::parseSpectrum] Error parsing line at offset {line_offset}: {}\n",
                                    text(line)
                                )));
                            }
                            Err(e) => return Err(e.into()),
                        }
                        continue;
                    }
                }
            }

            // in the peak list: always parse the peaks (intensity is summed for the TIC)
            let Some(delim) = line.iter().position(|&b| b == b' ' || b == b'\t') else {
                continue;
            };
            let Some(delim2) = line[delim + 1..]
                .iter()
                .position(|&b| b != b' ' && b != b'\t')
                .map(|p| p + delim + 1)
            else {
                continue;
            };
            let delim3 = line[delim2..]
                .iter()
                .position(|&b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                .map_or(line.len(), |p| p + delim2);
            let mz: f64 = lexical(&line[..delim])?;
            let inten: f64 = lexical(&line[delim2..delim3])?;
            tic += inten;
            if inten > base_peak_intensity {
                base_peak_mz = mz;
                base_peak_intensity = inten;
            }
            low_mz = low_mz.min(mz);
            high_mz = high_mz.max(mz);
            spectrum.default_array_length += 1;
            if get_binary_data {
                mz_array.push(mz);
                intensity_array.push(inten);
            }
        }

        spectrum.scan_list.scans[0] = scan;
        spectrum.precursors[0].selected_ions[0] = selected_ion;
        let default_array_length = spectrum.default_array_length;
        if get_binary_data {
            spectrum.set_mz_intensity_arrays(
                &mz_array,
                &intensity_array,
                MS_number_of_detector_counts,
            )?;
        }
        spectrum.default_array_length = default_array_length;

        spectrum.set_cv(if negative_polarity {
            MS_negative_scan
        } else {
            MS_positive_scan
        });
        spectrum.set_value(MS_lowest_observed_m_z, low_mz);
        spectrum.set_value(MS_highest_observed_m_z, high_mz);
        spectrum.set_value(MS_total_ion_current, tic);
        spectrum.set_value(MS_base_peak_m_z, base_peak_mz);
        spectrum.set_value(MS_base_peak_intensity, base_peak_intensity);
        Ok(())
    }

    /// One `NAME=value` line before the peak list. Unknown names are ignored.
    fn parse_attribute(
        &self,
        name: &[u8],
        value: &[u8],
        spectrum: &mut Spectrum,
        scan: &mut Scan,
        selected_ion: &mut SelectedIon,
        negative_polarity: &mut bool,
    ) -> rawbridge_msdata::model::Result<()> {
        match name {
            b"TITLE" => {
                let value = trim(value);
                // Some formats omit RTINSECONDS and store the retention time in the title.
                let scan_time_min = get_retention_time_from_title(value);
                if scan_time_min > 0.0 {
                    scan.set(MS_scan_start_time, scan_time_min * 60.0, UO_second);
                }
                let ccs = get_ccs_from_title(value);
                if ccs >= 0.0 {
                    selected_ion.set(MS_collisional_cross_sectional_area, ccs, UO_square_angstrom);
                }
                spectrum.set_value(MS_spectrum_title, text(&remove_ccs_from_title(value)));
            }
            b"PEPMASS" => {
                let value = trim(value);
                match value.iter().position(|&b| b == b' ') {
                    Some(d) => {
                        selected_ion.set(MS_selected_ion_m_z, text(&value[..d]), MS_m_z);
                        selected_ion.set(
                            MS_peak_intensity,
                            text(&value[d + 1..]),
                            MS_number_of_detector_counts,
                        );
                    }
                    None => selected_ion.set(MS_selected_ion_m_z, text(value), MS_m_z),
                }
            }
            b"ION_MOBILITY" => {
                let value = trim(value);
                let start = value.iter().rposition(|&b| b == b' ').map_or(0, |d| d + 1);
                scan.set(
                    MS_inverse_reduced_ion_mobility,
                    text(&value[start..]),
                    MS_volt_second_per_square_centimeter,
                );
            }
            b"CHARGE" => {
                let value = trim_if(value, |b| matches!(b, b' ' | b'\t' | b'\r'));
                *negative_polarity = value.ends_with(b"-");
                let charges: Vec<&[u8]> = value.split(|&b| b == b' ').collect();
                if charges.len() > 1 {
                    for charge in charges {
                        if charge != b"and" {
                            let charge = trim_if(charge, |b| b == b'+' || b == b'-');
                            selected_ion.cv_params.push(CVParam::with_value(
                                MS_possible_charge_state,
                                lexical::<i32>(charge)?,
                            ));
                        }
                    }
                } else {
                    let value = trim_if(value, |b| b == b'+' || b == b'-');
                    selected_ion.set_value(MS_charge_state, lexical::<i32>(value)?);
                }
            }
            b"RTINSECONDS" => {
                // TODO in pwiz: handle (multiple) time ranges
                let scan_time: f64 = lexical(trim(value))?;
                scan.set(MS_scan_start_time, scan_time, UO_second);
            }
            b"SCANS" => spectrum.set_value(MS_peak_list_scans, text(value)),
            b"RAWSCANS" => spectrum.set_value(MS_peak_list_raw_scans, text(value)),
            _ => {} // ignored attribute
        }
        Ok(())
    }
}

impl SpectrumList for SpectrumListMgf {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::runtime(
                "[SpectrumList_MGF::spectrumIdentity] Index out of bounds",
            )
        })
    }

    fn find(&self, id: &str) -> usize {
        match self.id_to_index.get(id) {
            Some(&i) => i,
            None => self.base.check_native_id_find_result(self, self.size(), id),
        }
    }

    fn find_spot_id(&self, spot_id: &str) -> IndexList {
        self.title_id_to_index_list
            .get(spot_id)
            .cloned()
            .unwrap_or_default()
    }

    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let to_model = |e: Error| rawbridge_msdata::model::Error::runtime(e.to_string());
        let mut guard = self.is.lock().unwrap_or_else(|e| e.into_inner());
        // pwiz checks `index > size()` and then reads index_[index]; reject index == size too.
        let Some(identity) = self.index.get(index) else {
            return Err(rawbridge_msdata::model::Error::runtime(
                "[SpectrumList_MGF::spectrum] Index out of bounds",
            ));
        };
        let mut result = Spectrum::default();
        result.identity.index = index;
        result.identity.source_file_position = identity.source_file_position;

        let seek_error = || {
            rawbridge_msdata::model::Error::runtime(
                "[SpectrumList_MGF::spectrum] Error seeking to BEGIN IONS tag",
            )
        };
        let Ok(position) = u64::try_from(result.identity.source_file_position) else {
            return Err(seek_error());
        };
        let is: &mut dyn ReadSeek = &mut **guard;
        is.seek(SeekFrom::Start(position))
            .map_err(|_| seek_error())?;
        let mut r = BufReader::new(is);
        self.parse_spectrum(&mut r, position, &mut result, get_binary_data)
            .map_err(|e| match e {
                Error::Model(m) => m,
                other => to_model(other),
            })?;
        // References::resolve is a no-op: MGF spectra hold no references.
        Ok(Arc::new(result))
    }

    fn data_processing_ptr(&self) -> Option<rawbridge_msdata::model::DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }
}

/// `Serializer_MGF::read`: file content terms, the lazy spectrum list and an empty
/// chromatogram list.
pub fn read_mgf_stream(is: Box<dyn ReadSeek>, msd: &mut MSData) -> Result<()> {
    // we treat all MGF data as MSn (PMF MGFs not currently supported)
    msd.file_description.file_content.set_cv(MS_MSn_spectrum);
    msd.file_description
        .file_content
        .set_cv(MS_centroid_spectrum);
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListMgf::create(is)?));
    msd.run.chromatogram_list_ptr = Some(Arc::new(ChromatogramListSimple::default()));
    Ok(())
}

/// `getSoftwarePwiz`.
fn get_software_pwiz(software_ptrs: &mut Vec<SoftwarePtr>) -> SoftwarePtr {
    if let Some(s) = software_ptrs
        .iter()
        .find(|s| s.has_cv_param(MS_pwiz) && s.version == PWIZ_VERSION)
    {
        return s.clone();
    }
    let mut s = Software::new(format!("pwiz_{PWIZ_VERSION}"));
    s.set_cv(MS_pwiz);
    s.version = PWIZ_VERSION.to_string();
    let sp = Arc::new(s);
    software_ptrs.push(sp.clone());
    sp
}

/// `appendSourceFile`: id = name = file name, location = `file:///` + absolute parent dir.
fn append_source_file(filename: &str, msd: &mut MSData) {
    let p = std::path::Path::new(filename);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = p.parent().unwrap_or(std::path::Path::new(""));
    let parent = std::path::absolute(parent)
        .or_else(|_| std::env::current_dir())
        .unwrap_or_default();
    let sf = SourceFile::new(name.clone(), name, format!("file:///{}", parent.display()));
    msd.file_description.source_file_ptrs.push(Arc::new(sf));
}

/// `fillInCommonMetadata` for the MGF reader: source file, default CV list, pwiz software and
/// the `pwiz_Reader_conversion` data processing on the spectrum and chromatogram lists. The
/// lists are built here, so the data processing is given to them at construction.
fn fill_in_common_metadata(
    filename: &str,
    msd: &mut MSData,
    list: &mut SpectrumListMgf,
    chromatograms: &mut ChromatogramListSimple,
) {
    append_source_file(filename, msd);
    msd.cvs = default_cv_list();
    let software_pwiz = get_software_pwiz(&mut msd.software_ptrs);
    let mut dp = DataProcessing::new("pwiz_Reader_conversion");
    let mut pm = ProcessingMethod {
        software_ptr: Some(software_pwiz),
        ..Default::default()
    };
    pm.cv_params.push(CVParam::new(MS_Conversion_to_mzML));
    dp.processing_methods.push(pm);
    let dp = Arc::new(dp);
    list.set_data_processing_ptr(Some(dp.clone()));
    chromatograms.dp = Some(dp);
    // the file-level ids can't be empty
    if msd.id.is_empty() || msd.run.id.is_empty() {
        let base = crate::mgf::write::bfs_basename(filename).to_string();
        msd.id = base.clone();
        msd.run.id = base;
    }
}

/// Opens `path`, transparently gunzipping (pwiz `random_access_compressed_ifstream`).
fn open_stream(path: &str) -> Result<Box<dyn ReadSeek>> {
    let mut f = std::fs::File::open(path).map_err(|e| {
        Error::Io(std::io::Error::new(
            e.kind(),
            format!("[Reader_MGF::read] Unable to open file {path}"),
        ))
    })?;
    let mut magic = [0u8; 2];
    let n = f.read(&mut magic)?;
    f.seek(SeekFrom::Start(0))?;
    if n == 2 && magic == [0x1f, 0x8b] {
        let mut data = Vec::new();
        flate2::read::MultiGzDecoder::new(f).read_to_end(&mut data)?;
        Ok(Box::new(Cursor::new(data)))
    } else {
        Ok(Box::new(f))
    }
}

/// `Reader_MGF::read` on any seekable stream; `filename` names the source file.
pub fn read_mgf(filename: &str, is: Box<dyn ReadSeek>) -> Result<MSData> {
    let mut msd = MSData::new();
    msd.file_description.file_content.set_cv(MS_MSn_spectrum);
    msd.file_description
        .file_content
        .set_cv(MS_centroid_spectrum);
    let mut list = SpectrumListMgf::create(is)?;
    let mut chromatograms = ChromatogramListSimple::default();
    fill_in_common_metadata(filename, &mut msd, &mut list, &mut chromatograms);
    msd.run.spectrum_list_ptr = Some(Arc::new(list));
    msd.run.chromatogram_list_ptr = Some(Arc::new(chromatograms));
    let sf = msd
        .file_description
        .source_file_ptrs
        .last_mut()
        .expect("source file appended");
    let sf = Arc::make_mut(sf);
    sf.set_cv(MS_multiple_peak_list_nativeID_format);
    sf.set_cv(MS_Mascot_MGF_format);
    Ok(msd)
}

/// The MGF reader. pwiz: `Reader_MGF` ("Mascot Generic").
#[derive(Clone, Copy, Debug, Default)]
pub struct MgfReader;

/// `bfs::extension` (boost filesystem v3): from the last `.` of the file name.
fn bfs_extension(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if name == "." || name == ".." {
        return "";
    }
    name.rfind('.').map_or("", |d| &name[d..])
}

impl Reader for MgfReader {
    fn type_name(&self) -> &'static str {
        "Mascot Generic"
    }

    /// pwiz identifies MGF by the `.mgf` extension alone (case-insensitive); the content is
    /// not inspected, and `x.mgf.gz` is not accepted.
    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        bfs_extension(path)
            .eq_ignore_ascii_case(".mgf")
            .then_some("Mascot Generic")
    }

    fn read(
        &self,
        path: &str,
        _head: &[u8],
        run_index: usize,
        _config: &ReaderConfig,
    ) -> Result<MSData> {
        if run_index != 0 {
            return Err(Error::Malformed(
                "[Reader_MGF::read] multiple runs not supported".into(),
            ));
        }
        read_mgf(path, open_stream(path)?)
    }

    fn read_ids(&self, _path: &str, _head: &[u8]) -> Result<Vec<String>> {
        // pwiz Reader_MGF does not override readIds (base Reader returns nothing).
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_helpers() {
        assert_eq!(
            get_ccs_from_title(b"frame=1 scan=230, ccs=282.771013392761"),
            282.771013392761
        );
        assert_eq!(
            remove_ccs_from_title(b"frame=1 scan=230, ccs=282.771013392761"),
            b"frame=1 scan=230"
        );
        assert_eq!(get_ccs_from_title(b"no ccs here"), -1.0);
        assert_eq!(get_ccs_from_title(b"x, ccs=abc"), -1.0);
        assert_eq!(remove_ccs_from_title(b"ccs=5"), b"ccs=5");
        assert_eq!(remove_ccs_from_title(b"a, ccs=5 tail"), b"a tail");
        assert_eq!(get_retention_time_from_title(b"Elution: 10.5 min"), 10.5);
        assert_eq!(
            get_retention_time_from_title(b"Elution: 10 to 12 min"),
            11.0
        );
        assert_eq!(get_retention_time_from_title(b"RT:3.5min"), 3.5);
        assert_eq!(get_retention_time_from_title(b"rt=3.5,"), 0.0);
        assert_eq!(get_retention_time_from_title(b"index=1"), 0.0);
    }

    #[test]
    fn identify_by_extension() {
        let r = MgfReader;
        assert_eq!(r.identify("a/b.MGF", b""), Some("Mascot Generic"));
        assert_eq!(r.identify("b.mgf", b""), Some("Mascot Generic"));
        assert_eq!(r.identify("b.mgf.gz", b""), None);
        assert_eq!(r.identify("b.mzML", b"BEGIN IONS"), None);
    }
}
