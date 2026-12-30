// Ported from ProteoWizard pwiz/data/msdata/Reader.hpp, MSDataFile.hpp and
// pwiz/utility/misc/IterationListener.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Interfaces shared by readers, writers and the conversion driver.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `Reader`, `Reader::Config` | [`Reader`], [`ReaderConfig`] |
//! | `ReaderList` / `ExtendedReaderList` | [`ReaderList`] (registry order = pwiz identification order) |
//! | `MSDataFile::Format`, `MSDataFile::WriteConfig` | [`Format`], [`WriteConfig`] |
//! | `Serializer_*::write` | [`Writer`] |
//! | `IterationListenerRegistry` | [`Progress`] |

use crate::model::MSData;
use std::fmt;
use std::io::Write;

/// Errors from readers and writers. Messages follow pwiz's exception text where pwiz throws.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The input or a mode in it is not supported. Fail closed with the precise mode named.
    Unsupported(String),
    /// The input is malformed or inconsistent.
    Malformed(String),
    /// A pwiz `user_error`: aborts the whole msconvert run (exit code 1).
    User(String),
    /// I/O failure.
    Io(std::io::Error),
    /// Error from the data model.
    Model(crate::model::Error),
    /// Error from the binary array codec.
    Codec(crate::numcodec::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unsupported(m) | Error::Malformed(m) | Error::User(m) => f.write_str(m),
            Error::Io(e) => write!(f, "{e}"),
            Error::Model(e) => write!(f, "{e}"),
            Error::Codec(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
impl From<crate::model::Error> for Error {
    fn from(e: crate::model::Error) -> Self {
        Error::Model(e)
    }
}
impl From<crate::numcodec::Error> for Error {
    fn from(e: crate::numcodec::Error) -> Self {
        Error::Codec(e)
    }
}

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// `MSDataFile::Format`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// `--text`
    Text,
    /// `--mzML` (default)
    MzML,
    /// `--mzXML`
    MzXML,
    /// `--mgf`
    Mgf,
    /// `--ms1`
    Ms1,
    /// `--cms1`
    Cms1,
    /// `--ms2`
    Ms2,
    /// `--cms2`
    Cms2,
    /// `--mz5`
    Mz5,
    /// `--mzMLb`
    MzMLb,
    /// `--mzPeak`: a rawbridge extra (not in pwiz), experimental.
    MzPeak,
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Format::Text => "Text",
            Format::MzML => "mzML",
            Format::MzXML => "mzXML",
            Format::Mgf => "MGF",
            Format::Ms1 => "MS1",
            Format::Cms1 => "CMS1",
            Format::Ms2 => "MS2",
            Format::Cms2 => "CMS2",
            Format::Mz5 => "mz5",
            Format::MzMLb => "mzMLb",
            Format::MzPeak => "mzPeak",
        })
    }
}

/// `MSDataFile::WriteConfig`.
#[derive(Clone, Debug)]
pub struct WriteConfig {
    /// Output format.
    pub format: Format,
    /// Binary array encoding (`BinaryDataEncoder::Config`).
    pub binary_encoder: crate::numcodec::Config,
    /// Write indexed mzML/mzXML.
    pub indexed: bool,
    /// gzip the whole output file.
    pub gzipped: bool,
    /// Writer may use worker threads (affects speed only, never content or order).
    pub use_worker_threads: bool,
    /// Worker threads the writer reads spectra ahead with (1: none). Speed only; never
    /// content or order. Not a pwiz setting (`--threads` extra).
    pub worker_threads: usize,
    /// `--mzMLbCompressionLevel`
    pub mzmlb_compression_level: i32,
    /// `--mzMLbChunkSize`
    pub mzmlb_chunk_size: i32,
    /// `--continueOnError`
    pub continue_on_error: bool,
}

impl Default for WriteConfig {
    fn default() -> Self {
        WriteConfig {
            format: Format::MzML,
            binary_encoder: crate::numcodec::Config::default(),
            indexed: true,
            gzipped: false,
            use_worker_threads: true,
            worker_threads: 1,
            mzmlb_compression_level: 4,
            mzmlb_chunk_size: 1_048_576,
            continue_on_error: false,
        }
    }
}

impl fmt::Display for WriteConfig {
    /// `operator<<(ostream&, const MSDataFile::WriteConfig&)`
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.format)?;
        match self.format {
            Format::MzML | Format::MzXML => {
                write!(f, " {} indexed=\"{}\"", self.binary_encoder, self.indexed)
            }
            Format::Mz5 | Format::MzMLb => write!(f, " {}", self.binary_encoder),
            _ => Ok(()),
        }
    }
}

/// `Reader::Config` (pwiz/data/msdata/Reader.hpp). Defaults are pwiz's.
#[derive(Clone, Debug, PartialEq)]
#[allow(missing_docs)]
pub struct ReaderConfig {
    pub sim_as_spectra: bool,
    pub srm_as_spectra: bool,
    pub accept_zero_length_spectra: bool,
    pub ignore_zero_intensity_points: bool,
    pub combine_ion_mobility_spectra: bool,
    pub pass_entire_dia_pasef_frame: bool,
    pub include_isolation_arrays: bool,
    pub ignore_calibration_scans: bool,
    pub report_sonar_bins: bool,
    pub unknown_instrument_is_error: bool,
    pub adjust_unknown_time_zones_to_host_time_zone: bool,
    pub prefer_only_ms_level: i32,
    pub allow_ms_ms_without_precursor: bool,
    pub sort_and_jitter: bool,
    pub global_chromatograms_are_ms1_only: bool,
    pub dda_processing: bool,
    /// Not in pwiz: write the precursor's 1/K0 on the selected ion (Bruker TDF), for the library.
    /// msconvert writes only the CCS there, and so does `rawbridge convert`, which never sets this.
    pub selected_ion_mobility: bool,
    /// Not in pwiz: leave out the SHA-1 of the source files, which the Bruker readers otherwise take
    /// over gigabytes when opening. For the library, which does not return it; `rawbridge convert`
    /// writes it and never sets this.
    pub skip_source_file_sha1: bool,
    /// Not in pwiz: read what an mzML or mzMLb file holds and pwiz does not read, which are
    /// chromatogram arrays described in a `referenceableParamGroup` and spectra the file's index
    /// leaves out; and give the points of SCIEX ion trap and quadrupole scans the m/z the file states,
    /// which pwiz can put 0.001 too low. For the library; `rawbridge convert` never sets this.
    pub beyond_pwiz: bool,
    /// Not in pwiz: keep the negative scans of a Thermo SRM transition out of its positive
    /// chromatogram, where msconvert puts them as well as in the negative one. For the library;
    /// `rawbridge convert` never sets this.
    pub separate_srm_polarities: bool,
}

impl Default for ReaderConfig {
    fn default() -> Self {
        ReaderConfig {
            sim_as_spectra: false,
            srm_as_spectra: false,
            accept_zero_length_spectra: false,
            ignore_zero_intensity_points: false,
            combine_ion_mobility_spectra: false,
            pass_entire_dia_pasef_frame: false,
            include_isolation_arrays: true,
            ignore_calibration_scans: false,
            report_sonar_bins: false,
            unknown_instrument_is_error: false,
            adjust_unknown_time_zones_to_host_time_zone: true,
            prefer_only_ms_level: 0,
            allow_ms_ms_without_precursor: true,
            sort_and_jitter: false,
            global_chromatograms_are_ms1_only: false,
            dda_processing: false,
            selected_ion_mobility: false,
            skip_source_file_sha1: false,
            beyond_pwiz: false,
            separate_srm_polarities: false,
        }
    }
}

/// Progress reporting (`IterationListener`). Called with (index, count) per spectrum written.
/// Return `false` to cancel.
pub trait Progress {
    /// Report progress; `false` cancels.
    fn update(&mut self, index: usize, count: usize, message: &str) -> bool;
}

/// A no-op progress sink.
pub struct NoProgress;
impl Progress for NoProgress {
    fn update(&mut self, _: usize, _: usize, _: &str) -> bool {
        true
    }
}

/// `pwiz::msdata::Reader`. One implementation per input format.
pub trait Reader: Send + Sync {
    /// pwiz `getType()`, e.g. "mzML", "Thermo RAW", "Bruker TDF".
    fn type_name(&self) -> &'static str;
    /// pwiz `identify(filename, head)`: `Some(type_name)` when this reader accepts the input.
    /// `head` is the first bytes of the file (empty for directories).
    fn identify(&self, path: &str, head: &[u8]) -> Option<&'static str>;
    /// Number of runs in the input (pwiz `readIds().size()`; 1 for most formats).
    fn run_count(&self, path: &str, head: &[u8]) -> Result<usize> {
        let _ = (path, head);
        Ok(1)
    }
    /// pwiz `read(filename, head, result, runIndex, config)`. Spectrum and chromatogram lists
    /// should be lazy; the writer pulls spectra in order.
    fn read(
        &self,
        path: &str,
        head: &[u8],
        run_index: usize,
        config: &ReaderConfig,
    ) -> Result<MSData>;
    /// pwiz `readIds`.
    fn read_ids(&self, path: &str, head: &[u8]) -> Result<Vec<String>> {
        let _ = (path, head);
        Ok(Vec::new())
    }
}

/// pwiz `ReaderList`: readers in identification order. The first reader whose
/// [`Reader::identify`] accepts the input is used.
#[derive(Default)]
pub struct ReaderList {
    readers: Vec<Box<dyn Reader>>,
}

impl ReaderList {
    /// Empty list.
    pub fn new() -> Self {
        Self::default()
    }
    /// Append a reader (registry order matters).
    pub fn push(&mut self, reader: Box<dyn Reader>) {
        self.readers.push(reader);
    }
    /// The first reader that identifies the input.
    pub fn identify(&self, path: &str, head: &[u8]) -> Option<&dyn Reader> {
        self.readers
            .iter()
            .find(|r| r.identify(path, head).is_some())
            .map(|r| r.as_ref())
    }
    /// All registered readers.
    pub fn readers(&self) -> impl Iterator<Item = &dyn Reader> {
        self.readers.iter().map(|r| r.as_ref())
    }
}

/// pwiz `Serializer_*::write`. One implementation per output format.
pub trait Writer: Send + Sync {
    /// The format this writer produces.
    fn format(&self) -> Format;
    /// Write `msd` to `out`. Writers pull spectra from the (possibly filtered, lazy)
    /// spectrum list in index order.
    fn write(
        &self,
        msd: &MSData,
        out: &mut dyn Write,
        config: &WriteConfig,
        progress: &mut dyn Progress,
    ) -> Result<()>;
}

/// pwiz `read_file_header(path, n)`: the first `n` bytes of a file for identification,
/// decompressed when the file is gzip (pwiz reads through `random_access_compressed_ifstream`)
/// and padded with NUL bytes to exactly `n`. Directories give an empty head.
pub fn read_head(path: &str, n: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    let p = std::path::Path::new(path);
    if p.is_dir() {
        return Ok(Vec::new());
    }
    if !p.exists() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("[read_file_header()] Unable to open file {path} (file does not exist)"),
        )));
    }
    let mut magic = Vec::with_capacity(2);
    std::fs::File::open(p)?.take(2).read_to_end(&mut magic)?;
    let mut buf = Vec::with_capacity(n);
    let file = std::fs::File::open(p)?;
    if magic == [0x1f, 0x8b] {
        flate2::read::MultiGzDecoder::new(file)
            .take(n as u64)
            .read_to_end(&mut buf)?;
    } else {
        file.take(n as u64).read_to_end(&mut buf)?;
    }
    buf.resize(n, 0);
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_is_padded_and_gunzipped() {
        let dir = std::env::temp_dir().join(format!("msc-io-head-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("a.mzML");
        std::fs::write(&plain, b"<?xml").unwrap();
        let head = read_head(plain.to_str().unwrap(), 512).unwrap();
        assert_eq!(head.len(), 512);
        assert_eq!(&head[..5], b"<?xml");
        assert!(head[5..].iter().all(|&b| b == 0));

        let gz = dir.join("a.mzML.gz");
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(b"<?xml version").unwrap();
        std::fs::write(&gz, enc.finish().unwrap()).unwrap();
        let head = read_head(gz.to_str().unwrap(), 512).unwrap();
        assert_eq!(&head[..13], b"<?xml version");
        assert_eq!(head.len(), 512);

        assert!(read_head(dir.join("missing").to_str().unwrap(), 512).is_err());
        assert!(read_head(dir.to_str().unwrap(), 512).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Ported from pwiz/data/msdata/ReaderTest.cpp (testAccept, testRead) at ed8dc8a. testGet
    // (`ReaderList::get<T>`, a downcast to a concrete reader) has no counterpart: nothing in the
    // converter needs it.
    struct NamedReader {
        name: &'static str,
        done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl Reader for NamedReader {
        fn type_name(&self) -> &'static str {
            self.name
        }
        fn identify(&self, path: &str, _head: &[u8]) -> Option<&'static str> {
            (path == self.name).then_some(self.name)
        }
        fn read(&self, _: &str, _: &[u8], _: usize, _: &ReaderConfig) -> Result<MSData> {
            self.done.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(MSData::new())
        }
    }

    #[test]
    fn reader_list_accept_and_read() {
        use std::sync::atomic::Ordering::SeqCst;
        let done: [std::sync::Arc<std::sync::atomic::AtomicBool>; 2] = Default::default();
        let mut readers = ReaderList::new();
        for (name, done) in ["1", "2"].into_iter().zip(&done) {
            readers.push(Box::new(NamedReader {
                name,
                done: done.clone(),
            }));
        }
        assert_eq!(readers.readers().count(), 2);
        assert!(readers.identify("1", b"head").is_some());
        assert!(readers.identify("2", b"head").is_some());
        assert!(readers.identify("3", b"head").is_none());

        let read = |path: &str| {
            let reader = readers.identify(path, b"head").unwrap();
            reader
                .read(path, b"head", 0, &ReaderConfig::default())
                .unwrap();
        };
        assert!(!done[0].load(SeqCst));
        read("1");
        assert!(done[0].load(SeqCst));
        done[0].store(false, SeqCst);
        assert!(!done[1].load(SeqCst));
        read("2");
        assert!(!done[0].load(SeqCst));
        assert!(done[1].load(SeqCst));
    }
}
