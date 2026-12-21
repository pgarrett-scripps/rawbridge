// Ported from ProteoWizard pwiz/analysis/demux/IPrecursorMaskCodec.hpp and PrecursorMaskCodec.hpp/.cpp
// at ed8dc8a (Apache-2.0). See NOTICE.

//! Interprets the precursor isolation scheme of a multiplexed run and builds design-matrix rows.
//! pwiz: `PrecursorMaskCodec` (the only `IPrecursorMaskCodec`), `IsoWindowHasher`, `DemuxWindow`,
//! `IsolationWindow`.

use super::helpers::{
    prec_to_string, precursor_lower_offset, precursor_mz_high, precursor_mz_low, precursor_target,
    precursor_upper_offset, string_to_float_less,
};
use crate::msvc_sort::msvc_sort;
use rawbridge_msdata::model::{Error, MS_ms_level, Precursor, Result, Spectrum, SpectrumList};
use std::collections::{BTreeMap, BTreeSet};

/// pwiz `MZHash`.
pub(super) type MzHash = u64;

/// pwiz `IsoWindowHasher::Hash`: `llround(mz * 1e8)` as an unsigned integer.
pub(super) fn hash(mz: f64) -> MzHash {
    (mz * 100000000.0).round() as i64 as u64
}

/// pwiz `DemuxWindow`: hashed isolation window boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DemuxWindow {
    /// pwiz `mzLow`.
    pub mz_low: MzHash,
    /// pwiz `mzHigh`.
    pub mz_high: MzHash,
}

impl DemuxWindow {
    /// pwiz `DemuxWindow(const Precursor&)`.
    pub fn from_precursor(p: &Precursor) -> Result<Self> {
        let target = precursor_target(p)?;
        let mz_low = hash(target - precursor_lower_offset(p)?);
        let mz_high = hash(target + precursor_upper_offset(p)?);
        Ok(DemuxWindow { mz_low, mz_high })
    }

    /// pwiz `ContainsCenter`: `llround(inner.mzLow + (inner.mzHigh - inner.mzLow) / 2.0)`.
    pub fn contains_center(&self, inner: &DemuxWindow) -> bool {
        let half = inner.mz_high.wrapping_sub(inner.mz_low) as f64 / 2.0;
        let center = (inner.mz_low as f64 + half).round() as i64 as u64;
        center >= self.mz_low && center <= self.mz_high
    }
}

/// pwiz `IsolationWindow`: full-precision boundaries plus their hashed window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct IsolationWindow {
    /// pwiz `lowMz`.
    pub low_mz: f64,
    /// pwiz `highMz`.
    pub high_mz: f64,
    /// pwiz `demuxWindow`.
    pub demux_window: DemuxWindow,
}

impl IsolationWindow {
    /// pwiz `IsolationWindow(const Precursor&)`.
    pub fn from_precursor(p: &Precursor) -> Result<Self> {
        Ok(IsolationWindow {
            low_mz: precursor_mz_low(p)?,
            high_mz: precursor_mz_high(p)?,
            demux_window: DemuxWindow::from_precursor(p)?,
        })
    }

    /// pwiz `IsolationWindow(double mzLow, double mzHigh)`.
    pub fn new(low_mz: f64, high_mz: f64) -> Self {
        IsolationWindow {
            low_mz,
            high_mz,
            demux_window: DemuxWindow {
                mz_low: hash(low_mz),
                mz_high: hash(high_mz),
            },
        }
    }
}

/// pwiz `PrecursorMaskCodec::Params`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CodecParams {
    /// pwiz `variableFill`.
    pub variable_fill: bool,
    /// pwiz `minimumWindowSize`.
    pub minimum_window_size: f64,
    /// pwiz `removeNonOverlappingEdges`.
    pub remove_non_overlapping_edges: bool,
}

impl Default for CodecParams {
    fn default() -> Self {
        CodecParams {
            variable_fill: false,
            minimum_window_size: 0.2,
            remove_non_overlapping_edges: false,
        }
    }
}

/// pwiz `PrecursorMaskCodec`.
#[derive(Clone, Debug)]
pub(super) struct PrecursorMaskCodec {
    isolation_windows: Vec<IsolationWindow>,
    edge_windows_to_remove: Vec<usize>,
    spectra_per_cycle: usize,
    precursors_per_spectrum: usize,
    overlaps_per_spectrum: usize,
    params: CodecParams,
}

/// `DemuxBoundary`: a boundary m/z and its hash (ordered and compared by hash only).
#[derive(Clone, Copy, Debug)]
struct DemuxBoundary {
    mz: f64,
    mz_hash: MzHash,
}

impl DemuxBoundary {
    fn new(mz: f64) -> Self {
        DemuxBoundary {
            mz,
            mz_hash: hash(mz),
        }
    }
}

/// C++ `ostream << double` with the default precision (6 significant digits, `%g` style).
fn ostream_double(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x}");
    }
    let exp = x.abs().log10().floor() as i32;
    if (-5..6).contains(&exp) {
        let decimals = (5 - exp).max(0) as usize;
        let s = format!("{x:.decimals$}");
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        }
    } else {
        format!("{x:.5e}")
    }
}

impl PrecursorMaskCodec {
    /// pwiz `PrecursorMaskCodec(slPtr, p)`: reads the isolation scheme (`ReadDemuxScheme`).
    pub fn new(sl: &dyn SpectrumList, params: CodecParams) -> Result<Self> {
        let mut pmc = PrecursorMaskCodec {
            isolation_windows: Vec::new(),
            edge_windows_to_remove: Vec::new(),
            spectra_per_cycle: 0,
            precursors_per_spectrum: 0,
            overlaps_per_spectrum: 0,
            params,
        };
        pmc.isolation_windows = pmc.identify_cycle(sl)?;
        let windows = std::mem::take(&mut pmc.isolation_windows);
        pmc.isolation_windows = pmc.identify_overlap(windows)?;
        Ok(pmc)
    }

    /// pwiz `IdentifyCycle`.
    fn identify_cycle(&mut self, sl: &dyn SpectrumList) -> Result<Vec<IsolationWindow>> {
        const MISSING: &str = "IdentifyCycle() MS2 spectrum is missing precursor information.";
        let mut precursor_map: BTreeMap<String, Precursor> = BTreeMap::new();
        self.precursors_per_spectrum = 0;
        let size = sl.size();
        let mut index = 0;
        let mut found_at_least_one_ms2 = false;
        while index < size {
            let spec = sl.spectrum(index, false)?;
            if spec.cv_param(MS_ms_level).value_as::<i32>()? == 2 {
                if spec.precursors.is_empty() {
                    return Err(Error::runtime(MISSING));
                }
                self.precursors_per_spectrum = spec.precursors.len();
                found_at_least_one_ms2 = true;
                break;
            }
            index += 1;
        }
        if !found_at_least_one_ms2 {
            return Err(Error::runtime(
                "IdentifyCycle() No MS2 scans found for this experiment.",
            ));
        }
        let mut mapped_already = 0usize;
        while index < size && mapped_already <= 2 * precursor_map.len() {
            let spec = sl.spectrum(index, false)?;
            index += 1;
            if spec.cv_param(MS_ms_level).value_as::<i32>()? != 2 {
                continue;
            }
            if spec.precursors.is_empty() {
                return Err(Error::runtime(MISSING));
            }
            if spec.precursors.len() != self.precursors_per_spectrum {
                return Err(Error::runtime(
                    "IdentifyCycle() Number of precursors is varying between individual MS2 scans. Cannot infer demultiplexing scheme.",
                ));
            }
            for p in &spec.precursors {
                let mz_string = prec_to_string(p)?;
                if let std::collections::btree_map::Entry::Vacant(e) =
                    precursor_map.entry(mz_string)
                {
                    mapped_already = 0;
                    e.insert(p.clone());
                } else {
                    mapped_already += 1;
                }
            }
        }
        if mapped_already <= 2 * precursor_map.len() {
            return Err(Error::runtime(
                "IdentifyCycle() Could not determine demultiplexing scheme. Too few spectra to determine the number of precursor windows.",
            ));
        }

        let keys: Vec<&String> = precursor_map.keys().collect();
        let mut order: Vec<usize> = (0..keys.len()).collect();
        msvc_sort(&mut order, &mut |&a, &b| {
            string_to_float_less(keys[a], keys[b])
        });
        let mut demux_windows = Vec::with_capacity(keys.len());
        for i in order {
            demux_windows.push(IsolationWindow::from_precursor(&precursor_map[keys[i]])?);
        }
        if self.precursors_per_spectrum == 0 {
            return Err(Error::runtime(
                "IdentifyCycle() Number of precursors per spectrum is 0.",
            ));
        }
        self.spectra_per_cycle = demux_windows.len() / self.precursors_per_spectrum;
        if self.spectra_per_cycle == 0 {
            return Err(Error::runtime(
                "IdentifyCycle() Number of spectra per cycle is 0.",
            ));
        }
        Ok(demux_windows)
    }

    /// pwiz `IdentifyOverlap`.
    fn identify_overlap(
        &mut self,
        isolation_windows: Vec<IsolationWindow>,
    ) -> Result<Vec<IsolationWindow>> {
        if isolation_windows.len() <= 1 {
            return Ok(isolation_windows);
        }
        let minimum_window_size = hash(self.params.minimum_window_size);

        // std::set<DemuxBoundary> ordered by hash; the first inserted boundary of a hash wins
        let mut seen: BTreeSet<MzHash> = BTreeSet::new();
        let mut boundaries: Vec<DemuxBoundary> = Vec::new();
        for w in &isolation_windows {
            for mz in [w.low_mz, w.high_mz] {
                let b = DemuxBoundary::new(mz);
                if seen.insert(b.mz_hash) {
                    boundaries.push(b);
                }
            }
        }
        boundaries.sort_by_key(|b| b.mz_hash);

        let mut exact_boundaries: Vec<DemuxBoundary> = Vec::new();
        let mut low = 0usize;
        let mut high = 1usize;
        while high != boundaries.len() {
            if boundaries[high].mz_hash - boundaries[low].mz_hash > minimum_window_size {
                exact_boundaries.push(DemuxBoundary::new(boundaries[low].mz));
            } else {
                let average_mz = (boundaries[high].mz + boundaries[low].mz) / 2.0;
                exact_boundaries.push(DemuxBoundary::new(average_mz));
                high += 1;
                low += 1;
                if high == boundaries.len() {
                    // pwiz then increments its set iterator past end(): undefined behaviour
                    return Err(Error::runtime(format!(
                        "[demultiplex] the two highest isolation window boundaries ({}, {}) are closer than minWindowSize; ProteoWizard's IdentifyOverlap() has undefined behaviour for this scheme",
                        boundaries[low - 1].mz,
                        boundaries[low].mz
                    )));
                }
            }
            high += 1;
            low += 1;
        }
        exact_boundaries.push(DemuxBoundary::new(boundaries[low].mz));

        let possible_windows: Vec<IsolationWindow> = exact_boundaries
            .windows(2)
            .map(|p| IsolationWindow::new(p[0].mz, p[1].mz))
            .collect();

        // std::multiset<IsolationWindow> ordered by demuxWindow.mzLow; equal keys keep insertion order
        let mut used_windows: BTreeMap<MzHash, Vec<IsolationWindow>> = BTreeMap::new();
        for w in &isolation_windows {
            for sub in &possible_windows {
                if w.demux_window.contains_center(&sub.demux_window) {
                    used_windows
                        .entry(sub.demux_window.mz_low)
                        .or_default()
                        .push(*sub);
                }
            }
        }

        let mut max_count = 0usize;
        let mut return_windows: Vec<IsolationWindow> = Vec::new();
        if self.params.remove_non_overlapping_edges {
            for group in used_windows.values() {
                max_count = max_count.max(group.len());
            }
            for group in used_windows.values() {
                let first = group[0];
                if group.len() != max_count {
                    eprintln!(
                        "Dropping non-overlapping edge isolation window: {}, {}",
                        ostream_double(first.low_mz),
                        ostream_double(first.high_mz)
                    );
                    self.edge_windows_to_remove.push(return_windows.len());
                }
                return_windows.push(first);
            }
        } else {
            for group in used_windows.values() {
                max_count = max_count.max(group.len());
                return_windows.push(group[0]);
            }
        }
        self.overlaps_per_spectrum = max_count;
        if self.overlaps_per_spectrum == 0 {
            return Err(Error::runtime(
                "IdentifyOverlap() Number of demux windows is 0.",
            ));
        }
        Ok(return_windows)
    }

    /// pwiz `SpectrumToIndices`: design-matrix columns of the demux windows inside the spectrum's
    /// precursor windows, in precursor (m/z) order.
    pub fn spectrum_to_indices(&self, spectrum: &Spectrum) -> Result<Vec<usize>> {
        if spectrum.precursors.len() != self.precursors_per_spectrum {
            return Err(Error::runtime(
                "SpectrumToIndices() Number of precursors in this spectrum differ from the number expected for this demultiplexing scheme.",
            ));
        }
        let mut overlapping: Vec<DemuxWindow> = spectrum
            .precursors
            .iter()
            .map(DemuxWindow::from_precursor)
            .collect::<Result<_>>()?;
        msvc_sort(&mut overlapping, &mut |a, b| a.mz_low < b.mz_low);
        let mut indices = Vec::new();
        let mut search_lower_bound = 0usize;
        for window in &overlapping {
            let mut search = search_lower_bound;
            while search < self.isolation_windows.len() {
                let candidate = &self.isolation_windows[search].demux_window;
                if window.mz_high <= candidate.mz_low {
                    break;
                }
                if window.contains_center(candidate) {
                    indices.push(search);
                    search_lower_bound = search + 1;
                }
                search += 1;
            }
        }
        if indices.len() != self.overlaps_per_spectrum * self.precursors_per_spectrum {
            return Err(Error::runtime(
                "SpectrumToIndices() Number of demultiplexing windows changed. Minimum window size or window boundary tolerance may be set too low.",
            ));
        }
        Ok(indices)
    }

    /// pwiz `GetMask` (template): the `(column, value)` assignments of the design-matrix row of
    /// `spectrum`, in pwiz's write order. Columns may exceed [`Self::demux_block_size`]; pwiz
    /// writes those past the end of its row (see the callers).
    pub fn mask_assignments(&self, spectrum: &Spectrum, weight: f64) -> Result<Vec<(usize, f64)>> {
        let indices = self.spectrum_to_indices(spectrum)?;
        let mut out = Vec::new();
        if self.params.variable_fill {
            let demux_windows: Vec<DemuxWindow> = indices
                .iter()
                .map(|&i| self.isolation_windows[i].demux_window)
                .collect();
            for p in &spectrum.precursors {
                let precursor_window = DemuxWindow::from_precursor(p)?;
                for (i, w) in demux_windows.iter().enumerate() {
                    if precursor_window.contains_center(w) {
                        let fill = p.user_param("MultiFillTime").value_as::<f64>()?;
                        out.push((indices[i], weight * fill / 1000.0));
                        break;
                    }
                }
            }
        } else {
            for index in indices {
                out.push((index, weight));
            }
        }
        Ok(out)
    }

    /// pwiz `GetIsolationWindow(i)`.
    pub fn isolation_window(&self, i: usize) -> Result<IsolationWindow> {
        self.isolation_windows.get(i).copied().ok_or_else(|| {
            Error::runtime(format!(
                "[demultiplex] demux window index {i} out of range ({} windows)",
                self.isolation_windows.len()
            ))
        })
    }

    /// pwiz `GetNumDemuxWindows`.
    pub fn num_demux_windows(&self) -> usize {
        self.isolation_windows.len()
    }

    /// pwiz `GetDemuxWindowEdgesRemoved`.
    pub fn demux_window_edges_removed(&self) -> &[usize] {
        &self.edge_windows_to_remove
    }

    /// pwiz `GetSpectraPerCycle`.
    pub fn spectra_per_cycle(&self) -> usize {
        self.spectra_per_cycle
    }

    /// pwiz `GetPrecursorsPerSpectrum`.
    pub fn precursors_per_spectrum(&self) -> usize {
        self.precursors_per_spectrum
    }

    /// pwiz `GetOverlapsPerCycle`.
    pub fn overlaps_per_cycle(&self) -> usize {
        self.overlaps_per_spectrum
    }

    /// pwiz `GetDemuxBlockSize`.
    pub fn demux_block_size(&self) -> usize {
        self.spectra_per_cycle * self.precursors_per_spectrum * self.overlaps_per_spectrum
    }
}
