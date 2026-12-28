// Ported from ProteoWizard pwiz/data/vendor_readers/UIMF/Reader_UIMF.cpp and Reader_UIMF.hpp at
// ed8dc8a (Apache-2.0). See NOTICE.

//! UIMF reader: the SQLite-based ion mobility TOF format of Pacific Northwest National Laboratory.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `Reader_UIMF` | [`ReaderUimf`] |
//! | `SpectrumList_UIMF` | [`SpectrumListUimf`] |
//! | `ChromatogramList_UIMF` | [`ChromatogramListUimf`] |
//! | vendor_api `UIMFReader` | [`data::UimfFile`] |
//!
//! The SQLite file is read by rawbridge-bruker's reader (no SQL engine). What was verified, and
//! what is refused, is in `docs/differences/reader-uimf.md`.

pub mod chromatogram_list;
pub(crate) mod combined;
pub mod data;
pub mod spectrum_list;

pub use chromatogram_list::ChromatogramListUimf;
pub use spectrum_list::SpectrumListUimf;

use data::{FrameType, UimfFile};
use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::warn;
use std::path::Path;
use std::sync::Arc;

/// pwiz `Reader_UIMF::getType()`.
pub const TYPE_NAME: &str = "UIMF";

/// pwiz `Reader_UIMF`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderUimf;

impl Reader for ReaderUimf {
    fn type_name(&self) -> &'static str {
        TYPE_NAME
    }

    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        let path = Path::new(path);
        let uimf = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("uimf"));
        (uimf && path.is_file()).then_some(TYPE_NAME)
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
                "[Reader_UIMF::read] multiple runs not supported".into(),
            ));
        }
        if config.ignore_zero_intensity_points {
            return Err(Error::Unsupported(
                "[Reader_UIMF] ignoreZeroIntensityPoints is unverified for UIMF".into(),
            ));
        }
        let path = Path::new(path);
        let file = UimfFile::open(path)?;
        if let Some(warning) = file.drift_time_warning() {
            warn(&warning);
        }
        read_file(path, Arc::new(file))
    }
}

/// pwiz `Reader_UIMF::read` and `fillInMetadata`.
fn read_file(path: &Path, file: Arc<UimfFile>) -> Result<MSData> {
    let mut msd = MSData::new();
    msd.cvs = default_cv_list();

    let content = &mut msd.file_description.file_content;
    if file.has_frame_type(FrameType::Ms1) {
        content.set_cv(MS_MS1_spectrum);
    }
    if file.has_frame_type(FrameType::Calibration) {
        content.set_cv(MS_calibration_spectrum);
    }
    if file.has_frame_type(FrameType::Prescan) {
        content.set_cv(MS_MS1_spectrum);
    }
    if file.has_frame_type(FrameType::Ms2) {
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
    source.set_cv(MS_UIMF_nativeID_format);
    source.set_cv(MS_UIMF_format);
    msd.file_description.source_file_ptrs.push(Arc::new(source));
    msd.id = name(path.file_stem());

    let mut pwiz = Software::new("pwiz");
    pwiz.set_cv(MS_pwiz);
    pwiz.version = "3.0.26121".into();
    let pwiz = Arc::new(pwiz);
    msd.software_ptrs.push(pwiz.clone());

    let mut dp = DataProcessing::new("pwiz_Reader_UIMF_conversion");
    let mut method = ProcessingMethod {
        software_ptr: Some(pwiz),
        ..Default::default()
    };
    method.set_cv(MS_Conversion_to_mzML);
    dp.processing_methods.push(method);
    let dp = Arc::new(dp);

    let mut ic = InstrumentConfiguration::new("IC");
    ic.set_cv(MS_instrument_model);
    let ic = Arc::new(ic);
    msd.instrument_configuration_ptrs.push(ic.clone());
    msd.run.default_instrument_configuration_ptr = Some(ic.clone());
    msd.run.id = msd.id.clone();
    msd.run.start_time_stamp = file.start_time_stamp.clone();

    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListUimf::new(
        file.clone(),
        Some(ic),
        dp.clone(),
    )?));
    msd.run.chromatogram_list_ptr = Some(Arc::new(ChromatogramListUimf::new(file, dp)));
    Ok(msd)
}
