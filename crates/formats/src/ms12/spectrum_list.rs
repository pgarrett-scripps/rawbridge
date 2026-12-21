// Ported from ProteoWizard pwiz/data/msdata/SpectrumList_MSn.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! `SpectrumList_MSn`: a lazy spectrum list over an MS1/MS2 text or BMS/CMS binary file.

use crate::ms12::cstr::{NPOS, find_first_not_of, find_first_of, find_last_of, lexical, substr};
use crate::ms12::header::MSnHeader;
use crate::ms12::{
    MSnType, PROTON, SIZE_CHARGE, SIZE_DOUBLE, SIZE_EZ, SIZE_FLOAT, SIZE_INT, SIZE_PEAK,
};
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::model::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

/// A seekable byte source (a file, or decompressed gzip data in memory).
pub trait ByteSource: Read + Seek + Send {}
impl<T: Read + Seek + Send> ByteSource for T {}

/// pwiz `MSnScanInfo`: the per-spectrum header of the binary formats.
#[derive(Clone, Copy, Debug)]
struct MSnScanInfo {
    scan_number: i32,
    mz: f64,
    r_time: f32,
    base_peak_intensity: f32,
    base_peak_mz: f64,
    conversion_factor_a: f64,
    conversion_factor_b: f64,
    tic: f64,
    ion_injection_time: f32,
    num_peaks: i32,
    num_charge_states: i32,
    num_ez_states: i32,
}

impl Default for MSnScanInfo {
    fn default() -> Self {
        MSnScanInfo {
            scan_number: -1,
            mz: -1.0,
            r_time: -1.0,
            base_peak_intensity: -1.0,
            base_peak_mz: -1.0,
            conversion_factor_a: -1.0,
            conversion_factor_b: -1.0,
            tic: -1.0,
            ion_injection_time: -1.0,
            num_peaks: -1,
            num_charge_states: -1,
            num_ez_states: 0,
        }
    }
}

/// Reads fixed-size little-endian fields; `None` on a short read (pwiz's failed stream).
struct BinReader<'a> {
    r: BufReader<&'a mut dyn ByteSource>,
}

impl<'a> BinReader<'a> {
    fn new(src: &'a mut dyn ByteSource) -> Self {
        BinReader {
            r: BufReader::with_capacity(1 << 16, src),
        }
    }
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut b = [0u8; N];
        self.r.read_exact(&mut b).ok().map(|_| b)
    }
    fn i32(&mut self) -> Option<i32> {
        self.bytes::<SIZE_INT>().map(i32::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.bytes::<SIZE_FLOAT>().map(f32::from_le_bytes)
    }
    fn f64(&mut self) -> Option<f64> {
        self.bytes::<SIZE_DOUBLE>().map(f64::from_le_bytes)
    }
    fn vec(&mut self, n: usize) -> Option<Vec<u8>> {
        let mut v = Vec::new();
        (&mut self.r).take(n as u64).read_to_end(&mut v).ok()?;
        (v.len() == n).then_some(v)
    }
    fn skip(&mut self, n: i64) -> Option<()> {
        self.r.seek_relative(n).ok()
    }
    fn position(&mut self) -> Option<u64> {
        self.r.stream_position().ok()
    }

    /// `MSnScanInfo::readSpectrumHeader`.
    fn spectrum_header(&mut self, version: i32) -> Option<MSnScanInfo> {
        let mut s = MSnScanInfo {
            scan_number: self.i32()?,
            ..Default::default()
        };
        s.scan_number = self.i32()?; // yes, there are two
        s.mz = self.f64()?;
        s.r_time = self.f32()?;
        if version >= 2 {
            s.base_peak_intensity = self.f32()?;
            s.base_peak_mz = self.f64()?;
            s.conversion_factor_a = self.f64()?;
            s.conversion_factor_b = self.f64()?;
            s.tic = self.f64()?;
            s.ion_injection_time = self.f32()?;
        }
        s.num_charge_states = self.i32()?;
        if version == 3 {
            s.num_ez_states = self.i32()?;
        }
        s.num_peaks = self.i32()?;
        Some(s)
    }
}

/// pwiz `SpectrumList_MSn` (`SpectrumList_MSnImpl`).
pub struct SpectrumListMSn {
    source: Mutex<Box<dyn ByteSource>>,
    index: Vec<SpectrumIdentity>,
    id_to_index: HashMap<String, usize>,
    /// Version from the binary file header (0 for text).
    version: i32,
    filetype: MSnType,
    base: SpectrumListBase,
}

impl std::fmt::Debug for SpectrumListMSn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpectrumListMSn")
            .field("filetype", &self.filetype)
            .field("version", &self.version)
            .field("size", &self.index.len())
            .finish()
    }
}

fn truncated(what: &str) -> Error {
    Error::Malformed(format!(
        "[SpectrumList_MSn::parseSpectrum] unexpected end of file reading {what}"
    ))
}

impl SpectrumListMSn {
    /// pwiz `SpectrumList_MSn::create`: indexes the file.
    pub fn create(source: Box<dyn ByteSource>, filetype: MSnType) -> Result<Self> {
        let mut list = SpectrumListMSn {
            source: Mutex::new(source),
            index: Vec::new(),
            id_to_index: HashMap::new(),
            version: 0,
            filetype,
            base: SpectrumListBase::default(),
        };
        match filetype {
            MSnType::Ms1 | MSnType::Ms2 => list.create_index_text()?,
            MSnType::Bms1 | MSnType::Cms1 | MSnType::Bms2 | MSnType::Cms2 => {
                list.create_index_binary()?
            }
            MSnType::Unknown => {
                return Err(Error::Unsupported(
                    "[SpectrumList_MSn::constructor] Cannot create index for unknown MSn file type.".into(),
                ));
            }
        }
        Ok(list)
    }

    /// The file type.
    pub fn filetype(&self) -> MSnType {
        self.filetype
    }

    /// The binary format version from the file header (0 for text files).
    pub fn version(&self) -> i32 {
        self.version
    }

    /// pwiz `setDataProcessingPtr` (done by `fillInCommonMetadata`).
    pub fn set_data_processing_ptr(&mut self, dp: Option<DataProcessingPtr>) {
        self.base.set_data_processing_ptr(dp);
    }

    /// pwiz `findNative`: the index from a decimal string.
    pub fn find_native(&self, native_id: &str) -> Result<usize> {
        let index = usize::lexical_cast(native_id).map_err(|_| {
            Error::Malformed(
                "[SpectrumList_MSn::findNative] invalid nativeID format (expected a positive integer)".into(),
            )
        })?;
        Ok(if index < self.size() {
            index
        } else {
            self.size()
        })
    }

    fn insert_identity(&mut self, id: String, position: i64) {
        let index = self.index.len();
        self.id_to_index.entry(id.clone()).or_insert(index);
        self.index.push(SpectrumIdentity {
            index,
            id,
            source_file_position: position,
            ..Default::default()
        });
    }

    /// `createIndexText`: one spectrum per line starting with `S`.
    fn create_index_text(&mut self) -> Result<()> {
        let mut found: Vec<(String, i64)> = Vec::new();
        {
            let mut guard = self.source.lock().unwrap_or_else(|e| e.into_inner());
            guard.seek(SeekFrom::Start(0))?;
            let mut r = BufReader::with_capacity(1 << 20, &mut **guard);
            let mut line = Vec::new();
            let mut pos: u64 = 0;
            loop {
                line.clear();
                let n = r.read_until(b'\n', &mut line)?;
                if n == 0 {
                    break;
                }
                let start = pos;
                pos += n as u64;
                if line.first() == Some(&b'S') {
                    let scan_num = sscanf_s_int(&line).ok_or_else(|| {
                        let text = line.strip_suffix(b"\n").unwrap_or(&line);
                        Error::Malformed(format!(
                            "[SpectrumList_MSn::createIndex] Did not find scan number at offset {start}: {}\n",
                            String::from_utf8_lossy(text)
                        ))
                    })?;
                    found.push((format!("scan={scan_num}"), start as i64));
                }
            }
        }
        for (id, position) in found {
            self.insert_identity(id, position);
        }
        Ok(())
    }

    /// `createIndexBinary`: reads the file header, then walks the spectrum headers.
    fn create_index_binary(&mut self) -> Result<()> {
        let mut found: Vec<(String, i64)> = Vec::new();
        let version;
        {
            let mut guard = self.source.lock().unwrap_or_else(|e| e.into_inner());
            guard.seek(SeekFrom::Start(0))?;
            let mut r = BinReader::new(&mut **guard);
            let _file_type = r.i32();
            version = r.i32().unwrap_or(0);
            let _header = r.vec(MSnHeader::SIZE);
            if version > 3 {
                return Err(Error::Unsupported(format!(
                    "[SpectrumList_MSn::createIndexBinary] The version of this file is {version} but the latest version handled is 3"
                )));
            }
            let compressed = self.filetype.is_compressed();
            while let Some(spec_begin) = r.position() {
                let Some(info) = r.spectrum_header(version) else {
                    break;
                };
                found.push((format!("scan={}", info.scan_number), spec_begin as i64));
                // skip to the next spectrum; a failed skip ends the walk at the next header
                let skipped = if compressed {
                    (|| {
                        r.skip(info.num_charge_states as i64 * SIZE_CHARGE as i64)?;
                        r.skip(info.num_ez_states as i64 * SIZE_EZ as i64)?;
                        let mz_len = r.i32()? as u32 as i64;
                        let intensity_len = r.i32()? as u32 as i64;
                        r.skip(mz_len + intensity_len)
                    })()
                } else {
                    // pwiz does not skip EZ states in BMS files
                    (|| {
                        r.skip(info.num_charge_states as i64 * SIZE_CHARGE as i64)?;
                        r.skip(info.num_peaks as i64 * SIZE_PEAK as i64)
                    })()
                };
                if skipped.is_none() {
                    break;
                }
            }
        }
        self.version = version;
        for (id, position) in found {
            self.insert_identity(id, position);
        }
        Ok(())
    }

    fn new_spectrum(&self, index: usize) -> Spectrum {
        let mut s = Spectrum::default();
        s.identity.index = index;
        s.identity.source_file_position = self.index[index].source_file_position;
        s
    }

    /// `parseSpectrumText`.
    fn parse_spectrum_text(
        &self,
        spectrum: &mut Spectrum,
        src: &mut dyn ByteSource,
        get_binary_data: bool,
    ) -> Result<()> {
        let ms1_file = self.filetype.is_ms1();
        spectrum.set_cv(MS_MSn_spectrum);
        spectrum.set_value(MS_ms_level, if ms1_file { 1 } else { 2 });
        spectrum.set_cv(MS_centroid_spectrum);
        if !ms1_file {
            let mut p = Precursor::default();
            p.selected_ions.push(SelectedIon::default());
            spectrum.precursors.push(p);
        }

        let mut in_peak_list = false;
        let mut low_mz = f64::MAX;
        let mut high_mz = 0.0f64;
        let mut tic = 0.0f64;
        let mut base_peak_mz = 0.0f64;
        let mut base_peak_intensity = 0.0f64;
        let mut count = 0usize;
        let mut mz_array: Vec<f64> = Vec::new();
        let mut intensity_array: Vec<f64> = Vec::new();
        let mut precursor_mz = 0.0f64;

        let start = spectrum.identity.source_file_position.max(0) as u64;
        src.seek(SeekFrom::Start(start))?;
        let mut r = BufReader::with_capacity(1 << 16, src);
        let mut pos = start;
        let mut raw = Vec::new();
        // getlinePortable: one line, without the newline and trailing \r; offset = start of line
        let mut next_line = |out: &mut Vec<u8>| -> Result<Option<u64>> {
            raw.clear();
            let n = r.read_until(b'\n', &mut raw)?;
            if n == 0 {
                return Ok(None);
            }
            pos += n as u64;
            let mut l = raw.as_slice();
            if l.last() == Some(&b'\n') {
                l = &l[..l.len() - 1];
            }
            while l.last() == Some(&b'\r') {
                l = &l[..l.len() - 1];
            }
            out.clear();
            out.extend_from_slice(l);
            // pwiz: tellg() - length - 1 (the stripped length)
            Ok(Some(pos.wrapping_sub(l.len() as u64 + 1)))
        };

        let mut line = Vec::new();
        match next_line(&mut line)? {
            Some(offset) => {
                if line.first() != Some(&b'S') {
                    return Err(Error::Malformed(format!(
                        "[SpectrumList_MSn::parseSpectrum] S line found mixed with other S/Z/I/D lines at offset {offset}\n"
                    )));
                }
                let first_num_pos = find_first_of(&line, b"123456789", 0);
                let second_space_pos = find_first_of(&line, b" \t", first_num_pos);
                let scan_num: i32 = lexical(substr(
                    &line,
                    first_num_pos,
                    second_space_pos.wrapping_sub(first_num_pos),
                )?)?;
                spectrum.identity.id = format!("scan={scan_num}");

                if !ms1_file {
                    let last_num_pos = find_last_of(&line, b"0123456789", NPOS);
                    let last_space_pos = find_last_of(&line, b" \t", last_num_pos);
                    precursor_mz = lexical(substr(
                        &line,
                        last_space_pos.wrapping_add(1),
                        last_num_pos.wrapping_sub(last_space_pos),
                    )?)?;
                    spectrum.precursors[0].isolation_window.set(
                        MS_isolation_window_target_m_z,
                        precursor_mz,
                        MS_m_z,
                    );
                }
            }
            None => return Ok(()),
        }

        let mut charges: Vec<i32> = Vec::new();
        let mut charge_mass_pairs: Vec<(i32, f64)> = Vec::new();

        while let Some(offset) = next_line(&mut line)? {
            let first = line.first().copied();
            if first == Some(b'S') {
                break;
            } else if first == Some(b'Z') {
                if ms1_file {
                    return Err(Error::Malformed(format!(
                        "[SpectrumList_MSn::parseSpectrum] Z line found in MS1 file at offset {offset}\n"
                    )));
                }
                if in_peak_list {
                    return Err(Error::Malformed(format!(
                        "[SpectrumList_MSn::parseSpectrum] Z line found without S line at offset {offset}\n"
                    )));
                }
                let first_space_pos = find_first_of(&line, b" \t", 0);
                let first_num_pos = find_first_of(&line, b"0123456789", first_space_pos);
                let next_space_pos = find_first_of(&line, b" \t", first_num_pos);
                let charge: i32 = lexical(substr(
                    &line,
                    first_num_pos,
                    next_space_pos.wrapping_sub(first_num_pos),
                )?)?;
                charges.push(charge);

                let last_num_pos = find_last_of(&line, b"0123456789", NPOS);
                let last_space_pos = find_last_of(&line, b" \t", last_num_pos);
                let mass: f64 = lexical(substr(
                    &line,
                    last_space_pos.wrapping_add(1),
                    last_num_pos.wrapping_sub(last_space_pos),
                )?)?;
                let z_precursor_mz = calculate_mass_over_charge(mass, charge, 1);
                spectrum.user_params.push(UserParam::new(
                    "ms2 file charge state",
                    format!("{charge} {z_precursor_mz:.4}"),
                    "",
                    CVID_Unknown,
                ));
            } else if first == Some(b'I') {
                if in_peak_list {
                    return Err(Error::Malformed(format!(
                        "[SpectrumList_MSn::parseSpectrum] I line found without S line at offset {offset}\n"
                    )));
                }
                if contains(&line, b"RTime") {
                    let last_num_pos = find_last_of(&line, b"0123456789", NPOS);
                    let last_space_pos = find_last_of(&line, b" \t", last_num_pos);
                    let len = last_num_pos.wrapping_sub(last_space_pos);
                    let rt: f64 = lexical(substr(&line, last_space_pos.wrapping_add(1), len)?)?;
                    let mut scan = Scan::default();
                    scan.set(MS_scan_start_time, rt * 60.0, UO_second);
                    spectrum.scan_list.scans.push(scan);
                } else if contains(&line, b"EZ") {
                    let num_start_pos = find_first_of(&line, b"123456789", 0);
                    let next_space_pos = find_first_of(&line, b" \t", num_start_pos);
                    let charge: i32 = lexical(substr(
                        &line,
                        num_start_pos,
                        next_space_pos.wrapping_sub(num_start_pos),
                    )?)?;
                    let num_start_pos = find_first_of(&line, b"0123456789", next_space_pos);
                    let next_space_pos = find_first_of(&line, b" \t", num_start_pos);
                    let mass: f64 = lexical(substr(
                        &line,
                        num_start_pos,
                        next_space_pos.wrapping_sub(num_start_pos),
                    )?)?;
                    charge_mass_pairs.push((charge, mass));
                }
            } else if first == Some(b'D') {
                // D lines are ignored
                if in_peak_list {
                    return Err(Error::Malformed(format!(
                        "[SpectrumList_MSn::parseSpectrum] D line found without S line at offset {offset}\n"
                    )));
                }
            } else {
                in_peak_list = true;
                let delim = find_first_of(&line, b" \t", 0);
                if delim == NPOS {
                    continue;
                }
                let delim2 = find_first_not_of(&line, b" \t", delim + 1);
                if delim2 == NPOS {
                    continue;
                }
                let mut delim3 = find_first_of(&line, b" \t\r\n", delim2);
                if delim3 == NPOS {
                    delim3 = line.len();
                }
                let mz: f64 = lexical(substr(&line, 0, delim)?)?;
                let inten: f64 = lexical(substr(&line, delim2, delim3 - delim2)?)?;
                tic += inten;
                if inten > base_peak_intensity {
                    base_peak_mz = mz;
                    base_peak_intensity = inten;
                }
                low_mz = low_mz.min(mz);
                high_mz = high_mz.max(mz);
                count += 1;
                if get_binary_data {
                    mz_array.push(mz);
                    intensity_array.push(inten);
                }
            }
        }

        if !ms1_file {
            let precursor = &mut spectrum.precursors[0];
            if charge_mass_pairs.is_empty() {
                let si = precursor
                    .selected_ions
                    .last_mut()
                    .expect("one selected ion");
                for &z in &charges {
                    si.cv_params
                        .push(CVParam::with_value(MS_possible_charge_state, z));
                }
                si.set(MS_selected_ion_m_z, precursor_mz, MS_m_z);
            } else {
                // one selected ion per (charge, accurate mass) pair
                precursor.selected_ions.clear();
                for &(z, mass) in &charge_mass_pairs {
                    precursor.selected_ions.push(accurate_mass_ion(z, mass));
                }
            }
        }
        finish_spectrum(
            spectrum,
            count,
            mz_array,
            intensity_array,
            [low_mz, high_mz, tic, base_peak_mz, base_peak_intensity],
        )
    }

    /// `parseSpectrumBinary`.
    fn parse_spectrum_binary(
        &self,
        spectrum: &mut Spectrum,
        src: &mut dyn ByteSource,
        get_binary_data: bool,
    ) -> Result<()> {
        let ms1_file = self.filetype.is_ms1();
        spectrum.set_cv(MS_MSn_spectrum);
        spectrum.set_value(MS_ms_level, if ms1_file { 1 } else { 2 });
        spectrum.set_cv(MS_centroid_spectrum);

        src.seek(SeekFrom::Start(
            spectrum.identity.source_file_position.max(0) as u64,
        ))?;
        let mut r = BinReader::new(src);
        let info = r
            .spectrum_header(self.version)
            .ok_or_else(|| truncated("the spectrum header"))?;
        if !ms1_file {
            let mut p = Precursor::default();
            p.selected_ions.push(SelectedIon::default());
            p.isolation_window
                .set(MS_isolation_window_target_m_z, info.mz, MS_m_z);
            spectrum.precursors.push(p);
        }
        spectrum.identity.id = format!("scan={}", info.scan_number);

        if !ms1_file {
            let mut charges = Vec::new();
            for _ in 0..info.num_charge_states.max(0) {
                charges.push(r.i32().ok_or_else(|| truncated("charge states"))?);
                let _mass = r.f64().ok_or_else(|| truncated("charge states"))?;
            }
            let precursor = &mut spectrum.precursors[0];
            if info.num_ez_states == 0 {
                let si = &mut precursor.selected_ions[0];
                for &z in &charges {
                    si.cv_params
                        .push(CVParam::with_value(MS_possible_charge_state, z));
                }
                si.set(MS_selected_ion_m_z, info.mz, MS_m_z);
            } else {
                precursor.selected_ions.clear();
                for _ in 0..info.num_ez_states.max(0) {
                    let e_charge = r.i32().ok_or_else(|| truncated("EZ states"))?;
                    let e_mass = r.f64().ok_or_else(|| truncated("EZ states"))?;
                    let _p_rtime = r.f32().ok_or_else(|| truncated("EZ states"))?;
                    let _p_area = r.f32().ok_or_else(|| truncated("EZ states"))?;
                    precursor
                        .selected_ions
                        .push(accurate_mass_ion(e_charge, e_mass));
                }
            }
        }

        let mut scan = Scan::default();
        scan.set(MS_scan_start_time, info.r_time * 60.0, UO_second);
        spectrum.scan_list.scans.push(scan);

        if info.num_peaks < 0 {
            return Err(Error::Malformed(format!(
                "[SpectrumList_MSn::parseSpectrum] negative peak count {} in spectrum \"{}\"",
                info.num_peaks,
                spectrum.id()
            )));
        }
        let num_peaks = info.num_peaks as usize;
        let mut mzs: Vec<f64> = Vec::new();
        let mut intensities: Vec<f32> = Vec::new();
        if self.filetype.is_compressed() {
            let mz_len = r.i32().ok_or_else(|| truncated("compressed lengths"))? as u32 as usize;
            let intensity_len =
                r.i32().ok_or_else(|| truncated("compressed lengths"))? as u32 as usize;
            let cm = r.vec(mz_len).ok_or_else(|| truncated("compressed m/z"))?;
            let md = uncompress(&cm, num_peaks * SIZE_DOUBLE)?;
            mzs = md
                .as_chunks::<SIZE_DOUBLE>()
                .0
                .iter()
                .map(|&c| f64::from_le_bytes(c))
                .collect();
            let ci = r
                .vec(intensity_len)
                .ok_or_else(|| truncated("compressed intensities"))?;
            let id = uncompress(&ci, num_peaks * SIZE_FLOAT)?;
            intensities = id
                .as_chunks::<SIZE_FLOAT>()
                .0
                .iter()
                .map(|&c| f32::from_le_bytes(c))
                .collect();
        }

        let mut low_mz = f64::MAX;
        let mut high_mz = 0.0f64;
        let mut tic = 0.0f64;
        let mut base_peak_mz = 0.0f64;
        let mut base_peak_intensity = 0.0f64;
        let mut mz_array = Vec::new();
        let mut intensity_array = Vec::new();
        for i in 0..num_peaks {
            let (mz, intensity) = if self.filetype.is_compressed() {
                (mzs[i], intensities[i])
            } else {
                let mz = r.f64().ok_or_else(|| truncated("peaks"))?;
                let intensity = r.f32().ok_or_else(|| truncated("peaks"))?;
                (mz, intensity)
            };
            tic += intensity as f64;
            if intensity as f64 > base_peak_intensity {
                base_peak_mz = mz;
                base_peak_intensity = intensity as f64;
            }
            low_mz = low_mz.min(mz);
            high_mz = high_mz.max(mz);
            if get_binary_data {
                mz_array.push(mz);
                intensity_array.push(intensity as f64);
            }
        }
        finish_spectrum(
            spectrum,
            num_peaks,
            mz_array,
            intensity_array,
            [low_mz, high_mz, tic, base_peak_mz, base_peak_intensity],
        )
    }
}

/// zlib `uncompress()` into exactly `expected` bytes (pwiz leaves a shorter result
/// uninitialised; here it is an error).
fn uncompress(input: &[u8], expected: usize) -> Result<Vec<u8>> {
    let err =
        || Error::Malformed("[SpectrumList_MSn::parseSpectrum] Error uncompressing peaks.".into());
    let mut d = flate2::Decompress::new(true);
    let mut out = Vec::with_capacity(expected.max(1));
    let status = d
        .decompress_vec(input, &mut out, flate2::FlushDecompress::Finish)
        .map_err(|_| err())?;
    if status != flate2::Status::StreamEnd || out.len() != expected {
        return Err(err());
    }
    Ok(out)
}

/// `calculateMassOverCharge(mass, charge, charges_on_mass)`.
fn calculate_mass_over_charge(mass: f64, charge: i32, charges_on_mass: i32) -> f64 {
    let neutral_mass = mass - (charges_on_mass as f64 * PROTON);
    (neutral_mass + (charge as f64 * PROTON)) / charge as f64
}

/// A selected ion for an EZ (charge, accurate [M+H]+ mass) pair.
fn accurate_mass_ion(charge: i32, mass: f64) -> SelectedIon {
    let mut si = SelectedIon::default();
    si.cv_params
        .push(CVParam::with_value(MS_charge_state, charge));
    si.user_params.push(UserParam::new(
        "accurate mass",
        to_string_f64(mass, RealConvertPolicy::AutoNotation),
        "xsd:double",
        CVID_Unknown,
    ));
    si.set(
        MS_selected_ion_m_z,
        calculate_mass_over_charge(mass, charge, 1),
        MS_m_z,
    );
    si
}

/// Arrays and the summary cvParams set at the end of both parsers.
fn finish_spectrum(
    spectrum: &mut Spectrum,
    count: usize,
    mz_array: Vec<f64>,
    intensity_array: Vec<f64>,
    [low_mz, high_mz, tic, base_peak_mz, base_peak_intensity]: [f64; 5],
) -> Result<()> {
    spectrum.set_mz_intensity_arrays(&mz_array, &intensity_array, MS_number_of_detector_counts)?;
    spectrum.default_array_length = count;
    spectrum.set_value(MS_lowest_observed_m_z, low_mz);
    spectrum.set_value(MS_highest_observed_m_z, high_mz);
    spectrum.set_value(MS_total_ion_current, tic);
    spectrum.set_value(MS_base_peak_m_z, base_peak_mz);
    spectrum.set_value(MS_base_peak_intensity, base_peak_intensity);
    Ok(())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// `sscanf(line, "S %d", &scanNum) == 1`.
fn sscanf_s_int(line: &[u8]) -> Option<i32> {
    let rest = line.strip_prefix(b"S")?;
    let mut i = 0;
    while i < rest.len() && rest[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut j = i;
    if j < rest.len() && (rest[j] == b'+' || rest[j] == b'-') {
        j += 1;
    }
    let digits_start = j;
    while j < rest.len() && rest[j].is_ascii_digit() {
        j += 1;
    }
    if j == digits_start {
        return None;
    }
    let v: i64 = std::str::from_utf8(&rest[i..j])
        .ok()?
        .parse()
        .unwrap_or(i64::MAX);
    Some(v.clamp(i32::MIN as i64, i32::MAX as i64) as i32)
}

impl SpectrumList for SpectrumListMSn {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::runtime(
                "[SpectrumList_MSn::spectrumIdentity] Index out of bounds",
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
        if index >= self.index.len() {
            return Err(rawbridge_msdata::model::Error::runtime(
                "[SpectrumList_MSn::spectrum] Index out of bounds",
            ));
        }
        let mut guard = self.source.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.new_spectrum(index);
        let parsed = if self.filetype.is_text() {
            self.parse_spectrum_text(&mut s, &mut **guard, get_binary_data)
        } else {
            self.parse_spectrum_binary(&mut s, &mut **guard, get_binary_data)
        };
        parsed.map_err(|e| rawbridge_msdata::model::Error::runtime(e.to_string()))?;
        Ok(Arc::new(s))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sscanf() {
        assert_eq!(sscanf_s_int(b"S\t116\t116\n"), Some(116));
        assert_eq!(sscanf_s_int(b"S 0"), Some(0));
        assert_eq!(sscanf_s_int(b"S\tx"), None);
        assert_eq!(sscanf_s_int(b"Sx"), None);
    }

    #[test]
    fn mass_over_charge() {
        assert!((calculate_mass_over_charge(1318.7270, 3, 1) - 440.2471843).abs() < 1e-4);
    }
}
