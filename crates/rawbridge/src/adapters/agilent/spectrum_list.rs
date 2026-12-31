// Ported from ProteoWizard pwiz/data/vendor_readers/Agilent/SpectrumList_Agilent.cpp and
// SpectrumList_Agilent.hpp at ed8dc8a (Apache-2.0). See NOTICE. The vendor-API (MHDAC and, for
// ion-mobility frames, MIDAC) calls are answered by crate::adapters::agilent::data.

//! `SpectrumList_Agilent`.

use crate::adapters::agilent::data::{BlockKind, CcsCalibration, MassHunterData, XAxis};
use crate::adapters::agilent::detail::*;
use crate::adapters::identities::LazyIdentities;
use rawbridge_agilent::layout::FORMAT_PEAK;
use rawbridge_filters::IntegerSet;
use rawbridge_filters::spectrum::peak_picking::{StoredCentroidCoverage, StoredCentroids};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::*;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// pwiz `SpectrumList_Agilent::IndexEntry`, without the ID ([`SpectrumListAgilent::native_id`]).
#[derive(Clone, Copy, Debug)]
struct IndexEntry {
    /// contiguous 0-based row (MSScan.bin row, or DAD spectrum row)
    row_number: usize,
    /// unique but not contiguous, -1 for non-MS scan
    scan_id: i64,
    /// ion-mobility frame index and, unless frames are combined, the drift scan's slot in it
    ims: Option<(usize, Option<usize>)>,
}

/// What the spectra are, without an entry per drift scan: a run can have millions.
enum Index {
    /// Rows of `MassHunterData::rows`, then the diode array spectra.
    Scans {
        rows: Vec<usize>,
        /// List index of each scanId, for `find`; made at its first use.
        by_scan_id: OnceLock<HashMap<i64, usize>>,
    },
    /// One spectrum per ion-mobility frame.
    CombinedFrames,
    /// One spectrum per drift scan: the list index of the first one of each frame.
    DriftScans { first: Vec<usize> },
}

/// pwiz `SpectrumList_Agilent`.
pub struct SpectrumListAgilent {
    data: Arc<MassHunterData>,
    config: ReaderConfig,
    default_ic: Option<InstrumentConfigurationPtr>,
    base: SpectrumListBase,
    index: Index,
    size: usize,
    identities: LazyIdentities,
}

/// The oracle's scanId of an ion-mobility drift scan: frame index * drift bins per frame +
/// drift bin, an error rather than an overflow (the bin count comes from IMSFrameMeth.xml).
fn ims_scan_id(frame_index: usize, drift_bins_per_frame: i64, drift_bin: i64) -> Result<i64> {
    i64::try_from(frame_index)
        .ok()
        .and_then(|i| i.checked_mul(drift_bins_per_frame))
        .and_then(|s| s.checked_add(drift_bin))
        .ok_or_else(|| {
            runtime(format!(
                "[Reader_Agilent] frame {frame_index} drift bin {drift_bin}: scanId past i64 ({drift_bins_per_frame} drift bins per frame)"
            ))
        })
}

/// pwiz `createIndex`: the index and the number of spectra.
fn create_index(data: &MassHunterData, config: &ReaderConfig) -> Result<(Index, usize)> {
    if let Some(ims) = &data.ims {
        // enumerate all drift scans (acceptZeroLengthSpectra fails closed in Reader::read)
        if config.combine_ion_mobility_spectra {
            return Ok((Index::CombinedFrames, ims.frames.len()));
        }
        let mut first = Vec::with_capacity(ims.frames.len());
        let mut size = 0;
        for (i, frame) in ims.frames.iter().enumerate() {
            // the scanId of the last drift bin is the largest
            if let Some(&(drift_bin, _)) = frame.scans.last() {
                ims_scan_id(i, ims.drift_bins_per_frame, drift_bin)?;
            }
            first.push(size);
            size += frame.scans.len();
        }
        return Ok((Index::DriftScans { first }, size));
    }
    let scan_types = data.scan_types;
    let enumerated = [
        MSScanType::Scan,
        MSScanType::ProductIon,
        MSScanType::SelectedIon,
        MSScanType::NeutralLoss,
        MSScanType::MultipleReaction,
    ]
    .iter()
    .any(|t| scan_types & t.bit() != 0);
    let mut rows = Vec::new();
    let mut size = 0;
    // if any of these types are present, we enumerate each spectrum
    if enumerated {
        // SIM and MRM scans are chromatogram-centric
        rows = (0..data.rows.len())
            .filter(|&i| match data.rows[i].scan_type {
                MSScanType::SelectedIon => config.sim_as_spectra,
                MSScanType::MultipleReaction => config.srm_as_spectra,
                _ => true,
            })
            .collect();
        size = rows.len() + data.non_ms_scan_count();
    }
    let by_scan_id = OnceLock::new();
    Ok((Index::Scans { rows, by_scan_id }, size))
}

fn runtime(msg: impl Into<String>) -> Error {
    Error::runtime(msg.into())
}

impl SpectrumListAgilent {
    /// Instrument, software, start time and acquisition type.
    pub(crate) fn run_info(&self) -> rawbridge_core::RunInfo {
        self.data.run_info()
    }

    /// The ionization mode of each instrument configuration msconvert writes, in order.
    pub(crate) fn configured_modes(&self) -> Vec<super::detail::IonizationMode> {
        super::detail::configured_modes(&self.data.ion_modes)
    }

    /// Whether the spectra are ion-mobility frames or drift scans.
    pub(crate) fn has_ion_mobility(&self) -> bool {
        self.data.ims.is_some()
    }

    /// Whether the record of a scan does not hold its collision energy, for which msconvert writes
    /// 0: MRM scans with an energy per product have it in the acquisition method only.
    pub(crate) fn energy_unknown(&self, index: usize) -> bool {
        let Some(entry) = self.entry(index) else {
            return false;
        };
        let scan = entry.ims.is_none() && entry.scan_id >= 0;
        scan && {
            let row = &self.data.rows[entry.row_number];
            row.dynamic_energy || row.rec.collision_energy.is_none()
        }
    }

    /// Total ion current and base peak intensity on the scale of the peaks, for a scan whose
    /// `ChromScaleFactor` is not 1: msconvert writes them times that factor.
    pub(crate) fn unscaled_totals(&self, index: usize) -> Option<(f64, f64)> {
        let entry = self.entry(index)?;
        if entry.ims.is_some() || entry.scan_id < 0 {
            return None;
        }
        let row = &self.data.rows[entry.row_number];
        (row.chrom_scale != 1.0).then_some((row.rec.tic, row.rec.base_peak_value))
    }

    pub(crate) fn new(data: Arc<MassHunterData>, config: ReaderConfig) -> Result<Self> {
        let (index, size) = create_index(&data, &config)?;
        Ok(SpectrumListAgilent {
            data,
            config,
            default_ic: None,
            base: SpectrumListBase::default(),
            index,
            size,
            identities: LazyIdentities::new(size),
        })
    }

    pub(crate) fn set_default_instrument_configuration(
        &mut self,
        ic: Option<InstrumentConfigurationPtr>,
    ) {
        self.default_ic = ic;
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.set_data_processing_ptr(Some(dp));
    }

    fn ccs(&self) -> Option<CcsCalibration> {
        self.data.ims.as_ref().and_then(|ims| ims.ccs)
    }

    /// pwiz `index_[index]`, `None` past the end.
    fn entry(&self, index: usize) -> Option<IndexEntry> {
        if index >= self.size {
            return None;
        }
        let (row_number, scan_id, ims) = match &self.index {
            Index::Scans { rows, .. } => match rows.get(index) {
                Some(&row) => (row, self.data.rows[row].rec.scan_id, None),
                None => (index - rows.len(), -1, None),
            },
            Index::CombinedFrames => (index, index as i64 + 1, Some((index, None))),
            Index::DriftScans { first } => {
                let ims = self.data.ims.as_ref()?;
                // the last frame that starts here or before: one without drift scans starts where
                // the next one does
                let frame = first.partition_point(|&f| f <= index) - 1;
                let slot = index - first[frame];
                let (drift_bin, _) = ims.frames[frame].scans[slot];
                let scan_id = ims_scan_id(frame, ims.drift_bins_per_frame, drift_bin).ok()?;
                (frame, scan_id, Some((frame, Some(slot))))
            }
        };
        Some(IndexEntry {
            row_number,
            scan_id,
            ims,
        })
    }

    /// Native ID of the spectrum at `index`, whose entry is `ie`.
    fn native_id(&self, index: usize, ie: &IndexEntry) -> String {
        match ie.ims {
            Some((_, None)) => format!("merged={0} frame={0}", ie.scan_id),
            None if self.is_non_ms(index) => format!("merged={index} row={}", ie.row_number),
            _ => format!("scanId={}", ie.scan_id),
        }
    }

    /// Whether spectrum `index` is one of the diode array spectra after the mass spectra.
    fn is_non_ms(&self, index: usize) -> bool {
        matches!(&self.index, Index::Scans { rows, .. } if index >= rows.len())
    }

    /// The spectrum with native ID `id`: the index its number points to, if that spectrum has
    /// exactly this ID.
    fn index_of(&self, id: &str) -> Option<usize> {
        let number = |name| id::value(id, name).ok()?.parse::<i64>().ok();
        let index = match &self.index {
            Index::CombinedFrames => usize::try_from(number("merged")?.checked_sub(1)?).ok()?,
            Index::DriftScans { first } => {
                let ims = self.data.ims.as_ref()?;
                let scan_id = number("scanId")?;
                let bins = ims.drift_bins_per_frame;
                let frame = usize::try_from(scan_id.checked_div_euclid(bins)?).ok()?;
                let bin = scan_id.checked_rem_euclid(bins)?;
                // drift scans are in drift order (MassHunterData::open)
                let scans = &ims.frames.get(frame)?.scans;
                first[frame] + scans.binary_search_by_key(&bin, |&(b, _)| b).ok()?
            }
            Index::Scans { rows, by_scan_id } => match number("scanId") {
                Some(scan_id) => *by_scan_id
                    .get_or_init(|| {
                        let rows = rows.iter().enumerate();
                        rows.map(|(i, &row)| (self.data.rows[row].rec.scan_id, i))
                            .collect()
                    })
                    .get(&scan_id)?,
                None => usize::try_from(number("merged")?).ok()?,
            },
        };
        (self.native_id(index, &self.entry(index)?) == id).then_some(index)
    }

    /// pwiz `spectrum(index, DetailLevel, msLevelsToCentroid)`: the vendor-centroiding entry point.
    /// For time-of-flight data a level in `ms_levels_to_centroid` reads MSPeak.bin centroids;
    /// triple-quadrupole data cannot be centroided by MHDAC and is returned as stored.
    pub fn spectrum_centroided(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
    ) -> Result<SpectrumPtr> {
        let ie = self.entry(index).ok_or_else(|| {
            runtime(format!(
                "[SpectrumList_Agilent::spectrum] Bad index: {index}"
            ))
        })?;
        let mut result = Spectrum::default();
        result.identity.index = index;
        result.identity.id = self.native_id(index, &ie);
        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan {
            instrument_configuration_ptr: self.default_ic.clone(),
            ..Default::default()
        };

        if let Some((frame, slot)) = ie.ims {
            self.ims_spectrum(&mut result, &mut scan, frame, slot, detail_level)?;
            return finish(result, scan);
        }
        if ie.scan_id < 0 {
            // non-MS spectrum
            self.non_ms_spectrum(&mut result, &mut scan, ie.row_number)?;
            result.scan_list.scans.push(scan);
            return Ok(Arc::new(result));
        }

        let data = &*self.data;
        let row = &data.rows[ie.row_number];
        let rec = &row.rec;
        let scan_type = row.scan_type;
        let device_type = data.device_type;
        let mut ms_level = rec.ms_level;
        let mut spectrum_type = translate_as_spectrum_type(scan_type);

        result.set_cv(translate_as_polarity_type(row.polarity));
        result.set(MS_base_peak_m_z, rec.base_peak_mz, MS_m_z);
        result.set(
            MS_base_peak_intensity,
            (rec.base_peak_value * row.chrom_scale) as f32,
            MS_number_of_detector_counts,
        );
        result.set(
            MS_total_ion_current,
            (rec.tic * row.chrom_scale) as f32,
            MS_number_of_detector_counts,
        );
        scan.set(MS_scan_start_time, rec.scan_time_min, UO_minute);

        // MSScan MzOfInterest, grouped for Q-TOF precursors (MassHunterData::open)
        let mz_of_interest = row.precursor_mz;
        let is_neutral_loss = scan_type == MSScanType::NeutralLoss;
        if ms_level > 1 && mz_of_interest > 0.0 {
            let mut precursor = Precursor::default();
            if is_neutral_loss {
                // Always positive, look at scan type to determine whether it's loss or gain
                scan.set(MS_analyzer_scan_offset, mz_of_interest, MS_m_z);
            } else {
                precursor.isolation_window.set(
                    MS_isolation_window_target_m_z,
                    mz_of_interest,
                    MS_m_z,
                );
                let mut selected_ion = SelectedIon::default();
                selected_ion.set(MS_selected_ion_m_z, mz_of_interest, MS_m_z);
                // data-dependent Q-TOF scans: the survey scan and the precursor charge
                // (3T3-L1_LD.d; MassHunterData::open gates these fields to that case)
                if device_type == DeviceType::QuadrupoleTimeOfFlight {
                    if let Some(parent) = rec.parent_scan_id.filter(|&p| p > 0 && p != rec.scan_id)
                    {
                        precursor.spectrum_id = format!("scanId={parent}");
                    }
                    if let Some(z) = rec.charge_state.filter(|&z| z > 0) {
                        selected_ion.set_value(MS_charge_state, z);
                    }
                }
                precursor.selected_ions.push(selected_ion);
            }
            precursor
                .activation
                .set_cv(translate_as_activation_type(device_type));
            // negative-ion scans store the energy with the polarity's sign; MHDAC reports its
            // magnitude (observed on MRM Neg C5.d and Thyrxox 5 TS Diff Scan B.d)
            precursor.activation.set(
                MS_collision_energy,
                rec.collision_energy.unwrap_or(0.0).abs(),
                UO_electronvolt,
            );
            result.precursors.push(precursor);
        }

        // watching out for MS1 with nonzero collision energy - return as an MS2 with a huge window
        // (Q-TOF All Ions; MassHunterData::open refuses it elsewhere)
        let collision_energy = rec.collision_energy.unwrap_or(0.0);
        let all_ions = rec.is_all_ions();
        if all_ions {
            ms_level = 2;
            spectrum_type = MS_MSn_spectrum;
            let mut precursor = Precursor::default();
            precursor
                .activation
                .set_cv(translate_as_activation_type(device_type));
            precursor
                .activation
                .set(MS_collision_energy, collision_energy.abs(), UO_electronvolt);
            result.precursors.push(precursor);
        }
        result.set_value(MS_ms_level, ms_level);
        result.set_cv(spectrum_type);

        // past this point the full spectrum is required
        if detail_level < DetailLevel::FullMetadata {
            return finish(result, scan);
        }

        // MHDAC doesn't support centroiding of non-TOF spectra
        let can_centroid = !matches!(
            device_type,
            DeviceType::Quadrupole | DeviceType::TandemQuadrupole
        );
        let mut do_centroid = can_centroid && ms_levels_to_centroid(ms_level);

        let read_err = |e: Error| {
            runtime(format!(
                "[SpectrumList_Agilent::spectrum] scan {}: {}",
                rec.scan_id,
                e.what()
            ))
        };
        // (x, y, storage is profile)
        let (x_array, y_array, has_profile) = match row.block {
            BlockKind::QuadProfile => {
                let (x, y) = data.quad_profile(ie.row_number).map_err(read_err)?;
                (XAxis::Values(x), y, true)
            }
            // getPeakSpectrumByRow, and getProfileSpectrumByRow without an MSProfile.bin
            BlockKind::QuadPoints | BlockKind::TofPeaksNoProfile => {
                let (x, y) = data.peaks(ie.row_number).map_err(read_err)?;
                (XAxis::Values(x), y, false)
            }
            // getPeakSpectrumByRow when centroiding, else getProfileSpectrumByRow
            BlockKind::TofCentroidOnly => {
                let (x, y) = data.tof_centroids(ie.row_number).map_err(read_err)?;
                (XAxis::Values(x), y, false)
            }
            BlockKind::TofProfile if do_centroid => {
                let (x, y) = data.tof_centroids(ie.row_number).map_err(read_err)?;
                (XAxis::Values(x), y, false)
            }
            BlockKind::TofProfile | BlockKind::TofProfileOnly => {
                let (x, y) = data.tof_profile(ie.row_number).map_err(read_err)?;
                (x, y, true)
            }
        };
        // getMeasuredMassRange(): the first and last x of the spectrum MHDAC returns; an empty
        // Q-TOF spectrum has the range 0-0 (3T3-L1_LD.d, PXD001507; profiles: see `classify`)
        let empty_peaks = matches!(
            row.block,
            BlockKind::TofProfile | BlockKind::TofCentroidOnly
        ) && x_array.len() == 0;
        let Some((min_mz, max_mz)) = x_array.ends().or(empty_peaks.then_some((0.0, 0.0))) else {
            return Err(runtime(format!(
                "[SpectrumList_Agilent::spectrum] scan {}: empty spectrum is not verified",
                rec.scan_id
            )));
        };
        let mut window = ScanWindow::new(min_mz, max_mz, MS_m_z);
        if !has_profile {
            window
                .user_params
                .push(UserParam::named("centroided min/max"));
        }
        scan.scan_windows.push(window);

        if is_neutral_loss || all_ions {
            // claim a target window that encompasses all ions
            let precursor = result
                .precursors
                .last_mut()
                .expect("precursor pushed above");
            let width = (max_mz - min_mz) * 0.5;
            precursor
                .isolation_window
                .set(MS_isolation_window_target_m_z, min_mz + width, MS_m_z);
            precursor
                .isolation_window
                .set(MS_isolation_window_lower_offset, width, MS_m_z);
            precursor
                .isolation_window
                .set(MS_isolation_window_upper_offset, width, MS_m_z);
            // to avoid an empty list, claim a selected ion right in the middle of the window
            let mut selected_ion = SelectedIon::default();
            selected_ion.set(MS_selected_ion_m_z, min_mz + width, MS_m_z);
            precursor.selected_ions.push(selected_ion);
        } else if ms_level > 1 && mz_of_interest > 0.0 {
            let precursor = result
                .precursors
                .last_mut()
                .expect("precursor pushed above");
            let selected_ion = precursor
                .selected_ions
                .last_mut()
                .expect("selected ion pushed above");
            // MHDAC's precursor intensity of a triple-quadrupole scan is the scan's TIC (observed
            // on GFb_4Scan_TimeSegs_1530_100ng.d and Thyrxox 5 TS Diff Scan B.d)
            let precursor_intensity = rec.tic;
            if precursor_intensity > 0.0 {
                selected_ion.set(
                    MS_peak_intensity,
                    precursor_intensity,
                    MS_number_of_detector_counts,
                );
            }
        }

        if has_profile && (!can_centroid || !do_centroid) {
            result.set_cv(MS_profile_spectrum);
        } else {
            result.set_cv(MS_centroid_spectrum);
            do_centroid = has_profile && can_centroid;
        }

        if detail_level == DetailLevel::FullData {
            if do_centroid {
                // let SpectrumList_PeakPicker know this was a profile spectrum
                result.set_cv(MS_profile_spectrum);
            }
            let (mz_array, intensity_array) = if do_centroid || x_array.len() < 3 {
                (
                    x_array.to_vec(),
                    y_array.iter().map(|&v| f64::from(v)).collect::<Vec<_>>(),
                )
            } else {
                trim_zero_runs(|k| x_array.at(k), &y_array)
            };
            if !mz_array.is_empty() {
                if let Some(i) =
                    (0..10.min(intensity_array.len())).find(|&i| intensity_array[i] > 0.0)
                {
                    result.set(MS_lowest_observed_m_z, mz_array[i], MS_m_z);
                }
                // else pwiz scans indexes 0..10 whatever the array size, so it reads past the end of a
                // short array without a positive intensity (MRM Neg C5.d --srmAsSpectra writes 0.0,
                // nothing, or 2.2e-308 for such spectra); nothing is written here
                for i in (1..intensity_array.len()).rev() {
                    if intensity_array[i] > 0.0 {
                        result.set(MS_highest_observed_m_z, mz_array[i], MS_m_z);
                        break;
                    }
                }
            }
            result
                .set_mz_intensity_arrays(&mz_array, &intensity_array, MS_number_of_detector_counts)
                .map_err(read_err)?;
            result.default_array_length = mz_array.len();
        } else if do_centroid || x_array.len() < 3 {
            result.default_array_length = y_array.len();
            if let Some((lo, hi)) = x_array.ends() {
                result.set(MS_lowest_observed_m_z, lo, MS_m_z);
                result.set(MS_highest_observed_m_z, hi, MS_m_z);
            }
        } else {
            set_profile_metadata(&mut result, |k| x_array.at(k), &y_array);
        }
        finish(result, scan)
    }

    /// The ion-mobility branch of pwiz `spectrum`: a drift scan, or with
    /// `combineIonMobilitySpectra` a whole frame with its raw ion mobility array.
    fn ims_spectrum(
        &self,
        result: &mut Spectrum,
        scan: &mut Scan,
        frame_index: usize,
        slot: Option<usize>,
        detail_level: DetailLevel,
    ) -> Result<()> {
        let data = &*self.data;
        let ims = data.ims.as_ref().expect("ion-mobility index");
        let frame = &ims.frames[frame_index];
        result.set_cv(translate_as_polarity_type(frame.polarity));
        scan.set(MS_scan_start_time, frame.rt_min, UO_minute);
        // MIDAC declares high-energy frames MS2; an all-ions scan (collision energy > 0) is
        // reported as MS2 with a single precursor and a window over all ions
        let all_ions = frame.collision_energy > 0.0;
        if all_ions {
            let mut precursor = Precursor::default();
            // MIDAC's device type has no activation mapping: pwiz assumes CID (all three fixtures)
            precursor.activation.set_cv(MS_CID);
            precursor
                .activation
                .set(MS_collision_energy, frame.collision_energy, UO_electronvolt);
            result.precursors.push(precursor);
        }
        result.set_value(MS_ms_level, frame.ms_level);
        result.set_cv(if all_ions {
            MS_MSn_spectrum
        } else {
            translate_as_spectrum_type(MSScanType::Scan)
        });
        if detail_level < DetailLevel::FullMetadata {
            return Ok(());
        }
        let read_err = |e: Error| {
            runtime(format!(
                "[SpectrumList_Agilent::spectrum] frame {}: {}",
                frame_index + 1,
                e.what()
            ))
        };
        let (window, arrays) = match slot {
            None => {
                result.set(
                    MS_total_ion_current,
                    frame.tic,
                    MS_number_of_detector_counts,
                );
                scan.set(
                    MS_ion_mobility_drift_time,
                    frame.drift_mid_ms,
                    UO_millisecond,
                );
                (frame.mz_range, None)
            }
            Some(slot) => {
                let (_, record) = frame.scans[slot];
                let (x, y, _, dt) = data.ims_scan(record).map_err(read_err)?;
                // the window: MIDAC's whole array, from the grid's first bin to the last stored one
                let window = (x[0], *x.last().expect("grid bin and stored bins"));
                scan.set(MS_ion_mobility_drift_time, dt, UO_millisecond);
                // accumulate(y, 0): an int accumulator
                let tic = y.iter().fold(0i64, |acc, &v| (acc as f32 + v) as i64);
                result.set(
                    MS_total_ion_current,
                    tic as f64,
                    MS_number_of_detector_counts,
                );
                (window, Some((x, y)))
            }
        };
        scan.scan_windows
            .push(ScanWindow::new(window.0, window.1, MS_m_z));
        if all_ions {
            let precursor = result
                .precursors
                .last_mut()
                .expect("precursor pushed above");
            let width = (window.1 - window.0) * 0.5;
            precursor.isolation_window.set(
                MS_isolation_window_target_m_z,
                window.0 + width,
                MS_m_z,
            );
            precursor
                .isolation_window
                .set(MS_isolation_window_lower_offset, width, MS_m_z);
            precursor
                .isolation_window
                .set(MS_isolation_window_upper_offset, width, MS_m_z);
            let mut selected_ion = SelectedIon::default();
            selected_ion.set(MS_selected_ion_m_z, window.0 + width, MS_m_z);
            precursor.selected_ions.push(selected_ion);
        }
        result.set_cv(MS_profile_spectrum);
        let full_data = detail_level == DetailLevel::FullData;
        if let (false, Some((x, y))) = (full_data, &arrays) {
            if x.len() >= 3 {
                set_profile_metadata(result, |k| x[k], y);
            } else {
                result.default_array_length = y.len();
                if let (Some(&lo), Some(&hi)) = (x.first(), x.last()) {
                    result.set(MS_lowest_observed_m_z, lo, MS_m_z);
                    result.set(MS_highest_observed_m_z, hi, MS_m_z);
                }
            }
            return Ok(());
        }
        let (mz, intensity, mobility) = match arrays {
            // Agilent profile mode data returns all zero-intensity samples, so we filter out
            // samples that aren't adjacent to a non-zero-intensity sample value
            Some((x, y)) if x.len() >= 3 => {
                let (mz, it) = trim_zero_runs(|k| x[k], &y);
                (mz, it, None)
            }
            Some((x, y)) => (x, y.iter().map(|&v| f64::from(v)).collect::<Vec<_>>(), None),
            None => {
                // MIDAC getCombinedSpectrumData: every drift scan opens with its grid's first bin
                // and closes with the bin past its grid's end, both at zero intensity
                let (mut mz, mut it, mut mob) = (Vec::new(), Vec::new(), Vec::new());
                for &(_, record) in &frame.scans {
                    // MIDAC's drift-scan array, closed by a zero at the bin after the last
                    // stored one
                    let (x, y, end, dt) = data.ims_scan(record).map_err(read_err)?;
                    mz.extend_from_slice(&x);
                    it.extend(y.iter().map(|&v| f64::from(v)));
                    mz.push(end);
                    it.push(0.0);
                    mob.resize(mz.len(), dt);
                }
                (mz, it, Some(mob))
            }
        };
        if full_data {
            result
                .set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
                .map_err(read_err)?;
        }
        if let Some(mob) = mobility.filter(|_| full_data) {
            let mut arr = BinaryDataArray::default();
            arr.set(MS_raw_ion_mobility_array, "", UO_millisecond);
            arr.data = mob;
            result.binary_data_array_ptrs.push(Arc::new(arr));
        }
        // SpectrumList_MetadataFixer::calculatePeakMetadata over the points of non-zero intensity
        let (mut total, mut base_x, mut base_y) = (0.0f64, -1.0f64, -1.0f64);
        let (mut lowest, mut highest) = (f64::MAX, f64::MIN_POSITIVE);
        for (&x, &y) in mz.iter().zip(&intensity) {
            if y == 0.0 {
                continue;
            }
            highest = highest.max(x);
            lowest = lowest.min(x);
            total += y;
            if base_y < y {
                base_y = y;
                base_x = x;
            }
        }
        if !mz.is_empty() {
            if base_y < 0.0 {
                return Err(runtime(format!(
                    "[SpectrumList_Agilent::spectrum] frame {}: an ion-mobility spectrum without a non-zero point is not verified",
                    frame_index + 1
                )));
            }
            // a combined frame has no base peak below DetailLevel_FullData, as in pwiz
            if full_data {
                result.set(MS_base_peak_intensity, base_y, MS_number_of_detector_counts);
                result.set(MS_base_peak_m_z, base_x, MS_m_z);
            }
            result.set(MS_lowest_observed_m_z, lowest, MS_m_z);
            result.set(MS_highest_observed_m_z, highest, MS_m_z);
        }
        result.set(MS_total_ion_current, total, MS_number_of_detector_counts);
        result.default_array_length = mz.len();
        Ok(())
    }

    /// pwiz `getNonMsSpectrum` (DAD spectra).
    fn non_ms_spectrum(&self, result: &mut Spectrum, scan: &mut Scan, row: usize) -> Result<()> {
        let (rt, mut wavelengths, values) = self.data.non_ms_spectrum(row)?;
        result.set_cv(MS_EMR_spectrum);
        result.set_cv(MS_profile_spectrum);
        scan.set(MS_scan_start_time, rt, UO_minute);
        let mut intensities: Vec<f64> = values.iter().map(|&v| f64::from(v)).collect();
        // replace "m/z array" term with "wavelength array"
        result.swap_mz_intensity_arrays(
            &mut wavelengths,
            &mut intensities,
            MS_number_of_detector_counts,
            UO_nanometer,
        )?;
        let wl = result
            .get_mz_array()
            .map(|a| a.data.clone())
            .unwrap_or_default();
        let it = result
            .get_intensity_array()
            .map(|a| a.data.clone())
            .unwrap_or_default();
        if !wl.is_empty() {
            if let Some(i) = (0..10.min(it.len())).find(|&i| it[i] != 0.0) {
                result.set(MS_lowest_observed_wavelength, wl[i], UO_nanometer);
            }
            // else pwiz reads past the end of an array of fewer than 10 points; nothing is written here
            for i in (1..it.len()).rev() {
                if it[i] != 0.0 {
                    result.set(MS_highest_observed_wavelength, wl[i], UO_nanometer);
                    break;
                }
            }
        }
        result.default_array_length = wl.len();
        Ok(())
    }
}

/// The array length and observed m/z range `SpectrumList_Agilent::spectrum` gives a profile of at
/// least 3 points below DetailLevel_FullData: Agilent profile data holds all zero-intensity
/// samples, and only those next to a non-zero one are counted. `x` gives the m/z of a sample.
fn set_profile_metadata(result: &mut Spectrum, x: impl Fn(usize) -> f64, y: &[f32]) {
    let (mut lowest, mut highest) = (f64::MAX, 0.0_f64);
    let mut n = 0usize;
    if y[0] > 0.0 || y[1] > 0.0 {
        n += 1;
        lowest = x(0);
    }
    let last = y.len() - 1;
    for i in 1..last {
        if y[i - 1] > 0.0 || y[i] > 0.0 || y[i + 1] > 0.0 {
            n += 1;
            let mz = x(i);
            lowest = lowest.min(mz);
            highest = highest.max(mz);
        }
    }
    if y[last - 1] > 0.0 || y[last] > 0.0 {
        n += 1;
        highest = x(last);
    }
    result.default_array_length = n;
    result.set(MS_lowest_observed_m_z, lowest, MS_m_z);
    result.set(MS_highest_observed_m_z, highest, MS_m_z);
}

fn finish(mut result: Spectrum, scan: Scan) -> Result<SpectrumPtr> {
    result.scan_list.scans.push(scan);
    Ok(Arc::new(result))
}

/// The FullData zero-run filter of `SpectrumList_Agilent::spectrum`: keep non-zero samples and the
/// zero samples next to them. `x` gives the m/z of a sample and is called for the kept ones only.
fn trim_zero_runs(x: impl Fn(usize) -> f64, y: &[f32]) -> (Vec<f64>, Vec<f64>) {
    let mut mz = Vec::with_capacity(y.len());
    let mut it = Vec::with_capacity(y.len());
    let last_index = y.len();
    let mut index = 0;
    // look for first nonzero value
    while index < last_index && y[index] == 0.0 {
        index += 1;
    }
    if index < last_index {
        if index > 0 {
            mz.push(x(index - 1));
            it.push(0.0);
        }
        mz.push(x(index));
        it.push(f64::from(y[index]));
        index += 1;
        while index < last_index {
            if y[index] != 0.0 {
                mz.push(x(index));
                it.push(f64::from(y[index]));
                index += 1;
            } else {
                // skip over a run of zeros if possible, preserving those adjacent to nonzeros
                mz.push(x(index));
                it.push(0.0);
                let mut z = index + 1;
                while z < last_index && y[z] == 0.0 {
                    z += 1;
                }
                if z < last_index {
                    if z != index + 1 {
                        mz.push(x(z - 1));
                        it.push(0.0);
                    }
                    mz.push(x(z));
                    it.push(f64::from(y[z]));
                }
                index = z + 1;
            }
        }
    }
    (mz, it)
}

impl SpectrumListAgilent {
    /// MS level as reported (All Ions MS1 scans with a collision energy are MS2), and whether the
    /// file stores centroids for the spectrum: `None` if it is not a profile spectrum.
    fn stores_centroids(&self, ie: &IndexEntry) -> Option<(i32, Option<bool>)> {
        if ie.ims.is_none() && ie.scan_id < 0 {
            return None; // not a mass spectrum
        }
        let row = self.data.rows.get(ie.row_number)?;
        let rec = &row.rec;
        let ms_level = if rec.is_all_ions() { 2 } else { rec.ms_level };
        let stored = match row.block {
            // ion mobility: pwiz has no vendor centroids for it either
            _ if ie.ims.is_some() => Some(false),
            // MHDAC cannot centroid triple-quadrupole profiles, and the file has no centroids
            BlockKind::QuadProfile | BlockKind::TofProfileOnly => Some(false),
            BlockKind::TofProfile => Some(rec.blocks.iter().any(|b| b.format_id == FORMAT_PEAK)),
            BlockKind::QuadPoints | BlockKind::TofPeaksNoProfile | BlockKind::TofCentroidOnly => {
                None
            }
        };
        Some((ms_level, stored))
    }
}

impl StoredCentroids for SpectrumListAgilent {
    fn processing_method_name(&self) -> &'static str {
        "Agilent/MassHunter peak picking"
    }

    fn coverage(&self, ms_levels: &IntegerSet) -> StoredCentroidCoverage {
        if self.data.ims.is_some() {
            return StoredCentroidCoverage::None;
        }
        StoredCentroidCoverage::of(
            (0..self.size)
                .filter_map(|i| self.stores_centroids(&self.entry(i)?))
                .filter(|(level, _)| ms_levels.contains(*level))
                .filter_map(|(_, stored)| stored),
        )
    }

    fn spectrum_with_stored_centroids(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels: &IntegerSet,
    ) -> Result<SpectrumPtr> {
        let stored = self
            .entry(index)
            .and_then(|ie| self.stores_centroids(&ie))
            .is_some_and(|(_, stored)| stored == Some(true));
        self.spectrum_centroided(index, detail_level, &|level| {
            stored && ms_levels.contains(level)
        })
    }
}

fn bad_identity(index: usize) -> Error {
    runtime(format!(
        "[SpectrumList_Agilent::spectrumIdentity] Bad index: {index}"
    ))
}

impl SpectrumList for SpectrumListAgilent {
    fn size(&self) -> usize {
        self.size
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.identities
            .get(index, |i| {
                self.native_id(i, &self.entry(i).expect("i < size"))
            })
            .ok_or_else(|| bad_identity(index))
    }

    fn make_spectrum_identity(&self, index: usize) -> Result<SpectrumIdentity> {
        self.identities
            .make(index, |i| {
                self.native_id(i, &self.entry(i).expect("i < size"))
            })
            .ok_or_else(|| bad_identity(index))
    }

    fn find(&self, id: &str) -> usize {
        // a bare number is a 1-based scan number
        if let Ok(scan_number) = id.parse::<usize>() {
            if scan_number >= 1 && scan_number <= self.size {
                return scan_number - 1;
            }
            return self.base.check_native_id_find_result(self, self.size, id);
        }
        match self.index_of(id) {
            Some(i) => i,
            None => self.base.check_native_id_find_result(self, self.size, id),
        }
    }

    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        let level = if get_binary_data {
            DetailLevel::FullData
        } else {
            DetailLevel::FullMetadata
        };
        self.spectrum_centroided(index, level, &|_| false)
    }

    fn known_ms_level(&self, index: usize) -> Option<i32> {
        let entry = self.entry(index)?;
        // a diode array spectrum; `spectrum_centroided` reads its data at every detail level
        (entry.ims.is_none() && entry.scan_id < 0).then_some(0)
    }

    fn spectrum_with_detail(&self, index: usize, detail_level: DetailLevel) -> Result<SpectrumPtr> {
        self.spectrum_centroided(index, detail_level, &|_| false)
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }

    fn as_ion_mobility(&self) -> Option<&dyn SpectrumListIonMobility> {
        Some(self)
    }
}

impl SpectrumListIonMobility for SpectrumListAgilent {
    fn has_ion_mobility(&self) -> bool {
        self.data.ims.is_some()
    }
    fn has_combined_ion_mobility(&self) -> bool {
        self.has_ion_mobility() && self.config.combine_ion_mobility_spectra
    }
    fn can_convert_ion_mobility_and_ccs(&self) -> bool {
        self.ccs().is_some()
    }
    /// NaN without a verified calibration, and for charges other than 1 (unverified).
    fn ion_mobility_to_ccs(&self, ion_mobility: f64, mz: f64, charge: i32) -> f64 {
        self.ccs()
            .map_or(f64::NAN, |c| c.drift_time_to_ccs(ion_mobility, mz, charge))
    }
    /// NaN as for [`ion_mobility_to_ccs`](SpectrumListIonMobility::ion_mobility_to_ccs).
    fn ccs_to_ion_mobility(&self, ccs: f64, mz: f64, charge: i32) -> f64 {
        self.ccs()
            .map_or(f64::NAN, |c| c.ccs_to_drift_time(ccs, mz, charge))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_runs_keep_adjacent_zeros() {
        let x: Vec<f64> = (0..10).map(f64::from).collect();
        let y = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 3.0, 0.0, 0.0];
        let (mz, it) = trim_zero_runs(|k| x[k], &y);
        assert_eq!(mz, vec![1.0, 2.0, 3.0, 5.0, 6.0, 7.0, 8.0]);
        assert_eq!(it, vec![0.0, 1.0, 0.0, 0.0, 2.0, 3.0, 0.0]);
        let (mz, _) = trim_zero_runs(|k| x[k], &[0.0, 0.0, 0.0]);
        assert!(mz.is_empty());
    }

    /// A scanId past i64 is an error, not an overflow panic (MaxMsPerFrame is untrusted).
    #[test]
    fn ims_scan_id_overflow_is_an_error() {
        assert_eq!(ims_scan_id(2, 354, 7).unwrap(), 715);
        assert!(ims_scan_id(2, i64::MAX - 1, 0).is_err());
        assert!(ims_scan_id(1, i64::MAX, 1).is_err());
    }
}
