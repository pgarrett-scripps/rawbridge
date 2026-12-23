// Ported from ProteoWizard pwiz/data/vendor_readers/Mobilion/Reader_Mobilion.cpp and
// Reader_Mobilion_Detail.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Mobilion `.mbi` reader: ion mobility (SLIM) TOF data in HDF5.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `Reader_Mobilion` | [`ReaderMobilion`] |
//! | `SpectrumList_Mobilion` | [`SpectrumListMobilion`] |
//! | `ChromatogramList_Mobilion` | [`ChromatogramListMobilion`] |
//! | Mobilion's MBI SDK (not ported) | [`data::MbiFile`] |
//!
//! What was verified, and what is refused, is in `docs/differences/reader-mobilion.md`.

pub mod chromatogram_list;
pub mod data;
pub mod spectrum_list;

pub use chromatogram_list::ChromatogramListMobilion;
pub use spectrum_list::SpectrumListMobilion;

use data::MbiFile;
use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::warn;
use std::path::Path;
use std::sync::Arc;

/// pwiz `Reader_Mobilion::getType()`.
pub const TYPE_NAME: &str = "Mobilion MBI";

const HDF5_SIGNATURE: [u8; 8] = [0x89, b'H', b'D', b'F', b'\r', b'\n', 0x1A, b'\n'];

/// Printed once per file whose frames have a non-zero `residual_terms` and no
/// `mz_residual_terms`.
pub const RESIDUAL_WARNING: &str = "[Reader_Mobilion] Warning: the residual m/z correction stored in this file (residual_terms) is not applied, as in msconvert; m/z can be more than 100 ppm off (up to 137 ppm in the one public file with it)";

/// pwiz `Reader_Mobilion`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderMobilion;

impl Reader for ReaderMobilion {
    fn type_name(&self) -> &'static str {
        TYPE_NAME
    }

    fn identify(&self, path: &str, head: &[u8]) -> Option<&'static str> {
        let mbi = Path::new(path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mbi"));
        (mbi && head.starts_with(&HDF5_SIGNATURE)).then_some(TYPE_NAME)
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
                "[Reader_Mobilion::read] multiple runs not supported".into(),
            ));
        }
        let path = Path::new(path);
        read_file(path, Arc::new(MbiFile::open(path)?), config)
    }
}

/// pwiz `Reader_Mobilion::read` and `fillInMetadata`.
fn read_file(path: &Path, file: Arc<MbiFile>, config: &ReaderConfig) -> Result<MSData> {
    if file.frames().iter().any(data::Frame::residual_not_applied) {
        warn(RESIDUAL_WARNING);
    }
    let mut msd = MSData::new();
    msd.cvs = default_cv_list();

    let content = &mut msd.file_description.file_content;
    if file.frames().iter().any(|f| f.ms_level() == 1) {
        content.set_cv(MS_MS1_spectrum);
    }
    if file.frames().iter().any(|f| f.ms_level() == 2) {
        content.set_cv(MS_MSn_spectrum);
    }
    content.set_cv(MS_profile_spectrum);
    content.set_cv(MS_TIC_chromatogram);

    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let name = |part: Option<&std::ffi::OsStr>| {
        part.map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let file_name = name(path.file_name());
    let mut source = SourceFile::new(
        file_name.clone(),
        file_name,
        format!(
            "file://{}",
            absolute.parent().unwrap_or(Path::new("")).display()
        ),
    );
    source.set_cv(MS_Mobilion_MBI_nativeID_format);
    source.set_cv(MS_Mobilion_MBI_format);
    msd.file_description.source_file_ptrs.push(Arc::new(source));
    msd.id = name(path.file_stem());
    msd.run.id = msd.id.clone();

    let mut acquisition = Software::new("MOBILion");
    acquisition.set_cv(MS_acquisition_software);
    acquisition.version = file.software_version.clone();
    msd.software_ptrs.push(Arc::new(acquisition));

    let mut pwiz = Software::new("pwiz_Reader_Mobilion");
    pwiz.set_cv(MS_pwiz);
    pwiz.version = "3.0.26121".into();
    let pwiz = Arc::new(pwiz);
    msd.software_ptrs.push(pwiz.clone());

    let mut dp = DataProcessing::new("pwiz_Reader_Mobilion_conversion");
    let mut method = ProcessingMethod {
        software_ptr: Some(pwiz),
        ..Default::default()
    };
    method.set_cv(MS_Conversion_to_mzML);
    dp.processing_methods.push(method);
    let dp = Arc::new(dp);

    let mut ic = InstrumentConfiguration::new("IC");
    ic.set_cv(MS_Agilent_instrument_model);
    ic.user_params.push(UserParam::new(
        "instrument model",
        file.instrument_model.as_str(),
        "",
        CVID_Unknown,
    ));
    for (order, term) in (1..).zip([
        MS_electrospray_ionization,
        MS_quadrupole,
        MS_quadrupole,
        MS_time_of_flight,
        MS_multichannel_plate,
    ]) {
        ic.component_list
            .push(Component::from_cvid(term, order).map_err(Error::Model)?);
    }
    let ic = Arc::new(ic);
    msd.instrument_configuration_ptrs.push(ic.clone());
    msd.run.default_instrument_configuration_ptr = Some(ic.clone());
    msd.run.start_time_stamp = file.start_time_stamp.clone();

    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListMobilion::new(
        file.clone(),
        config,
        Some(ic),
        dp.clone(),
    )?));
    msd.run.chromatogram_list_ptr = Some(Arc::new(ChromatogramListMobilion::new(file, dp)));
    Ok(msd)
}
