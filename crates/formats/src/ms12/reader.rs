// Ported from ProteoWizard pwiz/data/msdata/DefaultReaderList.cpp (Reader_MSn, Reader_MS1,
// Reader_MS2, fillInCommonMetadata) at ed8dc8a (Apache-2.0). See NOTICE.

//! `Reader_MS1` and `Reader_MS2`.

use crate::ms12::serializer::SerializerMSn;
use crate::ms12::spectrum_list::{ByteSource, SpectrumListMSn};
use crate::ms12::{MSnType, has_extension};
use crate::mzml::write::{PWIZ_VERSION, get_software_pwiz};
use rawbridge_msdata::io::{Error, Reader, ReaderConfig, Result};
use rawbridge_msdata::model::*;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;
use std::sync::Arc;

/// pwiz `Reader_MS1`. Like pwiz, this one reader identifies all six MSn extensions and
/// reports "MS1" or "MS2"; [`ReaderMS2`] never identifies anything.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderMS1;

/// pwiz `Reader_MS2`: same `read`, but `identify` always declines (pwiz: "no-op function:
/// Reader_MS1 is the only one that should do any work").
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderMS2;

/// `Reader_MSn::identify`: by extension only (`.gz` allowed).
fn identify_msn(filename: &str) -> Option<&'static str> {
    if has_extension(filename, ".ms1")
        || has_extension(filename, ".cms1")
        || has_extension(filename, ".bms1")
    {
        Some("MS1")
    } else if has_extension(filename, ".ms2")
        || has_extension(filename, ".cms2")
        || has_extension(filename, ".bms2")
    {
        Some("MS2")
    } else {
        None
    }
}

/// Opens `filename` like pwiz's `random_access_compressed_ifstream`: gzip files are
/// decompressed (into memory), others are read through a buffered file handle.
fn open_source(filename: &str) -> Result<Box<dyn ByteSource>> {
    let unable = || {
        Error::Io(std::io::Error::other(format!(
            "[Reader_MSn::read] Unable to open file {filename}"
        )))
    };
    let mut file = std::fs::File::open(filename).map_err(|_| unable())?;
    let mut magic = [0u8; 2];
    let n = file.read(&mut magic)?;
    use std::io::Seek;
    file.seek(std::io::SeekFrom::Start(0))?;
    if n == 2 && magic == [0x1f, 0x8b] {
        let mut data = Vec::new();
        flate2::read::MultiGzDecoder::new(BufReader::new(file)).read_to_end(&mut data)?;
        Ok(Box::new(Cursor::new(data)))
    } else {
        Ok(Box::new(file))
    }
}

/// `Reader_MSn::read`.
fn read_msn(filename: &str, run_index: usize) -> Result<MSData> {
    if run_index != 0 {
        return Err(Error::Unsupported(
            "[Reader_MSn::read] multiple runs not supported".into(),
        ));
    }
    let filetype = MSnType::from_filename(filename);
    let source = open_source(filename)?;
    let mut result = MSData::new();
    SerializerMSn::new(filetype).read(source, &mut result)?;
    let dp = fill_in_common_metadata(filename, &mut result);
    if let Some(sl) = result.run.spectrum_list_ptr.as_mut()
        && let Some(sl) = Arc::get_mut(sl)
        && let Some(sl) = sl.as_any_mut().downcast_mut::<SpectrumListMSn>()
    {
        sl.set_data_processing_ptr(Some(dp));
    }
    let sf = result
        .file_description
        .source_file_ptrs
        .last_mut()
        .expect("fill_in_common_metadata appends a source file");
    let sf = Arc::make_mut(sf);
    sf.set_cv(MS_scan_number_only_nativeID_format);
    // pwiz sets the MS2 format term for MS1 files too
    sf.set_cv(MS_MS2_format);
    Ok(result)
}

/// pwiz `fillInCommonMetadata` (DefaultReaderList.cpp): appends the input file as a source
/// file, resets the CV list, adds the pwiz software and fills empty ids. Returns the
/// `pwiz_Reader_conversion` data processing for the spectrum list. (ChromatogramListSimple is
/// not a ChromatogramListBase in pwiz, so the empty chromatogram list gets none.)
pub fn fill_in_common_metadata(filename: &str, msd: &mut MSData) -> DataProcessingPtr {
    let p = Path::new(filename);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = p.parent().unwrap_or(Path::new(""));
    let complete = if parent.as_os_str().is_empty() {
        std::env::current_dir().unwrap_or_default()
    } else {
        std::path::absolute(parent).unwrap_or_else(|_| parent.to_path_buf())
    };
    msd.file_description
        .source_file_ptrs
        .push(Arc::new(SourceFile::new(
            name.clone(),
            name,
            format!("file:///{}", complete.to_string_lossy()),
        )));
    msd.cvs = default_cv_list();
    let software = get_software_pwiz(&mut msd.software_ptrs, PWIZ_VERSION);

    let mut dp = DataProcessing::new("pwiz_Reader_conversion");
    let mut pm = ProcessingMethod {
        software_ptr: Some(software),
        ..Default::default()
    };
    pm.params
        .cv_params
        .push(CVParam::new(MS_Conversion_to_mzML));
    dp.processing_methods.push(pm);

    // the file-level ids can't be empty (bfs::basename: file name without its last extension)
    if msd.id.is_empty() || msd.run.id.is_empty() {
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        msd.id = stem.clone();
        msd.run.id = stem;
    }
    Arc::new(dp)
}

impl Reader for ReaderMS1 {
    fn type_name(&self) -> &'static str {
        "MS1"
    }
    fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
        identify_msn(path)
    }
    fn read(
        &self,
        path: &str,
        _head: &[u8],
        run_index: usize,
        _config: &ReaderConfig,
    ) -> Result<MSData> {
        read_msn(path, run_index)
    }
}

impl Reader for ReaderMS2 {
    fn type_name(&self) -> &'static str {
        "MS2"
    }
    fn identify(&self, _path: &str, _head: &[u8]) -> Option<&'static str> {
        None
    }
    fn read(
        &self,
        path: &str,
        _head: &[u8],
        run_index: usize,
        _config: &ReaderConfig,
    ) -> Result<MSData> {
        read_msn(path, run_index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identify_by_extension() {
        let r = ReaderMS1;
        assert_eq!(r.identify("a.ms1", b""), Some("MS1"));
        assert_eq!(r.identify("a.CMS1", b""), Some("MS1"));
        assert_eq!(r.identify("a.bms1.gz", b""), Some("MS1"));
        assert_eq!(r.identify("dir/a.ms2", b""), Some("MS2"));
        assert_eq!(r.identify("a.cms2.GZ", b""), Some("MS2"));
        assert_eq!(r.identify("a.bms2", b""), Some("MS2"));
        assert_eq!(r.identify("a.mzML", b""), None);
        assert_eq!(r.identify("a.ms2.zip", b""), None);
        assert_eq!(ReaderMS2.identify("a.ms2", b""), None);
        assert_eq!(MSnType::from_filename("x.ms2.gz"), MSnType::Ms2);
        assert_eq!(MSnType::from_filename("x.txt"), MSnType::Unknown);
    }
}
