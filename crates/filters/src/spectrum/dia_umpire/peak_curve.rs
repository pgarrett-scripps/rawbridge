// Ported from ProteoWizard pwiz/analysis/dia_umpire/PeakCurve.hpp at ed8dc8a
// (Apache-2.0; Java original by Chih-Chiang Tsou, Apache-2.0). See NOTICE.

//! Single m/z trace peak curve: B-spline smoothing, CWT peak-region detection
//! and splitting into one curve per region.

use super::math::{
    BSpline, WaveletMassDetector, calc_corr, is_definitely_greater_than, is_definitely_less_than,
};
use super::params::InstrumentParameter;
use super::scan_data::{XyData, XyPointCollection, XyzData};
use crate::error::{FilterError, Result};
use crate::msvc_sort::msvc_sort;
use rawbridge_msdata::model::{RealConvertPolicy, to_string_f32};
use std::collections::BTreeSet;

/// pwiz `PeakCurve::PeakRidge`.
#[derive(Clone, Copy, Debug, Default)]
struct PeakRidge {
    rt: f32,
    low_scale: i32,
    continuous_level: i32,
    intensity: f32,
}

/// pwiz `PeakCurve`. `ConflictCorr`, `RegionRidge`/`NoRidgeRegion` and the
/// cached SNR/baseline values only feed pwiz's cluster CSV export and are omitted.
#[derive(Clone, Debug)]
pub struct PeakCurve {
    /// `PeakList` (x = RT, y = m/z, z = intensity).
    pub peak_list: Vec<XyzData>,
    /// `SmoothData` (x = RT, y = intensity).
    pub smooth_data: XyPointCollection,
    total_int_mz_f: f32,
    total_int_f: f32,
    /// `PeakRegionList` (x = start RT, y = apex RT, z = end RT).
    pub peak_region_list: Vec<XyzData>,
    /// `Index` (1-based).
    pub index: i32,
    /// `StartScan`.
    pub start_scan: i32,
    /// `EndScan`.
    pub end_scan: i32,
    /// `MsLevel`.
    pub ms_level: i32,
    /// `TargetMz`.
    pub target_mz: f32,
    /// `ApexRT`.
    pub apex_rt: f32,
    /// `ApexInt`.
    pub apex_int: f32,
    min_int_f: f32,
    /// `ChargeGrouped`.
    pub charge_grouped: BTreeSet<i32>,
}

impl Default for PeakCurve {
    fn default() -> Self {
        PeakCurve {
            peak_list: Vec::new(),
            smooth_data: XyPointCollection::default(),
            total_int_mz_f: 0.0,
            total_int_f: 0.0,
            peak_region_list: Vec::new(),
            index: 0,
            start_scan: -1,
            end_scan: -1,
            ms_level: 0,
            target_mz: 0.0,
            apex_rt: -1.0,
            apex_int: 0.0,
            min_int_f: f32::INFINITY,
            charge_grouped: BTreeSet::new(),
        }
    }
}

impl PeakCurve {
    /// A new curve of `ms_level` (pwiz constructor plus `MsLevel = msLevel`).
    pub fn new(ms_level: i32) -> Self {
        PeakCurve {
            ms_level,
            ..Default::default()
        }
    }

    /// `AddPeak`.
    pub fn add_peak(&mut self, p: XyzData) -> Result<()> {
        if let Some(last) = self.peak_list.last()
            && p.x < last.x
        {
            return Err(FilterError::runtime(format!(
                "[DiaUmpire::PeakCurve::AddPeak] scan time is not monotonically increasing: new time {} < last added time {}",
                to_string_f32(p.x, RealConvertPolicy::AutoNotation),
                to_string_f32(last.x, RealConvertPolicy::AutoNotation)
            )));
        }
        self.peak_list.push(p);
        self.total_int_mz_f += p.y * p.z * p.z;
        self.total_int_f += p.z * p.z;
        if p.z > self.apex_int {
            self.apex_int = p.z;
            self.apex_rt = p.x;
        }
        if p.z < self.min_int_f {
            self.min_int_f = p.z;
        }
        self.target_mz = self.total_int_mz_f / self.total_int_f;
        Ok(())
    }

    /// `GetRawSNR`.
    pub fn raw_snr(&self) -> f32 {
        self.apex_int / self.min_int_f
    }

    /// `StartRT()`.
    pub fn start_rt(&self) -> f32 {
        if let Some(p) = self.smooth_data.data.first() {
            p.x
        } else {
            self.peak_list[1].x
        }
    }

    /// `EndRT()`.
    pub fn end_rt(&self) -> f32 {
        self.peak_list[self.peak_list.len() - 2].x
    }

    /// `RTWidth()`.
    pub fn rt_width(&self) -> Result<f32> {
        let mut width = 0f32;
        if !self.peak_list.is_empty() {
            width = self.peak_list[self.peak_list.len() - 1].x - self.peak_list[0].x;
        } else if !self.smooth_data.data.is_empty() {
            let d = &self.smooth_data.data;
            width = d[d.len() - 1].x - d[0].x;
        }
        if width < 0.0 {
            return Err(FilterError::runtime(
                "[DiaUmpire::PeakCurve::RTWidth] peak times out of order",
            ));
        }
        Ok(width)
    }

    /// `GetMaxIntensityByRegionRange`.
    pub fn max_intensity_by_region_range(&self, start_rt: f32, end_rt: f32) -> f32 {
        let mut max = 0f32;
        for pt in &self.smooth_data.data {
            if pt.x >= start_rt && pt.x <= end_rt && pt.y > max {
                max = pt.y;
            }
        }
        max
    }

    /// `GetSmoothPeakCollection(startRT, endRT)`.
    pub fn smooth_peak_collection(&self, start_rt: f32, end_rt: f32) -> XyPointCollection {
        let mut c = XyPointCollection::default();
        for pt in &self.smooth_data.data {
            if pt.x > end_rt {
                break;
            } else if pt.x >= start_rt && pt.x <= end_rt {
                c.add_point(pt.x, pt.y);
            }
        }
        c
    }

    /// `DoBspline()`.
    pub fn do_bspline(&mut self, parameter: &InstrumentParameter) -> Result<()> {
        for p in &self.peak_list {
            self.smooth_data.add_point(p.x, p.z);
        }
        let width_points = (self.rt_width()? * parameter.NoPeakPerMin as f32).round() as usize;
        let pt_num = width_points.max(self.peak_list.len()) as i32;
        let mut bspline = BSpline::default();
        self.smooth_data = bspline.run(&self.smooth_data, pt_num, 2);
        Ok(())
    }

    /// `DetectPeakRegion()`.
    pub fn detect_peak_region(&mut self, parameter: &InstrumentParameter) -> Result<()> {
        let mut ridges: Vec<PeakRidge> = Vec::new();
        self.peak_region_list.clear();
        let width = self.rt_width()?;
        if width * parameter.NoPeakPerMin as f32 >= 1.0 {
            // falls through below
        } else {
            return Ok(());
        }
        let peak_array = self.smooth_data.data.clone();
        let mut detector = WaveletMassDetector::new(
            parameter,
            &peak_array,
            (width * parameter.NoPeakPerMin as f32) as i32,
        );
        detector.run();
        let mut peak_ridge = std::mem::take(&mut detector.peak_ridge);

        let max_scale = peak_ridge.len() as i32 - 1;
        const NO_VALUE: f32 = f32::INFINITY;
        let sort_ridges = |r: &mut Vec<PeakRidge>| msvc_sort(r, &mut |a, b| a.rt < b.rt);

        let mut i = max_scale;
        while i >= 0 {
            let array = &mut peak_ridge[i as usize];
            if array.is_empty() {
                i -= 1;
                continue;
            }
            let mut dis = vec![vec![0f32; array.len()]; ridges.len()];
            for (k, r) in ridges.iter().enumerate() {
                for (l, a) in array.iter().enumerate() {
                    dis[k][l] = (r.rt - a.x).abs();
                }
            }
            let mut removed: Vec<usize> = Vec::new();
            loop {
                let mut closest = NO_VALUE;
                let mut existing = 0usize;
                let mut ridge_idx = 0usize;
                for (k, row) in dis.iter().enumerate().take(ridges.len()) {
                    for (l, &v) in row.iter().enumerate() {
                        if v < closest {
                            closest = v;
                            existing = k;
                            ridge_idx = l;
                        }
                    }
                }
                if closest != NO_VALUE && closest <= parameter.MinRTRange {
                    let mut ridge = ridges.remove(existing);
                    ridge.low_scale = i;
                    ridge.continuous_level += 1;
                    ridge.rt = array[ridge_idx].x;
                    ridges.push(ridge);
                    sort_ridges(&mut ridges);
                    removed.push(ridge_idx);
                    for row in dis.iter_mut().take(ridges.len()) {
                        row[ridge_idx] = NO_VALUE;
                    }
                    for v in dis[existing].iter_mut() {
                        *v = NO_VALUE;
                    }
                } else {
                    break;
                }
            }
            msvc_sort(&mut removed, &mut |a, b| a > b);
            for r in removed {
                array.remove(r);
            }

            let mut removelist: Vec<usize> = Vec::new();
            for (k, r) in ridges.iter().enumerate() {
                if r.low_scale - i > 2 && r.continuous_level < max_scale / 2 {
                    removelist.push(k);
                }
            }
            msvc_sort(&mut removelist, &mut |a, b| a > b);
            for k in removelist {
                ridges.remove(k);
            }

            if i > max_scale / 2 {
                for a in array.iter() {
                    let rt = a.x;
                    let ridge = PeakRidge {
                        rt,
                        low_scale: i,
                        continuous_level: 1,
                        intensity: self.smooth_data.get_point_by_x_closest(rt)?.y,
                    };
                    ridges.push(ridge);
                    sort_ridges(&mut ridges);
                }
            }
            array.clear();
            i -= 1;
        }

        let sd = &self.smooth_data.data;
        if ridges.len() <= 1 {
            self.peak_region_list
                .push(XyzData::new(sd[0].x, self.apex_rt, sd[sd.len() - 1].x));
        }
        if ridges.len() > 1 {
            let n = ridges.len();
            let mut valley = vec![XyData::default(); n + 1];
            valley[0] = sd[0];
            let mut current = 0usize;
            let mut localmin = XyData::new(-1.0, NO_VALUE);
            let mut startidx = self.smooth_data.get_lower_index_of_x(ridges[0].rt) as usize;
            for (j, v) in valley.iter_mut().enumerate().take(n).skip(1) {
                let next = j;
                for (ii, point) in sd.iter().enumerate().skip(startidx) {
                    if point.x > ridges[current].rt
                        && point.x < ridges[next].rt
                        && localmin.y > point.y
                    {
                        localmin = *point;
                    }
                    if point.x >= ridges[next].rt {
                        startidx = ii;
                        break;
                    }
                }
                *v = localmin;
                localmin = XyData::new(-1.0, NO_VALUE);
                current = next;
            }
            valley[n] = sd[sd.len() - 1];

            // correct ridge RT and intensity
            let mut startidx = 0usize;
            for (ii, ridge) in ridges.iter_mut().enumerate() {
                for (j, point) in sd.iter().enumerate().skip(startidx) {
                    if point.x < valley[ii + 1].x {
                        if ridge.intensity < point.y {
                            ridge.intensity = point.y;
                            ridge.rt = point.x;
                        }
                    } else {
                        startidx = j;
                        break;
                    }
                }
            }

            let mut split = vec![false; n - 1];
            find_split_point(parameter, &ridges, 0, n as i32 - 1, &valley, &mut split);

            let mut startidx = 0usize;
            let mut maxridge = 0usize;
            for ii in 0..n - 1 {
                if ridges[ii].intensity > ridges[maxridge].intensity {
                    maxridge = ii;
                }
                if split[ii] {
                    self.peak_region_list.push(XyzData::new(
                        valley[startidx].x,
                        ridges[maxridge].rt,
                        valley[ii + 1].x,
                    ));
                    maxridge = ii + 1;
                    startidx = ii + 1;
                }
            }
            if ridges[n - 1].intensity > ridges[maxridge].intensity {
                maxridge = n - 1;
            }
            self.peak_region_list.push(XyzData::new(
                valley[startidx].x,
                ridges[maxridge].rt,
                valley[n].x,
            ));
        }
        Ok(())
    }

    /// `SeparatePeakByRegion(SN)`.
    pub fn separate_peak_by_region(
        &mut self,
        parameter: &InstrumentParameter,
    ) -> Result<Vec<PeakCurve>> {
        let mut temp: Vec<PeakCurve> = Vec::with_capacity(self.peak_region_list.len());
        for i in 0..self.peak_region_list.len() {
            temp.push(PeakCurve {
                index: self.index,
                ms_level: self.ms_level,
                ..Default::default()
            });
            let region = self.peak_region_list[i];
            if region.z - region.x > parameter.MaxCurveRTRange {
                let sd = &self.smooth_data;
                let mut leftidx = sd.get_lower_index_of_x(region.x);
                let mut rightidx = sd.get_higher_index_of_x(region.z);
                let mut left = sd.at(leftidx)?;
                let mut right = sd.at(rightidx)?;
                while (right.x - left.x) > parameter.MaxCurveRTRange {
                    if right.x - region.y <= parameter.MaxCurveRTRange / 4.0 {
                        leftidx += 1;
                    } else if region.y - left.x <= parameter.MaxCurveRTRange / 4.0 {
                        rightidx -= 1;
                    } else if left.y < right.y {
                        leftidx += 1;
                    } else {
                        rightidx -= 1;
                    }
                    left = sd.at(leftidx)?;
                    right = sd.at(rightidx)?;
                }
                let r = &mut self.peak_region_list[i];
                r.x = left.x;
                r.z = right.x;
            }
        }

        let in_region = |x: f32, region: &XyzData| {
            is_definitely_greater_than(x, region.x, 1e-8, true)
                && is_definitely_less_than(x, region.z, 1e-8, true)
        };
        for peak in &self.peak_list {
            for (j, region) in self.peak_region_list.iter().enumerate() {
                if in_region(peak.x, region) {
                    temp[j].add_peak(*peak)?;
                    break;
                }
            }
        }
        for peak in &self.smooth_data.data {
            for (j, region) in self.peak_region_list.iter().enumerate() {
                if in_region(peak.x, region) {
                    temp[j].smooth_data.data.push(*peak);
                    break;
                }
            }
        }
        Ok(temp.into_iter().filter(|c| c.peak_list.len() > 2).collect())
    }
}

/// `FindSplitPoint`.
fn find_split_point(
    parameter: &InstrumentParameter,
    ridges: &[PeakRidge],
    left: i32,
    right: i32,
    valley: &[XyData],
    split: &mut [bool],
) {
    for i in left..right {
        if valid_split_point(parameter, ridges, left, right, i, valley) {
            split[i as usize] = true;
            find_split_point(parameter, ridges, left, i, valley, split);
            find_split_point(parameter, ridges, i + 1, right, valley, split);
            break;
        }
    }
}

/// `ValidSplitPoint`.
fn valid_split_point(
    parameter: &InstrumentParameter,
    ridges: &[PeakRidge],
    left: i32,
    right: i32,
    cut: i32,
    valley: &[XyData],
) -> bool {
    let mut leftridge = left as usize;
    let mut rightridge = (cut + 1) as usize;
    for i in left..=cut {
        if ridges[i as usize].intensity > ridges[leftridge].intensity {
            leftridge = i as usize;
        }
    }
    for i in cut + 1..=right {
        if ridges[i as usize].intensity > ridges[rightridge].intensity {
            rightridge = i as usize;
        }
    }
    let left_valley = (valley[left as usize].y - valley[(cut + 1) as usize].y).abs()
        / ridges[leftridge].intensity;
    let right_valley = (valley[(cut + 1) as usize].y - valley[(right + 1) as usize].y).abs()
        / ridges[rightridge].intensity;
    left_valley < parameter.SymThreshold && right_valley < parameter.SymThreshold
}

/// `PeakCurveCorrCalc::CalPeakCorr(peakA, peakB, NoPointPerMin)`.
pub fn cal_peak_corr(a: &PeakCurve, b: &PeakCurve, no_point_per_min: i32) -> f32 {
    let start_rt = a.start_rt().max(b.start_rt());
    let end_rt = a.end_rt().min(b.end_rt());
    let ca = a.smooth_peak_collection(start_rt, end_rt);
    let cb = b.smooth_peak_collection(start_rt, end_rt);
    if !ca.data.is_empty() && !cb.data.is_empty() {
        calc_corr(&ca, &cb, no_point_per_min)
    } else {
        0.0
    }
}
