// Ported from ProteoWizard pwiz/data/vendor_readers/Mobilion/SpectrumList_Mobilion.cpp at ed8dc8a
// (Apache-2.0). See NOTICE.

//! `SpectrumList_Mobilion`.

use crate::adapters::mobilion::data::{Frame, MbiFile};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::*;
use std::sync::Arc;

struct IndexEntry {
    identity: SpectrumIdentity,
    /// Frame number, from 1.
    frame: usize,
    /// Drift scan, from 0; `None` for a combined frame.
    scan: Option<usize>,
}

/// pwiz `SpectrumList_Mobilion`: one spectrum per drift scan with data, or per frame with
/// `combineIonMobilitySpectra`.
pub struct SpectrumListMobilion {
    file: Arc<MbiFile>,
    ignore_zero_intensity_points: bool,
    default_ic: Option<InstrumentConfigurationPtr>,
    base: SpectrumListBase,
    index: Vec<IndexEntry>,
}

/// m/z, intensity and drift scan of each point written.
#[derive(Default)]
struct Points {
    mz: Vec<f64>,
    intensity: Vec<f64>,
    scan: Vec<usize>,
}

impl SpectrumListMobilion {
    pub(crate) fn new(
        file: Arc<MbiFile>,
        config: &ReaderConfig,
        default_ic: Option<InstrumentConfigurationPtr>,
        dp: DataProcessingPtr,
    ) -> rawbridge_msdata::io::Result<Self> {
        let mut index = Vec::new();
        let mut push = |frame: usize, scan: Option<usize>| {
            let i = index.len();
            index.push(IndexEntry {
                identity: SpectrumIdentity {
                    index: i,
                    id: match scan {
                        None => format!("merged={} frame={frame}", i + 1),
                        Some(scan) => format!("frame={frame} scan={}", scan + 1),
                    },
                    spot_id: String::new(),
                    source_file_position: -1,
                },
                frame,
                scan,
            });
        };
        for frame in 1..=file.frames().len() {
            if config.combine_ion_mobility_spectra {
                push(frame, None);
            } else {
                for scan in file.scans(frame)? {
                    push(frame, Some(scan));
                }
            }
        }
        let mut base = SpectrumListBase::default();
        base.set_data_processing_ptr(Some(dp));
        Ok(SpectrumListMobilion {
            file,
            ignore_zero_intensity_points: config.ignore_zero_intensity_points,
            default_ic,
            base,
            index,
        })
    }

    /// The stored points `range` of a frame. Unless zeros are ignored, a zero is added on each
    /// side of every run of neighbouring TOF samples (pwiz `getCombinedSpectrumData`, and the
    /// same loop for one drift scan).
    fn points(&self, frame: &Frame, entry: &IndexEntry) -> rawbridge_msdata::io::Result<Points> {
        let data = self.file.frame_data(entry.frame)?;
        let scans = match entry.scan {
            Some(scan) => scan..scan + 1,
            None => 0..data.starts.len() - 1,
        };
        let mut out = Points::default();
        let mut push = |tof: i64, count: i32, scan: usize| {
            out.mz.push(self.file.mz(frame, tof));
            out.intensity.push(f64::from(count));
            out.scan.push(scan);
        };
        let mut previous: Option<(i64, usize)> = None;
        for scan in scans {
            for i in data.starts[scan]..data.starts[scan + 1] {
                let tof = data.tof[i];
                if !self.ignore_zero_intensity_points {
                    match previous {
                        None => push(tof - 1, 0, scan),
                        // pwiz subtracts unsigned indices, so a step back (the next drift scan)
                        // counts as a gap; the same or the next sample does not.
                        Some((p, s)) if tof < p || tof - p > 1 => {
                            push(p + 1, 0, s);
                            push(tof - 1, 0, scan);
                        }
                        Some(_) => {}
                    }
                }
                push(tof, data.counts[i], scan);
                previous = Some((tof, scan));
            }
        }
        if let (Some((p, s)), false) = (previous, self.ignore_zero_intensity_points) {
            push(p + 1, 0, s);
        }
        Ok(out)
    }

    fn build(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> rawbridge_msdata::io::Result<Spectrum> {
        let entry = self.index.get(index).ok_or_else(|| {
            rawbridge_msdata::io::Error::Malformed(format!(
                "[SpectrumList_Mobilion::spectrum()] Bad index: {index}"
            ))
        })?;
        let frame = &self.file.frames()[entry.frame - 1];
        let mut result = Spectrum {
            identity: entry.identity.clone(),
            ..Default::default()
        };
        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan {
            instrument_configuration_ptr: self.default_ic.clone(),
            ..Default::default()
        };

        let ms_level = frame.ms_level();
        result.set_cv(if ms_level == 2 {
            MS_MSn_spectrum
        } else {
            MS_MS1_spectrum
        });
        result.set(MS_ms_level, ms_level, CVID_Unknown);
        scan.set(MS_scan_start_time, frame.start_time, UO_second);
        if detail_level == DetailLevel::InstantMetadata {
            result.scan_list.scans.push(scan);
            return Ok(result);
        }

        result.set_cv(if frame.negative {
            MS_negative_scan
        } else {
            MS_positive_scan
        });
        result.set_cv(MS_profile_spectrum);
        // pwiz writes the total of the whole frame on each of its drift scans
        result.set(
            MS_total_ion_current,
            // an integer in pwiz, so written without an exponent
            self.file.frame_data(entry.frame)?.total() as i64,
            CVID_Unknown,
        );
        let max_mz = self.file.max_mz;
        scan.scan_windows.push(ScanWindow::new(0.0, max_mz, MS_m_z));
        if let Some(s) = entry.scan {
            scan.set(
                MS_ion_mobility_drift_time,
                frame.drift_time(s),
                UO_millisecond,
            );
        }
        result.scan_list.scans.push(scan);

        if ms_level > 1 {
            // All-ions fragmentation: pwiz writes the whole m/z range as the isolation window
            // and its middle as a placeholder selected ion.
            let half = max_mz / 2.0;
            let mut precursor = Precursor::default();
            precursor
                .isolation_window
                .set(MS_isolation_window_upper_offset, half, MS_m_z);
            precursor
                .isolation_window
                .set(MS_isolation_window_lower_offset, half, MS_m_z);
            precursor
                .isolation_window
                .set(MS_isolation_window_target_m_z, half, MS_m_z);
            precursor
                .activation
                .set_cv(MS_beam_type_collision_induced_dissociation);
            if let Some(energy) = frame.collision_energy {
                precursor
                    .activation
                    .set(MS_collision_energy, energy, UO_electronvolt);
            }
            precursor.selected_ions.push(SelectedIon::new(half));
            result.precursors.push(precursor);
        }
        if detail_level < DetailLevel::FullMetadata {
            return Ok(result);
        }

        let points = self.points(frame, entry)?;
        if detail_level == DetailLevel::FullMetadata {
            result.default_array_length = points.mz.len();
            return Ok(result);
        }
        result
            .set_mz_intensity_arrays(&points.mz, &points.intensity, MS_number_of_detector_counts)
            .map_err(|e| rawbridge_msdata::io::Error::Malformed(e.to_string()))?;
        if entry.scan.is_none() {
            let mut mobility = BinaryDataArray::default();
            mobility.set(MS_raw_ion_mobility_array, "", UO_millisecond);
            mobility.data = points.scan.iter().map(|&s| frame.drift_time(s)).collect();
            result.binary_data_array_ptrs.push(Arc::new(mobility));
        }
        Ok(result)
    }
}

impl SpectrumList for SpectrumListMobilion {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            Error::Runtime(format!(
                "[SpectrumList_Mobilion::spectrumIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        // sorted by frame, then drift scan
        let field = |name| id::value(id, name).ok()?.parse::<usize>().ok();
        let scan = field("scan").and_then(|s| s.checked_sub(1));
        let key = (field("frame"), scan);
        self.index
            .binary_search_by_key(&key, |e| (Some(e.frame), e.scan))
            .ok()
            .filter(|&i| self.index[i].identity.id == id)
            .unwrap_or_else(|| {
                self.base
                    .check_native_id_find_result(self, self.index.len(), id)
            })
    }

    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        self.spectrum_with_detail(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
        )
    }

    fn spectrum_with_detail(&self, index: usize, detail_level: DetailLevel) -> Result<SpectrumPtr> {
        self.build(index, detail_level)
            .map(Arc::new)
            .map_err(|e| Error::Runtime(e.to_string()))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }

    fn warn_once(&self, msg: &str) {
        self.base.warn_once(msg);
    }
}
