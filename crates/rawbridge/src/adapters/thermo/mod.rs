// Ported from ProteoWizard pwiz/data/vendor_readers/Thermo/Reader_Thermo.cpp and Reader_Thermo.hpp
// at ed8dc8a (Apache-2.0). See NOTICE.

//! Thermo RAW reader (owner: S4-thermo).
//!
//! Port of pwiz `Reader_Thermo`, `SpectrumList_Thermo` and `ChromatogramList_Thermo` onto
//! the open sage-plus-raw reader. pwiz's vendor_api layer (RawFileReader calls) is replaced
//! by [`raw`]; what that layer cannot read faithfully fails with a precise reason, and
//! known gaps are listed in `docs/differences/reader-thermo.md`.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `Reader_Thermo` | [`ReaderThermo`] (`rawbridge_msdata::io::Reader`, type `"Thermo RAW"`) |
//! | `SpectrumList_Thermo` | [`SpectrumListThermo`] |
//! | `ChromatogramList_Thermo` | [`ChromatogramListThermo`] |
//! | `Reader_Thermo_Detail` | [`detail`] |
//! | vendor_api `RawFile`, `ScanInfo` (not ported) | [`raw`], [`filter`] (reimplemented) |
//!
//! `peakPicking vendor`: pwiz's `SpectrumList_PeakPicker` downcasts its inner list to
//! `SpectrumList_Thermo` and calls `spectrum(index, detail, msLevelsToCentroid)`. The same
//! entry point is [`SpectrumListThermo::spectrum_centroided`]; a peak picker finds it with
//! `inner.downcast_ref::<SpectrumListThermo>()`.

pub mod chromatogram_list;
pub mod detail;
pub mod filter;
pub mod raw;
pub mod spectrum_list;

pub use chromatogram_list::ChromatogramListThermo;
pub use spectrum_list::SpectrumListThermo;

use crate::adapters::thermo::detail::{
    InstrumentModelType, MassAnalyzerType, ScanType, create_instrument_configurations_for_model,
    translate_as_inlet_type, translate_as_instrument_model, translate_as_ionization_type,
};
use crate::adapters::thermo::raw::{ControllerType, RawFile};
use rawbridge_msdata::io::{Error as IoError, Reader, ReaderConfig, Result as IoResult};
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::warn;
use std::path::Path;
use std::sync::Arc;

/// pwiz `Version::str()` of the reference build.
pub const PWIZ_VERSION: &str = "3.0.26121";

/// pwiz `Reader_Thermo::hasRAWHeader`: "\x01\xA1" followed by "Finnigan" in UTF-16LE.
pub fn has_raw_header(head: &[u8]) -> bool {
    const RAW_HEADER: [u8; 18] = [
        0x01, 0xA1, b'F', 0, b'i', 0, b'n', 0, b'n', 0, b'i', 0, b'g', 0, b'a', 0, b'n', 0,
    ];
    head.len() >= RAW_HEADER.len() && head[..RAW_HEADER.len()] == RAW_HEADER
}

/// pwiz `Reader_Thermo`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderThermo;

impl Reader for ReaderThermo {
    fn type_name(&self) -> &'static str {
        "Thermo RAW"
    }

    fn identify(&self, _path: &str, head: &[u8]) -> Option<&'static str> {
        has_raw_header(head).then_some("Thermo RAW")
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
                "[Reader_Thermo::read] multiple samples not supported".into(),
            ));
        }
        read_raw(path, config)
    }
}

/// pwiz `Reader_Thermo::read`.
pub fn read_raw(filename: &str, config: &ReaderConfig) -> IoResult<MSData> {
    let rawfile = Arc::new(RawFile::open(Path::new(filename))?);
    let mut sl = SpectrumListThermo::new(rawfile.clone(), config)?;
    let mut cl = ChromatogramListThermo::new(rawfile.clone(), config)?;
    let mut msd = MSData::new();
    fill_in_metadata(filename, &rawfile, &mut msd, &mut sl, &mut cl, config)?;
    sl.set_instrument_configurations(msd.instrument_configuration_ptrs.clone());
    msd.run.spectrum_list_ptr = Some(Arc::new(sl));
    msd.run.chromatogram_list_ptr = Some(Arc::new(cl));
    Ok(msd)
}

/// pwiz `encode_xml_datetime` of the creation time (seconds since the Unix epoch, no zone).
fn encode_xml_datetime(t: f64) -> String {
    let secs = t.floor() as i64;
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

/// pwiz `initializeInstrumentConfigurationPtrs`.
fn initialize_instrument_configuration_ptrs(
    msd: &mut MSData,
    rawfile: &RawFile,
    instrument_software: &SoftwarePtr,
) -> IoResult<()> {
    let model = rawfile.model;
    let cvid_model = translate_as_instrument_model(model);
    let inst = &rawfile.instrument_data;

    // set common instrument parameters
    let mut common = ParamGroup::new("CommonInstrumentParams");
    if cvid_model == MS_Thermo_Electron_instrument_model && !inst.model.is_empty() {
        common.user_params.push(UserParam::new(
            "instrument model",
            inst.model.as_str(),
            "",
            CVID_Unknown,
        ));
    }
    common.set_cv(cvid_model);
    if !inst.serial_number.is_empty() {
        common.set_value(MS_instrument_serial_number, inst.serial_number.as_str());
    }
    let common = Arc::new(common);
    msd.param_group_ptrs.push(common.clone());

    // create instrument configuration templates based on the instrument model
    for (i, ic) in create_instrument_configurations(rawfile)?
        .into_iter()
        .enumerate()
    {
        let mut ic = ic;
        ic.id = format!("IC{}", i + 1);
        ic.params.param_group_ptrs.push(common.clone());
        ic.software_ptr = Some(instrument_software.clone());
        msd.instrument_configuration_ptrs.push(Arc::new(ic));
    }
    Ok(())
}

/// pwiz `createInstrumentConfigurations(RawFile&)`.
fn create_instrument_configurations(rawfile: &RawFile) -> IoResult<Vec<InstrumentConfiguration>> {
    let model = rawfile.model;
    if rawfile.raw.num_scans == 0 {
        return Ok(Vec::new());
    }
    let first = rawfile.scan_info(rawfile.first_scan())?;
    let first_ionization_type = translate_as_ionization_type(first.ionization_type());
    let first_inlet_type = translate_as_inlet_type(first.ionization_type());

    let mut common_source = Component::new(ComponentType::Source, 1);
    common_source.set_cv(if first_ionization_type == CVID_Unknown {
        MS_electrospray_ionization
    } else {
        first_ionization_type
    });
    if first_inlet_type != CVID_Unknown {
        common_source.set_cv(first_inlet_type);
    }

    let mut configurations = create_instrument_configurations_for_model(&common_source, model);

    // pwiz adds a PDA configuration before its empty-list fallback, so a model without
    // configurations then gets only the PDA one
    if rawfile.number_of_controllers_of_type(ControllerType::Pda) > 0
        && !configurations.iter().any(|ic| {
            ic.component_list
                .0
                .first()
                .is_some_and(|c| c.has_cv_param(MS_PDA))
        })
    {
        let mut ic = InstrumentConfiguration::default();
        ic.component_list
            .0
            .push(Component::from_cvid(MS_PDA, 1).map_err(IoError::Model)?);
        configurations.push(ic);
    }

    if configurations.is_empty() {
        let mut ic = InstrumentConfiguration::default();
        ic.component_list.0.push(common_source);
        let (analyzer, detector) = match first.mass_analyzer_type() {
            MassAnalyzerType::Fticr => (MS_FT_ICR, MS_inductive_detector),
            MassAnalyzerType::Orbitrap => (MS_orbitrap, MS_inductive_detector),
            MassAnalyzerType::LinearIonTrap => {
                (MS_radial_ejection_linear_ion_trap, MS_electron_multiplier)
            }
            MassAnalyzerType::QuadrupoleIonTrap => (MS_quadrupole_ion_trap, MS_electron_multiplier),
            MassAnalyzerType::MagneticSector => (MS_magnetic_sector, MS_electron_multiplier),
            MassAnalyzerType::Astral => (
                MS_asymmetric_track_lossless_time_of_flight_analyzer,
                MS_electron_multiplier,
            ),
            _ => (CVID_Unknown, CVID_Unknown),
        };
        if analyzer != CVID_Unknown {
            ic.component_list
                .0
                .push(Component::from_cvid(analyzer, 2).map_err(IoError::Model)?);
            ic.component_list
                .0
                .push(Component::from_cvid(detector, 3).map_err(IoError::Model)?);
        }
        configurations.push(ic);
    }
    Ok(configurations)
}

/// pwiz `fillInMetadata`.
fn fill_in_metadata(
    filename: &str,
    rawfile: &RawFile,
    msd: &mut MSData,
    sl: &mut SpectrumListThermo,
    cl: &mut ChromatogramListThermo,
    config: &ReaderConfig,
) -> IoResult<()> {
    msd.cvs = default_cv_list();

    let p = Path::new(filename);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // BFS_COMPLETE: an absolute parent as is, else the working directory joined with it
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
        "RAW1",
        name,
        format!("file:///{}", complete.to_string_lossy()),
    );
    source_file.set_cv(MS_Thermo_nativeID_format);
    source_file.set_cv(MS_Thermo_RAW_format);
    let source_file = Arc::new(source_file);
    msd.file_description
        .source_file_ptrs
        .push(source_file.clone());
    msd.run.default_source_file_ptr = Some(source_file);

    msd.id = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let sample_id = rawfile.sample_id();
    if !sample_id.is_empty() {
        let mut sample = Sample::new(sample_id, "");
        sample.set_value(MS_sample_name, sample_id);
        msd.sample_ptrs.push(Arc::new(sample));
    }

    let mut xcalibur = Software::new("Xcalibur");
    xcalibur.set_cv(MS_Xcalibur);
    xcalibur.version = rawfile.instrument_data.software_version.clone();
    let xcalibur = Arc::new(xcalibur);
    msd.software_ptrs.push(xcalibur.clone());

    let mut pwiz = Software::new("pwiz");
    pwiz.set_cv(MS_pwiz);
    pwiz.version = PWIZ_VERSION.to_string();
    let pwiz = Arc::new(pwiz);
    msd.software_ptrs.push(pwiz.clone());

    let mut dp = DataProcessing::new("pwiz_Reader_Thermo_conversion");
    let mut pm = ProcessingMethod {
        software_ptr: Some(pwiz),
        ..Default::default()
    };
    pm.set_cv(MS_Conversion_to_mzML);
    dp.processing_methods.push(pm);
    let dp = Arc::new(dp);
    // give ownership of dpPwiz to the SpectrumList (and ChromatogramList)
    sl.set_data_processing_ptr(dp.clone());
    cl.set_data_processing_ptr(dp);

    // add file content metadata
    let fc = &mut msd.file_description.file_content;
    let sim_scan_count = sl.num_spectra_of_scan_type(ScanType::Sim); // MS1
    let srm_scan_count = sl.num_spectra_of_scan_type(ScanType::Srm); // MS2
    if sl.num_spectra_of_scan_type(ScanType::Full) > 0 {
        // MS can be either Full scans or SIM scans so we compare against the SIM scan count
        if sl.num_spectra_of_ms_order(1) > sim_scan_count {
            fc.set_cv(MS_MS1_spectrum);
        }
        // MS2 can be either Full or SRM scans so we compare against the SRM scan count
        if sl.num_spectra_of_ms_order(2) > srm_scan_count {
            fc.set_cv(MS_MSn_spectrum);
        }
        // MS3+ scans are definitely MSn
        if (3..=8).any(|o| sl.num_spectra_of_ms_order(o) > 0) {
            fc.set_cv(MS_MSn_spectrum);
        }
    }
    if sl.num_pda_spectra() > 0 {
        fc.set_cv(MS_EMR_spectrum);
    }
    // these scan types should be represented as chromatograms
    if sim_scan_count > 0 {
        fc.set_cv(MS_SIM_chromatogram);
    }
    if srm_scan_count > 0 {
        fc.set_cv(MS_SRM_chromatogram);
    }

    // add instrument configuration metadata
    initialize_instrument_configuration_ptrs(msd, rawfile, &xcalibur)?;
    if let Some(ic) = msd.instrument_configuration_ptrs.first() {
        msd.run.default_instrument_configuration_ptr = Some(ic.clone());
    }

    let inst = &rawfile.instrument_data;
    if !inst.model.is_empty()
        && !inst.name.is_empty()
        && rawfile.model == InstrumentModelType::Unknown
    {
        let msg = format!(
            "[Reader_Thermo::fillInMetadata] unable to parse instrument model; make sure you are using the latest version of ProteoWizard; if you are, please report this error to the ProteoWizard developers with this information: model({}) name({})",
            inst.model, inst.name
        );
        if config.unknown_instrument_is_error {
            return Err(IoError::Malformed(format!(
                "{msg}; if you want to convert the file anyway, use the ignoreUnknownInstrumentError flag"
            )));
        }
        warn(&msg);
    }

    msd.run.id = msd.id.clone();
    msd.run.start_time_stamp = encode_xml_datetime(rawfile.creation_time());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_raw_header() {
        let mut head = vec![0x01, 0xA1];
        for c in "Finnigan".bytes() {
            head.push(c);
            head.push(0);
        }
        assert!(has_raw_header(&head));
        assert!(!has_raw_header(&head[..10]));
        assert!(!has_raw_header(b"<?xml version"));
    }

    #[test]
    fn xml_datetime() {
        assert_eq!(encode_xml_datetime(1573133623.535), "2019-11-07T13:33:43Z");
        assert_eq!(encode_xml_datetime(0.0), "1970-01-01T00:00:00Z");
    }
}
