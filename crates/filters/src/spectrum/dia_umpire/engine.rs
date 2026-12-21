// Ported from ProteoWizard pwiz/analysis/dia_umpire/DiaUmpire.cpp (DiaUmpire::Impl, DiaWindow)
// at ed8dc8a (Apache-2.0; Java original by Chih-Chiang Tsou, Apache-2.0). See NOTICE.

//! The DIA-Umpire signal extraction: DIA window assignment, MS1 and MS2 peak
//! curve detection, isotope clustering, precursor-fragment grouping and
//! pseudo-MS/MS spectrum generation.
//!
//! Determinism: pwiz runs windows, smoothing and clustering on thread pools
//! and collects some results in completion order before sorting them with
//! `std::sort`. This port computes every window independently (windows run in
//! parallel, each window sequentially), merges in window order and sorts with
//! MSVC's `std::sort`, so the result never depends on the thread count.

use super::math::{ChiSquareGof, in_mass_defect_range};
use super::params::{Config, InstrumentParameter, MzRange, PROTON_F, WindowScheme};
use super::peak_cluster::{
    ClusteringContext, IsotopePatternMap, PeakCluster, PrecursorFragmentPairEdge, cluster_curve,
    corr_calc_cluster_to_curve, generate_isotope_pattern_map, pseudo_msms_peaks,
};
use super::peak_curve::PeakCurve;
use super::scan_data::{ScanCollection, XyzData};
use crate::error::{FilterError, Result};
use crate::msvc_sort::msvc_sort;
use rawbridge_msdata::model::{
    InstrumentConfigurationPtr, MS_MSn_spectrum, MS_centroid_spectrum,
    MS_isolation_window_lower_offset, MS_isolation_window_target_m_z,
    MS_isolation_window_upper_offset, MS_m_z, MS_ms_level, MS_number_of_detector_counts,
    MS_profile_spectrum, MS_scan_start_time, MS_selected_ion_m_z, Precursor, Scan, Spectrum,
    SpectrumList, UO_minute, UserParam,
};
use std::collections::{BTreeMap, HashSet};

/// One generated pseudo-MS/MS spectrum with its sort key (pwiz `PseudoMsMsKey`).
pub struct PseudoMsMs {
    pub scan_time: f32,
    pub target_mz: f32,
    pub charge: i32,
    pub spectrum: Spectrum,
}

/// pwiz `TargetWindow` / `DiaWindow`.
#[derive(Clone, Debug)]
struct DiaWindow {
    mz_range: MzRange,
    spectra_in_range: Vec<usize>,
    /// `nextWindowMzRange` (`MzRange::Empty` = (0, 0) for the last window).
    next_window_mz_range: MzRange,
}

/// Total-order key for pwiz's `std::map<float, ...>`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TimeKey(f32);
impl Eq for TimeKey {}
impl PartialOrd for TimeKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for TimeKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// Peak curves of one level (or window) and their isotope clusters.
struct LevelResult {
    curves: Vec<PeakCurve>,
    clusters: Vec<PeakCluster>,
}

/// pwiz `DiaUmpire::Impl` (computation done in `run`).
pub struct DiaUmpireRun<'a> {
    sl: &'a dyn SpectrumList,
    config: Config,
    instrument_configuration: Option<InstrumentConfigurationPtr>,
    isotope_map: IsotopePatternMap,
    windows: Vec<DiaWindow>,
    ms1_count: i32,
    ms1_cycle_time: f32,
    index_by_scan_time: BTreeMap<TimeKey, usize>,
    ms_level_and_scan_time_by_index: Vec<(i32, f32)>,
    threads: usize,
}

fn runtime(msg: impl Into<String>) -> FilterError {
    FilterError::runtime(msg)
}

impl<'a> DiaUmpireRun<'a> {
    /// `DiaUmpire::Impl::Impl`: runs the whole algorithm, returning the pseudo
    /// spectra sorted by (scan time, target m/z, charge).
    pub fn run(
        sl: &'a dyn SpectrumList,
        config: &Config,
        instrument_configuration: Option<InstrumentConfigurationPtr>,
    ) -> Result<Vec<PseudoMsMs>> {
        check_supported(config)?;
        let threads = if config.multithread_over_windows {
            let t = if config.max_threads > 0 {
                config.max_threads as usize
            } else {
                std::thread::available_parallelism().map_or(1, |n| n.get()) / 2
            };
            t.max(1)
        } else {
            1
        };
        let mut run = DiaUmpireRun {
            sl,
            config: config.clone(),
            instrument_configuration,
            isotope_map: generate_isotope_pattern_map(&config.instrument_parameters),
            windows: Vec::new(),
            ms1_count: 0,
            ms1_cycle_time: 0.0,
            index_by_scan_time: BTreeMap::new(),
            ms_level_and_scan_time_by_index: Vec::new(),
            threads,
        };
        run.build_dia_windows()?;
        let (ms1, ms2_scans) = run.ms1_peak_detection()?;
        run.dia_ms2_peak_detection(&ms1, &ms2_scans)
    }

    /// `BuildDIAWindows()`.
    fn build_dia_windows(&mut self) -> Result<()> {
        let sl = self.sl;
        sl.min_level_accepted(&|s: &Spectrum| Some(s.has_cv_param(MS_ms_level)))?;
        let level = sl
            .min_level_accepted(&|s: &Spectrum| {
                if s.cv_param(MS_ms_level).value_as::<i32>().unwrap_or(0) == 1 {
                    return None;
                }
                Some(
                    !s.precursors.is_empty()
                        && (s.precursors[0]
                            .isolation_window
                            .has_cv_param(MS_isolation_window_target_m_z)
                            || !s.precursors[0].selected_ions.is_empty()
                                && s.precursors[0].selected_ions[0]
                                    .has_cv_param(MS_selected_ion_m_z)),
                )
            })
            .map_err(|_| {
                runtime(
                    "[DiaUmpire::BuildDIAWindows] no MS2 spectra with isolation window target m/z",
                )
            })?;

        let scheme = self.config.dia_target_window_scheme.ok_or_else(|| {
            runtime("[diaUmpire] the params file has no WindowType (SWATH or V_SWATH); pwiz leaves the window scheme undefined in this case")
        })?;
        let ip = &self.config.instrument_parameters;

        // (range, spectra) in creation order
        let mut targets: Vec<(MzRange, Vec<usize>)> = Vec::new();
        if scheme == WindowScheme::SwathVariable {
            for w in &self.config.dia_variable_windows {
                targets.push((*w, Vec::new()));
            }
        }

        for i in 0..sl.size() {
            let s = sl.spectrum_with_detail(i, level)?;
            if s.has_cv_param(MS_profile_spectrum) {
                return Err(runtime(
                    "[DiaUmpire::BuildDIAWindows] DIA Umpire requires centroided spectra; use the peakPicking filter",
                ));
            }
            let ms_level = s.cv_param_value_or_default::<i32>(MS_ms_level, 0)?;
            if s.scan_list.empty() {
                continue;
            }
            let first = s.scan_list.scans.first().ok_or_else(|| {
                runtime("[diaUmpire] scan list has parameters but no scan (undefined in pwiz)")
            })?;
            let scan_time = (first.cv_param(MS_scan_start_time).time_in_seconds()? / 60.0) as f32;
            if self.ms_level_and_scan_time_by_index.len() != i {
                return Err(runtime(
                    "[diaUmpire] a spectrum without a scan list precedes others; pwiz indexes its scan table out of bounds",
                ));
            }
            self.ms_level_and_scan_time_by_index
                .push((ms_level, scan_time));
            self.index_by_scan_time.insert(TimeKey(scan_time), i);
            if ms_level == 1 {
                self.ms1_count += 1;
            }
            if scan_time > ip.EndRT {
                break;
            }
            if ms_level < 2 || s.precursors.is_empty() {
                continue;
            }
            let p0 = &s.precursors[0];
            let mut target = p0
                .isolation_window
                .cv_param_value_or_default::<f32>(MS_isolation_window_target_m_z, 0.0)?;
            if target == 0.0 && !p0.selected_ions.is_empty() {
                target = p0.selected_ions[0]
                    .cv_param_value_or_default::<f32>(MS_selected_ion_m_z, 0.0)?;
                if target == 0.0 {
                    continue;
                }
            }
            let mut lower = p0
                .isolation_window
                .cv_param_value_or_default::<f32>(MS_isolation_window_lower_offset, 0.0)?;
            let mut upper = p0
                .isolation_window
                .cv_param_value_or_default::<f32>(MS_isolation_window_upper_offset, 0.0)?;

            if scheme == WindowScheme::SwathVariable {
                if let Some(w) = targets
                    .iter_mut()
                    .find(|(r, _)| r.begin <= target && r.end >= target)
                {
                    w.1.push(i);
                }
            } else {
                if lower == 0.0 || upper == 0.0 {
                    let size = self.config.dia_fixed_window_size.ok_or_else(|| {
                        runtime("[diaUmpire] spectra lack isolation window offsets and the params file has no WindowSize (undefined in pwiz)")
                    })?;
                    lower = (size + 1) as f32 * 0.2f32;
                    upper = (size + 1) as f32 * 0.8f32;
                }
                let range = MzRange::new(target - lower, target + upper);
                if let Some(w) = targets.iter_mut().find(|(r, _)| *r == range) {
                    w.1.push(i);
                } else {
                    targets.push((range, vec![i]));
                }
            }
        }

        if self.ms1_count == 0 {
            return Err(runtime(
                "[DiaUmpire::BuildDIAWindows] no MS1 scans detected; they are required for DIA Umpire to work",
            ));
        }
        let first = self.index_by_scan_time.keys().next().expect("ms1").0;
        let last = self.index_by_scan_time.keys().next_back().expect("ms1").0;
        self.ms1_cycle_time = (last - first) / self.ms1_count as f32;

        if targets.is_empty() {
            return Err(runtime("[DiaUmpire::BuildDIAWindows] no target windows"));
        }
        // descending begin m/z (MSVC std::sort)
        let mut order: Vec<usize> = (0..targets.len()).collect();
        msvc_sort(&mut order, &mut |a, b| {
            targets[*a].0.begin > targets[*b].0.begin
        });
        for k in 0..order.len() - 1 {
            let (range, spectra) = &targets[order[k]];
            if spectra.is_empty() {
                if scheme == WindowScheme::SwathVariable {
                    eprintln!(
                        "Warning: DIA window [{}-{}] has no spectra assigned to it; are the variable windows set correctly?",
                        range.begin, range.end
                    );
                }
                continue;
            }
            self.windows.push(DiaWindow {
                mz_range: *range,
                spectra_in_range: spectra.clone(),
                next_window_mz_range: targets[order[k + 1]].0,
            });
        }
        let (range, spectra) = &targets[order[order.len() - 1]];
        self.windows.push(DiaWindow {
            mz_range: *range,
            spectra_in_range: spectra.clone(),
            next_window_mz_range: MzRange::default(),
        });
        Ok(())
    }

    /// `GetAllScanCollectionByMSLabel` for MS1 and MS2 in one pass; returns
    /// (MS1 collection, MS2 collection). pwiz's MS1 collection also holds the
    /// MS2 scans, which MS1 peak detection never reads.
    fn read_scan_collections(&self) -> Result<(ScanCollection, ScanCollection)> {
        let ip = &self.config.instrument_parameters;
        let lower_bound_or = |t: f32, default: usize| {
            self.index_by_scan_time
                .range(TimeKey(t)..)
                .next()
                .map_or(default, |(_, &i)| i)
        };
        let last_index = *self.index_by_scan_time.values().next_back().expect("ms1");
        let mut start = lower_bound_or(ip.StartRT, 0);
        let mut end = lower_bound_or(ip.EndRT, last_index);
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }
        let mut ms1 = ScanCollection::default();
        let mut ms2 = ScanCollection::default();
        for index in start..=end {
            let s = self.sl.spectrum(index, true)?;
            let ms_level = self
                .ms_level_and_scan_time_by_index
                .get(s.identity.index)
                .ok_or_else(|| {
                    runtime("[diaUmpire] spectrum index beyond the scan table (undefined in pwiz)")
                })?
                .0;
            if ms_level == 1 {
                ms1.add_scan(&s)?;
            } else if ms_level == 2 {
                ms2.add_scan(&s)?;
            }
        }
        // Preprocessing (pwiz posts each scan to a thread pool; per-scan independent)
        for coll in [&mut ms1, &mut ms2] {
            let mut scans: Vec<&mut super::scan_data::ScanData> = coll.scans.values_mut().collect();
            let chunk = scans.len().div_ceil(self.threads.max(1)).max(1);
            std::thread::scope(|scope| {
                for part in scans.chunks_mut(chunk) {
                    scope.spawn(move || {
                        for s in part.iter_mut() {
                            s.preprocessing(ip);
                        }
                    });
                }
            });
            coll.sort_indices();
        }
        Ok((ms1, ms2))
    }

    /// `MS1PeakDetection()`; returns the MS1 curves/clusters and the MS2 scans.
    fn ms1_peak_detection(&mut self) -> Result<(LevelResult, ScanCollection)> {
        let ip = &mut self.config.instrument_parameters;
        ip.NoPeakPerMin = (ip.SmoothFactor as f32 / self.ms1_cycle_time) as i32;
        let (ms1_scans, ms2_scans) = self.read_scan_collections()?;
        let ip = &self.config.instrument_parameters;
        let curves = find_all_mz_trace_peak_curves(&ms1_scans, ip.MS1PPM, 1, ip, &[])
            .map_err(|e| runtime(format!("[DiaUmpire::MS1PeakDetection] {}", e.what())))?;
        drop(ms1_scans);
        let curves = peak_curve_smoothing(curves, ip)?;
        let result =
            peak_curve_corr_clustering(MzRange::new(-1e30, 1e30), curves, 1, ip, &self.isotope_map);
        Ok((result, ms2_scans))
    }

    /// `DIAMS2PeakDetection()`.
    fn dia_ms2_peak_detection(
        &self,
        ms1: &LevelResult,
        ms2_scans: &ScanCollection,
    ) -> Result<Vec<PseudoMsMs>> {
        let n = self.windows.len();
        let mut results: Vec<Option<Result<Vec<PseudoMsMs>>>> = (0..n).map(|_| None).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workers = self.threads.min(n).max(1);
        let slots: Vec<std::sync::Mutex<Option<Result<Vec<PseudoMsMs>>>>> =
            (0..n).map(|_| std::sync::Mutex::new(None)).collect();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let w = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if w >= n {
                            break;
                        }
                        let r = self.process_window(&self.windows[w], ms1, ms2_scans);
                        *slots[w].lock().expect("slot") = Some(r);
                    }
                });
            }
        });
        for (w, slot) in slots.into_iter().enumerate() {
            results[w] = slot.into_inner().expect("slot");
        }
        let mut all = Vec::new();
        for r in results {
            all.extend(r.expect("window processed")?);
        }
        // sort keys (MSVC std::sort over the window-ordered list)
        let mut order: Vec<usize> = (0..all.len()).collect();
        msvc_sort(&mut order, &mut |a, b| {
            let (l, r) = (&all[*a], &all[*b]);
            if l.scan_time == r.scan_time {
                if l.target_mz == r.target_mz {
                    l.charge < r.charge
                } else {
                    l.target_mz < r.target_mz
                }
            } else {
                l.scan_time < r.scan_time
            }
        });
        let mut slots: Vec<Option<PseudoMsMs>> = all.into_iter().map(Some).collect();
        let mut out = Vec::with_capacity(slots.len());
        for (index, o) in order.into_iter().enumerate() {
            let mut p = slots[o].take().expect("unique");
            p.spectrum.identity.index = index;
            p.spectrum.identity.id = format!("merged={index}");
            out.push(p);
        }
        Ok(out)
    }

    /// The body of pwiz's per-window lambda in `DIAMS2PeakDetection`.
    fn process_window(
        &self,
        window: &DiaWindow,
        ms1: &LevelResult,
        ms2_scans: &ScanCollection,
    ) -> Result<Vec<PseudoMsMs>> {
        let ip = &self.config.instrument_parameters;
        let curves =
            find_all_mz_trace_peak_curves(ms2_scans, ip.MS2PPM, 2, ip, &window.spectra_in_range)
                .map_err(|e| runtime(format!("[DiaUmpire::DIAMS2PeakDetection] {}", e.what())))?;
        let curves = peak_curve_smoothing(curves, ip)?;
        let level = peak_curve_corr_clustering(window.mz_range, curves, 2, ip, &self.isotope_map);

        if level.curves.is_empty() {
            return Err(runtime(format!(
                "[diaUmpire] no peak detected for window {}-{}; pwiz never finishes in this case",
                window.mz_range.begin, window.mz_range.end
            )));
        }

        // mass defect filter (pwiz keeps the curves in reverse order)
        let kept: Vec<usize> = if ip.MassDefectFilter {
            (0..level.curves.len())
                .rev()
                .filter(|&i| {
                    (1..=2).any(|charge| {
                        let mass = charge as f32 * (level.curves[i].target_mz - PROTON_F);
                        in_mass_defect_range(mass, ip.MassDefectOffset)
                    })
                })
                .collect()
        } else {
            (0..level.curves.len()).collect()
        };
        // multimap<float ApexRT, curve> in insertion order
        let mut by_rt: Vec<(f32, usize)> =
            kept.iter().map(|&i| (level.curves[i].apex_rt, i)).collect();
        by_rt.sort_by(|a, b| a.0.total_cmp(&b.0));

        let fragments_clu2cur = pair_building(
            &ms1.clusters,
            &ms1.curves,
            window.mz_range,
            &by_rt,
            &level.curves,
            ip,
            true,
        );
        let unfrag_clu2cur = pair_building(
            &level.clusters,
            &level.curves,
            window.mz_range,
            &by_rt,
            &level.curves,
            ip,
            false,
        );

        let mut out = Vec::new();
        // PreparePseudoMSMS
        for c in &ms1.clusters {
            let target_mz = c.target_mz(&ms1.curves);
            if window.mz_range.begin > c.max_mz() || window.mz_range.end < target_mz {
                continue;
            }
            let Some(frags) = fragments_clu2cur.get(&c.index) else {
                continue;
            };
            // pwiz MzRange::empty() compares addresses and is never true for the copy
            if window.next_window_mz_range.end < target_mz {
                let quality = if c.isotope_complete(3) { 1 } else { 2 };
                out.push(self.make_spectrum(c, &ms1.curves, frags.clone(), quality)?);
            }
        }
        for c in &level.clusters {
            let target_mz = c.target_mz(&level.curves);
            if window.mz_range.begin > target_mz || window.mz_range.end < target_mz {
                continue;
            }
            let Some(frags) = unfrag_clu2cur.get(&c.index) else {
                continue;
            };
            out.push(self.make_spectrum(c, &level.curves, frags.clone(), 3)?);
        }
        Ok(out)
    }

    /// Builds the pseudo spectrum as pwiz writes it to (and reads it back from) the spill file.
    fn make_spectrum(
        &self,
        cluster: &PeakCluster,
        curves: &[PeakCurve],
        fragments: Vec<PrecursorFragmentPairEdge>,
        quality: i32,
    ) -> Result<PseudoMsMs> {
        let ip = &self.config.instrument_parameters;
        let (mut mz, mut intensity) = pseudo_msms_peaks(fragments, cluster.neutral_mass, ip);
        let rt = cluster.peak_height_rt[0];
        let target_mz = cluster.target_mz(curves);

        let mut s = Spectrum::default();
        s.set(MS_ms_level, 2, rawbridge_msdata::model::CVID_Unknown);
        s.set_cv(MS_MSn_spectrum);
        s.set_cv(MS_centroid_spectrum);
        s.user_params.push(UserParam::new(
            "DIA-Umpire quality level",
            quality.to_string(),
            "xsd:positiveInteger",
            rawbridge_msdata::model::CVID_Unknown,
        ));
        let mut scan = Scan::default();
        scan.set(
            MS_scan_start_time,
            (rt as f64 * 10000.0).round() / 10000.0,
            UO_minute,
        );
        scan.instrument_configuration_ptr = self.instrument_configuration.clone();
        s.scan_list.scans.push(scan);
        s.precursors.push(Precursor::with_intensity_and_charge(
            target_mz as f64,
            cluster.peak_height[0] as f64,
            cluster.charge,
            MS_number_of_detector_counts,
        ));
        s.swap_mz_intensity_arrays(
            &mut mz,
            &mut intensity,
            MS_number_of_detector_counts,
            MS_m_z,
        )?;
        Ok(PseudoMsMs {
            scan_time: rt,
            target_mz,
            charge: cluster.charge,
            spectrum: s,
        })
    }
}

/// Fails closed on settings whose pwiz behaviour is a side effect outside the
/// spectrum list or undefined.
fn check_supported(config: &Config) -> Result<()> {
    let ip = &config.instrument_parameters;
    if config.export_ms1_cluster_table || config.export_ms2_cluster_table {
        return Err(runtime(
            "[diaUmpire] ExportPrecursorPeak/ExportFragmentPeak (cluster CSV export) is not supported",
        ));
    }
    if !(3..=10).contains(&ip.MaxNoPeakCluster) || !(3..=10).contains(&ip.MaxMS2NoPeakCluster) {
        return Err(runtime(
            "[diaUmpire] MaxNoPeakCluster must be between 3 and 10 (other values index out of bounds in pwiz)",
        ));
    }
    if ip.MinNoPeakCluster > ip.MaxNoPeakCluster || ip.MinMS2NoPeakCluster > ip.MaxMS2NoPeakCluster
    {
        return Err(runtime(
            "[diaUmpire] MinNoPeakCluster exceeds MaxNoPeakCluster (out of bounds in pwiz)",
        ));
    }
    Ok(())
}

/// `FindAllMzTracePeakCurves`.
fn find_all_mz_trace_peak_curves(
    scans: &ScanCollection,
    ppm_tolerance: f32,
    ms_level: i32,
    ip: &InstrumentParameter,
    scan_indices: &[usize],
) -> Result<Vec<PeakCurve>> {
    let mut included: HashSet<(i32, u32)> = HashSet::new();
    let mut curves = Vec::new();
    let mut pre_rt = 0f32;
    let snr = if ms_level == 1 { ip.SN } else { ip.MS2SN };
    let scan_nos: &[usize] = if scan_indices.is_empty() {
        scans.get_scan_no_array(ms_level)?
    } else {
        scan_indices
    };

    for scan_idx in 0..scan_nos.len() {
        let Some(scan) = scans.get_scan(scan_nos[scan_idx] as i32) else {
            continue;
        };
        if pre_rt == 0.0 {
            pre_rt = scan.retention_time - 0.01f32;
        }
        let data = &scan.points.data;
        for peak_idx in 0..data.len() {
            let peak = data[peak_idx];
            if peak.x < ip.MinMZ {
                continue;
            }
            if !included.insert((scan.scan_num, peak.x.to_bits())) {
                continue;
            }
            let mut startmz = peak.x;
            let mut startint = peak.y;
            for next in &data[peak_idx + 1..] {
                if InstrumentParameter::calc_ppm(next.x, startmz) > ppm_tolerance {
                    break;
                }
                if !included.insert((scan.scan_num, next.x.to_bits())) {
                    continue;
                }
                if next.y >= startint {
                    startmz = next.x;
                    startint = next.y;
                }
            }

            let mut curve = PeakCurve::new(ms_level);
            curve.add_peak(XyzData::new(pre_rt, startmz, scan.background))?;
            curve.add_peak(XyzData::new(scan.retention_time, startmz, startint))?;
            curve.start_scan = scan.scan_num;

            let mut missed_scan = 0;
            let mut endrt = scan.retention_time;
            let mut end_scan = scan.scan_num;
            let mut bk = 0f32;
            let mut scan2_idx = scan_idx + 1;
            while scan2_idx < scan_nos.len() && missed_scan < ip.NoMissedScan {
                let Some(scan2) = scans.get_scan(scan_nos[scan2_idx] as i32) else {
                    break;
                };
                scan2_idx += 1;
                let scan_no2 = scan2.scan_num;
                endrt = scan2.retention_time;
                end_scan = scan2.scan_num;
                bk = scan2.background;
                let mut currentmz = 0f32;
                let mut currentint = 0f32;

                if scan2.points.data.is_empty() {
                    if ip.FillGapByBK {
                        curve.add_peak(XyzData::new(
                            scan2.retention_time,
                            curve.target_mz,
                            scan2.background,
                        ))?;
                    }
                    missed_scan += 1;
                    continue;
                }

                let mzidx = scan2.points.get_lower_index_of_x(curve.target_mz) as usize;
                for current in &scan2.points.data[mzidx..] {
                    if current.x < ip.MinMZ {
                        continue;
                    }
                    if included.contains(&(scan_no2, current.x.to_bits())) {
                        continue;
                    }
                    if InstrumentParameter::calc_ppm(current.x, curve.target_mz) > ppm_tolerance {
                        if current.x > curve.target_mz {
                            break;
                        }
                    } else {
                        included.insert((scan_no2, current.x.to_bits()));
                        if currentint < current.y {
                            currentmz = current.x;
                            currentint = current.y;
                        }
                    }
                }

                if currentmz == 0.0 {
                    if ip.FillGapByBK {
                        curve.add_peak(XyzData::new(
                            scan2.retention_time,
                            curve.target_mz,
                            scan2.background,
                        ))?;
                    }
                    missed_scan += 1;
                } else {
                    missed_scan = 0;
                    curve.add_peak(XyzData::new(scan2.retention_time, currentmz, currentint))?;
                }
            }
            curve.add_peak(XyzData::new(endrt, curve.target_mz, bk))?;
            curve.end_scan = end_scan;

            if curve.raw_snr() > snr && curve.peak_list.len() as i32 >= ip.MinPeakPerPeakCurve + 2 {
                curves.push(curve);
            }
        }
        pre_rt = scan.retention_time;
    }
    for (i, c) in curves.iter_mut().enumerate() {
        c.index = i as i32 + 1;
    }
    Ok(curves)
}

/// `PeakCurveSmoothing`: B-spline, CWT region detection and splitting, then
/// sorting by (TargetMz, ApexRT) and re-indexing.
fn peak_curve_smoothing(
    curves: Vec<PeakCurve>,
    ip: &InstrumentParameter,
) -> Result<Vec<PeakCurve>> {
    let mut result: Vec<PeakCurve> = Vec::with_capacity(curves.len());
    for mut curve in curves {
        curve.do_bspline(ip)?;
        if ip.DetectByCWT {
            curve.detect_peak_region(ip)?;
            result.extend(curve.separate_peak_by_region(ip)?);
        } else {
            result.push(curve);
        }
    }
    let mut order: Vec<usize> = (0..result.len()).collect();
    msvc_sort(&mut order, &mut |a, b| {
        let (l, r) = (&result[*a], &result[*b]);
        if l.target_mz == r.target_mz {
            l.apex_rt < r.apex_rt
        } else {
            l.target_mz < r.target_mz
        }
    });
    let mut slots: Vec<Option<PeakCurve>> = result.into_iter().map(Some).collect();
    let mut sorted = Vec::with_capacity(slots.len());
    for (i, o) in order.into_iter().enumerate() {
        let mut c = slots[o].take().expect("unique");
        c.index = i as i32 + 1;
        sorted.push(c);
    }
    Ok(sorted)
}

/// `PeakCurveCorrClustering`.
fn peak_curve_corr_clustering(
    mz_range: MzRange,
    mut curves: Vec<PeakCurve>,
    ms_level: i32,
    ip: &InstrumentParameter,
    isotope_map: &IsotopePatternMap,
) -> LevelResult {
    let (max_no, min_no, start_charge, end_charge) = if ms_level == 1 {
        (
            ip.MaxNoPeakCluster,
            ip.MinNoPeakCluster,
            ip.StartCharge,
            ip.EndCharge,
        )
    } else {
        (
            ip.MaxMS2NoPeakCluster,
            ip.MinMS2NoPeakCluster,
            ip.MS2StartCharge,
            ip.MS2EndCharge,
        )
    };
    let gof = ChiSquareGof::new(max_no);
    let mut job_results = Vec::new();
    {
        let ctx = ClusteringContext {
            curves: &curves,
            parameter: ip,
            isotope_map,
            gof: &gof,
            start_charge,
            end_charge,
            max_no_of_clusters: max_no,
            min_no_of_clusters: min_no,
        };
        for (t, c) in curves.iter().enumerate() {
            if c.target_mz < mz_range.begin || c.target_mz > mz_range.end {
                continue;
            }
            job_results.push(cluster_curve(&ctx, t));
        }
    }
    for r in &job_results {
        for &(c, charge) in &r.charge_grouped {
            curves[c].charge_grouped.insert(charge);
        }
    }
    let mut clusters: Vec<PeakCluster> = Vec::new();
    for r in job_results {
        for mut cluster in r.clusters {
            if !ip.RemoveGroupedPeaks
                || !curves[cluster.mono]
                    .charge_grouped
                    .contains(&cluster.charge)
            {
                cluster.index = clusters.len() as i32 + 1;
                clusters.push(cluster);
            }
        }
    }
    LevelResult { curves, clusters }
}

/// `PrecursorFragmentPairBuildingForMS1` (`for_ms1`) and
/// `PrecursorFragmentPairBuildingForUnfragmentedIon`: cluster index -> edges.
fn pair_building(
    clusters: &[PeakCluster],
    cluster_curves: &[PeakCurve],
    mz_range: MzRange,
    by_rt: &[(f32, usize)],
    window_curves: &[PeakCurve],
    ip: &InstrumentParameter,
    for_ms1: bool,
) -> BTreeMap<i32, Vec<PrecursorFragmentPairEdge>> {
    let mut clu2cur: BTreeMap<i32, Vec<PrecursorFragmentPairEdge>> = BTreeMap::new();
    if !for_ms1 && clusters.is_empty() {
        return clu2cur;
    }
    for c in clusters {
        if c.max_mz() < mz_range.begin || c.target_mz(cluster_curves) > mz_range.end {
            continue;
        }
        let list = corr_calc_cluster_to_curve(c, cluster_curves, by_rt, window_curves, ip);
        if !list.is_empty() {
            clu2cur.insert(c.index, list);
        }
    }

    if for_ms1 {
        // BuildFragmentMS1ranking
        let mut ranking: BTreeMap<i32, Vec<f32>> = BTreeMap::new();
        for edges in clu2cur.values() {
            for e in edges {
                ranking
                    .entry(e.peak_curve_index_b)
                    .or_default()
                    .push(e.correlation);
            }
        }
        for v in ranking.values_mut() {
            // descending std::sort of floats (ties are equal values)
            v.sort_by(|a, b| b.total_cmp(a));
        }
        for edges in clu2cur.values_mut() {
            for e in edges.iter_mut() {
                let list = &ranking[&e.peak_curve_index_b];
                if let Some(pos) = list.iter().position(|&s| s <= e.correlation) {
                    e.fragment_ms1_rank = pos as i32 + 1;
                    e.fragment_ms1_rank_score = e.fragment_ms1_rank as f32 / list.len() as f32;
                }
            }
        }
    }
    // the unfragmented-ion variant ranks against an always-empty map in pwiz,
    // so its edges keep FragmentMS1Rank = 0

    // FilterByCriteria
    let mut filtered = BTreeMap::new();
    for (k, edges) in &clu2cur {
        let score_of = |e: &PrecursorFragmentPairEdge| {
            e.correlation * e.correlation * ((e.intensity as f64).ln() as f32)
        };
        // map keyed by (A, B): the last edge with a given pair wins
        let mut score_list: BTreeMap<(i32, i32), f32> = BTreeMap::new();
        let mut corr_array: Vec<f32> = Vec::with_capacity(edges.len());
        for e in edges {
            let s = score_of(e);
            score_list.insert((e.peak_curve_index_a, e.peak_curve_index_b), s);
            corr_array.push(s);
        }
        corr_array.sort_by(|a, b| b.total_cmp(a));
        let mut newlist = Vec::new();
        for e in edges {
            let s = score_list[&(e.peak_curve_index_a, e.peak_curve_index_b)];
            let corr_rank = corr_array
                .iter()
                .position(|&v| v <= s)
                .map_or(0, |p| p as i32 + 1);
            if e.correlation >= ip.CorrThreshold
                && corr_rank <= ip.RFmax
                && e.fragment_ms1_rank <= ip.RPmax
                && e.delta_apex <= ip.DeltaApex
            {
                newlist.push(*e);
            }
        }
        filtered.insert(*k, newlist);
    }
    filtered
}
