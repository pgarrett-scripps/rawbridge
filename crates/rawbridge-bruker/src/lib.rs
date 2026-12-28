//! Pure-Rust Bruker readers for rawbridge, one cargo feature per file family (both on by default):
//!
//! - `tdf`: timsTOF TDF frames and TSF spectra, and ProteoScape miniTDF spectra with the
//!   `minitdf` feature: the [`tdf`] module (formerly the rawbridge-bruker-tdf crate, before that
//!   sage-plus-tdf).
//! - `baf`: BAF acquisitions: the [`baf`] module (formerly the rawbridge-bruker-baf crate, before
//!   that sage-plus-baf).
//!
//! Each module keeps its old crate root's API: `rawbridge_bruker_tdf::X` is
//! `rawbridge_bruker::tdf::X` and `rawbridge_bruker_baf::X` is `rawbridge_bruker::baf::X`.
//!
//! [`detect`] names what a `.d` directory holds, from the `analysis.tdf`, `analysis.tsf` or
//! `analysis.baf` inside it, and [`open`] opens the matching reader.
//!
//! ```no_run
//! # #[cfg(all(feature = "tdf", feature = "baf"))]
//! # fn main() -> Result<(), rawbridge_bruker::Error> {
//! let reader = rawbridge_bruker::open("run.d")?;
//! println!("{:?}: {} reads", reader.info().instrument_model, reader.len());
//! if let rawbridge_bruker::Reader::Tdf(tdf) = &reader {
//!     println!("{} ddaPASEF precursors", tdf.precursors()?.len());
//! }
//! # Ok(())
//! # }
//! # #[cfg(not(all(feature = "tdf", feature = "baf")))]
//! # fn main() {}
//! ```

#[cfg(feature = "baf")]
pub mod baf;
#[cfg(feature = "tdf")]
pub mod tdf;

use std::fmt;
use std::path::{Path, PathBuf};

/// A Bruker acquisition format, as [`detect`] finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Format {
    /// timsTOF TDF: `analysis.tdf` and `analysis.tdf_bin`. Read with the `tdf` feature.
    Tdf,
    /// timsTOF TSF: `analysis.tsf` and `analysis.tsf_bin`. Read with the `tdf` feature.
    Tsf,
    /// BAF: `analysis.baf`. Read with the `baf` feature.
    Baf,
}

impl Format {
    /// Every format, in the order [`detect`] looks for them.
    pub const ALL: [Format; 3] = [Format::Tdf, Format::Tsf, Format::Baf];

    /// The file inside a `.d` directory that marks this format.
    pub fn file_name(self) -> &'static str {
        match self {
            Format::Tdf => "analysis.tdf",
            Format::Tsf => "analysis.tsf",
            Format::Baf => "analysis.baf",
        }
    }

    /// The cargo feature that reads this format.
    pub fn feature(self) -> &'static str {
        match self {
            Format::Tdf | Format::Tsf => "tdf",
            Format::Baf => "baf",
        }
    }

    /// Whether this build reads this format.
    pub fn is_enabled(self) -> bool {
        match self {
            Format::Tdf | Format::Tsf => cfg!(feature = "tdf"),
            Format::Baf => cfg!(feature = "baf"),
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Format::Tdf => "Bruker TDF",
            Format::Tsf => "Bruker TSF",
            Format::Baf => "Bruker BAF",
        })
    }
}

/// Why [`detect`] or [`open`] failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The path does not exist.
    NotFound(PathBuf),
    /// The path is neither a `.d` directory holding `analysis.tdf`, `analysis.tsf` or
    /// `analysis.baf`, nor one of those files.
    NotBruker(PathBuf),
    /// The acquisition is in a format whose cargo feature this build leaves out.
    FeatureDisabled {
        /// The `.d` directory.
        path: PathBuf,
        /// What it holds.
        format: Format,
    },
    /// The TDF/TSF reader refused the acquisition.
    #[cfg(feature = "tdf")]
    Tdf(tdf::Error),
    /// The BAF reader refused the acquisition.
    #[cfg(feature = "baf")]
    Baf(baf::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound(path) => write!(f, "{}: no such file or directory", path.display()),
            Error::NotBruker(path) => write!(
                f,
                "{}: not a Bruker .d acquisition (no analysis.tdf, analysis.tsf or analysis.baf)",
                path.display()
            ),
            Error::FeatureDisabled { path, format } => write!(
                f,
                "{}: {format} acquisition, but rawbridge-bruker was built without feature `{}`",
                path.display(),
                format.feature()
            ),
            #[cfg(feature = "tdf")]
            Error::Tdf(e) => e.fmt(f),
            #[cfg(feature = "baf")]
            Error::Baf(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            #[cfg(feature = "tdf")]
            Error::Tdf(e) => Some(e),
            #[cfg(feature = "baf")]
            Error::Baf(e) => Some(e),
            _ => None,
        }
    }
}

#[cfg(feature = "tdf")]
impl From<tdf::Error> for Error {
    fn from(e: tdf::Error) -> Self {
        Error::Tdf(e)
    }
}

#[cfg(feature = "baf")]
impl From<baf::Error> for Error {
    fn from(e: baf::Error) -> Self {
        Error::Baf(e)
    }
}

/// The `.d` directory `path` names (the directory itself, or one of the marker files inside it)
/// and the format it holds: [`Format::Tdf`] if it has `analysis.tdf`, else [`Format::Tsf`] for
/// `analysis.tsf`, else [`Format::Baf`] for `analysis.baf`. Only the file names are checked;
/// the reader checks the contents. Works whatever features are on.
pub fn locate(path: impl AsRef<Path>) -> Result<(PathBuf, Format), Error> {
    let path = path.as_ref();
    if !path.exists() {
        return Err(Error::NotFound(path.to_path_buf()));
    }
    if path.is_file() {
        let name = path.file_name().and_then(|n| n.to_str());
        let format = Format::ALL
            .into_iter()
            .find(|f| name == Some(f.file_name()));
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        return match format {
            Some(format) => Ok((dir.to_path_buf(), format)),
            None => Err(Error::NotBruker(path.to_path_buf())),
        };
    }
    Format::ALL
        .into_iter()
        .find(|f| path.join(f.file_name()).is_file())
        .map(|format| (path.to_path_buf(), format))
        .ok_or_else(|| Error::NotBruker(path.to_path_buf()))
}

/// The format of the Bruker acquisition at `path`, a `.d` directory or the `analysis.tdf`,
/// `analysis.tsf` or `analysis.baf` inside one. See [`locate`] for the rules.
pub fn detect(path: impl AsRef<Path>) -> Result<Format, Error> {
    locate(path).map(|(_, format)| format)
}

/// An open Bruker acquisition, as [`open`] returns it. Which variants exist depends on the
/// features, so a `match` needs a `_` arm.
#[non_exhaustive]
// Made once per acquisition, so the size difference between the readers does not matter.
#[allow(clippy::large_enum_variant)]
pub enum Reader {
    /// A timsTOF TDF acquisition.
    #[cfg(feature = "tdf")]
    Tdf(tdf::TdfReader),
    /// A timsTOF TSF acquisition.
    #[cfg(feature = "tdf")]
    Tsf(tdf::TsfReader),
    /// A BAF acquisition.
    #[cfg(feature = "baf")]
    Baf(baf::BafDataset),
}

impl Reader {
    /// The format this reader reads.
    pub fn format(&self) -> Format {
        match *self {
            #[cfg(feature = "tdf")]
            Reader::Tdf(_) => Format::Tdf,
            #[cfg(feature = "tdf")]
            Reader::Tsf(_) => Format::Tsf,
            #[cfg(feature = "baf")]
            Reader::Baf(_) => Format::Baf,
        }
    }

    /// Instrument, software, start time and acquisition type, as the file states them.
    pub fn info(&self) -> rawbridge_core::RunInfo {
        match self {
            #[cfg(feature = "tdf")]
            Reader::Tdf(r) => r.info(),
            #[cfg(feature = "tdf")]
            Reader::Tsf(r) => r.info(),
            #[cfg(feature = "baf")]
            Reader::Baf(r) => r.info(),
        }
    }

    /// Number of native reads: frames of TDF and TSF, spectra of BAF.
    pub fn len(&self) -> usize {
        match self {
            #[cfg(feature = "tdf")]
            Reader::Tdf(r) => r.len(),
            #[cfg(feature = "tdf")]
            Reader::Tsf(r) => r.len(),
            #[cfg(feature = "baf")]
            Reader::Baf(r) => r.len(),
        }
    }

    /// True when there is nothing to read.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What was wrong, lost or left out, as far as it is known once the file is open.
    pub fn warnings(&self) -> &[String] {
        match self {
            #[cfg(feature = "tdf")]
            Reader::Tdf(r) => r.warnings(),
            #[cfg(feature = "tdf")]
            Reader::Tsf(r) => r.warnings(),
            #[cfg(feature = "baf")]
            Reader::Baf(r) => r.warnings(),
        }
    }
}

impl fmt::Debug for Reader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Reader").field(&self.format()).finish()
    }
}

/// Detect the format of the acquisition at `path` ([`detect`]) and open it with the matching
/// reader. A format whose feature is off is [`Error::FeatureDisabled`].
pub fn open(path: impl AsRef<Path>) -> Result<Reader, Error> {
    let (dir, format) = locate(path)?;
    match format {
        #[cfg(feature = "tdf")]
        Format::Tdf => Ok(Reader::Tdf(tdf::TdfReader::open(&dir)?)),
        #[cfg(feature = "tdf")]
        Format::Tsf => Ok(Reader::Tsf(tdf::TsfReader::open(&dir)?)),
        #[cfg(feature = "baf")]
        Format::Baf => Ok(Reader::Baf(baf::BafDataset::open(&dir)?)),
        #[allow(unreachable_patterns)]
        format => Err(Error::FeatureDisabled { path: dir, format }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(rel: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(rel)
    }

    #[test]
    fn detects_each_format_from_the_directory_and_the_marker_file() {
        assert_eq!(detect(fixture("tdf/synthetic.d")).unwrap(), Format::Tdf);
        assert_eq!(detect(fixture("tdf/tsf.d")).unwrap(), Format::Tsf);
        assert_eq!(detect(fixture("baf/baf-synthetic.d")).unwrap(), Format::Baf);
        let (dir, format) = locate(fixture("tdf/tsf.d/analysis.tsf")).unwrap();
        assert_eq!((dir, format), (fixture("tdf/tsf.d"), Format::Tsf));
        assert_eq!(
            detect(fixture("baf/baf-synthetic.d/analysis.baf")).unwrap(),
            Format::Baf
        );
    }

    #[test]
    fn unknown_and_missing_paths_are_errors() {
        let missing = fixture("no-such.d");
        assert!(matches!(detect(&missing), Err(Error::NotFound(p)) if p == missing));
        let other = fixture("tdf/minitdf.d");
        let err = detect(&other).unwrap_err();
        assert!(matches!(&err, Error::NotBruker(p) if *p == other));
        assert!(err.to_string().contains("not a Bruker .d acquisition"));
        let file = fixture("tdf/mz_calibration_sdk.json");
        assert!(matches!(detect(&file), Err(Error::NotBruker(_))));
    }

    #[test]
    fn open_picks_the_reader_or_says_which_feature_is_missing() {
        for (rel, format) in [
            ("tdf/synthetic.d", Format::Tdf),
            ("tdf/tsf.d", Format::Tsf),
            ("baf/baf-synthetic.d", Format::Baf),
        ] {
            match open(fixture(rel)) {
                Ok(reader) => {
                    assert!(format.is_enabled());
                    assert_eq!(reader.format(), format);
                }
                Err(Error::FeatureDisabled { format: f, .. }) => {
                    assert!(!format.is_enabled());
                    assert_eq!(f, format);
                }
                Err(e) => panic!("{rel}: {e}"),
            }
        }
    }
}
