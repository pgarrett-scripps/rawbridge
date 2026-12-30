// Ported from ProteoWizard pwiz/data/msdata/Serializer_MSn.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! `Serializer_MSn`: MSData <-> MS1/CMS1/BMS1/MS2/CMS2/BMS2.

use crate::ms12::header::{MSnHeader, ctime_now};
use crate::ms12::spectrum_list::{ByteSource, SpectrumListMSn};
use crate::ms12::{MSnType, PROTON, SIZE_DOUBLE, SIZE_FLOAT};
use rawbridge_msdata::io::{Error, Format, Progress, Result, WriteConfig, Writer};
use rawbridge_msdata::model::id;
use rawbridge_msdata::model::*;
use std::io::Write;
use std::sync::Arc;

/// The binary format version pwiz writes.
const BINARY_VERSION: i32 = 3;

/// pwiz `Serializer_MSn`.
#[derive(Clone, Debug)]
pub struct SerializerMSn {
    filetype: MSnType,
    creation_date: Option<String>,
    threads: usize,
}

impl SerializerMSn {
    /// pwiz `Serializer_MSn(MSn_Type)`.
    pub fn new(filetype: MSnType) -> Self {
        SerializerMSn {
            filetype,
            creation_date: None,
            threads: 1,
        }
    }

    /// Use a fixed `ctime()` text (with its trailing newline) for the `CreationDate` header
    /// instead of the current local time. For tests and reproducible output.
    pub fn with_creation_date(mut self, ctime: impl Into<String>) -> Self {
        self.creation_date = Some(ctime.into());
        self
    }

    /// Read spectra ahead on `threads` worker threads ([`rawbridge_msdata::model::workers`]); the output
    /// does not depend on it.
    pub fn with_threads(mut self, threads: usize) -> Self {
        self.threads = threads;
        self
    }

    /// The file type.
    pub fn filetype(&self) -> MSnType {
        self.filetype
    }

    /// pwiz `Serializer_MSn::write`. pwiz's public `write` drops its `useWorkerThreads` and
    /// `continueOnError` arguments (it calls `impl_->write(os, msd, iterationListenerRegistry)`),
    /// so a failing spectrum always aborts the write; this port keeps that.
    pub fn write(
        &self,
        out: &mut dyn Write,
        msd: &MSData,
        progress: &mut dyn Progress,
    ) -> Result<()> {
        let native_id_format = id::get_default_native_id_format(msd);
        let ctime = match &self.creation_date {
            Some(c) => c.clone(),
            None => ctime_now(),
        };

        match self.filetype {
            MSnType::Bms1 | MSnType::Cms1 | MSnType::Bms2 | MSnType::Cms2 => {
                write_binary_file_header(self.filetype, BINARY_VERSION, msd, &ctime, out)?
            }
            MSnType::Ms1 | MSnType::Ms2 => write_text_file_header(msd, &ctime, out)?,
            MSnType::Unknown => {}
        }

        let ms1_file = self.filetype.is_ms1();
        let Some(sl) = msd.run.spectrum_list_ptr.as_ref() else {
            return Ok(());
        };
        let end = sl.size();
        let threads = self.threads;
        rawbridge_msdata::model::workers::with_spectra(
            sl.as_ref(),
            threads,
            |s| s,
            |get| -> Result<()> {
                for i in 0..end {
                    let s = get(i)?;
                    let ms_level: i32 = s.cv_param(MS_ms_level).value_as()?;
                    let selected = (ms1_file && ms_level == 1)
                        || (!ms1_file
                            && ms_level == 2
                            && s.precursors
                                .first()
                                .is_some_and(|p| !p.selected_ions.is_empty()));
                    if selected {
                        match self.filetype {
                            MSnType::Ms1 | MSnType::Ms2 => {
                                write_spectrum_text(sl.as_ref(), &s, out, native_id_format)?
                            }
                            MSnType::Cms1 | MSnType::Cms2 => write_spectrum_binary(
                                &s,
                                BINARY_VERSION,
                                true,
                                out,
                                native_id_format,
                            )?,
                            MSnType::Bms1 | MSnType::Bms2 => write_spectrum_binary(
                                &s,
                                BINARY_VERSION,
                                false,
                                out,
                                native_id_format,
                            )?,
                            MSnType::Unknown => {
                                return Err(Error::Unsupported(
                            "[SpectrumList_MSn::Impl::write] Cannot create unknown MSn file type."
                                .into(),
                        ));
                            }
                        }
                        sl.written(i);
                    }
                    if !progress.update(i, end, "") {
                        break;
                    }
                }
                Ok(())
            },
        )
    }

    /// pwiz `Serializer_MSn::read`: sets the file content terms and installs a lazy
    /// [`SpectrumListMSn`] over `source` and an empty chromatogram list.
    pub fn read(&self, source: Box<dyn ByteSource>, msd: &mut MSData) -> Result<()> {
        let fc = &mut msd.file_description.file_content.params;
        fc.set_cv(MS_MSn_spectrum);
        fc.set_cv(MS_centroid_spectrum);
        fc.set_cv(MS_scan_number_only_nativeID_format);
        msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListMSn::create(source, self.filetype)?));
        msd.run.chromatogram_list_ptr = Some(Arc::new(ChromatogramListSimple::default()));
        Ok(())
    }
}

/// `writeBinaryFileHeader`.
fn write_binary_file_header(
    filetype: MSnType,
    version: i32,
    msd: &MSData,
    ctime: &str,
    out: &mut dyn Write,
) -> Result<()> {
    out.write_all(&(filetype as i32).to_le_bytes())?;
    out.write_all(&version.to_le_bytes())?;
    let mut header = MSnHeader::default();
    header.set_line(0, &format!("CreationDate {ctime}"));
    header.set_line(1, "Extractor\tProteoWizard\n");
    header.set_line(
        2,
        &format!("Extractor version\t{}\n", extractor_version(msd)),
    );
    header.set_line(3, &format!("Source file\t{}\n", source_file_name(msd)));
    out.write_all(&header.bytes)?;
    Ok(())
}

/// `writeTextFileHeader`.
fn write_text_file_header(msd: &MSData, ctime: &str, out: &mut dyn Write) -> Result<()> {
    write!(out, "H\tCreationDate {ctime}")?;
    writeln!(out, "H\tExtractor\tProteoWizard")?;
    writeln!(out, "H\tExtractor version\t{}", extractor_version(msd))?;
    writeln!(out, "H\tSource file\t{}", source_file_name(msd))?;
    Ok(())
}

fn extractor_version(msd: &MSData) -> &str {
    msd.software_ptrs
        .first()
        .map_or("unknown", |s| s.id.as_str())
}

fn source_file_name(msd: &MSData) -> &str {
    msd.file_description
        .source_file_ptrs
        .first()
        .map_or("unknown", |s| s.name.as_str())
}

/// `calculateMass`: `[M+H]+` from m/z and charge.
fn calculate_mass(mz: f64, charge: i32) -> f64 {
    (mz * charge as f64) - ((charge - 1) as f64 * PROTON)
}

/// `getChargeStates`: appends the charge state (with its accurate mass, or the mass computed
/// from the selected ion m/z) or, without one, every possible charge state.
fn get_charge_states(
    si: &SelectedIon,
    charges: &mut Vec<i32>,
    masses: &mut Vec<f64>,
) -> Result<usize> {
    let start = charges.len();
    let charge_param = si.cv_param(MS_charge_state);
    let mass_param = si.user_param("accurate mass");
    let mz: f64 = si.cv_param(MS_selected_ion_m_z).value_as()?;
    if !charge_param.empty() {
        let z: i32 = charge_param.value_as()?;
        charges.push(z);
        if !mass_param.empty() {
            masses.push(mass_param.value_as()?);
        } else {
            masses.push(calculate_mass(mz, z));
        }
    } else {
        for p in &si.cv_params {
            if p.cvid == MS_possible_charge_state {
                let z: i32 = p.value_as()?;
                charges.push(z);
                masses.push(calculate_mass(mz, z));
            }
        }
    }
    Ok(charges.len() - start)
}

/// `getScanNumber`: the scan number from the native ID, else index + 1.
fn get_scan_number(s: &Spectrum, native_id_format: CVID) -> Result<i32> {
    let scan_number = id::translate_native_id_to_scan_number(native_id_format, s.id())?;
    if scan_number.is_empty() {
        Ok(s.index() as i32 + 1)
    } else {
        Ok(i32::lexical_cast(&scan_number)?)
    }
}

/// `getPrecursorScanTimeInMinutes`.
fn get_precursor_scan_time_in_minutes(sl: &dyn SpectrumList, p: &Precursor) -> Result<f64> {
    if p.spectrum_id.is_empty() {
        return Ok(0.0);
    }
    let index = sl.find(&p.spectrum_id);
    if index == sl.size() {
        return Ok(0.0);
    }
    let precursor_spectrum = sl.spectrum_with_detail(index, DetailLevel::FastMetadata)?;
    match precursor_spectrum.scan_list.scans.first() {
        None => Ok(0.0),
        Some(scan) => Ok(scan.cv_param(MS_scan_start_time).time_in_seconds()? / 60.0),
    }
}

/// `os << setprecision(7) << double` (MSVC CRT: exact ties round away from zero).
fn g7(v: f64) -> String {
    rawbridge_msdata::model::lexical::format_g_msvc(v, 7)
}

/// The first scan's start time in seconds, as pwiz reads it (`scanList.empty()` guards
/// `scans[0]`; pwiz dereferences a missing scan when the scan list has only params).
fn first_scan_start_time(s: &Spectrum) -> Result<Option<f64>> {
    if s.scan_list.empty() {
        return Ok(None);
    }
    let scan = s.scan_list.scans.first().ok_or_else(|| {
        Error::Malformed(format!(
            "[Serializer_MSn] spectrum \"{}\" has a scanList with params but no scan",
            s.id()
        ))
    })?;
    Ok(Some(scan.cv_param(MS_scan_start_time).time_in_seconds()?))
}

/// The m/z and intensity arrays for `defaultArrayLength` peaks (pwiz dereferences them
/// unchecked; a missing or short array fails here).
fn peak_arrays(s: &Spectrum) -> Result<(Option<BinaryDataArrayPtr>, Option<BinaryDataArrayPtr>)> {
    let n = s.default_array_length;
    let mz = s.get_mz_array();
    let intensity = s.get_intensity_array();
    if n > 0 {
        let ok = |a: &Option<BinaryDataArrayPtr>| a.as_ref().is_some_and(|a| a.data.len() >= n);
        if !ok(&mz) || !ok(&intensity) {
            return Err(Error::Malformed(format!(
                "[Serializer_MSn] spectrum \"{}\" has defaultArrayLength {n} but no m/z and intensity arrays of that length",
                s.id()
            )));
        }
    }
    Ok((mz, intensity))
}

fn ms2_precursor(s: &Spectrum) -> Result<&Precursor> {
    s.precursors
        .first()
        .filter(|p| !p.selected_ions.is_empty())
        .ok_or_else(|| {
            Error::Malformed(format!(
                "[Serializer_MSn] MSn spectrum \"{}\" has no precursor with a selected ion",
                s.id()
            ))
        })
}

/// `writeSpectrumText`.
fn write_spectrum_text(
    sl: &dyn SpectrumList,
    s: &Spectrum,
    out: &mut dyn Write,
    native_id_format: CVID,
) -> Result<()> {
    let ms1_file = s.cv_param(MS_ms_level).value_as::<i32>()? == 1;
    let mut buf = String::new();
    use std::fmt::Write as _;

    let scan_num = get_scan_number(s, native_id_format)?;
    let _ = write!(buf, "S\t{scan_num}\t{scan_num}");
    if !ms1_file {
        let precursor = ms2_precursor(s)?;
        let mz: f64 = precursor
            .isolation_window
            .cv_param(MS_isolation_window_target_m_z)
            .value_as()?;
        let _ = write!(buf, "\t{}", g7(mz));
    }
    buf.push('\n');
    let _ = writeln!(buf, "I\tNativeID\t{}", s.id());

    if let Some(t) = first_scan_start_time(s)?
        && t != 0.0
    {
        let _ = writeln!(buf, "I\tRTime\t{}", g7(t / 60.0));
    }

    if s.default_array_length > 0 {
        if s.has_cv_param(MS_base_peak_intensity) {
            let bpi: f64 = s.cv_param(MS_base_peak_intensity).value_as()?;
            let _ = writeln!(buf, "I\tBPI\t{}", g7(bpi));
        }
        if s.has_cv_param(MS_base_peak_m_z) {
            let bpm: f64 = s.cv_param(MS_base_peak_m_z).value_as()?;
            let _ = writeln!(buf, "I\tBPM\t{}", g7(bpm));
        }
        if s.has_cv_param(MS_total_ion_current) {
            let tic: f64 = s.cv_param(MS_total_ion_current).value_as()?;
            let _ = writeln!(buf, "I\tTIC\t{}", g7(tic));
        }
    }

    if !ms1_file {
        let precursor = ms2_precursor(s)?;
        let si = &precursor.selected_ions[0];
        let mut charges = Vec::new();
        let mut masses = Vec::new();
        let mut num_charge_states = 0;
        for ion in &precursor.selected_ions {
            num_charge_states += get_charge_states(ion, &mut charges, &mut masses)?;
        }

        if !si.user_param("accurate mass").empty() {
            let precursor_intensity = &precursor.cv_param(MS_peak_intensity).value;
            for i in 0..num_charge_states {
                let rt = get_precursor_scan_time_in_minutes(sl, precursor)?;
                let _ = writeln!(
                    buf,
                    "I\tEZ\t{}\t{}\t{}\t{}",
                    charges[i],
                    g7(masses[i]),
                    g7(rt),
                    precursor_intensity
                );
            }
        }

        for i in 0..num_charge_states {
            let _ = writeln!(buf, "Z\t{}\t{}", charges[i], g7(masses[i]));
        }
    }

    let (mz, intensity) = peak_arrays(s)?;
    if let (Some(mz), Some(intensity)) = (mz, intensity) {
        for p in 0..s.default_array_length {
            let _ = writeln!(buf, "{} {}", g7(mz.data[p]), g7(intensity.data[p]));
        }
    }
    out.write_all(buf.as_bytes())?;
    Ok(())
}

/// `writeCompressedPeaks`: zlib `compress()` of the f64 m/z and f32 intensity arrays.
fn write_compressed_peaks(s: &Spectrum, out: &mut dyn Write) -> Result<()> {
    let n = s.default_array_length;
    let (mz, intensity) = peak_arrays(s)?;
    let mut md = Vec::with_capacity(n * SIZE_DOUBLE);
    let mut id = Vec::with_capacity(n * SIZE_FLOAT);
    if let (Some(mz), Some(intensity)) = (mz, intensity) {
        for j in 0..n {
            md.extend_from_slice(&mz.data[j].to_le_bytes());
            id.extend_from_slice(&(intensity.data[j] as f32).to_le_bytes());
        }
    }
    let compress = |bytes: &[u8]| -> Result<Vec<u8>> {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(bytes).and_then(|_| e.finish()).map_err(|_| {
            Error::Malformed(
                "[Serializer_MSn::writeCompressedPeaks] Error compressing peaks.".into(),
            )
        })
    };
    let cm = compress(&md)?;
    let ci = compress(&id)?;
    out.write_all(&(cm.len() as i32).to_le_bytes())?;
    out.write_all(&(ci.len() as i32).to_le_bytes())?;
    out.write_all(&cm)?;
    out.write_all(&ci)?;
    Ok(())
}

/// `writeSpectrumBinary`.
fn write_spectrum_binary(
    s: &Spectrum,
    version: i32,
    compress: bool,
    out: &mut dyn Write,
    native_id_format: CVID,
) -> Result<()> {
    let ms1_file = s.cv_param(MS_ms_level).value_as::<i32>()? == 1;
    let mut buf: Vec<u8> = Vec::with_capacity(128 + s.default_array_length * 12);

    let scan_num = get_scan_number(s, native_id_format)?;
    buf.extend_from_slice(&scan_num.to_le_bytes());
    buf.extend_from_slice(&scan_num.to_le_bytes()); // Yes, there are two

    let default_precursor = Precursor::default();
    let precursor = if ms1_file {
        &default_precursor
    } else {
        ms2_precursor(s)?
    };
    let default_ion = SelectedIon::default();
    let si = precursor.selected_ions.first().unwrap_or(&default_ion);
    let mz: f64 = if ms1_file {
        0.0
    } else {
        precursor
            .isolation_window
            .cv_param(MS_isolation_window_target_m_z)
            .value_as()?
    };
    buf.extend_from_slice(&mz.to_le_bytes());

    let mut rt: f32 = 0.0;
    if let Some(t) = first_scan_start_time(s)?
        && t != 0.0
    {
        // `(float) timeInSeconds() / 60`: the cast binds first, the division is in float
        rt = (t as f32) / 60.0;
    }
    buf.extend_from_slice(&rt.to_le_bytes());

    if version >= 2 {
        let bpi: f32 = s.cv_param(MS_base_peak_intensity).value_as()?;
        buf.extend_from_slice(&bpi.to_le_bytes());
        let bpm: f64 = s.cv_param(MS_base_peak_m_z).value_as()?;
        buf.extend_from_slice(&bpm.to_le_bytes());
        buf.extend_from_slice(&0f64.to_le_bytes()); // conversion factor A
        buf.extend_from_slice(&0f64.to_le_bytes()); // conversion factor B
        let tic: f64 = s.cv_param(MS_total_ion_current).value_as()?;
        buf.extend_from_slice(&tic.to_le_bytes());
        buf.extend_from_slice(&0f32.to_le_bytes()); // ion injection time
    }

    let mut charges = Vec::new();
    let mut masses = Vec::new();
    let mut num_charge_states = 0usize;
    if !ms1_file {
        for ion in &precursor.selected_ions {
            num_charge_states += get_charge_states(ion, &mut charges, &mut masses)?;
        }
    }
    buf.extend_from_slice(&(num_charge_states as i32).to_le_bytes());

    let mut has_accurate_mass = false;
    if version == 3 {
        let mut num_ez_states = 0i32;
        if !si.user_param("accurate mass").empty() {
            num_ez_states = num_charge_states as i32;
            has_accurate_mass = true;
        }
        buf.extend_from_slice(&num_ez_states.to_le_bytes());
    }

    let num_peaks = s.default_array_length;
    buf.extend_from_slice(&(num_peaks as i32).to_le_bytes());

    for i in 0..num_charge_states {
        buf.extend_from_slice(&charges[i].to_le_bytes());
        buf.extend_from_slice(&masses[i].to_le_bytes());
    }
    if has_accurate_mass {
        for i in 0..num_charge_states {
            buf.extend_from_slice(&charges[i].to_le_bytes());
            buf.extend_from_slice(&masses[i].to_le_bytes());
            buf.extend_from_slice(&0f32.to_le_bytes());
            buf.extend_from_slice(&0f32.to_le_bytes());
        }
    }
    out.write_all(&buf)?;

    if compress {
        write_compressed_peaks(s, out)?;
    } else {
        let (mz, intensity) = peak_arrays(s)?;
        if let (Some(mz), Some(intensity)) = (mz, intensity) {
            let mut peaks = Vec::with_capacity(num_peaks * 12);
            for i in 0..num_peaks {
                peaks.extend_from_slice(&mz.data[i].to_le_bytes());
                peaks.extend_from_slice(&(intensity.data[i] as f32).to_le_bytes());
            }
            out.write_all(&peaks)?;
        }
    }
    Ok(())
}

/// `MSDataFile::write` for `--ms1`, `--cms1`, `--ms2` and `--cms2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MSnWriter {
    format: Format,
}

impl MSnWriter {
    /// A writer for `format`; `None` unless it is MS1, CMS1, MS2 or CMS2.
    pub fn new(format: Format) -> Option<Self> {
        MSnType::from_format(format).map(|_| MSnWriter { format })
    }

    /// The writers for all four formats.
    pub fn all() -> [MSnWriter; 4] {
        [Format::Ms1, Format::Cms1, Format::Ms2, Format::Cms2].map(|format| MSnWriter { format })
    }
}

impl Writer for MSnWriter {
    fn format(&self) -> Format {
        self.format
    }

    fn write(
        &self,
        msd: &MSData,
        out: &mut dyn Write,
        config: &WriteConfig,
        progress: &mut dyn Progress,
    ) -> Result<()> {
        if config.format != self.format {
            return Err(Error::Unsupported(format!(
                "[MSnWriter] a {} writer cannot write format {}",
                self.format, config.format
            )));
        }
        let filetype = MSnType::from_format(self.format).ok_or_else(|| {
            Error::Unsupported(format!("[MSnWriter] not an MSn format: {}", self.format))
        })?;
        let mut buffered = std::io::BufWriter::with_capacity(1 << 20, out);
        SerializerMSn::new(filetype)
            .with_threads(config.worker_threads)
            .write(&mut buffered, msd, progress)?;
        buffered.flush()?;
        Ok(())
    }
}
