//! ddaPASEF runs with one MS2 spectrum per precursor
//! ([`DdaPasefMs2::PerPrecursor`](crate::DdaPasefMs2::PerPrecursor)).
//!
//! The per-frame run stays underneath: it gives the MS1 frames, and the metadata of a merged
//! spectrum are those of the precursor's per-frame spectra.

use crate::adapters::bruker::SpectrumListBruker;
use crate::adapters::bruker::tims::{
    Backend as Acquisition, CompassData, PasefKind, Tdf, normalized_intensity,
};
use crate::msc::MscBackend;
use crate::spectrum::{IonMobilityArray, IonMobilityUnit, Spectrum};
use crate::{Backend, Error, Format, PrecursorMergingSettings, Remarks, Result};
use rawbridge_bruker::tdf::{PrecursorMerging, PrecursorSpectra, TdfReader};
use rawbridge_msdata::model::DetailLevel;
use std::borrow::{Borrow, Cow};
use std::collections::HashMap;
use std::sync::Arc;

/// The TDF part of an open run.
struct OpenTdf(Arc<CompassData>);

fn tdf_of(data: &CompassData) -> Option<&Tdf> {
    match &data.backend {
        Acquisition::Tdf(tdf) => Some(tdf),
        Acquisition::Tsf(_) => None,
    }
}

impl OpenTdf {
    fn tdf(&self) -> &Tdf {
        tdf_of(&self.0).expect("checked by PerPrecursorBackend::new")
    }
}

impl Borrow<TdfReader> for OpenTdf {
    fn borrow(&self) -> &TdfReader {
        &self.tdf().reader
    }
}

/// One spectrum of the run.
enum Entry {
    /// The per-frame run's spectrum at this index.
    Frame(usize),
    Precursor(Merged),
}

struct Merged {
    /// Index in [`PrecursorSpectra`].
    at: usize,
    native_id: String,
    /// The per-frame spectra of the precursor.
    parts: Vec<usize>,
    /// The survey frame's spectrum in the per-frame run; `None` for a survey frame without peaks.
    survey: Option<usize>,
}

pub(crate) struct PerPrecursorBackend {
    per_frame: MscBackend,
    tdf: OpenTdf,
    spectra: PrecursorSpectra<OpenTdf>,
    entries: Vec<Entry>,
    centroided: bool,
    /// Precursors without a spectrum, and why.
    excluded: [(&'static str, usize); 2],
}

/// `per_frame` with its MS2 spectra merged per precursor; unchanged, with a note, when it is not a
/// ddaPASEF run.
pub(crate) fn per_precursor(
    per_frame: MscBackend,
    settings: PrecursorMergingSettings,
) -> Result<Box<dyn Backend>> {
    let list = per_frame.unfiltered.as_any();
    let data = list
        .downcast_ref::<SpectrumListBruker>()
        .map(|list| list.data.clone());
    let data = data.filter(|data| tdf_of(data).is_some_and(|tdf| tdf.kind == PasefKind::Dda));
    let Some(data) = data else {
        let mut per_frame = per_frame;
        per_frame.notes.push(
            "bruker.ddapasef_ms2 has no effect: this is not a ddaPASEF acquisition".to_string(),
        );
        return Ok(Box::new(per_frame));
    };
    Ok(Box::new(PerPrecursorBackend::new(
        per_frame, data, settings,
    )?))
}

impl PerPrecursorBackend {
    fn new(
        per_frame: MscBackend,
        data: Arc<CompassData>,
        settings: PrecursorMergingSettings,
    ) -> Result<Self> {
        let merging = PrecursorMerging {
            smoothing_window: settings.smoothing_window,
            centroiding_window: settings.centroiding_window,
        };
        let spectra =
            PrecursorSpectra::new(OpenTdf(data.clone()), merging).map_err(|e| Error::Reader {
                path: per_frame.path.clone(),
                format: Format::BrukerTdf,
                message: e.to_string(),
            })?;
        let tdf = OpenTdf(data);
        let (entries, excluded) = entries(tdf.tdf(), &spectra);
        Ok(Self {
            per_frame,
            tdf,
            spectra,
            entries,
            centroided: settings.centroiding_window > 0,
            excluded,
        })
    }

    fn error(&self, index: usize, message: impl ToString) -> Error {
        Error::Spectrum {
            path: self.per_frame.path.clone(),
            index,
            message: message.to_string(),
        }
    }

    fn merged(&self, index: usize, merged: &Merged, peaks: bool) -> Result<Spectrum> {
        let tdf = self.tdf.tdf();
        let failed = |e: rawbridge_msdata::io::Error| self.error(index, e);
        let &last = merged
            .parts
            .last()
            .ok_or_else(|| self.error(index, "a precursor without spectra"))?;
        // The precursor and its isolation: those of the last frame, as in Sage Plus. This detail
        // level does not decode the frame.
        let part = self
            .per_frame
            .unfiltered
            .spectrum_with_detail(last, DetailLevel::FastMetadata)
            .map_err(|e| self.error(index, e))?;
        let mut out = crate::msc::convert(&part);
        out.index = index;
        out.native_id.clone_from(&merged.native_id);
        out.centroided = self.centroided;
        out.metadata_only = !peaks;
        // Those of the per-frame spectrum are of its whole frame.
        (out.tic, out.base_peak_mz, out.base_peak_intensity) = (None, None, None);

        let parent = self.spectra.precursor(merged.at).and_then(|p| p.parent);
        out.rt = parent
            .and_then(|id| tdf.reader.frame(id))
            .ok_or_else(|| self.error(index, "the precursor's survey frame is not in the file"))?
            .retention_time_seconds;
        let survey = merged.survey.and_then(|at| self.per_frame.native_id(at));
        for precursor in &mut out.precursors {
            precursor.spectrum_ref = survey.as_deref().map(str::to_string);
        }
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for &at in &merged.parts {
            let part = tdf.combined[at];
            // 1/K0 falls with the scan number
            let k0 = |scan: u32| tdf.one_over_k0(part.frame, f64::from(scan)).map_err(failed);
            low = low.min(k0(part.end.saturating_sub(1))?);
            high = high.max(k0(part.begin)?);
        }
        out.ion_mobility_range = Some((low, high));
        if peaks {
            self.add_peaks(index, merged.at, &mut out)?;
        }
        Ok(out)
    }

    fn add_peaks(&self, index: usize, at: usize, out: &mut Spectrum) -> Result<()> {
        let tdf = self.tdf.tdf();
        let mut total = 0;
        // The rule of the per-frame spectra, point by point.
        let intensity = |frame: u64, count: u32| {
            let time = tdf
                .reader
                .frame(frame)
                .and_then(|info| info.accumulation_time_ms);
            let value = match time {
                Some(time) if tdf.normalize_intensity => normalized_intensity(count, time) as u64,
                _ => u64::from(count),
            };
            total += value;
            value
        };
        let spectrum = self
            .spectra
            .get_scaled(at, intensity)
            .map_err(|e| self.error(index, e))?;
        out.mz = self
            .spectra
            .mz(&spectrum)
            .map_err(|e| self.error(index, e))?;
        out.intensity = spectrum.intensities.iter().map(|&i| i as f32).collect();
        out.tic = Some(total as f64);
        let base = (0..out.mz.len())
            .rev()
            .max_by_key(|&i| spectrum.intensities[i]);
        out.base_peak_mz = base.map(|i| out.mz[i]);
        out.base_peak_intensity = base.map(|i| spectrum.intensities[i] as f64);
        out.ion_mobility = Some(IonMobilityArray {
            values: spectrum.one_over_k0,
            unit: IonMobilityUnit::InverseK0VsPerCm2,
        });
        Ok(())
    }
}

/// The spectra of the run: those of the per-frame run that have no precursor, in their order, and
/// each precursor after its survey frame.
fn entries(
    tdf: &Tdf,
    spectra: &PrecursorSpectra<OpenTdf>,
) -> (Vec<Entry>, [(&'static str, usize); 2]) {
    let mut parts: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut frame_spectra: HashMap<u32, usize> = HashMap::new();
    // (frame position, frame before its precursors, order among equals)
    let mut entries: Vec<((u32, bool, usize), Entry)> = Vec::new();
    for (at, combined) in tdf.combined.iter().enumerate() {
        let window = combined
            .window
            .map(|k| &tdf.frames[combined.frame as usize].windows[k as usize]);
        match window.and_then(|window| window.isolation.precursor_id) {
            Some(id) => parts.entry(id).or_default().push(at),
            None => {
                frame_spectra.entry(combined.frame).or_insert(at);
                entries.push(((combined.frame, false, at), Entry::Frame(at)));
            }
        }
    }
    let (mut no_peaks, mut no_row) = (0, 0);
    for at in 0..spectra.len() {
        let Some(precursor) = spectra.precursor(at) else {
            no_row += 1;
            continue;
        };
        let Some(parts) = parts.remove(&precursor.id) else {
            no_peaks += 1;
            continue;
        };
        let survey = precursor
            .parent
            .and_then(|id| tdf.frame_pos.get(&id).copied());
        // Without its survey frame the spectrum is an error when read; it still has a place.
        let after = survey.unwrap_or(tdf.combined[parts[0]].frame);
        let merged = Merged {
            at,
            native_id: format!("precursor={}", precursor.id),
            parts,
            survey: survey.and_then(|pos| frame_spectra.get(&pos).copied()),
        };
        entries.push(((after, true, at), Entry::Precursor(merged)));
    }
    entries.sort_by_key(|(place, _)| *place);
    let excluded = [
        (
            "ddaPASEF precursors isolated only in frames without peaks",
            no_peaks,
        ),
        (
            "ddaPASEF precursor ids that are not in the Precursors table",
            no_row,
        ),
    ];
    (entries.into_iter().map(|(_, e)| e).collect(), excluded)
}

impl Backend for PerPrecursorBackend {
    fn len(&self) -> usize {
        self.entries.len()
    }

    fn get(&self, index: usize, peaks: bool) -> Result<(Spectrum, Remarks)> {
        match &self.entries[index] {
            Entry::Frame(at) => {
                let (mut spectrum, remarks) = self.per_frame.get(*at, peaks)?;
                spectrum.index = index;
                Ok((spectrum, remarks))
            }
            Entry::Precursor(merged) => {
                let spectrum = self.merged(index, merged, peaks)?;
                Ok((spectrum, Remarks::default()))
            }
        }
    }

    fn native_id(&self, index: usize) -> Option<Cow<'_, str>> {
        match &self.entries[index] {
            Entry::Frame(at) => self.per_frame.native_id(*at),
            Entry::Precursor(merged) => Some(merged.native_id.as_str().into()),
        }
    }

    fn ms_level(&self, index: usize) -> Option<u8> {
        match &self.entries[index] {
            Entry::Frame(at) => self.per_frame.ms_level(*at),
            Entry::Precursor(_) => Some(2),
        }
    }

    fn describe(&self, report: &mut crate::ReadReport) {
        self.per_frame.describe(report);
        for (why, n) in self.excluded.iter().filter(|(_, n)| *n > 0) {
            report.excluded.insert((*why).to_string(), *n);
        }
        report
            .notes
            .push("ddaPASEF MS2 spectra are merged per precursor (bruker.ddapasef_ms2)".into());
    }
}
