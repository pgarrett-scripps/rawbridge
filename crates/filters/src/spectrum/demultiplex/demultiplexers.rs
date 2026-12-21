// Ported from ProteoWizard pwiz/analysis/demux/IDemultiplexer.hpp, MSXDemultiplexer.hpp/.cpp and
// OverlapDemultiplexer.hpp/.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Builds the design (mask) and response (signal) matrices for one multiplexed spectrum.
//! pwiz: `IDemultiplexer`, `MSXDemultiplexer`, `OverlapDemultiplexer`.

use super::codec::PrecursorMaskCodec;
use super::extractor::{SpectrumPeakExtractor, mz_intensity};
use super::helpers::{find_nearby_spectra, try_get_start_time};
use super::matrix::Mat;
use super::spline::CubicHermiteSpline;
use crate::msvc_sort::msvc_sort;
use crate::mz_tolerance::MzTolerance;
use rawbridge_msdata::model::{Error, Result, SpectrumList};

/// One block to solve: pwiz `BuildDeconvBlock` outputs plus the cached `SpectrumIndices()`.
pub(super) struct DeconvBlock {
    /// Design matrix (spectra x demux windows).
    pub masks: Mat,
    /// Response matrix (spectra x peaks of the spectrum being demultiplexed).
    pub signal: Mat,
    /// Rows of the solution that belong to the spectrum being demultiplexed.
    pub spectrum_indices: Vec<usize>,
}

/// pwiz's chromatographic weighting: `1 / (1 + (5 * scanDiff / specPerCycle)^2)`.
fn elution_weight(index: usize, current: usize, spec_per_cycle: usize) -> f64 {
    let scan_diff = index as i32 - current as i32;
    let t = 5.0 * f64::from(scan_diff) / spec_per_cycle as f64;
    1.0 / (1.0 + t * t)
}

/// pwiz `MSXDemultiplexer::Params`.
#[derive(Clone, Copy, Debug)]
pub(super) struct MsxParams {
    pub mass_error: MzTolerance,
    pub apply_weighting: bool,
    pub variable_fill: bool,
}

/// pwiz `OverlapDemultiplexer::Params`.
#[derive(Clone, Copy, Debug)]
pub(super) struct OverlapParams {
    pub mass_error: MzTolerance,
    pub apply_weighting: bool,
    pub interpolate_retention_time: bool,
}

/// pwiz `IDemultiplexer` implementations.
#[derive(Clone, Copy, Debug)]
pub(super) enum Demultiplexer {
    /// pwiz `MSXDemultiplexer`.
    Msx(MsxParams),
    /// pwiz `OverlapDemultiplexer` (`overlapRegionsInApprox_ = 7`, `cyclesInBlock_ = 3`).
    Overlap(OverlapParams),
}

const OVERLAP_REGIONS_IN_APPROX: usize = 7;
const CYCLES_IN_BLOCK: usize = 3;

impl Demultiplexer {
    /// pwiz `GetMatrixBlockIndices`.
    pub fn matrix_block_indices(
        &self,
        sl: &dyn SpectrumList,
        pmc: &PrecursorMaskCodec,
        index_to_demux: usize,
        demux_block_extra: f64,
    ) -> Result<Vec<usize>> {
        let extra = demux_block_extra.max(0.0);
        let spc = pmc.spectra_per_cycle();
        let base = match self {
            Demultiplexer::Msx(_) => pmc.demux_block_size(),
            Demultiplexer::Overlap(_) => spc,
        };
        let num = base + (extra * spc as f64).round() as usize;
        let mut mux_indices = Vec::new();
        if !find_nearby_spectra(&mut mux_indices, sl, index_to_demux, num, 1)? {
            return Err(Error::runtime(
                "GetMatrixBlockIndices() Not enough spectra to demultiplex this block",
            ));
        }
        Ok(mux_indices)
    }

    /// pwiz `BuildDeconvBlock` followed by `SpectrumIndices()`.
    pub fn build_deconv_block(
        &self,
        sl: &dyn SpectrumList,
        pmc: &PrecursorMaskCodec,
        index: usize,
        mux_indices: &[usize],
    ) -> Result<DeconvBlock> {
        match self {
            Demultiplexer::Msx(p) => build_msx(p, sl, pmc, index, mux_indices),
            Demultiplexer::Overlap(p) => build_overlap(p, sl, pmc, index, mux_indices),
        }
    }
}

/// pwiz `MSXDemultiplexer::BuildDeconvBlock`.
fn build_msx(
    params: &MsxParams,
    sl: &dyn SpectrumList,
    pmc: &PrecursorMaskCodec,
    index: usize,
    mux_indices: &[usize],
) -> Result<DeconvBlock> {
    let (mzs_to_demux, _) = mz_intensity(&*sl.spectrum(index, true)?)?;
    let peak_extractor = SpectrumPeakExtractor::new(&mzs_to_demux, &params.mass_error);
    let mut masks = Mat::zeros(mux_indices.len(), pmc.demux_block_size());
    let mut signal = Mat::zeros(mux_indices.len(), mzs_to_demux.len());
    let spec_per_cycle = pmc.spectra_per_cycle();
    for (matrix_row, &current_index) in mux_indices.iter().enumerate() {
        let s = sl.spectrum(current_index, true)?;
        let mut weight = 1.0;
        if params.apply_weighting {
            weight = elution_weight(index, current_index, spec_per_cycle);
        }
        masks.zero_row(matrix_row);
        for (col, v) in pmc.mask_assignments(&s, weight)? {
            // pwiz writes columns past the end of the row outside the matrix (lost)
            if col < masks.cols {
                *masks.get_mut(matrix_row, col) = v;
            }
        }
        if params.variable_fill {
            let mut total_injection_time = 0.0;
            for p in &s.precursors {
                let inject_param = p.user_param("MultiFillTime");
                if inject_param.empty() {
                    return Err(Error::runtime(
                        "[SpectrumlList_MsxDemux] Tried to process an MS2 scan without multi-fill times written using variable fill demux ",
                    ));
                }
                total_injection_time += inject_param.value_as::<f64>()?;
            }
            weight *= total_injection_time / 1000.0;
        }
        peak_extractor.extract(&s, &mut signal, matrix_row, weight)?;
    }
    let spectrum_indices = pmc.spectrum_to_indices(&*sl.spectrum(index, true)?)?;
    Ok(DeconvBlock {
        masks,
        signal,
        spectrum_indices,
    })
}

/// Mean of a list of indices, `sum / size` with the sum accumulated in order.
fn mean_index(indices: &[usize]) -> f64 {
    let mut sum = 0.0;
    for &i in indices {
        sum += i as f64;
    }
    sum / indices.len() as f64
}

/// pwiz `OverlapDemultiplexer::BuildDeconvBlock`.
fn build_overlap(
    params: &OverlapParams,
    sl: &dyn SpectrumList,
    pmc: &PrecursorMaskCodec,
    index: usize,
    mux_indices: &[usize],
) -> Result<DeconvBlock> {
    let deconv_spectrum = sl.spectrum(index, true)?;
    let (mzs_to_demux, _) = mz_intensity(&deconv_spectrum)?;
    let peak_extractor = SpectrumPeakExtractor::new(&mzs_to_demux, &params.mass_error);
    let num_mux_spectra = OVERLAP_REGIONS_IN_APPROX;
    let num_demux_spectra = OVERLAP_REGIONS_IN_APPROX;
    let num_transitions = mzs_to_demux.len();
    let mut masks = Mat::zeros(num_mux_spectra, num_demux_spectra);
    let mut signal = Mat::zeros(num_mux_spectra, num_transitions);

    let deconv_indices = pmc.spectrum_to_indices(&deconv_spectrum)?;
    let center_of_deconv_indices = mean_index(&deconv_indices);

    let num_windows = pmc.num_demux_windows();
    if num_windows < OVERLAP_REGIONS_IN_APPROX {
        // pwiz computes size_t(numWindows - 7) and casts it to a 32-bit long: undefined behaviour
        return Err(Error::runtime(format!(
            "[demultiplex] optimization=overlap_only needs at least {OVERLAP_REGIONS_IN_APPROX} demultiplexing windows, found {num_windows}"
        )));
    }
    let ideal_lower_mz_bound =
        (center_of_deconv_indices - OVERLAP_REGIONS_IN_APPROX as f64 / 2.0).round() as i64;
    let lower_mz_bound = ideal_lower_mz_bound
        .max(0)
        .min((num_windows - OVERLAP_REGIONS_IN_APPROX) as i64) as usize;

    let mut demux_window_distances: Vec<(f64, usize)> = Vec::new();
    for &scan_index in mux_indices {
        let offset_spectrum = sl.spectrum(scan_index, true)?;
        let offset_indices = pmc.spectrum_to_indices(&offset_spectrum)?;
        let distance = mean_index(&offset_indices) - center_of_deconv_indices;
        demux_window_distances.push((distance, scan_index));
    }
    if demux_window_distances.len() < OVERLAP_REGIONS_IN_APPROX {
        // pwiz copies 7 elements regardless: undefined behaviour
        return Err(Error::runtime(format!(
            "[demultiplex] optimization=overlap_only needs at least {OVERLAP_REGIONS_IN_APPROX} spectra per block, found {}",
            demux_window_distances.len()
        )));
    }
    msvc_sort(&mut demux_window_distances, &mut |l, r| {
        l.0.abs() < r.0.abs() && (l.0.abs() - r.0.abs()).abs() > 10e-4
    });
    let mut best_mask_averages: Vec<(f64, usize)> =
        demux_window_distances[..OVERLAP_REGIONS_IN_APPROX].to_vec();
    msvc_sort(&mut best_mask_averages, &mut |l, r| {
        l.0 < r.0 && (l.0 - r.0).abs() > 10e-4
    });
    let scans_in_deconv: Vec<usize> = best_mask_averages.iter().map(|p| p.1).collect();

    for (matrix_row, &current_index) in scans_in_deconv.iter().enumerate() {
        let mux_spectrum = sl.spectrum(current_index, true)?;
        // VectorXd::Zero(GetDemuxBlockSize()); pwiz writes and later reads columns past its end,
        // which behaves like a row as long as the number of demux windows
        let mut full_mask_row = vec![0.0; pmc.demux_block_size().max(num_windows)];
        for (col, v) in pmc.mask_assignments(&mux_spectrum, 1.0)? {
            if col >= full_mask_row.len() {
                full_mask_row.resize(col + 1, 0.0);
            }
            full_mask_row[col] = v;
        }
        for c in 0..num_demux_spectra {
            *masks.get_mut(matrix_row, c) = full_mask_row[lower_mz_bound + c];
        }
    }

    let spec_per_cycle = pmc.spectra_per_cycle();
    if params.interpolate_retention_time {
        let deconv_start_time = try_get_start_time(&deconv_spectrum)?.ok_or_else(|| {
            Error::runtime(
                "BuildDeconvBlock() Tried to process an MS2 scan without retention times written.",
            )
        })?;
        let mut binned_intensities_cache: Vec<Mat> = Vec::new();
        let mut scan_times_cache: Vec<Vec<f64>> = Vec::new();
        for &scan in &scans_in_deconv {
            let mut binned = Mat::zeros(CYCLES_IN_BLOCK, num_transitions);
            let mut times = vec![0.0; CYCLES_IN_BLOCK];
            let mut interpolation_indices = Vec::new();
            if !find_nearby_spectra(
                &mut interpolation_indices,
                sl,
                scan,
                CYCLES_IN_BLOCK,
                spec_per_cycle,
            )? {
                return Err(Error::runtime(
                    "BuildDeconvBlock() Not enough spectra to interpolate for the overlap.",
                ));
            }
            for (i, &spectrum_index) in interpolation_indices.iter().enumerate() {
                let current = sl.spectrum(spectrum_index, true)?;
                let start_time = try_get_start_time(&current)?.ok_or_else(|| {
                    Error::runtime(
                        "BuildDeconvBlock() Tried to process an MS2 scan without retention times written.",
                    )
                })?;
                times[i] = start_time;
                peak_extractor.extract(&current, &mut binned, i, 1.0)?;
            }
            binned_intensities_cache.push(binned);
            scan_times_cache.push(times);
        }
        for matrix_row in 0..OVERLAP_REGIONS_IN_APPROX {
            let intensities = &binned_intensities_cache[matrix_row];
            let scan_times = &scan_times_cache[matrix_row];
            for transition in 0..num_transitions {
                let values = intensities.col(transition);
                let spline = CubicHermiteSpline::new(scan_times, values)?;
                let y = spline.interpolate(deconv_start_time);
                // std::max(0.0, y): NaN gives 0
                *signal.get_mut(matrix_row, transition) = if 0.0 < y { y } else { 0.0 };
            }
        }
    } else {
        for (matrix_row, &current_index) in scans_in_deconv.iter().enumerate() {
            let s = sl.spectrum(current_index, true)?;
            let mut weight = 1.0;
            if params.apply_weighting {
                weight = elution_weight(index, current_index, spec_per_cycle);
            }
            peak_extractor.extract(&s, &mut signal, matrix_row, weight)?;
        }
    }

    let mut spectrum_indices = Vec::with_capacity(deconv_indices.len());
    for demux_index in deconv_indices {
        if demux_index < lower_mz_bound {
            // pwiz asserts this (debug only) and wraps around otherwise
            return Err(Error::runtime(
                "[demultiplex] demux window lies below the overlap block",
            ));
        }
        spectrum_indices.push(demux_index - lower_mz_bound);
    }
    Ok(DeconvBlock {
        masks,
        signal,
        spectrum_indices,
    })
}
