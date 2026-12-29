//! Per-run read report: what was read, what was skipped and why.

use crate::Format;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// What a run has read so far. Counts cover the spectra requested through
/// [`crate::Run::get`], [`crate::Run::spectra`] and [`crate::Run::par_spectra`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ReadReport {
    /// The detected format.
    pub format: Option<Format>,
    /// Spectra in the run (`Run::len`).
    pub spectra: usize,
    /// Spectra returned with peaks.
    pub read: usize,
    /// Spectra returned metadata-only, by setting ([`Settings::decode_ms1`](crate::Settings::decode_ms1)).
    pub metadata_only: usize,
    /// Spectra read, by MS level.
    pub by_ms_level: BTreeMap<u8, usize>,
    /// Spectra that failed to decode and were returned as errors.
    pub failed: usize,
    /// The first error message for each distinct failure kind, with its count.
    pub failures: BTreeMap<String, usize>,
    /// Peaks the reader dropped for an invalid m/z or intensity.
    pub dropped_peaks: usize,
    /// Peaks removed by the rules of [`Settings::denoise`](crate::Settings::denoise).
    #[serde(default)]
    pub denoised_peaks: usize,
    /// Spectra returned without peaks although the file has a profile signal for them: Thermo
    /// ion-trap scans, mostly zoom scans, stored without centroids. With
    /// [`PeakPickingSettings::enabled`](crate::PeakPickingSettings::enabled) they are centroided
    /// instead and not counted here.
    #[serde(default)]
    pub empty_profile_only: usize,
    /// MSn spectra without a selected ion m/z, all-ion fragmentation spectra included (see
    /// [`Precursor::selected_mz`](crate::Precursor::selected_mz)).
    pub msn_without_precursor_mz: usize,
    /// Scans that exist in the file but are not spectra in this run, and why (e.g. SIM or SRM
    /// scans that msconvert reports as chromatograms under the current settings). Filled at open
    /// when the reader can count them.
    pub excluded: BTreeMap<String, usize>,
    /// Notes about how the file was read, and every warning the reader printed to stderr, once each
    /// (from opening the run and from the spectra read so far), as `warning: ...`.
    pub notes: Vec<String>,
}

/// The most distinct warnings a report holds; stderr has them all.
const MAX_WARNINGS: usize = 100;

/// Add `messages` to the notes of `report`, each once.
pub(crate) fn add_warnings(report: &mut ReadReport, messages: Vec<String>) {
    for message in messages {
        let note = format!("warning: {}", message.trim_end());
        let held = report.notes.iter().filter(|n| n.starts_with("warning: "));
        if held.count() < MAX_WARNINGS && !report.notes.contains(&note) {
            report.notes.push(note);
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Recorder {
    report: Mutex<ReadReport>,
    /// Spectra read whose m/z array holds wavelengths.
    wavelengths: AtomicUsize,
}

impl Recorder {
    pub(crate) fn new(report: ReadReport) -> Self {
        Recorder {
            report: Mutex::new(report),
            wavelengths: AtomicUsize::new(0),
        }
    }

    fn with(&self, f: impl FnOnce(&mut ReadReport)) {
        let mut guard = self
            .report
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard);
    }

    /// Count a spectrum that was read. True for the first one whose profile was left out.
    pub(crate) fn ok(&self, s: &crate::Spectrum, remarks: crate::Remarks) -> bool {
        let mut first = false;
        if remarks.wavelengths {
            self.wavelengths.fetch_add(1, Relaxed);
        }
        self.with(|r| {
            if s.metadata_only {
                r.metadata_only += 1;
            } else {
                r.read += 1;
            }
            *r.by_ms_level.entry(s.ms_level).or_default() += 1;
            r.dropped_peaks += remarks.peaks;
            r.denoised_peaks += remarks.denoised;
            if remarks.profile {
                first = r.empty_profile_only == 0;
                r.empty_profile_only += 1;
            }
            if s.ms_level > 1 && s.precursors.iter().all(|p| p.selected_mz.is_none()) {
                r.msn_without_precursor_mz += 1;
            }
        });
        first
    }

    /// Add the reader's warnings to the notes, each once.
    pub(crate) fn warnings(&self, messages: Vec<String>) {
        if !messages.is_empty() {
            self.with(|r| add_warnings(r, messages));
        }
    }

    pub(crate) fn failed(&self, kind: String) {
        self.with(|r| {
            r.failed += 1;
            *r.failures.entry(kind).or_default() += 1;
        });
    }

    pub(crate) fn snapshot(&self) -> ReadReport {
        let mut report = self
            .report
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let wavelengths = self.wavelengths.load(Relaxed);
        if wavelengths > 0 {
            report.notes.push(format!(
                "{wavelengths} of the spectra read are of a diode array detector (ms_level 0): mz holds wavelengths in nm"
            ));
        }
        report
    }
}
