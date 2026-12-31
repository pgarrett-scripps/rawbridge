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
//! Bruker spectra view, goes through the adapters `rawbridge convert` uses. See the README for why.
//!
//! rawbridge is not affiliated with or endorsed by Thermo Fisher Scientific, Bruker, Waters,
//! SCIEX, Agilent or Shimadzu.

mod chromatogram;
mod denoise;
mod detect;
mod error;
mod report;
mod settings;
mod spectrum;
mod truncated;

#[cfg(feature = "msc")]
mod msc;
// Public only for rawbridge-cli and the workspace tests; not part of the stable API.
#[cfg(feature = "msc")]
#[doc(hidden)]
pub mod adapters;
#[cfg(feature = "bruker")]
mod ddapasef;
#[cfg(any(feature = "msc", feature = "thermo"))]
mod instrument;
#[cfg(feature = "thermo")]
mod thermo;
#[cfg(feature = "thermo")]
mod thermo_terms;

pub use chromatogram::{Chromatogram, ChromatogramKind, ChromatogramUnit, Chromatograms};
pub use denoise::{DenoiseRule, TopNPerWindow};
pub use detect::{Format, detect};
pub use error::{Error, ErrorKind, Result};
#[cfg(feature = "bruker")]
pub use rawbridge_bruker::tdf::PrecursorMerging;
pub use rawbridge_core::{AcquisitionType, CvTerm, InstrumentConfiguration, RunInfo, Software};
pub use report::ReadReport;
pub use settings::{
    AgilentSettings, BrukerSettings, DdaPasefMs2, PeakPickingAlgorithm, PeakPickingSettings,
    SciexSettings, Settings, ThermoCalibration, ThermoPrecursors, ThermoSettings, WatersSettings,
};
pub use spectrum::{
    Dissociation, IonMobility, IonMobilityArray, IonMobilityUnit, MassAnalyzer, Polarity,
    Precursor, QuadrupoleRangeArray, Spectrum, SpectrumType,
};

use report::Recorder;
use std::path::{Path, PathBuf};

/// timsTOF frame-level access: the TDF/TSF reader of `rawbridge-bruker` (module `tdf`),
/// re-exported whole. `TdfReader` is `Send + Sync` and reads frames through `&self`.
///
/// Frames and PASEF/diaPASEF metadata are returned as stored. The one thing computed from them is the MS2
/// spectrum of a ddaPASEF precursor, summed over its frames ([`bruker::TdfReader::precursor_spectra`]).
/// Window splitting, MS1 centroiding and denoising are the caller's.
#[cfg(feature = "bruker-frames")]
pub mod bruker {
    pub use rawbridge_bruker::tdf;
    pub use rawbridge_bruker::tdf::{
        AcquisitionType, DiaFrameMsMsInfo, DiaFrameMsMsWindow, DiaFrameMsMsWindowGroup, Frame,
        FrameInfo, LinearMobilityScale, LinearMzScale, PasefFrameMsMsInfo, Precursor,
        PrecursorMerging, PrecursorSpectra, PrecursorSpectrum, TdfReader, TsfReader,
    };
    #[cfg(feature = "bruker-minitdf")]
    pub use rawbridge_bruker::tdf::{MiniTdfPrecursor, MiniTdfReader, MiniTdfSpectrum};

    /// Open the frame-level reader of a timsTOF `.d` (or its `analysis.tdf`).
    pub fn open_tdf(path: impl AsRef<std::path::Path>) -> crate::Result<TdfReader> {
        let path = crate::detect::normalise(path.as_ref());
        TdfReader::open(&path).map_err(|e| {
            let format = crate::Format::BrukerTdf;
            crate::truncated::check(&path, format, None).unwrap_or_else(|| crate::Error::Reader {
                path,
                format,
                message: e.to_string(),
            })
        })
    }
}

/// A spectrum of the msconvert layer as a [`Spectrum`]: the conversion the adapter-backed formats
/// use. For tests that compare against msconvert in memory.
#[cfg(feature = "msc")]
#[doc(hidden)]
pub fn spectrum_from_msconvert(s: &rawbridge_msdata::model::Spectrum) -> Spectrum {
    msc::convert(s)
}

/// What the read report should say about a spectrum a backend returned.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Remarks {
    /// Peaks left out for an invalid m/z or intensity.
    pub(crate) peaks: usize,
    /// The file stores a profile signal and no centroids; the spectrum has no peaks.
    pub(crate) profile: bool,
    /// Peaks removed by the denoising rules.
    pub(crate) denoised: usize,
    /// `Settings::peak_picking` centroided the spectrum.
    pub(crate) picked: bool,
}

/// How a run reads its spectra.
pub(crate) trait Backend: Send + Sync {
    fn len(&self) -> usize;
    /// The spectrum at `index` and what to report about it.
    fn get(&self, index: usize, peaks: bool) -> Result<(Spectrum, Remarks)>;
    /// The native id of the spectrum at `index`, without reading the spectrum. `None` when the
    /// file's index does not give it.
    fn native_id(&self, index: usize) -> Option<std::borrow::Cow<'_, str>>;
    /// The MS level of the spectrum at `index` when it can be had for less than its metadata.
    fn ms_level(&self, _index: usize) -> Option<u8> {
        None
    }
    /// What the file says about the run. Asked for once.
    fn info(&self) -> Result<RunInfo>;
    /// The run's chromatograms. Asked for once.
    fn chromatograms(&self) -> Result<Box<dyn chromatogram::Source>>;
    /// Fill what the backend knows at open: scans left out and why, notes.
    fn describe(&self, _report: &mut ReadReport) {}
    /// The warning for spectra returned with [`Remarks::profile`], asked for at the first one.
    fn empty_profile_only(&self) -> String {
        "spectra stored as a profile only are returned without peaks".into()
    }
}

/// An open acquisition.
pub struct Run {
    path: PathBuf,
    format: Format,
    settings: Settings,
    backend: Box<dyn Backend>,
    recorder: Recorder,
    denoiser: denoise::Denoiser,
    /// Set when the warning about profile spectra and `denoiser` was given.
    profile_not_denoised: std::sync::Once,
    /// Read at the first call of [`Run::info`].
    info: std::sync::OnceLock<RunInfo>,
    /// Opened at the first call of [`Run::chromatograms`].
    chromatograms: std::sync::OnceLock<Box<dyn chromatogram::Source>>,
    /// Spectrum indices ordered by native id, for [`Run::find`]. Built at its first call.
    by_native_id: std::sync::OnceLock<Vec<usize>>,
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
    let denoiser =
        denoise::Denoiser::new(&settings.denoise).map_err(|(rule, reason)| Error::Settings {
            setting: format!("denoise[{rule}]"),
            reason,
        })?;
    let (backend, warnings) = with_warnings(|| backend(&path, format, settings));
    let backend = backend?;
    let mut report = ReadReport {
        format: Some(format),
        spectra: backend.len(),
        ..ReadReport::default()
    };
    backend.describe(&mut report);
    let source = match format {
        Format::Thermo if settings.thermo.centroid => {
            "Peaks are the centroids the instrument stored in the file."
        }
        Format::Thermo => "Scans recorded as profiles are returned as profiles.",
        _ => "The file is converted as msconvert does.",
    };
    report.notes.push(source.into());
    report::add_warnings(&mut report, warnings);
    Ok(Run {
        path,
        format,
        settings: settings.clone(),
        backend,
        recorder: Recorder::new(report, picker_note(format, settings)),
        denoiser,
        profile_not_denoised: std::sync::Once::new(),
        info: std::sync::OnceLock::new(),
        chromatograms: std::sync::OnceLock::new(),
        by_native_id: std::sync::OnceLock::new(),
        #[cfg(feature = "bruker-frames")]
        tdf: std::sync::OnceLock::new(),
    })
}

/// What the read report says about the peak picking of `settings`, before the number of spectra it
/// centroided. `None` when it centroids nothing.
fn picker_note(format: Format, settings: &Settings) -> Option<String> {
    let picking = &settings.peak_picking;
    // profiles were asked for
    if !picking.enabled || (format == Format::Thermo && !settings.thermo.centroid) {
        return None;
    }
    let algorithm = match picking.algorithm {
        PeakPickingAlgorithm::LocalMaximum => "msconvert's local maximum picker",
        PeakPickingAlgorithm::Cwt => "msconvert's wavelet picker (CWT)",
        PeakPickingAlgorithm::Gaussian => "rawbridge's Gaussian fit picker",
    };
    Some(format!(
        "Profile spectra of MS levels {} are centroided by {algorithm}",
        picking.ms_levels.trim()
    ))
}

/// Instrument, software and start time of the acquisition at `path`, for a caller that needs no
/// spectra. The format is detected from the content ([`detect`]).
///
/// The values are those of [`Run::info`]. A Thermo file is not opened for this: only its header is
/// read, in milliseconds whatever its size. What its scans tell is missing: `acquisition` is always
/// [`AcquisitionType::Unknown`], `ion_mobility_type` and the ion sources are `None`, and an
/// instrument whose model is not known has no configurations. Open the run to learn them. Files of
/// every other format are opened.
pub fn read_run_info(path: impl AsRef<Path>) -> Result<RunInfo> {
    #[cfg(feature = "thermo")]
    if detect(path.as_ref())? == Format::Thermo {
        return thermo::read_run_info(&detect::normalise(path.as_ref()));
    }
    open(path)?.info().cloned()
}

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
    {
        let (out, warnings) = rawbridge_msdata::warning::collect(f);
        let plain = |w: &String| rawbridge_msdata::warning::without_source(w).to_string();
        (out, warnings.iter().map(plain).collect())
    }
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
        #[cfg(feature = "bruker")]
        if let (DdaPasefMs2::PerPrecursor(merging), Some("bruker")) =
            (settings.bruker.ddapasef_ms2, format.vendor())
        {
            if !settings.combine_ion_mobility_spectra {
                return Err(Error::Settings {
                    setting: "bruker.ddapasef_ms2".into(),
                    reason: "per_precursor needs combine_ion_mobility_spectra = true".into(),
                });
            }
            let per_frame = msc::MscBackend::open(path, format, settings)?;
            return ddapasef::per_precursor(per_frame, merging);
        }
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
        Error::Truncated { detail, .. } => detail.clone(),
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
        self.count(index, self.read(index, peaks))
    }

    /// The spectrum at `index < len` and what to report about it, not counted in the read
    /// report.
    fn read(&self, index: usize, peaks: bool) -> Result<(Spectrum, Remarks)> {
        self.collecting_warnings(|| self.backend.get(index, peaks))
    }

    /// Run `f` and add the warnings the readers printed meanwhile to the read report.
    pub(crate) fn collecting_warnings<T>(&self, f: impl FnOnce() -> T) -> T {
        let (out, warnings) = with_warnings(f);
        self.recorder.warnings(warnings);
        out
    }

    /// Instrument, software, start time and acquisition type, as the file states them; what it does
    /// not say is `None`. The acquisition type of ordinary data-independent Thermo runs is
    /// [`AcquisitionType::Unknown`]: look at the isolation windows of their spectra.
    ///
    /// Read at the first call.
    pub fn info(&self) -> Result<&RunInfo> {
        if self.info.get().is_none() {
            let info = self.collecting_warnings(|| self.backend.info())?;
            let _ = self.info.set(info);
        }
        Ok(self.info.get().expect("just set"))
    }

    /// The chromatograms of the run, the ones msconvert writes: the total ion current, SRM transitions
    /// and SIM ions, and the traces of pumps and detectors the file has.
    ///
    /// SRM/MRM and SIM data are chromatograms and not spectra unless a setting of the vendor says
    /// otherwise, so such a run can have no spectra at all. MGF has no chromatograms.
    ///
    /// A Thermo SRM transition measured in both polarities has one chromatogram for each, with the
    /// scans of its own polarity. msconvert puts the negative scans in the positive chromatogram as
    /// well: to get that one, add the points of the negative chromatogram of the same `precursor_mz`
    /// and `product_mz` and sort by time.
    ///
    /// Thermo needs the cargo feature `thermo-msconvert`, and the first call opens the file a second
    /// time; without the feature this is [`Error::FeatureDisabled`].
    pub fn chromatograms(&self) -> Result<Chromatograms<'_>> {
        if self.chromatograms.get().is_none() {
            let source = self.collecting_warnings(|| self.backend.chromatograms())?;
            // another thread may have been first; its list is the same
            let _ = self.chromatograms.set(source);
        }
        let source = self.chromatograms.get().expect("just set").as_ref();
        Ok(Chromatograms { run: self, source })
    }

    /// Finish a spectrum for the caller and count it in the read report.
    fn count(&self, index: usize, spectrum: Result<(Spectrum, Remarks)>) -> Result<Spectrum> {
        match spectrum {
            Ok((mut s, mut remarks)) => {
                if s.metadata_only {
                    // some readers decode arrays even when no peaks are asked for
                    s.clear_peaks();
                }
                // a combined frame keeps the order of its mobility scans
                if s.ion_mobility.is_none() {
                    s.sort_by_mz();
                }
                remarks.denoised = self.denoise(&mut s);
                if self.recorder.ok(index, &s, remarks) {
                    self.warn(&self.backend.empty_profile_only());
                }
                Ok(s)
            }
            Err(e) => {
                self.recorder.failed(index, &failure_kind(&e));
                Err(e)
            }
        }
    }

    /// Apply the denoising rules; the number of peaks removed.
    fn denoise(&self, s: &mut Spectrum) -> usize {
        if s.is_empty() || !self.denoiser.applies_to(s.ms_level) {
            return 0;
        }
        if s.centroided {
            return self.denoiser.apply(s);
        }
        self.profile_not_denoised.call_once(|| {
            self.warn("the denoise rules are for centroided spectra; profile spectra are left as they are (peak_picking.enabled = true centroids them)");
        });
        0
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

    /// The metadata of every spectrum in order, without peaks: [`Run::get_metadata`] of each, and
    /// counted as such in the read report.
    ///
    /// Cheap for Thermo and Bruker BAF only. The other vendors' metadata include values computed
    /// from the peaks (base peak, total ion current, number of points), so there this takes about as
    /// long as [`Run::spectra`]. [`Run::ms_level`] does not need them.
    pub fn headers(&self) -> impl Iterator<Item = Result<Spectrum>> + '_ {
        (0..self.len()).map(move |i| self.get_metadata(i))
    }

    /// The spectra of one MS level in order, with peaks: the ones [`Run::spectra`] yields at that
    /// level. The peaks of other levels are not asked for.
    ///
    /// The read report counts the spectra yielded, and those of other levels not at all. A spectrum whose MS level cannot be read may be of any level: it is yielded as an
    /// `Err` and counted as failed.
    ///
    /// Level 1 includes SIM scans; [`Spectrum::spectrum_type`] tells them from survey scans.
    ///
    /// Level 0 holds the spectra that are not mass spectra: those of a diode array detector (Waters,
    /// Agilent, mzML), with wavelengths in `mz`.
    pub fn ms_level(&self, ms_level: u8) -> impl Iterator<Item = Result<Spectrum>> + '_ {
        (0..self.len()).filter_map(move |i| self.get_at_level(i, ms_level).transpose())
    }

    /// The spectrum at `index`, with peaks, if it is of this MS level, else `None`. This is what
    /// [`Run::ms_level`] does for each index, for a caller that spreads the indices over threads.
    pub fn get_at_level(&self, index: usize, ms_level: u8) -> Result<Option<Spectrum>> {
        let len = self.len();
        if index >= len {
            return Err(Error::IndexOutOfRange { index, len });
        }
        // The metadata cost as much as the spectrum in some formats, so ask for the level first.
        let (known, warnings) = with_warnings(|| self.backend.ms_level(index));
        self.recorder.warnings(warnings);
        let level = match known {
            Some(level) => level,
            None => match self.read(index, false) {
                Ok((s, _)) => s.ms_level,
                Err(e) => return self.count(index, Err(e)).map(Some),
            },
        };
        if level != ms_level {
            return Ok(None);
        }
        self.get(index).map(Some)
    }

    /// The index of the spectrum with this native id ([`Spectrum::native_id`]), the first one if
    /// several have it; `None` when the run has none.
    ///
    /// The whole id must match. No spectrum is read; the first call builds an index of the ids.
    pub fn find(&self, native_id: &str) -> Option<usize> {
        let id = |&i: &usize| self.backend.native_id(i);
        let order = self.by_native_id.get_or_init(|| {
            let mut order: Vec<usize> = (0..self.len()).filter(|i| id(i).is_some()).collect();
            // stable: equal ids stay in file order
            order.sort_by_cached_key(id);
            order
        });
        let at = order.partition_point(|i| id(i).is_some_and(|other| *other < *native_id));
        let found = *order.get(at)?;
        (id(&found)? == native_id).then_some(found)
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
            .map_err(|message| {
                truncated::check(&self.path, self.format, None).unwrap_or_else(|| Error::Reader {
                    path: self.path.clone(),
                    format: self.format,
                    message: message.clone(),
                })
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
            fn get(&self, index: usize, _peaks: bool) -> Result<(Spectrum, Remarks)> {
                rawbridge_msdata::warning::warn("same for all");
                if index == 3 {
                    rawbridge_msdata::warning::warn("before the error");
                    return Err(Error::IndexOutOfRange { index, len: 0 });
                }
                let s = Spectrum {
                    ms_level: 1,
                    ..Spectrum::default()
                };
                Ok((s, Remarks::default()))
            }
            fn native_id(&self, _index: usize) -> Option<std::borrow::Cow<'_, str>> {
                None
            }
            fn info(&self) -> Result<crate::RunInfo> {
                unreachable!()
            }
            fn chromatograms(&self) -> Result<Box<dyn chromatogram::Source>> {
                unreachable!()
            }
        }
        let mut report = ReadReport {
            spectra: 4,
            ..ReadReport::default()
        };
        report::add_warnings(&mut report, vec!["at open\n".into(), "at open".into()]);
        let run = Run {
            path: "test".into(),
            format: Format::Mgf,
            settings: Settings::default(),
            backend: Box::new(Warning),
            recorder: Recorder::new(report, None),
            denoiser: crate::denoise::Denoiser::default(),
            profile_not_denoised: std::sync::Once::new(),
            info: std::sync::OnceLock::new(),
            chromatograms: std::sync::OnceLock::new(),
            by_native_id: std::sync::OnceLock::new(),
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

    /// MS levels 1, 2, 2, 1, 3, 2 with ids `b a c a d e`. The metadata of index 4 cannot be read,
    /// nor the peaks of index 5. Holds the indices whose peaks were asked for.
    #[derive(Default)]
    struct Levels {
        decoded: std::sync::Arc<std::sync::Mutex<Vec<usize>>>,
        /// Whether the levels are known without the metadata.
        known: bool,
    }

    impl super::Backend for Levels {
        fn info(&self) -> super::Result<crate::RunInfo> {
            unreachable!()
        }
        fn chromatograms(&self) -> super::Result<Box<dyn crate::chromatogram::Source>> {
            unreachable!()
        }
        fn len(&self) -> usize {
            6
        }
        fn get(
            &self,
            index: usize,
            peaks: bool,
        ) -> super::Result<(super::Spectrum, super::Remarks)> {
            if peaks {
                self.decoded.lock().unwrap().push(index);
            }
            if index == 4 || (peaks && index == 5) {
                return Err(super::Error::Spectrum {
                    path: "test".into(),
                    index,
                    message: format!("damaged {index}"),
                });
            }
            let s = super::Spectrum {
                index,
                ms_level: [1, 2, 2, 1, 3, 2][index],
                metadata_only: !peaks,
                mz: if peaks { vec![200.0, 100.0] } else { vec![] },
                intensity: if peaks { vec![2.0, 1.0] } else { vec![] },
                ..super::Spectrum::default()
            };
            let remarks = super::Remarks {
                peaks: usize::from(peaks),
                ..super::Remarks::default()
            };
            Ok((s, remarks))
        }
        fn native_id(&self, index: usize) -> Option<std::borrow::Cow<'_, str>> {
            Some(["b", "a", "c", "a", "d", "e"][index].into())
        }
        fn ms_level(&self, index: usize) -> Option<u8> {
            self.known.then(|| [1, 2, 2, 1, 3, 2][index])
        }
    }

    fn run_of(backend: impl super::Backend + 'static) -> super::Run {
        let report = super::ReadReport {
            spectra: backend.len(),
            ..super::ReadReport::default()
        };
        super::Run {
            path: "test".into(),
            format: super::Format::Mgf,
            settings: super::Settings::default(),
            backend: Box::new(backend),
            recorder: super::Recorder::new(report, None),
            denoiser: crate::denoise::Denoiser::default(),
            profile_not_denoised: std::sync::Once::new(),
            info: std::sync::OnceLock::new(),
            chromatograms: std::sync::OnceLock::new(),
            by_native_id: std::sync::OnceLock::new(),
            #[cfg(feature = "bruker-frames")]
            tdf: std::sync::OnceLock::new(),
        }
    }

    #[test]
    fn one_ms_level_is_decoded_and_counted_once() {
        let levels = Levels::default();
        let decoded = levels.decoded.clone();
        let run = run_of(levels);
        let ms2: Vec<_> = run.ms_level(2).collect();
        let indices: Vec<_> = ms2
            .iter()
            .map(|s| s.as_ref().ok().map(|s| s.index))
            .collect();
        // the unreadable header could be MS2, and the MS2 spectrum with damaged peaks is one
        assert_eq!(indices, [Some(1), Some(2), None, None]);
        assert_eq!(ms2[0].as_ref().unwrap().mz, [100.0, 200.0]);
        assert_eq!(*decoded.lock().unwrap(), [1, 2, 5]);
        let report = run.read_report();
        assert_eq!((report.read, report.metadata_only), (2, 0));
        assert_eq!(report.by_ms_level, [(2, 2)].into());
        assert_eq!((report.failed, report.dropped_peaks), (2, 2));
        assert_eq!(report.failures["damaged #"], 2);
    }

    /// MS levels 1, 2, 2, 3; the file stores only a profile for all but the last.
    struct ProfileOnly;

    impl super::Backend for ProfileOnly {
        fn info(&self) -> super::Result<crate::RunInfo> {
            unreachable!()
        }
        fn chromatograms(&self) -> super::Result<Box<dyn crate::chromatogram::Source>> {
            unreachable!()
        }
        fn len(&self) -> usize {
            4
        }
        fn get(
            &self,
            index: usize,
            peaks: bool,
        ) -> super::Result<(super::Spectrum, super::Remarks)> {
            let s = super::Spectrum {
                index,
                ms_level: [1, 2, 2, 3][index],
                metadata_only: !peaks,
                ..super::Spectrum::default()
            };
            let remarks = super::Remarks {
                peaks: 0,
                profile: peaks && index < 3,
                ..super::Remarks::default()
            };
            Ok((s, remarks))
        }
        fn native_id(&self, _index: usize) -> Option<std::borrow::Cow<'_, str>> {
            None
        }
    }

    #[test]
    fn empty_profile_only_spectra_of_one_ms_level_are_counted_and_warned_about_once() {
        let run = run_of(ProfileOnly);
        let state = |run: &super::Run| {
            let report = run.read_report();
            (report.empty_profile_only, report.notes.len())
        };
        assert_eq!(run.ms_level(3).count(), 1);
        assert_eq!(run.headers().count(), 4);
        assert_eq!(state(&run), (0, 0));
        assert_eq!(run.ms_level(2).count(), 2);
        assert_eq!(state(&run), (2, 1));
        assert_eq!(run.ms_level(1).count(), 1);
        assert_eq!(state(&run), (3, 1));
        assert!(run.read_report().notes[0].contains("returned without peaks"));
    }

    #[test]
    fn a_known_ms_level_needs_no_metadata() {
        let run = run_of(Levels {
            known: true,
            ..Levels::default()
        });
        // the spectrum with unreadable metadata is known to be MS3
        let read = |level| run.ms_level(level).map(|s| s.is_ok()).collect::<Vec<_>>();
        assert_eq!(read(2), [true, true, false]);
        assert_eq!(read(3), [false]);
        assert_eq!(run.read_report().failed, 2);
        assert!(run.get_at_level(0, 2).unwrap().is_none());
        assert_eq!(run.get_at_level(0, 1).unwrap().unwrap().index, 0);
        assert!(run.get_at_level(6, 1).is_err());
    }

    #[test]
    fn headers_read_no_peaks() {
        let levels = Levels::default();
        let decoded = levels.decoded.clone();
        let run = run_of(levels);
        let headers: Vec<_> = run.headers().filter_map(super::Result::ok).collect();
        assert_eq!(headers.len(), 5);
        assert!(headers.iter().all(|s| s.metadata_only && s.is_empty()));
        assert!(decoded.lock().unwrap().is_empty());
        let report = run.read_report();
        assert_eq!(
            (report.read, report.metadata_only, report.failed),
            (0, 5, 1)
        );
    }

    #[test]
    fn a_spectrum_counts_once_at_its_best() {
        let run = run_of(Levels::default());
        let counts = || {
            let r = run.read_report();
            assert_eq!(
                r.by_ms_level.values().sum::<usize>(),
                r.read + r.metadata_only
            );
            assert_eq!(r.failures.values().sum::<usize>(), r.failed);
            (r.read, r.metadata_only, r.failed, r.dropped_peaks)
        };
        // index 5: the peaks fail, then the metadata are read; index 4 fails always
        assert!(run.get(5).is_err() && run.get(4).is_err() && run.get(4).is_err());
        assert_eq!(counts(), (0, 0, 2, 0));
        assert!(run.get_metadata(5).is_ok() && run.get(5).is_err());
        assert_eq!(counts(), (0, 1, 1, 0));
        assert_eq!(run.headers().filter(Result::is_ok).count(), 5);
        assert_eq!(counts(), (0, 5, 1, 0));
        for _ in 0..2 {
            assert_eq!(run.spectra().filter(Result::is_ok).count(), 4);
            assert_eq!(counts(), (4, 1, 1, 4));
            assert!(run.get_metadata(0).is_ok());
        }
    }

    #[test]
    fn find_gives_the_first_spectrum_with_the_id() {
        let run = run_of(Levels::default());
        let found: Vec<_> = ["a", "b", "c", "d", "e"].map(|id| run.find(id)).into();
        assert_eq!(found, [Some(1), Some(0), Some(2), Some(4), Some(5)]);
        for absent in ["", "aa", "f", "A"] {
            assert_eq!(run.find(absent), None, "{absent:?}");
        }
        // nothing was read
        let report = run.read_report();
        assert_eq!(
            (report.read, report.metadata_only, report.failed),
            (0, 0, 0)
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
