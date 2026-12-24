//! rawbridge: open every mass-spec instrument file without vendor software, licences or Windows.
//!
//! One call, [`open`], detects the format from the file's content and returns a [`Run`]: random
//! access by index ([`Run::get`]), a bounded-memory stream ([`Run::spectra`]) and, with the
//! `rayon` feature, a parallel stream ([`Run::par_spectra`]). A [`Run`] is `Send + Sync`; nothing
//! loads a whole file.
//!
//! ```no_run
//! # fn main() -> Result<(), rawbridge::Error> {
//! let run = rawbridge::open("sample.raw")?;
//! for spectrum in run.spectra() {
//!     let s = spectrum?;
//!     println!("{} MS{} rt={:.2}s {} peaks", s.native_id, s.ms_level, s.rt, s.mz.len());
//! }
//! println!("{:?}", run.read_report());
//! # Ok(())
//! # }
//! ```
//!
//! Layering: Thermo `.raw` is read directly through `rawbridge-thermo`; timsTOF frames come
//! directly from `rawbridge-bruker` ([`Run::tdf`], [`bruker`]); every other format, and the
//! Bruker spectra view, goes through msconvert-rs's parity-tested reader adapters. See the
//! README for why.
//!
//! rawbridge is not affiliated with or endorsed by Thermo Fisher Scientific, Bruker, Waters,
//! SCIEX, Agilent or Shimadzu.

mod detect;
mod error;
mod report;
mod settings;
mod spectrum;

#[cfg(feature = "msc")]
mod msc;
// Public only for rawbridge-cli and the workspace tests; not part of the stable API.
#[cfg(feature = "msc")]
#[doc(hidden)]
pub mod adapters;
#[cfg(feature = "thermo")]
mod thermo;

pub use detect::{Format, detect};
pub use error::{Error, ErrorKind, Result};
pub use report::ReadReport;
pub use settings::{
    AgilentSettings, BrukerSettings, MobilionSettings, PeakPickingAlgorithm, PeakPickingSettings,
    SciexSettings, Settings, ShimadzuSettings, ThermoPrecursors, ThermoSettings, WatersSettings,
};
pub use spectrum::{
    Dissociation, IonMobility, IonMobilityArray, IonMobilityUnit, MassAnalyzer, Polarity,
    Precursor, Spectrum,
};

use report::Recorder;
use std::path::{Path, PathBuf};

/// timsTOF frame-level access: the TDF/TSF reader of `rawbridge-bruker` (module `tdf`, formerly sage-plus-tdf),
/// re-exported whole. `TdfReader` is `Send + Sync` and reads frames through `&self`.
///
/// sage-plus builds its spectra from these frames with its own `BrukerProcessingConfig`
/// (ddaPASEF MS2 merged per precursor, diaPASEF window splitting, MS1 centroiding, calibrated or
/// linear 1/K0, optional dnoise), so this module returns frames and PASEF/diaPASEF metadata as
/// stored and does not process them.
#[cfg(feature = "bruker-frames")]
pub mod bruker {
    pub use rawbridge_bruker::tdf;
    pub use rawbridge_bruker::tdf::{
        AcquisitionType, DiaFrameMsMsInfo, DiaFrameMsMsWindow, DiaFrameMsMsWindowGroup, Frame,
        FrameInfo, LinearMobilityScale, LinearMzScale, PasefFrameMsMsInfo, Precursor, TdfReader,
        TsfReader,
    };
    #[cfg(feature = "bruker-minitdf")]
    pub use rawbridge_bruker::tdf::{MiniTdfPrecursor, MiniTdfReader, MiniTdfSpectrum};

    /// Open the frame-level reader of a timsTOF `.d` (or its `analysis.tdf`).
    pub fn open_tdf(path: impl AsRef<std::path::Path>) -> crate::Result<TdfReader> {
        let path = crate::detect::normalise(path.as_ref());
        TdfReader::open(&path).map_err(|e| crate::Error::Reader {
            path,
            format: crate::Format::BrukerTdf,
            message: e.to_string(),
        })
    }
}

/// A msconvert-rs spectrum as a rawbridge [`Spectrum`]: the conversion the adapter-backed formats
/// use. For tests that compare against msconvert in memory.
#[cfg(feature = "msc")]
#[doc(hidden)]
pub fn spectrum_from_msconvert(s: &rawbridge_msdata::model::Spectrum) -> Spectrum {
    msc::convert(s)
}

/// What a backend left out of a spectrum it returned, for the read report.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LeftOut {
    /// Peaks with an invalid m/z or intensity.
    pub(crate) peaks: usize,
    /// The file stores a profile signal and no centroids; the spectrum has no peaks.
    pub(crate) profile: bool,
}

/// How a run reads its spectra.
pub(crate) trait Backend: Send + Sync {
    fn len(&self) -> usize;
    /// The spectrum at `index` and what the reader left out of it.
    fn get(&self, index: usize, peaks: bool) -> Result<(Spectrum, LeftOut)>;
    /// Fill what the backend knows at open: scans left out and why, notes.
    fn describe(&self, _report: &mut ReadReport) {}
}

/// An open acquisition.
pub struct Run {
    path: PathBuf,
    format: Format,
    settings: Settings,
    backend: Box<dyn Backend>,
    recorder: Recorder,
    #[cfg(feature = "bruker-frames")]
    tdf: std::sync::OnceLock<std::result::Result<bruker::TdfReader, String>>,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run")
            .field("path", &self.path)
            .field("format", &self.format)
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

/// Open `path` with the default [`Settings`].
pub fn open(path: impl AsRef<Path>) -> Result<Run> {
    open_with(path, &Settings::default())
}

/// Open `path` with `settings`. The format is detected from the content ([`detect`]).
pub fn open_with(path: impl AsRef<Path>, settings: &Settings) -> Result<Run> {
    let format = detect(path.as_ref())?;
    let path = detect::normalise(path.as_ref());
    let (backend, warnings) = with_warnings(|| backend(&path, format, settings));
    let backend = backend?;
    let mut report = ReadReport {
        format: Some(format),
        spectra: backend.len(),
        ..ReadReport::default()
    };
    backend.describe(&mut report);
    report.notes.push(match format {
        Format::Thermo => format!(
            "read directly by rawbridge-thermo; centroid={}, decode_ms1={}, include_sim={}, precursors={:?}",
            settings.thermo.centroid,
            settings.thermo.decode_ms1,
            settings.thermo.include_sim,
            settings.thermo.precursors
        ) + &match settings.peak_picking.msconvert_filter() {
            Some(filter) if settings.thermo.centroid => {
                format!("; scans without stored centroids: --filter \"{filter}\" (peak_picking)")
            }
            _ => String::new(),
        },
        _ => match settings.peak_picking.msconvert_filter() {
            Some(filter) => format!(
                "read through the msconvert-rs adapter (msconvert's conversion) with --filter \"{filter}\" (peak_picking)"
            ),
            None => "read through the msconvert-rs adapter (msconvert's conversion)".to_string(),
        },
    });
    report::add_warnings(&mut report, warnings);
    Ok(Run {
        path,
        format,
        settings: settings.clone(),
        backend,
        recorder: Recorder::new(report),
        #[cfg(feature = "bruker-frames")]
        tdf: std::sync::OnceLock::new(),
    })
}

/// The warning for [`ReadReport::empty_profile_only`], once per run.
const EMPTY_PROFILE_ONLY: &str = "one or more spectra are returned without peaks although the file \
    has a profile signal for them: it stores no centroids there. Set peak_picking.enabled to \
    centroid them, or thermo.centroid = false to read profiles \
    (ReadReport.empty_profile_only counts them)";

/// Print a warning of the library itself, as the readers print theirs.
pub(crate) fn print_warning(message: &str) {
    #[cfg(feature = "msc")]
    rawbridge_msdata::warning::warn(message);
    #[cfg(not(feature = "msc"))]
    eprintln!("{message}");
}

/// Run `f`; its result and the warnings the readers printed to stderr meanwhile.
fn with_warnings<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    #[cfg(feature = "msc")]
    return rawbridge_msdata::warning::collect(f);
    // rawbridge-thermo, the only reader without the msconvert layer, prints nothing.
    #[cfg(not(feature = "msc"))]
    (f(), Vec::new())
}

#[allow(unused_variables)]
fn backend(path: &Path, format: Format, settings: &Settings) -> Result<Box<dyn Backend>> {
    #[cfg(feature = "thermo")]
    if format == Format::Thermo {
        return Ok(Box::new(thermo::ThermoBackend::open(path, settings)?));
    }
    #[cfg(feature = "msc")]
    if msc::supports(format) {
        return Ok(Box::new(msc::MscBackend::open(path, format, settings)?));
    }
    Err(Error::FeatureDisabled {
        path: path.to_path_buf(),
        format,
        feature: format.feature(),
    })
}

/// A failure message with its numbers masked, so failures of one kind count together.
fn failure_kind(e: &Error) -> String {
    let text = match e {
        Error::Spectrum { message, .. } => message.clone(),
        Error::Decode { source, .. } => source.to_string(),
        other => other.to_string(),
    };
    text.chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .take(200)
        .collect()
}

impl Run {
    /// The path the run was opened from (a Bruker `analysis.tdf` is replaced by its `.d`).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The detected format.
    pub fn format(&self) -> Format {
        self.format
    }

    /// Number of spectra.
    pub fn len(&self) -> usize {
        self.backend.len()
    }

    /// True when the run has no spectra.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn fetch(&self, index: usize, peaks: bool) -> Result<Spectrum> {
        let len = self.len();
        if index >= len {
            return Err(Error::IndexOutOfRange { index, len });
        }
        let (spectrum, warnings) = with_warnings(|| self.backend.get(index, peaks));
        self.recorder.warnings(warnings);
        match spectrum {
            Ok((mut s, left_out)) => {
                s.sort_by_mz();
                if self.recorder.ok(&s, left_out) {
                    self.warn(EMPTY_PROFILE_ONLY);
                }
                Ok(s)
            }
            Err(e) => {
                self.recorder.failed(failure_kind(&e));
                Err(e)
            }
        }
    }

    /// Print a warning of the library itself and add it to the read report.
    fn warn(&self, message: &str) {
        print_warning(message);
        self.recorder.warnings(vec![message.to_string()]);
    }

    /// The spectrum at `index`, with peaks.
    pub fn get(&self, index: usize) -> Result<Spectrum> {
        self.fetch(index, true)
    }

    /// The spectrum at `index` without decoding its peaks (`mz` and `intensity` empty,
    /// `metadata_only` set). Cheap on Thermo: no scan data packet is read.
    pub fn get_metadata(&self, index: usize) -> Result<Spectrum> {
        self.fetch(index, false)
    }

    /// Every spectrum in order. One spectrum is alive at a time; a spectrum that fails to decode
    /// is yielded as an `Err` and the stream continues.
    pub fn spectra(&self) -> impl Iterator<Item = Result<Spectrum>> + '_ {
        (0..self.len()).map(move |i| self.get(i))
    }

    /// Every spectrum, in parallel on the rayon pool. Indexed, so `.collect::<Vec<_>>()` keeps
    /// file order.
    #[cfg(feature = "rayon")]
    pub fn par_spectra(
        &self,
    ) -> impl rayon::iter::IndexedParallelIterator<Item = Result<Spectrum>> + '_ {
        use rayon::prelude::*;
        (0..self.len()).into_par_iter().map(move |i| self.get(i))
    }

    /// The settings the run was opened with. Only the detected vendor's section applies
    /// (see [`Format::vendor`]).
    pub fn settings_used(&self) -> &Settings {
        &self.settings
    }

    /// What has been read so far: counts by MS level, failures and why, dropped peaks, notes.
    pub fn read_report(&self) -> ReadReport {
        self.recorder.snapshot()
    }

    /// The timsTOF frame-level reader, for a Bruker TDF run. Opened on first use and shared.
    #[cfg(feature = "bruker-frames")]
    pub fn tdf(&self) -> Result<&bruker::TdfReader> {
        if self.format != Format::BrukerTdf {
            return Err(Error::Unsupported {
                path: self.path.clone(),
                format: Some(self.format),
                reason: "frame-level access is for Bruker TDF runs".into(),
            });
        }
        self.tdf
            .get_or_init(|| bruker::TdfReader::open(&self.path).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(|message| Error::Reader {
                path: self.path.clone(),
                format: self.format,
                message: message.clone(),
            })
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "msc")]
    #[test]
    fn warnings_of_open_and_of_spectra_are_noted_once() {
        use super::*;
        /// Warns about every spectrum, and for one of them also fails.
        struct Warning;
        impl Backend for Warning {
            fn len(&self) -> usize {
                4
            }
            fn get(&self, index: usize, _peaks: bool) -> Result<(Spectrum, LeftOut)> {
                rawbridge_msdata::warning::warn("same for all");
                if index == 3 {
                    rawbridge_msdata::warning::warn("before the error");
                    return Err(Error::IndexOutOfRange { index, len: 0 });
                }
                Ok((Spectrum::default(), LeftOut::default()))
            }
        }
        let mut report = ReadReport::default();
        report::add_warnings(&mut report, vec!["at open\n".into(), "at open".into()]);
        let run = Run {
            path: "test".into(),
            format: Format::Mgf,
            settings: Settings::default(),
            backend: Box::new(Warning),
            recorder: Recorder::new(report),
            #[cfg(feature = "bruker-frames")]
            tdf: std::sync::OnceLock::new(),
        };
        assert_eq!(run.read_report().notes, ["warning: at open"]);
        assert_eq!(run.spectra().filter(Result::is_err).count(), 1);
        assert_eq!(
            run.read_report().notes,
            [
                "warning: at open",
                "warning: same for all",
                "warning: before the error"
            ]
        );
    }

    /// A reader that prints with `eprintln!` hides the warning from library users.
    #[test]
    fn adapters_warn_through_the_collector() {
        fn check(dir: &std::path::Path) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    check(&path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    // unit tests stand last in a file and may print
                    let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
                    assert!(
                        !code.contains("eprint"),
                        "{}: use rawbridge_msdata::warning::warn",
                        path.display()
                    );
                }
            }
        }
        check(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/adapters"));
    }

    #[test]
    fn a_report_holds_a_bounded_number_of_warnings() {
        let mut report = crate::ReadReport::default();
        crate::report::add_warnings(&mut report, (0..500).map(|i| i.to_string()).collect());
        assert_eq!(report.notes.len(), 100);
    }

    #[test]
    fn run_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<super::Run>();
    }
}
