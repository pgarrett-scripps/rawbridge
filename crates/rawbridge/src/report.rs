//! Per-run read report: what was read, what was skipped and why.

use crate::Format;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// What a run has read so far.
///
/// The counts are of reads, not of different spectra: a spectrum read twice counts twice. They
/// cover [`crate::Run::get`], [`crate::Run::spectra`] and everything else that returns spectra.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ReadReport {
    /// The detected format.
    pub format: Option<Format>,
    /// Spectra in the run (`Run::len`).
    pub spectra: usize,
    /// Reads that returned a spectrum with peaks: a spectrum read twice counts twice.
    pub read: usize,
    /// Reads without peaks: [`crate::Run::get_metadata`], [`crate::Run::headers`], or by setting (Thermo
    /// MS1 with `decode_ms1 = false`).
    pub metadata_only: usize,
    /// Both kinds of reads, by MS level.
    pub by_ms_level: BTreeMap<u8, usize>,
    /// Reads that failed and returned an error.
    pub failed: usize,
    /// Each kind of failure (its message with the digits masked) and its number of reads.
    pub failures: BTreeMap<String, usize>,
    /// Reads of a spectrum that [`Settings::peak_picking`](crate::Settings::peak_picking) centroided.
    /// The notes name the algorithm.
    #[serde(default)]
    pub centroided: usize,
    /// Peaks the reader dropped for an invalid m/z or intensity, over all reads.
    pub dropped_peaks: usize,
    /// Peaks removed by the rules of [`Settings::denoise`](crate::Settings::denoise), over all reads.
    #[serde(default)]
    pub denoised_peaks: usize,
    /// Reads returned without peaks although the file has a profile signal for them: Thermo
    /// ion-trap scans, mostly zoom scans, stored without centroids. With
    /// [`PeakPickingSettings::enabled`](crate::PeakPickingSettings::enabled) they are centroided
    /// instead and not counted here.
    #[serde(default)]
    pub empty_profile_only: usize,
    /// Reads of an MSn spectrum without a selected ion m/z, all-ion fragmentation spectra included (see
    /// [`Precursor::selected_mz`](crate::Precursor::selected_mz)).
    pub msn_without_precursor_mz: usize,
    /// Scans that exist in the file but are not spectra in this run, and why (e.g. SIM or SRM
    /// scans that msconvert reports as chromatograms under the current settings). Filled at open
    /// when the reader can count them.
    pub excluded: BTreeMap<String, usize>,
    /// How the file was read, in sentences, and every warning of the reader once (from opening the run
    /// and from the spectra read so far), as `warning: ...`.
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
    /// The note about peak picking, without its count.
    picker: Option<String>,
}

impl Recorder {
    pub(crate) fn new(report: ReadReport, picker: Option<String>) -> Self {
        Recorder {
            picker,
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
            r.centroided += usize::from(remarks.picked);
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
        if let Some(picker) = &self.picker {
            let n = report.centroided;
            report.notes.push(format!("{picker}: {n} so far."));
        }
        let wavelengths = self.wavelengths.load(Relaxed);
        if wavelengths > 0 {
            report.notes.push(format!(
                "{wavelengths} of the spectra read are of a diode array detector (ms_level 0): mz holds wavelengths in nm"
            ));
        }
        report
    }
}
