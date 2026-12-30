// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_Demux.hpp/.cpp,
// SpectrumListFactory.cpp (filterCreator_demux), pwiz/analysis/demux/DemuxSolver.hpp/.cpp and
// DemuxDataProcessingStrings.hpp at ed8dc8a (Apache-2.0). See NOTICE.
// The NNLS solver (demultiplex/nnls.rs) is MPL-2.0, ported from Eigen via pwiz libraries/Eigen/nnls.h.

//! `demultiplex`: splits MSX-multiplexed or overlapping-window DIA spectra into one spectrum per
//! demultiplexed isolation window by solving a non-negative least-squares problem over nearby
//! spectra. pwiz: `SpectrumList_Demux`.
//!
//! | pwiz | here |
//! | --- | --- |
//! | `SpectrumList_Demux` (+ `Impl`, `IndexMapper`) | [`SpectrumListDemux`] |
//! | `PrecursorMaskCodec` | `codec` |
//! | `MSXDemultiplexer`, `OverlapDemultiplexer` | `demultiplexers` |
//! | `SpectrumPeakExtractor` | `extractor` |
//! | `NNLSSolver` / Eigen `NNLS` | `nnls` (MPL-2.0) |
//! | `CubicHermiteSpline` / `cSpline` | `spline` |
//! | `SpectrumListCache` (MRU, 1000 spectra) | `SpectrumCache` |

mod codec;
mod demultiplexers;
mod extractor;
mod helpers;
mod matrix;
mod nnls;
#[cfg(test)]
mod nnls_textbook;
mod spline;
#[cfg(test)]
mod tests;

use crate::args::{LocaleBool, parse_key_value_pair, trim};
use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::mz_tolerance::{MzTolerance, MzUnits};
use crate::peak_filter::append_processing_method;
use codec::{CodecParams, IsolationWindow, PrecursorMaskCodec};
use demultiplexers::{Demultiplexer, MsxParams, OverlapParams};
use helpers::{id_tokens, precursor_mz_high, precursor_mz_low, try_get_ms_level};
use matrix::Mat;
use nnls::NnlsSolver;
use rawbridge_msdata::model::{
    DetailLevel, Error, MS_data_processing, MS_isolation_window_lower_offset,
    MS_isolation_window_target_m_z, MS_isolation_window_upper_offset, MS_number_of_detector_counts,
    MS_peak_intensity, MS_profile_spectrum, MS_selected_ion_m_z, Spectrum, SpectrumIdentity,
    SpectrumList, SpectrumListPtr, SpectrumListWrapper, SpectrumPtr, UserParam,
};
use rawbridge_msdata::warning::warn;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "demultiplex",
    usage: "massError=<tolerance and units, eg 0.5Da (default 10ppm)> nnlsMaxIter=<int (50)> nnlsEps=<real (1e-10)> noWeighting=<bool (false)> demuxBlockExtra=<real (0)> variableFill=<bool (false)> noSumNormalize=<bool (false)> optimization=<(none)|overlap_only> interpolateRT=<bool (true)> minWindowSize=<real (0.2)> removeNonOverlappingEdges=<bool (false)>",
    details: "Separates overlapping or MSX multiplexed spectra into several demultiplexed spectra by inferring from adjacent multiplexed spectra. Optionally handles variable fill times (for Thermo).",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

/// pwiz `DemuxDataProcessingStrings::kDEMUX_NAME` (SpectrumWorkerThreads looks for it to disable
/// worker threads).
pub const DEMUX_NAME: &str = "Demultiplexing";

/// pwiz `SpectrumList_Demux::Params::Optimization`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemuxOptimization {
    /// pwiz `NONE`: `MSXDemultiplexer`.
    None,
    /// pwiz `OVERLAP_ONLY`: `OverlapDemultiplexer`.
    OverlapOnly,
}

impl DemuxOptimization {
    /// pwiz `stringToOptimization` (BOOST_ENUM `get_by_name_case_insensitive`).
    pub fn parse(s: &str) -> std::result::Result<Self, String> {
        if s.eq_ignore_ascii_case("NONE") {
            Ok(DemuxOptimization::None)
        } else if s.eq_ignore_ascii_case("OVERLAP_ONLY") {
            Ok(DemuxOptimization::OverlapOnly)
        } else {
            Err(format!("no optimization method corresponding to '{s}'"))
        }
    }
}

/// pwiz `SpectrumList_Demux::Params`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemuxParams {
    /// pwiz `massError` (peak extraction window).
    pub mass_error: MzTolerance,
    /// pwiz `demuxBlockExtra`.
    pub demux_block_extra: f64,
    /// pwiz `nnlsMaxIter`.
    pub nnls_max_iter: i32,
    /// pwiz `nnlsEps`.
    pub nnls_eps: f64,
    /// pwiz `applyWeighting`.
    pub apply_weighting: bool,
    /// pwiz `regularizeSums` (parsed; pwiz does not use it).
    pub regularize_sums: bool,
    /// pwiz `variableFill`.
    pub variable_fill: bool,
    /// pwiz `interpolateRetentionTime`.
    pub interpolate_retention_time: bool,
    /// pwiz `optimization`.
    pub optimization: DemuxOptimization,
    /// pwiz `minimumWindowSize`.
    pub minimum_window_size: f64,
    /// pwiz `removeNonOverlappingEdges`.
    pub remove_non_overlapping_edges: bool,
}

impl Default for DemuxParams {
    fn default() -> Self {
        DemuxParams {
            mass_error: MzTolerance::new(10.0, MzUnits::Ppm),
            demux_block_extra: 0.0,
            nnls_max_iter: 50,
            nnls_eps: 1e-10,
            apply_weighting: true,
            regularize_sums: true,
            variable_fill: false,
            interpolate_retention_time: true,
            optimization: DemuxOptimization::None,
            minimum_window_size: 0.2,
            remove_non_overlapping_edges: false,
        }
    }
}

/// pwiz `filterCreator_demux`.
fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut arg = arg.to_string();
    let d = DemuxParams::default();
    let mut p = DemuxParams {
        mass_error: parse_key_value_pair(&mut arg, "massError=", d.mass_error)?,
        nnls_max_iter: parse_key_value_pair::<u32>(
            &mut arg,
            "nnlsMaxIter=",
            d.nnls_max_iter as u32,
        )? as i32,
        nnls_eps: parse_key_value_pair(&mut arg, "nnlsEps=", d.nnls_eps)?,
        apply_weighting: !parse_key_value_pair(
            &mut arg,
            "noWeighting=",
            LocaleBool(!d.apply_weighting),
        )?
        .0,
        demux_block_extra: parse_key_value_pair(&mut arg, "demuxBlockExtra=", d.demux_block_extra)?,
        variable_fill: parse_key_value_pair(
            &mut arg,
            "variableFill=",
            LocaleBool(d.variable_fill),
        )?
        .0,
        regularize_sums: !parse_key_value_pair(
            &mut arg,
            "noSumNormalize=",
            LocaleBool(!d.regularize_sums),
        )?
        .0,
        ..d
    };
    let optimization = parse_key_value_pair(&mut arg, "optimization=", "none".to_string())?;
    p.interpolate_retention_time = parse_key_value_pair(
        &mut arg,
        "interpolateRT=",
        LocaleBool(d.interpolate_retention_time),
    )?
    .0;
    p.minimum_window_size =
        parse_key_value_pair(&mut arg, "minWindowSize=", d.minimum_window_size)?;
    p.remove_non_overlapping_edges = parse_key_value_pair(
        &mut arg,
        "removeNonOverlappingEdges=",
        LocaleBool(d.remove_non_overlapping_edges),
    )?
    .0;
    let rest = trim(&arg);
    if !rest.is_empty() {
        return Err(FilterError::runtime(format!(
            "[demultiplex] unhandled text remaining in argument string: \"{rest}\""
        )));
    }
    if p.mass_error.value <= 0.0 || p.nnls_eps <= 0.0 || p.demux_block_extra < 0.0 {
        return Err(FilterError::user(
            "massError, nnlsEps must be positive real numbers; demuxBlockExtra must be a positive real number or 0",
        ));
    }
    p.optimization = DemuxOptimization::parse(&optimization).map_err(FilterError::runtime)?;
    let demux = SpectrumListDemux::new(inner.clone(), p)?;
    if demux.pmc.num_demux_windows() <= 1 {
        // pwiz writes no MS2 spectrum at all
        warn(
            "[demultiplex] all MS2 spectra have the same isolation window, so there is nothing to demultiplex: the spectra are left as they are",
        );
        return Ok(inner);
    }
    Ok(Arc::new(demux))
}

/// pwiz `SpectrumListCache` in `MemoryMRUCacheMode_MetaDataAndBinaryData` with 1000 entries: the
/// demultiplexer reads the same neighbouring spectra many times.
struct SpectrumCache {
    inner: SpectrumListPtr,
    /// Use clock and cached spectra with their last use.
    entries: Mutex<CacheEntries>,
    /// Most spectra kept (pwiz `max_size()`).
    capacity: usize,
}

/// MRU clock and `index -> (last use, spectrum)`.
type CacheEntries = (u64, HashMap<usize, (u64, SpectrumPtr)>);

impl SpectrumCache {
    const CAPACITY: usize = 1000;

    fn new(inner: SpectrumListPtr) -> Self {
        Self::with_capacity(inner, Self::CAPACITY)
    }

    fn with_capacity(inner: SpectrumListPtr, capacity: usize) -> Self {
        SpectrumCache {
            inner,
            entries: Mutex::new((0, HashMap::new())),
            capacity,
        }
    }
}

impl SpectrumList for SpectrumCache {
    fn size(&self) -> usize {
        self.inner.size()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.inner.spectrum_identity(index)
    }

    fn make_spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<SpectrumIdentity> {
        self.inner.make_spectrum_identity(index)
    }

    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        // metadata-only access goes past the cache and does not count as a use, as in pwiz
        if !get_binary_data {
            return self.inner.spectrum(index, false);
        }
        {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            let (clock, map) = &mut *guard;
            *clock += 1;
            if let Some(entry) = map.get_mut(&index) {
                entry.0 = *clock;
                return Ok(entry.1.clone());
            }
        }
        let s = self.inner.spectrum(index, true)?;
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let (clock, map) = &mut *guard;
        if map.len() >= self.capacity
            && let Some(&oldest) = map.iter().min_by_key(|(_, v)| v.0).map(|(k, _)| k)
        {
            map.remove(&oldest);
        }
        map.insert(index, (*clock, s.clone()));
        Ok(s)
    }
}

/// pwiz `IndexMapper::DemuxRequestIndex`.
#[derive(Clone, Copy, Debug)]
struct DemuxRequestIndex {
    ms_level: i32,
    spectrum_original_index: usize,
    precursor_index: usize,
    demux_index: usize,
}

/// pwiz `IndexMapper::injectScanId`: `scan=N` becomes `originalScan=N demux=D scan=<scan_number>`.
fn inject_scan_id(id: &str, scan_number: usize, demux_index: usize) -> String {
    let mut new_id = String::new();
    for (token, attrs) in id_tokens(id) {
        if attrs.len() == 2 && attrs[0] == "scan" {
            new_id.push_str(&format!(
                "originalScan={} demux={demux_index} scan={scan_number} ",
                attrs[1]
            ));
            continue;
        }
        new_id.push_str(token);
        new_id.push(' ');
    }
    new_id.trim_end_matches(' ').to_string()
}

/// pwiz `SpectrumList_Demux::Impl::IndexMapper`.
struct IndexMapper {
    spectrum_identities: Vec<SpectrumIdentity>,
    index_map: Vec<DemuxRequestIndex>,
}

impl IndexMapper {
    /// pwiz `IndexMapper(original, pmc)`.
    fn new(
        original: &dyn SpectrumList,
        pmc: &PrecursorMaskCodec,
    ) -> rawbridge_msdata::model::Result<Self> {
        let mut mapper = IndexMapper {
            spectrum_identities: Vec::new(),
            index_map: Vec::new(),
        };
        let removed = pmc.demux_window_edges_removed();
        let n = pmc.num_demux_windows();
        let mut lowest = 0;
        while lowest < n {
            if !removed.contains(&lowest) {
                break;
            }
            lowest += 1;
        }
        let mut highest = n.wrapping_sub(1);
        while highest > 0 {
            if !removed.contains(&highest) {
                break;
            }
            highest -= 1;
        }
        // Without removed edges every window counts. pwiz compares with the edges of the first
        // cycle here too, and so loses the edge window of a scan whose isolation target differs in
        // the fourth decimal.
        let (lowest_mz, highest_mz) = if removed.is_empty() {
            (f64::NEG_INFINITY, f64::INFINITY)
        } else {
            (
                pmc.isolation_window(lowest)?.low_mz,
                pmc.isolation_window(highest)?.high_mz,
            )
        };

        // pwiz keeps the detail level across spectra and runs its do-while body once more at
        // DetailLevel_FullData (and beyond, as plain metadata) after a spectrum without MS level
        let level = |l: usize| match l {
            0 => DetailLevel::InstantMetadata,
            1 => DetailLevel::FastMetadata,
            3 => DetailLevel::FullData,
            _ => DetailLevel::FullMetadata,
        };
        let mut detail_level = 0usize;
        for i in 0..original.size() {
            loop {
                let spectrum = original.spectrum_with_detail(i, level(detail_level))?;
                let mut ms_level = 0;
                // a vendor list gives the precursors only after `InstantMetadata`; pwiz takes the
                // spectrum for one without a precursor and writes its first window only
                let known = try_get_ms_level(&spectrum, &mut ms_level)?;
                let no_precursor_yet =
                    ms_level == 2 && spectrum.precursors.is_empty() && detail_level < 2;
                if known && !no_precursor_yet {
                    mapper.push_spectrum(
                        &spectrum,
                        ms_level,
                        pmc.precursors_per_spectrum(),
                        pmc.overlaps_per_cycle(),
                        lowest_mz,
                        highest_mz,
                    )?;
                    break;
                }
                detail_level += 1;
                if detail_level > 2 {
                    break;
                }
            }
        }
        Ok(mapper)
    }

    /// pwiz `pushSpectrum`.
    fn push_spectrum(
        &mut self,
        spectrum: &Spectrum,
        ms_level: i32,
        num_precursors: usize,
        num_overlap: usize,
        lowest_mz: f64,
        highest_mz: f64,
    ) -> rawbridge_msdata::model::Result<()> {
        let mut num_demux_indices = (num_precursors * num_overlap) as i64;
        if ms_level != 2 || spectrum.precursors.is_empty() {
            num_demux_indices = 1;
        }
        let (isolation_low_mz, isolation_high_mz) = match spectrum.precursors.first() {
            None => (lowest_mz, highest_mz),
            Some(p) => (precursor_mz_low(p)?, precursor_mz_high(p)?),
        };
        let mut demux_index: i64 = if isolation_low_mz < lowest_mz { 1 } else { 0 };
        if isolation_high_mz > highest_mz {
            num_demux_indices -= 1;
        }
        while demux_index < num_demux_indices {
            // floored division repeats the precursor index for each overlap section
            let precursor_index = (demux_index as usize).checked_div(num_overlap).unwrap_or(0);
            self.index_map.push(DemuxRequestIndex {
                ms_level,
                spectrum_original_index: spectrum.identity.index,
                precursor_index,
                demux_index: demux_index as usize,
            });
            let mut identity = spectrum.identity.clone();
            identity.index = self.spectrum_identities.len();
            identity.id = inject_scan_id(
                &identity.id,
                self.spectrum_identities.len() + 1,
                demux_index as usize,
            );
            self.spectrum_identities.push(identity);
            demux_index += 1;
        }
        Ok(())
    }
}

/// The last solved block. pwiz `PreviousDemuxSolution` plus the demultiplexer's cached
/// `SpectrumIndices()`, which belong to the same block.
struct LastSolved {
    orig_spec_index: usize,
    solution: Arc<Mat>,
    spectrum_indices: Arc<Vec<usize>>,
}

/// pwiz `NNLSSolver::Solve`: one NNLS solve per signal column with the same design matrix; the
/// solver's result is used even when it stops at the iteration limit.
fn nnls_solve(
    masks: &Mat,
    signal: &Mat,
    max_iter: i32,
    eps: f64,
) -> rawbridge_msdata::model::Result<Mat> {
    let mut solution = Mat::zeros(masks.cols, signal.cols);
    let mut solver = NnlsSolver::new(masks, max_iter, eps);
    for frag_index in 0..signal.cols {
        solver
            .solve(signal.col(frag_index))
            .map_err(Error::runtime)?;
        solution.col_mut(frag_index).copy_from_slice(solver.x());
    }
    Ok(solution)
}

/// Demultiplexing spectrum list. pwiz: `SpectrumList_Demux`.
pub struct SpectrumListDemux {
    base: SpectrumListWrapper,
    params: DemuxParams,
    pmc: PrecursorMaskCodec,
    demux: Demultiplexer,
    sl: SpectrumCache,
    index_mapper: IndexMapper,
    last_solved: Mutex<Option<LastSolved>>,
}

impl SpectrumListDemux {
    /// pwiz `SpectrumList_Demux(inner, p)`: reads the isolation scheme and maps every output
    /// spectrum to its source (this reads the metadata of every input spectrum).
    pub fn new(
        inner: SpectrumListPtr,
        params: DemuxParams,
    ) -> rawbridge_msdata::model::Result<Self> {
        let mut base = SpectrumListWrapper::new(inner.clone());
        let codec_params = CodecParams {
            variable_fill: params.variable_fill,
            minimum_window_size: params.minimum_window_size,
            remove_non_overlapping_edges: params.remove_non_overlapping_edges,
        };
        let pmc = PrecursorMaskCodec::new(&*inner, codec_params)?;
        let demux = match params.optimization {
            DemuxOptimization::None => Demultiplexer::Msx(MsxParams {
                mass_error: params.mass_error,
                apply_weighting: params.apply_weighting,
                variable_fill: params.variable_fill,
            }),
            DemuxOptimization::OverlapOnly => Demultiplexer::Overlap(OverlapParams {
                mass_error: params.mass_error,
                apply_weighting: params.apply_weighting,
                interpolate_retention_time: params.interpolate_retention_time,
            }),
        };
        let index_mapper = IndexMapper::new(&*inner, &pmc)?;
        let sl = SpectrumCache::new(inner);
        append_processing_method(base.dp_mut(), |method| {
            method.set_cv(MS_data_processing);
            method
                .user_params
                .push(UserParam::named(format!("PRISM {DEMUX_NAME}")));
        });
        Ok(SpectrumListDemux {
            base,
            params,
            pmc,
            demux,
            sl,
            index_mapper,
            last_solved: Mutex::new(None),
        })
    }

    fn request(&self, index: usize) -> rawbridge_msdata::model::Result<DemuxRequestIndex> {
        self.index_mapper
            .index_map
            .get(index)
            .copied()
            .ok_or_else(|| {
                Error::runtime(format!(
                    "[SpectrumList_Demux] spectrum index {index} out of range ({} spectra)",
                    self.index_mapper.index_map.len()
                ))
            })
    }

    /// The solution block for `orig`, solving it unless it is the last one solved.
    fn solution_for(
        &self,
        orig: usize,
    ) -> rawbridge_msdata::model::Result<(Arc<Mat>, Arc<Vec<usize>>)> {
        let mut guard = self.last_solved.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(last) = guard.as_ref()
            && last.orig_spec_index == orig
        {
            return Ok((last.solution.clone(), last.spectrum_indices.clone()));
        }
        let mux_indices = self.demux.matrix_block_indices(
            &self.sl,
            &self.pmc,
            orig,
            self.params.demux_block_extra,
        )?;
        let block = self
            .demux
            .build_deconv_block(&self.sl, &self.pmc, orig, &mux_indices)?;
        let solution = Arc::new(nnls_solve(
            &block.masks,
            &block.signal,
            self.params.nnls_max_iter,
            self.params.nnls_eps,
        )?);
        let spectrum_indices = Arc::new(block.spectrum_indices);
        *guard = Some(LastSolved {
            orig_spec_index: orig,
            solution: solution.clone(),
            spectrum_indices: spectrum_indices.clone(),
        });
        Ok((solution, spectrum_indices))
    }

    /// pwiz `GetDemuxSpectrum`.
    fn demux_spectrum(
        &self,
        index: usize,
        request: DemuxRequestIndex,
    ) -> rawbridge_msdata::model::Result<Spectrum> {
        let ref_spectrum = self.sl.spectrum(request.spectrum_original_index, true)?;
        let (solution, reference_demux_indices) =
            self.solution_for(request.spectrum_original_index)?;

        let mut demuxed = (*ref_spectrum).clone();
        demuxed.precursors.clear();
        let deconv_indices = self.pmc.spectrum_to_indices(&ref_spectrum)?;
        let window_index = *deconv_indices
            .get(request.demux_index)
            .ok_or_else(|| Error::runtime("[SpectrumList_Demux] demux index out of range"))?;
        let demux_isolation_window = self.pmc.isolation_window(window_index)?;

        let original_precursor = ref_spectrum
            .precursors
            .get(request.precursor_index)
            .ok_or_else(|| Error::runtime("[SpectrumList_Demux] precursor index out of range"))?;
        // pwiz builds (and discards) IsolationWindow(originalPrecursor), which validates the window
        IsolationWindow::from_precursor(original_precursor)?;
        let mut demux_precursor = original_precursor.clone();
        {
            let low_mz = demux_isolation_window.low_mz;
            let high_mz = demux_isolation_window.high_mz;
            let offset_mz = (high_mz - low_mz) / 2.0;
            let target_mz = low_mz + offset_mz;
            let mz_units = demux_precursor
                .isolation_window
                .cv_param(MS_isolation_window_target_m_z)
                .units;
            let iw = &mut demux_precursor.isolation_window;
            iw.set(MS_isolation_window_target_m_z, target_mz, mz_units);
            iw.set(MS_isolation_window_lower_offset, offset_mz, mz_units);
            iw.set(MS_isolation_window_upper_offset, offset_mz, mz_units);
            if let Some(si) = demux_precursor.selected_ions.first_mut() {
                si.set(MS_selected_ion_m_z, target_mz, mz_units);
                // the precursor intensity is invalidated by splitting the window
                let intensity_units = si.cv_param(MS_peak_intensity).units;
                si.set(MS_peak_intensity, 0i32, intensity_units);
            }
        }
        demuxed.precursors.push(demux_precursor);

        demuxed.identity.index = index;
        demuxed.identity.id = self.index_mapper.spectrum_identities[index].id.clone();
        for precursor in &mut demuxed.precursors {
            precursor.spectrum_id = demuxed.identity.id.clone();
        }
        for scan in &mut demuxed.scan_list.scans {
            scan.spectrum_id = demuxed.identity.id.clone();
        }

        let is_profile_spectrum = ref_spectrum.has_cv_param(MS_profile_spectrum);

        demuxed.binary_data_array_ptrs.clear();
        let (original_mzs, original_intensities) = extractor::mz_intensity(&ref_spectrum)?;

        let row_of = |k: usize| -> rawbridge_msdata::model::Result<Vec<f64>> {
            let r = *reference_demux_indices
                .get(k)
                .ok_or_else(|| Error::runtime("[SpectrumList_Demux] demux index out of range"))?;
            if r >= solution.rows {
                return Err(Error::runtime(
                    "[SpectrumList_Demux] demux window outside the solved block",
                ));
            }
            Ok(solution.row(r))
        };
        let mut summed_intensities = row_of(0)?;
        for k in 1..reference_demux_indices.len() {
            for (s, v) in summed_intensities.iter_mut().zip(row_of(k)?) {
                *s += v;
            }
        }
        let raw_solution_intensities = row_of(request.demux_index)?;

        let mut new_mzs = Vec::new();
        let mut new_intensities = Vec::new();
        for (i, &raw) in raw_solution_intensities.iter().enumerate() {
            // zero-valued entries stay in profile spectra (Thermo's centroider assumes even spacing)
            if raw <= 0.0 && !is_profile_spectrum {
                continue;
            }
            let (Some(&original_intensity), Some(&original_mz)) =
                (original_intensities.get(i), original_mzs.get(i))
            else {
                return Err(Error::runtime(format!(
                    "[SpectrumList_Demux] spectrum \"{}\" has fewer intensities than m/z values",
                    ref_spectrum.identity.id
                )));
            };
            if original_intensity <= 0.0 && !is_profile_spectrum {
                continue;
            }
            new_mzs.push(original_mz);
            if !self.params.variable_fill {
                new_intensities.push(original_intensity * raw / summed_intensities[i]);
            } else {
                new_intensities.push(raw);
            }
        }
        demuxed.set_mz_intensity_arrays(
            &new_mzs,
            &new_intensities,
            MS_number_of_detector_counts,
        )?;
        Ok(demuxed)
    }
}

impl SpectrumList for SpectrumListDemux {
    fn size(&self) -> usize {
        self.index_mapper.index_map.len()
    }

    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.index_mapper
            .spectrum_identities
            .get(index)
            .ok_or_else(|| {
                Error::runtime(format!(
                    "[SpectrumList_Demux] spectrum index {index} out of range"
                ))
            })
    }

    /// pwiz `spectrum(index, getBinaryData)`: binary data is always produced.
    fn spectrum(
        &self,
        index: usize,
        _get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let request = self.request(index)?;
        if request.ms_level != 2 {
            let original = self.sl.spectrum(request.spectrum_original_index, true)?;
            let mut s = (*original).clone();
            s.identity.index = index;
            s.identity.id = self.index_mapper.spectrum_identities[index].id.clone();
            return Ok(Arc::new(s));
        }
        Ok(Arc::new(self.demux_spectrum(index, request)?))
    }

    /// pwiz `spectrum(index, DetailLevel)`: always the full spectrum.
    fn spectrum_with_detail(
        &self,
        index: usize,
        _detail_level: DetailLevel,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        self.spectrum(index, true)
    }

    fn wrapper(&self) -> Option<&SpectrumListWrapper> {
        Some(&self.base)
    }
}
