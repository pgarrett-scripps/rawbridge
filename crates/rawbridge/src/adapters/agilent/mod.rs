// Ported from ProteoWizard pwiz/data/vendor_readers/Agilent/Reader_Agilent.cpp and
// Reader_Agilent.hpp (identify, read, fillInMetadata, initializeInstrumentConfigurationPtrs) at
// ed8dc8a (Apache-2.0). See NOTICE.

//! Agilent MassHunter `.d` reader (owner: S4-agilent).
//!
//! A port of pwiz `Reader_Agilent`, `SpectrumList_Agilent` and `ChromatogramList_Agilent` at
//! ed8dc8a onto the open decoder sage-plus-agilent, a fork of openreadout-agilent-ms (MIT OR Apache-2.0). pwiz answers
//! the vendor-API calls with Agilent's MassHunter Data Access library; [`data`] reconstructs those
//! answers from the decoder and from black-box study of msconvert output, and fails closed on
//! everything the oracle fixtures do not verify (docs/differences/reader-agilent.md). The
//! vendor-centroiding entry point is [`SpectrumListAgilent::spectrum_centroided`].

mod chromatogram_list;
mod data;
mod detail;
mod spectrum_list;

pub use chromatogram_list::ChromatogramListAgilent;
pub use spectrum_list::SpectrumListAgilent;

use data::{MassHunterData, find_ci};
use detail::*;
use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// pwiz `Reader_Agilent`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderAgilent;

/// `Reader_Agilent::identify` for a directory: `AcqData` holding `mspeak.bin` or `msprofile.bin`
/// (names matched case-insensitively, as on the Windows file system pwiz runs on).
fn is_agilent_dir(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let Some(acq) = find_ci(path, "AcqData").filter(|p| p.is_dir()) else {
        return false;
    };
    find_ci(&acq, "mspeak.bin").is_some() || find_ci(&acq, "msprofile.bin").is_some()
}

impl Reader for ReaderAgilent {
    fn type_name(&self) -> &'static str {
        "Agilent MassHunter"
    }

    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        if Path::new(path).is_dir() {
            if is_agilent_dir(Path::new(path)) {
                return Some(self.type_name());
            }
        } else {
            let lower = path.to_lowercase();
            // pwiz matches through bfs::path, which accepts either separator on Windows.
            #[cfg(windows)]
            let lower = lower.replace('\\', "/");
            if lower.contains(".d/acqdata/mspeak.bin") || lower.contains(".d/acqdata/msprofile.bin")
            {
                return Some(self.type_name());
            }
        }
        None
    }

    fn read(
        &self,
        path: &str,
        _head: &[u8],
        run_index: usize,
        config: &ReaderConfig,
    ) -> Result<MSData> {
        if run_index != 0 {
            return Err(Error::Malformed(
                "[Reader_Agilent::read] multiple runs not supported".into(),
            ));
        }
        let rawpath = PathBuf::from(path);
        if !rawpath.is_dir() {
            // pwiz's fillInMetadata iterates "<path>/AcqData", which fails for a file path
            return Err(Error::Unsupported(format!(
                "[Reader_Agilent::read] {path} is not a .d directory; pass the .d directory"
            )));
        }
        let data = Arc::new(MassHunterData::open(&rawpath)?);
        if data.ims.is_some()
            && (config.accept_zero_length_spectra || config.ignore_zero_intensity_points)
        {
            // MIDAC's empty drift bins and zero-free frame data are unverified
            return Err(Error::Unsupported(
                "[Reader_Agilent] acceptZeroLengthSpectra and ignoreZeroIntensityPoints on ion-mobility data are not verified".into(),
            ));
        }
        let sl = SpectrumListAgilent::new(data.clone(), config.clone())?;
        let cl = ChromatogramListAgilent::new(data.clone(), config.clone());
        fill_in_metadata(&rawpath, &data, sl, cl)
    }
}

/// NTFS directory order: ordinal comparison of the upper-cased names.
fn windows_name_order(a: &str, b: &str) -> Ordering {
    let up = |s: &str| -> Vec<char> { s.chars().flat_map(char::to_uppercase).collect() };
    up(a).cmp(&up(b))
}

fn fill_in_metadata(
    rawpath: &Path,
    data: &MassHunterData,
    mut sl: SpectrumListAgilent,
    mut cl: ChromatogramListAgilent,
) -> Result<MSData> {
    let mut msd = MSData::new();
    msd.cvs = default_cv_list();

    let scan_types = data.scan_types;
    let fc = &mut msd.file_description.file_content;
    if scan_types & MSScanType::Scan.bit() != 0 {
        fc.set_cv(MS_MS1_spectrum);
    }
    if scan_types & MSScanType::ProductIon.bit() != 0 {
        fc.set_cv(MS_MSn_spectrum);
    }
    if scan_types & MSScanType::NeutralLoss.bit() != 0 {
        fc.set_cv(MS_constant_neutral_loss_spectrum);
    }
    // other scan types are not enumerated
    if !fc.empty() {
        // determine which spectrum representations are available
        match data.spectra_format {
            MSStorageMode::Mixed => {
                fc.set_cv(MS_centroid_spectrum);
                fc.set_cv(MS_profile_spectrum);
            }
            MSStorageMode::ProfileSpectrum => fc.set_cv(MS_profile_spectrum),
            MSStorageMode::PeakDetectedSpectrum => fc.set_cv(MS_centroid_spectrum),
            MSStorageMode::Unspecified => {}
        }
    }
    fc.set_cv(MS_TIC_chromatogram);
    if scan_types & MSScanType::SelectedIon.bit() != 0 {
        fc.set_cv(MS_SIM_chromatogram);
    }
    if scan_types & MSScanType::MultipleReaction.bit() != 0 {
        fc.set_cv(MS_SRM_chromatogram);
    }

    // iterate over all files in AcqData
    let acq = find_ci(rawpath, "AcqData").unwrap_or_else(|| rawpath.join("AcqData"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&acq)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| !p.is_dir())
        .collect();
    files.sort_by(|a, b| {
        windows_name_order(
            &a.file_name().unwrap_or_default().to_string_lossy(),
            &b.file_name().unwrap_or_default().to_string_lossy(),
        )
    });
    let abs = std::path::absolute(&acq).unwrap_or_else(|_| acq.clone());
    let location = format!("file://{}", abs.display());
    for f in files {
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // skip non-native files that might be cluttering up the directory
        let ext = f
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        if matches!(
            ext.as_str(),
            ".mzxml" | ".mzdata" | ".mgf" | ".ms2" | ".txt"
        ) {
            continue;
        }
        let mut sf = SourceFile::new(name.clone(), name, location.clone());
        sf.set_cv(MS_Agilent_MassHunter_nativeID_format);
        sf.set_cv(MS_Agilent_MassHunter_format);
        let sf = Arc::new(sf);
        msd.file_description.source_file_ptrs.push(sf.clone());
        if ext == ".bin" {
            msd.run.default_source_file_ptr = Some(sf);
        }
    }

    // bfs::basename: the leaf without its extension
    let trimmed = rawpath
        .to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_string();
    msd.id = Path::new(&trimmed)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut mass_hunter = Software::new("MassHunter");
    mass_hunter.set_cv(MS_MassHunter_Data_Acquisition);
    // MassHunterData::getVersion(): "8.0" on every oracle fixture (2006 triple-quadrupole and 2007
    // TOF acquisitions alike), i.e. the data-access library's version, not the acquisition's
    // (ion-mobility data: Contents.xml AcqSoftwareVersion, as MIDAC reports it)
    mass_hunter.version = data.software_version.clone();
    let mass_hunter = Arc::new(mass_hunter);
    msd.software_ptrs.push(mass_hunter.clone());

    let mut pwiz = Software::new("pwiz");
    pwiz.set_cv(MS_pwiz);
    pwiz.version = "3.0.26121".into();
    let pwiz = Arc::new(pwiz);
    msd.software_ptrs.push(pwiz.clone());

    let mut dp = DataProcessing::new("pwiz_Reader_Agilent_conversion");
    let mut pm = ProcessingMethod {
        software_ptr: Some(pwiz),
        ..Default::default()
    };
    pm.set_cv(MS_Conversion_to_mzML);
    dp.processing_methods.push(pm);
    let dp = Arc::new(dp);
    sl.set_data_processing_ptr(dp.clone());
    cl.set_data_processing_ptr(dp);

    initialize_instrument_configuration_ptrs(&mut msd, data, mass_hunter)?;
    let default_ic = msd.instrument_configuration_ptrs.first().cloned();
    msd.run.default_instrument_configuration_ptr = default_ic.clone();
    sl.set_default_instrument_configuration(default_ic);

    msd.run.id = msd.id.clone();
    // All but the oldest Agilent formats state their time zones: zone-less times are written with
    // "Z", zoned ones converted to UTC (MassHunterData::open)
    msd.run.start_time_stamp = data.acquisition_time.clone();
    msd.run.spectrum_list_ptr = Some(Arc::new(sl));
    msd.run.chromatogram_list_ptr = Some(Arc::new(cl));
    Ok(msd)
}

/// pwiz `initializeInstrumentConfigurationPtrs`.
fn initialize_instrument_configuration_ptrs(
    msd: &mut MSData,
    data: &MassHunterData,
    instrument_software: SoftwarePtr,
) -> Result<()> {
    let device_type = data.device_type;
    let cvid_model = translate_as_instrument_model(device_type);

    // set common instrument parameters
    let mut common = ParamGroup::new("CommonInstrumentParams");
    if cvid_model == MS_Agilent_instrument_model {
        common.user_params.push(UserParam::new(
            "instrument model",
            data.device_name.clone(),
            "",
            CVID_Unknown,
        ));
    }
    common.set_cv(cvid_model);
    if let Some(name) = &data.sample_name {
        let mut sample = Sample::new(name.clone(), "");
        sample.set_value(MS_sample_name, name.clone());
        msd.sample_ptrs.push(Arc::new(sample));
    }
    if !data.serial_number.is_empty() {
        common.set_value(MS_instrument_serial_number, data.serial_number.clone());
    }
    let common = Arc::new(common);
    msd.param_group_ptrs.push(common.clone());

    // create instrument configuration templates based on the instrument model
    let mut configurations =
        create_instrument_configurations(device_type, &data.ion_modes).map_err(Error::Model)?;
    if configurations.is_empty() {
        // provide at least one configuration
        configurations.push(InstrumentConfiguration::default());
    }
    for (i, mut ic) in configurations.into_iter().enumerate() {
        ic.id = format!("IC{}", i + 1);
        ic.params.param_group_ptrs.push(common.clone());
        ic.software_ptr = Some(instrument_software.clone());
        msd.instrument_configuration_ptrs.push(Arc::new(ic));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntfs_order() {
        let mut v = vec![
            "MSScan.bin",
            "acqmethod.xml",
            "DAD1.cd",
            "Contents.xml",
            "MSPeriodicActuals.bin",
            "MSPeak.bin",
            "MSMassCal.bin",
        ];
        v.sort_by(|a, b| windows_name_order(a, b));
        assert_eq!(
            v,
            [
                "acqmethod.xml",
                "Contents.xml",
                "DAD1.cd",
                "MSMassCal.bin",
                "MSPeak.bin",
                "MSPeriodicActuals.bin",
                "MSScan.bin"
            ]
        );
    }

    #[test]
    fn identifies_acqdata_directories() {
        let dir = std::env::temp_dir().join(format!("msc-agilent-id-{}", std::process::id()));
        let d = dir.join("x.d");
        std::fs::create_dir_all(d.join("AcqData")).unwrap();
        assert_eq!(ReaderAgilent.identify(d.to_str().unwrap(), &[]), None);
        std::fs::write(d.join("AcqData").join("MSPeak.bin"), b"").unwrap();
        assert_eq!(
            ReaderAgilent.identify(d.to_str().unwrap(), &[]),
            Some("Agilent MassHunter")
        );
        let f = d.join("AcqData").join("MSPeak.bin");
        assert_eq!(
            ReaderAgilent.identify(f.to_str().unwrap(), &[]),
            Some("Agilent MassHunter")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
