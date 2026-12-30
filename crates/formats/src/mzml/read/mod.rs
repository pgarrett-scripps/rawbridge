// Ported from ProteoWizard pwiz/data/msdata/Serializer_mzML.cpp (read), IO.cpp (read handlers),
// SpectrumList_mzML.cpp, ChromatogramList_mzML.cpp, Index_mzML.cpp and DefaultReaderList.cpp
// (Reader_mzML, fillInCommonMetadata) at ed8dc8a (Apache-2.0). See NOTICE.

//! mzML reader.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `Reader_mzML` (identify, read) | [`ReaderMzML`] (`rawbridge_msdata::io::Reader`, type `"mzML"`) |
//! | `Serializer_mzML::read` | [`read_mzml`] |
//! | `fillInCommonMetadata` | [`fill_in_common_metadata`] |
//! | `SpectrumList_mzML`, `ChromatogramList_mzML` | [`SpectrumListMzML`], [`ChromatogramListMzML`] |
//! | `Index_mzML` | private `index` module |
//! | `IO::read` handlers | private `handlers` module |
//! | `SAXParser`, `xml_root_element` | private `sax` module, [`xml_root_element`] |
//!
//! The header (everything before `<spectrumList>`) is parsed eagerly and its
//! references resolved; spectra and chromatograms are parsed on demand from the
//! offsets in `<indexList>`, or from a scan of the file when there is no usable
//! index. gzip input is decompressed once to an anonymous temporary file (see
//! [`source`](self) docs in `source.rs`).

mod handlers;
mod index;
mod lists;
pub(crate) mod sax;
pub(crate) mod source;

pub use lists::{ChromatogramListMzML, SpectrumListMzML};
pub use sax::xml_root_element;

use crate::mzml::write::{PWIZ_VERSION, get_software_pwiz};
use handlers::{HIndexedMzML, HMSData};
use index::Index;
use lists::Shared;
use rawbridge_msdata::io::{Error as IoError, Reader, ReaderConfig, Result as IoResult};
use rawbridge_msdata::model::cv::MS_Conversion_to_mzML;
use rawbridge_msdata::model::*;
use sax::parse;
use source::{GZIP_MAGIC, Source, decompressed_head};
use std::path::Path;
use std::sync::Arc;

/// Maps the model's runtime errors (pwiz `runtime_error`) to malformed-input errors.
pub(crate) fn io_error(e: Error) -> IoError {
    match e {
        Error::Runtime(m) => IoError::Malformed(m),
        other => IoError::Model(other),
    }
}

/// pwiz `Reader_mzML::type`: `Some(true)` for `<indexedmzML>`, `Some(false)` for `<mzML>`.
fn mzml_type(head: &[u8]) -> Option<bool> {
    match xml_root_element(head)?.as_str() {
        "indexedmzML" => Some(true),
        "mzML" => Some(false),
        _ => None,
    }
}

/// pwiz `Reader_mzML`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReaderMzML;

impl Reader for ReaderMzML {
    fn type_name(&self) -> &'static str {
        "mzML"
    }

    /// By content: the root element of the first 512 bytes is `indexedmzML` or
    /// `mzML`. A gzip head is decompressed first (pwiz reads heads through
    /// `random_access_compressed_ifstream`).
    fn identify(&self, path: &str, head: &[u8]) -> Option<&'static str> {
        let decompressed;
        let head = if head.starts_with(&GZIP_MAGIC) {
            decompressed = decompressed_head(Path::new(path), 512)
                .or_else(|| gunzip_prefix(head))
                .unwrap_or_default();
            &decompressed[..]
        } else {
            head
        };
        mzml_type(head).map(|_| "mzML")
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
        open(Path::new(path), true, config.beyond_pwiz).map_err(io_error)
    }

    fn read_ids(&self, _path: &str, _head: &[u8]) -> IoResult<Vec<String>> {
        Ok(Vec::new())
    }
}

/// Decompresses as much of an in-memory gzip prefix as possible.
fn gunzip_prefix(head: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut d = flate2::read::MultiGzDecoder::new(head);
    let mut out = Vec::new();
    let mut buf = [0u8; 512];
    while out.len() < 512 {
        match d.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    Some(out)
}

/// pwiz `Serializer_mzML::read`: header, index and lazy lists, without
/// [`fill_in_common_metadata`]. Accepts gzip-compressed input.
pub fn read_mzml(path: &Path) -> IoResult<MSData> {
    open(path, false, false).map_err(io_error)
}

/// `beyond_pwiz`: see [`ReaderConfig::beyond_pwiz`].
pub(crate) fn open(path: &Path, common_metadata: bool, beyond_pwiz: bool) -> Result<MSData> {
    let source = Source::open(path)?;
    let mut head = vec![0u8; 512.min(source.len() as usize)];
    source.read_at(0, &mut head)?;
    let indexed = mzml_type(&head)
        .ok_or_else(|| Error::runtime("[MSDataFile::Reader_mzML] This isn't happening."))?;

    let mut msd = MSData::new();
    let mut stated_spectra = None;
    {
        let mut x = source.xml_at(0);
        if indexed {
            parse(&mut x, &mut HIndexedMzML)?;
        }
        parse(
            &mut x,
            &mut HMSData {
                msd: &mut msd,
                version: 0,
                stated_spectra: &mut stated_spectra,
            },
        )?;
    }
    resolve_msdata(&mut msd)?;

    let version = if msd.version().starts_with("1.0") {
        1
    } else {
        0
    };
    let mut index = Index::read_or_build(&source, version)?;
    if let Some(stated) = stated_spectra
        && index.from_index_list
        && index.spectra.len() != stated
    {
        if beyond_pwiz {
            index = Index::scan(&source, version)?;
        } else {
            // written as msconvert does, from the index alone
            rawbridge_msdata::warning::warn(&format!(
                "[Reader_mzML::read] The index of the file lists {} spectra, and the file states {stated}; only those in the index are read.",
                index.spectra.len()
            ));
        }
    }
    let shared = Arc::new(Shared::new(
        source,
        version,
        msd.referents(),
        index,
        beyond_pwiz,
    ));
    let dp = if common_metadata {
        Some(fill_in_common_metadata(&path.to_string_lossy(), &mut msd))
    } else {
        None
    };
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListMzML::new(shared.clone(), dp.clone())));
    msd.run.chromatogram_list_ptr = Some(Arc::new(ChromatogramListMzML::new(shared, dp)));
    Ok(msd)
}

/// pwiz `fillInCommonMetadata` (DefaultReaderList.cpp): appends the input file as a
/// source file, resets the CV list, adds the pwiz software and fills empty ids.
/// Returns the `pwiz_Reader_conversion` data processing, which pwiz hands to the
/// spectrum and chromatogram lists (`setDataProcessingPtr`); readers attach it
/// when building their lists.
///
/// The source file location is `"file:///"` + the parent directory made absolute
/// without normalisation, as pwiz's POSIX build writes it (the Windows oracle writes
/// `file:///C:\...`); for a bare file name the working directory is used.
pub fn fill_in_common_metadata(filename: &str, msd: &mut MSData) -> DataProcessingPtr {
    let p = Path::new(filename);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // BFS_COMPLETE: an absolute parent as is, else cwd joined with it, without
    // normalisation ("./a.mzML" gives "<cwd>/."). For a bare file name pwiz's POSIX
    // build writes "file:///"; the clone writes the working directory instead.
    let parent = p.parent().unwrap_or(Path::new(""));
    let cwd = std::env::current_dir().unwrap_or_default();
    let complete = if parent.is_absolute() {
        parent.to_path_buf()
    } else if parent.as_os_str().is_empty() {
        cwd
    } else {
        cwd.join(parent)
    };
    let source_file = SourceFile::new(
        name.clone(),
        name,
        format!("file:///{}", complete.to_string_lossy()),
    );
    msd.file_description
        .source_file_ptrs
        .push(Arc::new(source_file));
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
