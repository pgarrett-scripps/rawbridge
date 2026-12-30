// Ported from ProteoWizard pwiz/analysis/dia_umpire/ScanData.hpp at ed8dc8a
// (Apache-2.0; Java original by Chih-Chiang Tsou, Apache-2.0). See NOTICE.

//! Point collections, scans and the scan collection of DIA-Umpire.

use super::params::InstrumentParameter;
use crate::error::{FilterError, Result};
use rawbridge_msdata::model::{MS_centroid_spectrum, MS_ms_level, MS_scan_start_time, Spectrum};
use std::collections::BTreeMap;

/// pwiz `XYZData` (x = retention time, y = m/z, z = intensity).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct XyzData {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl XyzData {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        XyzData { x, y, z }
    }
}

/// pwiz `XYData` (x = m/z or time, y = intensity).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct XyData {
    pub x: f32,
    pub y: f32,
}

impl XyData {
    pub const fn new(x: f32, y: f32) -> Self {
        XyData { x, y }
    }
}

/// pwiz `XYPointCollection`.
#[derive(Clone, Debug, Default)]
pub struct XyPointCollection {
    /// `MaxY`.
    pub max_y: f32,
    /// `Data`.
    pub data: Vec<XyData>,
}

impl XyPointCollection {
    pub fn point_count(&self) -> i32 {
        self.data.len() as i32
    }

    /// `AddPoint(x, y)`.
    pub fn add_point(&mut self, x: f32, y: f32) {
        self.data.push(XyData::new(x, y));
        if self.max_y < y {
            self.max_y = y;
        }
    }

    /// `AddPoint(XYData)`.
    pub fn add_xy(&mut self, p: XyData) {
        self.add_point(p.x, p.y);
    }

    /// `AddPointKeepMaxIfCloseValueExisted`. pwiz edits a copy of the close
    /// point, so only `MaxY` changes when a close point exists.
    pub fn add_point_keep_max_if_close_value_existed(&mut self, x: f32, y: f32, ppm: f32) {
        let mut insert = true;
        if !self.data.is_empty() {
            let idx = self.get_closest_index_of_x(x);
            let pt = self.data[idx as usize];
            if InstrumentParameter::calc_ppm(pt.x, x) < ppm {
                insert = false;
                if self.max_y < y {
                    self.max_y = y;
                }
            }
        }
        if insert {
            self.add_point(x, y);
        }
    }

    /// `CentroidingbyLocalMaximum`.
    pub fn centroiding_by_local_maximum(&mut self, resolution: i32, min_mz: f32) {
        if self.data.is_empty() {
            return;
        }
        let oldcount = self.data.len();
        let temp = self.clone();
        let startindex = temp.binary_search_higher(min_mz) as usize;
        let pt = temp.data[startindex];
        let mut maxintensity = pt.y;
        let mut maxmz = pt.x;
        let mut gap = pt.x / resolution as f32;
        self.data.clear();
        for pti in &temp.data[startindex + 1..oldcount] {
            if pti.x - maxmz < gap {
                if pti.y > maxintensity {
                    maxintensity = pti.y;
                    maxmz = pti.x;
                    gap = pti.x / resolution as f32;
                }
            } else {
                self.add_point(maxmz, maxintensity);
                maxintensity = pti.y;
                maxmz = pti.x;
                gap = pti.x / resolution as f32;
            }
        }
    }

    pub fn get_lower_index_of_x(&self, x: f32) -> i32 {
        self.binary_search_lower(x)
    }

    pub fn get_higher_index_of_x(&self, x: f32) -> i32 {
        self.binary_search_higher(x)
    }

    pub fn get_closest_index_of_x(&self, x: f32) -> i32 {
        self.binary_search_closest(x)
    }

    /// `GetPoinByXCloset`.
    pub fn get_point_by_x_closest(&self, x: f32) -> Result<XyData> {
        let i = self.get_closest_index_of_x(x);
        self.at(i)
    }

    /// `Data.at(index)`.
    pub fn at(&self, index: i32) -> Result<XyData> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.data.get(i).copied())
            .ok_or_else(|| FilterError::runtime("invalid vector<T> subscript"))
    }

    fn x(&self, i: i32) -> f32 {
        self.data[i as usize].x
    }

    /// `BinarySearchHigher`.
    pub fn binary_search_higher(&self, value: f32) -> i32 {
        if self.data.is_empty() {
            return 0;
        }
        let size = self.data.len() as i32;
        let mut lower = 0;
        let mut upper = size - 1;
        if value - self.x(upper) >= 0.0 {
            return upper;
        }
        if value - self.x(0) <= 0.0 {
            return 0;
        }
        while lower <= upper {
            let mut middle = (lower + upper) / 2;
            let cmp = value - self.x(middle);
            if cmp == 0.0 {
                while middle > 0 && self.x(middle - 1) == value {
                    middle -= 1;
                }
                return middle;
            } else if cmp < 0.0 {
                upper = middle - 1;
            } else {
                lower = middle + 1;
            }
        }
        if lower > size - 1 {
            return size - 1;
        }
        while lower < size - 1 && self.x(lower) <= value {
            lower += 1;
        }
        lower
    }

    /// `BinarySearchLower`.
    pub fn binary_search_lower(&self, value: f32) -> i32 {
        if self.data.is_empty() {
            return 0;
        }
        let size = self.data.len() as i32;
        let mut lower = 0;
        let mut upper = size - 1;
        if value - self.x(upper) >= 0.0 {
            return upper;
        }
        if value - self.x(0) <= 0.0 {
            return 0;
        }
        while lower <= upper {
            let mut middle = (lower + upper) / 2;
            let cmp = value - self.x(middle);
            if cmp == 0.0 {
                while middle > 0 && self.x(middle - 1) == value {
                    middle -= 1;
                }
                return middle;
            } else if cmp < 0.0 {
                upper = middle - 1;
            } else {
                lower = middle + 1;
            }
        }
        if upper < 0 {
            return 0;
        }
        while upper > 0 && self.x(upper) >= value {
            upper -= 1;
        }
        upper
    }

    /// `BinarySearchClosest`.
    pub fn binary_search_closest(&self, value: f32) -> i32 {
        if self.data.is_empty() {
            return 0;
        }
        let size = self.data.len() as i32;
        let mut lower = 0;
        let mut upper = size - 1;
        if value - self.x(upper) >= 0.0 {
            return upper;
        }
        if value - self.x(0) <= 0.0 {
            return 0;
        }
        while lower <= upper {
            let middle = (lower + upper) / 2;
            let cmp = value - self.x(middle);
            if cmp == 0.0 {
                return middle;
            } else if cmp < 0.0 {
                upper = middle - 1;
            } else {
                lower = middle + 1;
            }
        }
        // lower/upper stay within [0, size-1] here because value lies strictly
        // inside (x[0], x[size-1])
        if (value - self.x(lower)).abs() > (value - self.x(upper)).abs() {
            upper
        } else {
            lower
        }
    }
}

/// pwiz `ScanData` (only the members DIA-Umpire reads).
#[derive(Clone, Debug, Default)]
pub struct ScanData {
    /// Peaks (`XYPointCollection` base).
    pub points: XyPointCollection,
    /// `ScanNum` (the spectrum index).
    pub scan_num: i32,
    /// `MsLevel`.
    pub ms_level: i32,
    /// `RetentionTime` (minutes).
    pub retention_time: f32,
    /// `centroided`.
    pub centroided: bool,
    /// `background`.
    pub background: f32,
}

impl ScanData {
    /// `RemoveSignalBelowBG`.
    fn remove_signal_below_bg(&mut self) {
        let bg = self.background;
        self.points.data.retain(|p| p.y > bg);
    }

    /// `Preprocessing`.
    pub fn preprocessing(&mut self, parameter: &InstrumentParameter) {
        if !self.centroided {
            self.points
                .centroiding_by_local_maximum(parameter.Resolution, parameter.MinMZ);
            self.centroided = true;
        }
        if parameter.EstimateBG {
            self.adjacent_peak_histogram();
        } else {
            if self.ms_level == 1 {
                self.background = parameter.MinMSIntensity;
            }
            if self.ms_level == 2 {
                self.background = parameter.MinMSMSIntensity;
            }
        }
        if parameter.Denoise {
            self.remove_signal_below_bg();
        }
    }

    /// `AdjacentPeakHistogram`.
    fn adjacent_peak_histogram(&mut self) {
        let data = &self.points.data;
        if data.len() < 10 {
            return;
        }
        const RATIO: f32 = 2.0;
        let mut int_list: Vec<f32> = data.iter().map(|p| p.y).collect();
        int_list.sort_by(|a, b| a.total_cmp(b));
        let upper = int_list[(int_list.len() as f32 * 0.7f32) as i32 as usize];
        let lower = int_list[0];
        if (upper as f64) <= lower as f64 + 0.001 {
            return;
        }
        let interval = (upper - lower) / 20.0;
        let mut bk = lower;
        while bk < upper {
            let mut count1 = 0;
            let mut count2 = 0;
            let mut count3 = 0;
            let mut count4 = 0;
            let mut noise = 0;
            let mut preidx: Option<usize> = None;
            for i in 1..data.len() {
                if data[i].y > bk {
                    if let Some(pre) = preidx {
                        let dist = data[i].x - data[pre].x;
                        let d = dist as f64;
                        let pre_higher = data[pre].y > data[i].y;
                        if d > 0.95 && d < 1.05 && pre_higher {
                            count1 += 1;
                        } else if d > 0.45 && d < 0.55 && pre_higher {
                            count2 += 1;
                        } else if d > 0.3 && d < 0.36 && pre_higher {
                            count3 += 1;
                        } else if d > 0.24 && d < 0.26 && pre_higher {
                            count4 += 1;
                        } else if dist < 0.23f32 {
                            noise += 1;
                        }
                    }
                    preidx = Some(i);
                }
            }
            if (noise as f32) < (count1 + count2 + count3 + count4) as f32 * RATIO {
                break;
            }
            bk += interval;
        }
        if bk > 0.0 {
            self.background = bk;
            self.remove_signal_below_bg();
        }
    }
}

/// pwiz `ScanCollection` (the parts DIA-Umpire uses).
#[derive(Debug, Default)]
pub struct ScanCollection {
    /// `ScanHashMap`.
    pub scans: BTreeMap<i32, ScanData>,
    ms1_scan_index: Vec<usize>,
    ms2_scan_index: Vec<usize>,
}

impl ScanCollection {
    /// `GetScanNoArray(mslevel)`.
    pub fn get_scan_no_array(&self, ms_level: i32) -> Result<&[usize]> {
        match ms_level {
            1 => Ok(&self.ms1_scan_index),
            2 => Ok(&self.ms2_scan_index),
            _ => Err(FilterError::runtime("unsupported ms level")),
        }
    }

    /// `GetScan(ScanNO)`.
    pub fn get_scan(&self, scan_no: i32) -> Option<&ScanData> {
        self.scans.get(&scan_no)
    }

    /// `sortIndices`.
    pub fn sort_indices(&mut self) {
        self.ms1_scan_index.sort_unstable();
        self.ms2_scan_index.sort_unstable();
    }

    /// `AddScan(spectrum)` without the preprocessing; returns the key of the scan.
    /// Only the members DIA-Umpire reads later are kept.
    pub fn add_scan(&mut self, spectrum: &Spectrum) -> Result<Option<i32>> {
        let key = spectrum.identity.index as i32;
        if self.scans.contains_key(&key) {
            return Ok(None);
        }
        let mut scan = ScanData {
            scan_num: key,
            ms_level: spectrum.cv_param_value_or_default::<i32>(MS_ms_level, 0)?,
            ..Default::default()
        };
        let first_scan = spectrum
            .scan_list
            .scans
            .first()
            .ok_or_else(|| FilterError::runtime("invalid vector<T> subscript"))?;
        scan.retention_time =
            (first_scan.cv_param(MS_scan_start_time).time_in_seconds()? / 60.0) as f32;
        scan.centroided = spectrum.has_cv_param(MS_centroid_spectrum);

        crate::peak_filter::require_mz_order("diaUmpire", spectrum)?;
        let mz = spectrum
            .get_mz_array()
            .map(|a| a.data.clone())
            .unwrap_or_default();
        let intensity = spectrum
            .get_intensity_array()
            .map(|a| a.data.clone())
            .unwrap_or_default();
        if mz.len() != intensity.len() {
            return Err(FilterError::runtime(
                "[DiaUmpire] m/z and intensity arrays differ in length",
            ));
        }
        // pwiz::util::sort_together (std::sort of indices by m/z)
        let mut indices: Vec<usize> = (0..mz.len()).collect();
        crate::msvc_sort::msvc_sort(&mut indices, &mut |a, b| mz[*a] < mz[*b]);
        for i in indices {
            scan.points.add_point(mz[i] as f32, intensity[i] as f32);
        }

        if scan.ms_level == 1 {
            self.ms1_scan_index.push(key as usize);
        }
        if scan.ms_level == 2 {
            self.ms2_scan_index.push(key as usize);
            // pwiz reads precursors.at(0).selectedIons.at(0) here
            let p = spectrum
                .precursors
                .first()
                .ok_or_else(|| FilterError::runtime("invalid vector<T> subscript"))?;
            if p.selected_ions.is_empty() {
                return Err(FilterError::runtime("invalid vector<T> subscript"));
            }
        }
        self.scans.insert(key, scan);
        Ok(Some(key))
    }
}
