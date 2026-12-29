//! Per-run read report: what was read, what was skipped and why.

use crate::Format;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What a run has read so far.
///
/// Every spectrum counts once, at the best it was read: with peaks, else without, else failed. Reading
/// it again adds nothing to any count. A failed read of peaks is thus not counted when the spectrum's
/// metadata could be read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ReadReport {
    /// The detected format.
    pub format: Option<Format>,
    /// Spectra in the run (`Run::len`).
    pub spectra: usize,
    /// Spectra returned with peaks.
    pub read: usize,
    /// Spectra returned only without peaks: by [`crate::Run::get_metadata`] or [`crate::Run::headers`], or
    /// by setting ([`Settings::decode_ms1`](crate::Settings::decode_ms1)).
    pub metadata_only: usize,
    /// Spectra returned with or without peaks, by MS level.
    pub by_ms_level: BTreeMap<u8, usize>,
    /// Spectra that could not be read.
    pub failed: usize,
    /// Each kind of failure (its message with the digits masked) and its number of
    /// spectra.
    pub failures: BTreeMap<String, usize>,
    /// Spectra that [`Settings::peak_picking`](crate::Settings::peak_picking) centroided.
    /// The notes name the algorithm.
    #[serde(default)]
    pub centroided: usize,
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

/// The best a spectrum was read so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
enum State {
    NotRead,
    Failed,
    Metadata,
    Peaks,
}

#[derive(Debug)]
struct Counts {
    report: ReadReport,
    /// One per spectrum: a run can have millions.
    states: Vec<State>,
    /// The kind of failure of each spectrum in [`State::Failed`].
    failures: HashMap<usize, Arc<str>>,
}

#[derive(Debug)]
pub(crate) struct Recorder {
    counts: Mutex<Counts>,
    /// The note about peak picking, without its count.
    picker: Option<String>,
}

impl Recorder {
    /// For a run of `report.spectra` spectra.
    pub(crate) fn new(report: ReadReport, picker: Option<String>) -> Self {
        Recorder {
            counts: Mutex::new(Counts {
                states: vec![State::NotRead; report.spectra],
                report,
                failures: HashMap::new(),
            }),
            picker,
        }
    }

    fn counts(&self) -> MutexGuard<'_, Counts> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Count the spectrum at `index`, which was read. True for the first one whose profile was left
    /// out.
    pub(crate) fn ok(&self, index: usize, s: &crate::Spectrum, remarks: crate::Remarks) -> bool {
        let state = if s.metadata_only {
            State::Metadata
        } else {
            State::Peaks
        };
        let mut counts = self.counts();
        let before = counts.states[index];
        if before >= state {
            return false;
        }
        counts.states[index] = state;
        let failure = match before {
            State::Failed => counts.failures.remove(&index),
            _ => None,
        };
        let r = &mut counts.report;
        if let Some(kind) = failure {
            r.failed -= 1;
            if let Some(n) = r.failures.get_mut(&*kind) {
                *n -= 1;
            }
            r.failures.retain(|_, n| *n > 0);
        }
        if before == State::Metadata {
            r.metadata_only -= 1;
        } else {
            // what the metadata tell
            *r.by_ms_level.entry(s.ms_level).or_default() += 1;
            if s.ms_level > 1 && s.precursors.iter().all(|p| p.selected_mz.is_none()) {
                r.msn_without_precursor_mz += 1;
            }
        }
        if state == State::Metadata {
            r.metadata_only += 1;
            return false;
        }
        r.read += 1;
        r.dropped_peaks += remarks.peaks;
        r.denoised_peaks += remarks.denoised;
        r.centroided += usize::from(remarks.picked);
        r.empty_profile_only += usize::from(remarks.profile);
        remarks.profile && r.empty_profile_only == 1
    }

    /// Add the reader's warnings to the notes, each once.
    pub(crate) fn warnings(&self, messages: Vec<String>) {
        if !messages.is_empty() {
            add_warnings(&mut self.counts().report, messages);
        }
    }

    /// Count the spectrum at `index`, which could not be read.
    pub(crate) fn failed(&self, index: usize, kind: &str) {
        let mut counts = self.counts();
        if counts.states[index] != State::NotRead {
            return;
        }
        counts.states[index] = State::Failed;
        counts.report.failed += 1;
        *counts.report.failures.entry(kind.into()).or_default() += 1;
        // a cut file fails for thousands of spectra in the same words
        let same = counts.failures.values().next().filter(|k| ***k == *kind);
        let kind = same.cloned().unwrap_or_else(|| kind.into());
        counts.failures.insert(index, kind);
    }

    pub(crate) fn snapshot(&self) -> ReadReport {
        let mut report = self.counts().report.clone();
        if let Some(picker) = &self.picker {
            let n = report.centroided;
            report.notes.push(format!("{picker}: {n} so far."));
        }
        // no mass spectrum has MS level 0
        if let Some(wavelengths) = report.by_ms_level.get(&0) {
            report.notes.push(format!(
                "{wavelengths} of the spectra read are of a diode array detector (ms_level 0): mz holds wavelengths in nm"
            ));
        }
        report
    }
}
