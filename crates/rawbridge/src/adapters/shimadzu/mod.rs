// Ported from ProteoWizard pwiz/data/vendor_readers/Shimadzu/Reader_Shimadzu.cpp and
// Reader_Shimadzu.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Shimadzu LabSolutions .lcd reader (owner: S4-shimadzu).
//!
//! Port of pwiz `Reader_Shimadzu`, `SpectrumList_Shimadzu` and `ChromatogramList_Shimadzu`.
//! pwiz reads .lcd files through Shimadzu's Windows SDK. Neither open decoder reproduces the
//! oracle for Q-TOF data (OpenSZRaw 0.4.0 decodes centroid times as m/z and has no profile
//! decoder; OpenReadout refuses profile LC-MS), so [`lcd`] is a clean-room decoder written from
//! observing the fixture's data streams next to the oracle's output. It accepts only what was
//! verified: LCMS-9030 Q-TOF (`QTFL RawData`), MS1 and data-dependent MS/MS, either
//! polarity; single-quadrupole scans (`Mass Raw Data`); triple-quadrupole SRM chromatograms
//! (`TLM Raw Data`). Every other .lcd fails with a precise reason. Rules and their provenance are in
//! `docs/differences/reader-shimadzu.md`.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `Reader_Shimadzu` | [`ReaderShimadzu`] (`rawbridge_msdata::io::Reader`, type `"Shimadzu LCD"`) |
//! | `SpectrumList_Shimadzu` | [`SpectrumListShimadzu`] |
//! | `ChromatogramList_Shimadzu` | [`ChromatogramListShimadzu`] |
//! | `Reader_Shimadzu_Detail` | [`detail`] |
//! | vendor_api `ShimadzuReader` (not ported) | [`lcd`] (reimplemented) |
//!
//! `peakPicking vendor`: pwiz's `SpectrumList_PeakPicker` downcasts its inner list to
//! `SpectrumList_Shimadzu` and calls `spectrum(index, detail, msLevelsToCentroid)`. The same
//! entry point is [`SpectrumListShimadzu::spectrum_centroided`]; a peak picker finds it with
//! `inner.downcast_ref::<SpectrumListShimadzu>()`.

pub mod chromatogram_list;
pub mod detail;
/// The `.lcd` decoder, now the rawbridge-shimadzu crate (it moved there from this file).
pub mod lcd {
    pub use rawbridge_shimadzu::lcd::*;

    /// Map a decoder error onto the msconvert reader error of the same kind.
    pub(crate) fn io_err(e: rawbridge_shimadzu::Error) -> rawbridge_msdata::io::Error {
        match e {
            rawbridge_shimadzu::Error::Unsupported(m) => {
                rawbridge_msdata::io::Error::Unsupported(m)
            }
            rawbridge_shimadzu::Error::Malformed(m) => rawbridge_msdata::io::Error::Malformed(m),
            other => rawbridge_msdata::io::Error::Malformed(other.to_string()),
        }
    }
}
pub mod spectrum_list;

pub use chromatogram_list::ChromatogramListShimadzu;
pub use spectrum_list::SpectrumListShimadzu;

use crate::adapters::shimadzu::lcd::{LcdFile, Polarity, QtofSpectrum};
use rawbridge_msdata::io::{Error as IoError, Reader, ReaderConfig, Result as IoResult};
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::warn;
use rawbridge_shimadzu::{LcdKind, QuadFile, ScanFile, SrmFile, SrmTransition};
use std::path::Path;
use std::sync::Arc;

/// pwiz `Version::str()` of the reference build.
pub const PWIZ_VERSION: &str = "3.0.26121";

/// pwiz `Reader_Shimadzu::getType()`.
pub const TYPE_NAME: &str = "Shimadzu LCD";

/// pwiz `Reader_Shimadzu`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderShimadzu;

/// pwiz `bal::iends_with(filename, ".lcd")`.
fn has_lcd_extension(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".lcd")
}

impl Reader for ReaderShimadzu {
    fn type_name(&self) -> &'static str {
        TYPE_NAME
    }

    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        has_lcd_extension(path).then_some(TYPE_NAME)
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
                "[Reader_Shimadzu::read] multiple runs not supported".into(),
            ));
        }
        read_lcd(path, config)
    }
}

/// The decoded file (pwiz `ShimadzuReader`): one of the four verified data kinds.
pub enum RawFile {
    /// LCMS-9030 Q-TOF.
    Qtof(LcdFile),
    /// Single quadrupole (LCMS-2020).
    Quad(QuadFile),
    /// Triple-quadrupole SRM.
    Srm(SrmFile),
    /// Triple-quadrupole scans.
    Scans(ScanFile),
}

impl RawFile {
    /// Opens `path` with the decoder for its data kind.
    pub fn open(path: &Path) -> rawbridge_shimadzu::Result<Self> {
        Ok(match rawbridge_shimadzu::kind(path)? {
            LcdKind::SingleQuad => RawFile::Quad(QuadFile::open(path)?),
            LcdKind::Srm => RawFile::Srm(SrmFile::open(path)?),
            LcdKind::TripleQuadScans => RawFile::Scans(ScanFile::open(path)?),
            LcdKind::Qtof | LcdKind::Other => RawFile::Qtof(LcdFile::open(path)?),
        })
    }

    /// pwiz `getSystemName`.
    pub fn system_name(&self) -> &str {
        match self {
            RawFile::Qtof(f) => f.system_name(),
            RawFile::Quad(f) => f.system_name(),
            RawFile::Scans(f) => f.system_name(),
            RawFile::Srm(f) => f.system_name(),
        }
    }

    /// pwiz `getAnalysisDate`.
    pub fn analysis_date(&self) -> Option<i64> {
        match self {
            RawFile::Qtof(f) => f.analysis_date(),
            RawFile::Quad(f) => f.analysis_date(),
            RawFile::Scans(f) => f.analysis_date(),
            RawFile::Srm(f) => f.analysis_date(),
        }
    }

    /// pwiz `getScanCount` (SRM files: no spectra).
    pub fn scan_count(&self) -> usize {
        match self {
            RawFile::Qtof(f) => f.scan_count(),
            RawFile::Quad(f) => f.scan_count(),
            RawFile::Scans(f) => f.scan_count(),
            RawFile::Srm(_) => 0,
        }
    }

    /// pwiz `getMSLevels`.
    pub fn ms_levels(&self) -> Vec<i32> {
        match self {
            RawFile::Qtof(f) => f.ms_levels(),
            RawFile::Quad(f) => f.ms_levels(),
            RawFile::Scans(f) => f.ms_levels(),
            RawFile::Srm(_) => Vec::new(),
        }
    }

    /// pwiz `getSpectrumInfo(scan).msLevel`.
    pub fn ms_level(&self, scan: usize) -> i32 {
        match self {
            RawFile::Qtof(f) => f.ms_level(scan),
            RawFile::Quad(f) => f.ms_level(scan),
            RawFile::Scans(f) => f.ms_level(scan),
            RawFile::Srm(_) => 0,
        }
    }

    /// pwiz `getPolarity`.
    pub fn polarity(&self, scan: usize) -> Polarity {
        match self {
            RawFile::Qtof(f) => f.polarity(scan),
            RawFile::Quad(f) => f.polarity(scan),
            RawFile::Scans(f) => f.polarity(scan),
            RawFile::Srm(_) => Polarity::Positive,
        }
    }

    /// pwiz `getSpectrum(scan)`.
    pub fn spectrum(&self, scan: usize) -> rawbridge_shimadzu::Result<QtofSpectrum> {
        match self {
            RawFile::Qtof(f) => f.spectrum(scan),
            RawFile::Quad(f) => f.spectrum(scan),
            RawFile::Scans(f) => f.spectrum(scan),
            RawFile::Srm(_) => Err(rawbridge_shimadzu::Error::Malformed(format!(
                "[Reader_Shimadzu] scan {scan}: SRM files have no spectra"
            ))),
        }
    }

    /// What the decoder left out.
    fn notes(&self) -> &[String] {
        match self {
            RawFile::Qtof(_) => &[],
            RawFile::Quad(f) => f.notes(),
            RawFile::Srm(f) => f.notes(),
            RawFile::Scans(f) => f.notes(),
        }
    }

    /// pwiz `getTransitions`.
    pub fn transitions(&self) -> &[SrmTransition] {
        match self {
            RawFile::Srm(f) => f.transitions(),
            _ => &[],
        }
    }
}

/// pwiz `Reader_Shimadzu::read`.
pub fn read_lcd(filename: &str, config: &ReaderConfig) -> IoResult<MSData> {
    // instantiate RawFile, share ownership with SpectrumList_Shimadzu
    let data_reader = Arc::new(RawFile::open(Path::new(filename)).map_err(lcd::io_err)?);

    for note in data_reader.notes() {
        let note = note.replace("[Reader_Shimadzu] ", "");
        warn(&format!("[Reader_Shimadzu] {note}"));
    }

    // SRM spectra (srmAsSpectra) were not verified: pwiz's reference for them
    // (`-srmSpectra-centroid.mzML`) is not reproduced yet
    let srm = !data_reader.transitions().is_empty();
    if config.srm_as_spectra && srm {
        return Err(IoError::Unsupported(
            "[Reader_Shimadzu] SRM data as spectra (srmAsSpectra) is not supported; the SRM chromatograms are".into(),
        ));
    }
    // pwiz reopens such a file with srmAsSpectra, a workaround for a bug of the vendor library
    if srm && data_reader.system_name().contains("8060RX") {
        warn(
            "[Reader_Shimadzu] LCMS-8060RX: the SRM data are written as chromatograms; msconvert writes them as spectra",
        );
    }

    let mut sl = SpectrumListShimadzu::new(data_reader.clone(), config);
    let mut cl = ChromatogramListShimadzu::new(data_reader.clone(), config)?;
    let mut result = MSData::new();
    fill_in_metadata(
        filename,
        &data_reader,
        &mut result,
        &mut sl,
        &mut cl,
        config,
    )?;
    sl.set_default_instrument_configuration(
        result.run.default_instrument_configuration_ptr.clone(),
    );
    result.run.spectrum_list_ptr = Some(Arc::new(sl));
    result.run.chromatogram_list_ptr = Some(Arc::new(cl));
    Ok(result)
}

/// pwiz `encode_xml_datetime` of a wall-clock time (seconds since the Unix epoch).
fn encode_xml_datetime(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil_from_days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// pwiz `Reader::Config::instrumentMetadataError`.
fn instrument_metadata_error(config: &ReaderConfig, msg: &str) -> IoResult<()> {
    if config.unknown_instrument_is_error {
        return Err(IoError::Malformed(format!(
            "{msg}; if you want to convert the file anyway, use the ignoreUnknownInstrumentError flag"
        )));
    }
    warn(msg);
    Ok(())
}

/// pwiz `initializeInstrumentConfigurationPtrs`.
fn initialize_instrument_configuration_ptrs(
    msd: &mut MSData,
    rawfile: &RawFile,
    instrument_software: &SoftwarePtr,
    config: &ReaderConfig,
) -> IoResult<()> {
    // create instrument configuration templates based on the instrument model
    let mut ic = InstrumentConfiguration::new("IC1");
    ic.software_ptr = Some(instrument_software.clone());
    let instrument_model = detail::translate_as_instrument_model(rawfile.system_name());
    ic.set_cv(instrument_model);
    if instrument_model == MS_Shimadzu_instrument_model {
        instrument_metadata_error(
            config,
            &format!(
                "unable to parse instrument model; make sure you are using the latest version of ProteoWizard; if you are, please report this error to the ProteoWizard developers with this information: systemName({})",
                rawfile.system_name()
            ),
        )?;
        ic.user_params.push(UserParam::new(
            "system name",
            rawfile.system_name(),
            "xsd:string",
            CVID_Unknown,
        ));
    }

    let component =
        |cvid: CVID, order: i32| Component::from_cvid(cvid, order).map_err(IoError::Model);
    ic.component_list.push(component(MS_ESI, 1)?);
    if !rawfile.transitions().is_empty() {
        // assume transitions present means SRM and QQQ
        ic.component_list.push(component(MS_quadrupole, 2)?);
        ic.component_list.push(component(MS_quadrupole, 3)?);
        ic.component_list.push(component(MS_quadrupole, 4)?);
        ic.component_list
            .push(component(MS_conversion_dynode_electron_multiplier, 5)?);
    } else {
        // pwiz writes this Q-TOF template for single-quadrupole files too
        ic.component_list.push(component(MS_quadrupole, 2)?);
        ic.component_list.push(component(MS_quadrupole, 3)?);
        ic.component_list.push(component(MS_TOF, 4)?);
        ic.component_list
            .push(component(MS_microchannel_plate_detector, 5)?);
    }
    ic.component_list[4].set_cv(MS_pulse_counting);

    msd.instrument_configuration_ptrs.push(Arc::new(ic));
    Ok(())
}

/// pwiz `fillInMetadata`.
fn fill_in_metadata(
    rawpath: &str,
    rawfile: &RawFile,
    msd: &mut MSData,
    sl: &mut SpectrumListShimadzu,
    cl: &mut ChromatogramListShimadzu,
    config: &ReaderConfig,
) -> IoResult<()> {
    msd.cvs = default_cv_list();

    // The oracle writes "MSn spectrum" for a DDA run only when its last scan is MS2 (4 of 9
    // runs): the SDK's getMSLevels does not report level 2 otherwise. srmAsSpectra is refused in
    // read_lcd.
    let ms_levels = rawfile.ms_levels();
    let last_is_ms2 = rawfile.ms_level(rawfile.scan_count()) == 2;
    let fc = &mut msd.file_description.file_content;
    if !rawfile.transitions().is_empty() {
        fc.set_cv(MS_SRM_chromatogram);
    } else {
        if ms_levels.contains(&1) {
            fc.set_cv(MS_MS1_spectrum);
        }
        if last_is_ms2 {
            fc.set_cv(MS_MSn_spectrum);
        }
    }
    if fc.empty() {
        return Err(IoError::Malformed(
            "[Reader_Shimadzu::fillInMetadata] unexpected values from getMSLevels()".into(),
        ));
    }

    let p = Path::new(rawpath);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // bfs::system_complete: an absolute parent as is, else the working directory joined with it
    let parent = p.parent().unwrap_or(Path::new(""));
    let cwd = std::env::current_dir().unwrap_or_default();
    let complete = if parent.is_absolute() {
        parent.to_path_buf()
    } else if parent.as_os_str().is_empty() {
        cwd
    } else {
        cwd.join(parent)
    };
    let mut source_file = SourceFile::new(
        name.clone(),
        name,
        format!("file:///{}", complete.to_string_lossy()),
    );
    source_file.set_cv(MS_Shimadzu_Biotech_QTOF_nativeID_format);
    source_file.set_cv(MS_Shimadzu_Biotech_LCD_format);
    let source_file = Arc::new(source_file);
    msd.file_description
        .source_file_ptrs
        .push(source_file.clone());
    msd.run.default_source_file_ptr = Some(source_file);

    msd.id = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut software_shimadzu = Software::new("Shimadzu software");
    software_shimadzu.set_cv(MS_Shimadzu_Corporation_software);
    software_shimadzu.version = "5.0".into();
    let software_shimadzu = Arc::new(software_shimadzu);
    msd.software_ptrs.push(software_shimadzu.clone());

    let mut software_pwiz = Software::new("pwiz");
    software_pwiz.set_cv(MS_pwiz);
    software_pwiz.version = PWIZ_VERSION.to_string();
    let software_pwiz = Arc::new(software_pwiz);
    msd.software_ptrs.push(software_pwiz.clone());

    let mut dp_pwiz = DataProcessing::new("pwiz_Reader_Shimadzu_conversion");
    let mut pm = ProcessingMethod {
        software_ptr: Some(software_pwiz),
        ..Default::default()
    };
    pm.set_cv(MS_Conversion_to_mzML);
    dp_pwiz.processing_methods.push(pm);
    let dp_pwiz = Arc::new(dp_pwiz);
    // give ownership of dpPwiz to the SpectrumList (and ChromatogramList)
    sl.set_data_processing_ptr(dp_pwiz.clone());
    cl.set_data_processing_ptr(dp_pwiz);

    initialize_instrument_configuration_ptrs(msd, rawfile, &software_shimadzu, config)?;
    if let Some(ic) = msd.instrument_configuration_ptrs.first() {
        msd.run.default_instrument_configuration_ptr = Some(ic.clone());
    }

    msd.run.id = msd.id.clone();

    // pwiz getAnalysisDate(adjustUnknownTimeZonesToHostTimeZone): the oracle ran on a UTC host,
    // where the stored wall-clock time is written unchanged (docs/differences/reader-shimadzu.md)
    if let Some(analysis_date) = rawfile.analysis_date() {
        msd.run.start_time_stamp = encode_xml_datetime(analysis_date);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identify_by_extension() {
        let r = ReaderShimadzu;
        assert_eq!(r.identify("a/b/x.lcd", b""), Some(TYPE_NAME));
        assert_eq!(r.identify("X.LCD", b""), Some(TYPE_NAME));
        assert_eq!(r.identify("x.lcd.gz", b""), None);
        assert_eq!(r.identify("lcd", b""), None);
        assert_eq!(r.identify("x.qgd", b""), None);
    }

    #[test]
    fn xml_datetime() {
        assert_eq!(encode_xml_datetime(1_511_173_302), "2017-11-20T10:21:42Z");
        assert_eq!(encode_xml_datetime(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn multiple_runs_refused() {
        let e = ReaderShimadzu
            .read("x.lcd", b"", 1, &ReaderConfig::default())
            .unwrap_err();
        assert_eq!(
            e.to_string(),
            "[Reader_Shimadzu::read] multiple runs not supported"
        );
    }
}
