// Ported from ProteoWizard pwiz/data/vendor_readers/Thermo/ChromatogramList_Thermo.cpp and
// ChromatogramList_Thermo.hpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// The RawFileReader chromatogram calls are mapped to sums over the MS controller's scans.
// Chromatograms of non-MS controllers (UV, CAD, pump pressure) are not readable with
// sage-plus-raw and are not produced (docs/differences/reader-thermo.md).

//! Chromatogram list over a Thermo RAW file.

use crate::adapters::thermo::detail::{ScanType, translate_polarity};
use crate::adapters::thermo::raw::RawFile;
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::lexical::format_g_msvc;
use rawbridge_msdata::model::*;
use std::collections::HashMap;
use std::sync::Arc;

/// pwiz `ChromatogramList_Thermo::IndexEntry`.
#[derive(Clone, Debug)]
struct IndexEntry {
    identity: ChromatogramIdentity,
    chromatogram_type: CVID,
    /// MS1 full scans only (pwiz filter "Full ms"), for the TIC.
    ms1_only: bool,
    polarity_type: CVID,
    /// Source filter string (SIM chromatograms).
    filter: String,
    /// SIM: center of the scan range (pwiz `q1`).
    q1: f64,
    /// SIM: half the scan range width (pwiz `q3Offset`).
    q3_offset: f64,
}

/// pwiz `ChromatogramList_Thermo`.
pub struct ChromatogramListThermo {
    base: ChromatogramListBase,
    raw: Arc<RawFile>,
    index: Vec<IndexEntry>,
    id_map: HashMap<String, usize>,
}

fn runtime(msg: impl Into<String>) -> Error {
    Error::runtime(msg.into())
}

impl ChromatogramListThermo {
    pub(crate) fn new(
        raw: Arc<RawFile>,
        config: &ReaderConfig,
    ) -> rawbridge_msdata::io::Result<Self> {
        let mut list = ChromatogramListThermo {
            base: ChromatogramListBase::default(),
            raw,
            index: Vec::new(),
            id_map: HashMap::new(),
        };
        list.create_index(config)?;
        Ok(list)
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.dp = Some(dp);
    }

    fn add_chromatogram(&mut self, id: String, chromatogram_type: CVID) -> &mut IndexEntry {
        let index = self.index.len();
        self.id_map.insert(id.clone(), index);
        self.index.push(IndexEntry {
            identity: ChromatogramIdentity {
                index,
                id,
                ..Default::default()
            },
            chromatogram_type,
            ms1_only: false,
            polarity_type: CVID_Unknown,
            filter: String::new(),
            q1: 0.0,
            q3_offset: 0.0,
        });
        self.index.last_mut().expect("just pushed")
    }

    /// pwiz `createIndex` for the MS controller.
    fn create_index(&mut self, config: &ReaderConfig) -> rawbridge_msdata::io::Result<()> {
        let raw = self.raw.clone();
        // skip this controller if it has no spectra
        if raw.raw.num_scans == 0 {
            return Ok(());
        }
        // support file-level TIC for all file types
        let ms1_only = config.global_chromatograms_are_ms1_only;
        self.add_chromatogram("TIC".into(), MS_TIC_chromatogram)
            .ms1_only = ms1_only;

        // for certain filter types, support additional chromatograms (pwiz getFilters():
        // the distinct filter strings, here in order of first use)
        let mut seen = std::collections::HashSet::new();
        for scan in raw.first_scan()..=raw.last_scan() {
            let info = raw.scan_info(scan)?;
            let filter = info.filter()?;
            if !seen.insert(filter.clone()) {
                continue;
            }
            match info.scan_type {
                ScanType::Srm => {
                    if config.srm_as_spectra {
                        continue;
                    }
                    return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                        "[ChromatogramList_Thermo] scan {scan}: SRM chromatograms are not supported"
                    )));
                }
                ScanType::Sim => {
                    // produce spectra rather than a chromatogram (refused by
                    // SpectrumListThermo: no oracle fixture verifies SIM spectra)
                    if config.sim_as_spectra {
                        continue;
                    }
                    // pwiz reads the chromatogram with RawFileReader's partial filter
                    // "SIM ms [<range>]": every positive MS1 SIM scan with that range, from
                    // any filter (verified: LTQ Velos, and PXD066444's msx tSIM, where two
                    // filters share 487.2791-489.2791 and each gets a chromatogram of the
                    // scans of both). Negative polarity is unverified.
                    if info.ms_order != 1 {
                        return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                            "[ChromatogramList_Thermo] scan {scan}: SIM chromatograms of MS{} scans are not supported (only MS1 SIM is verified)",
                            info.ms_order
                        )));
                    }
                    let polarity_type = translate_polarity(info.polarity_type());
                    if polarity_type != MS_positive_scan {
                        return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                            "[ChromatogramList_Thermo] scan {scan}: SIM chromatograms of non-positive scans are not supported (only positive SIM is verified)"
                        )));
                    }
                    let polarity = ChromatogramListBase::polarity_string_for_filter(polarity_type);
                    for (lo, hi) in info.scan_ranges() {
                        // the range as the filter prints it, as RawFileReader's filter holds it
                        // (PXD066444: "SIM SIC 353.2183", not the raw 353.21833)
                        let (lo, hi) = (
                            round_to(lo, raw.filter_mass_precision)?,
                            round_to(hi, raw.filter_mass_precision)?,
                        );
                        let q1 = (lo + hi) / 2.0;
                        let id = format!("{polarity}SIM SIC {}", format_g_msvc(q1, 10));
                        let ci = self.add_chromatogram(id, MS_SIM_chromatogram);
                        ci.q1 = q1;
                        ci.polarity_type = polarity_type;
                        ci.filter = filter.clone();
                        // this should be q1Offset
                        ci.q3_offset = (hi - lo) / 2.0;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// TIC data: (time, TIC, MS order) of every MS scan (or every MS1 full scan).
    fn tic(&self, ms1_only: bool) -> Result<(Vec<f64>, Vec<f64>, Vec<i64>)> {
        let raw = &*self.raw;
        let mut t = Vec::new();
        let mut v = Vec::new();
        let mut l = Vec::new();
        for (i, entry) in raw.raw.scan_index.iter().enumerate() {
            let scan = raw.first_scan() + i as u32;
            let event = &raw.raw.scan_events[i];
            let ms_order = crate::adapters::thermo::raw::ms_order(event, scan)
                .map_err(|e| runtime(e.to_string()))?;
            if ms1_only {
                let st = crate::adapters::thermo::raw::scan_type(event, scan)
                    .map_err(|e| runtime(e.to_string()))?;
                if ms_order != 1 || st != ScanType::Full {
                    continue;
                }
            }
            t.push(entry.start_time);
            v.push(entry.total_current);
            l.push(ms_order as i64);
        }
        Ok((t, v, l))
    }

    /// SIM chromatogram data: the time of every MS1 SIM scan with the scan range
    /// `[low, high]` (compared as the filter string prints it, from any filter: RawFileReader's
    /// partial filter "SIM ms [<low>-<high>]") and the summed intensity of its peaks inside
    /// the range (pwiz `getChromatogramData(Type_MassRange, ...)`; each point equals the
    /// oracle's for LTQ Velos and PXD066444, read with sage-plus-raw 0.3.0's multi-range SIM
    /// peak lists).
    fn sim(&self, low: f64, high: f64) -> rawbridge_msdata::io::Result<(Vec<f64>, Vec<f64>)> {
        let raw = &*self.raw;
        let precision = raw.filter_mass_precision;
        let range = |lo: f64, hi: f64| {
            (
                crate::adapters::thermo::filter::fixed(lo, precision),
                crate::adapters::thermo::filter::fixed(hi, precision),
            )
        };
        let wanted = range(low, high);
        let mut t = Vec::new();
        let mut v = Vec::new();
        for scan in raw.first_scan()..=raw.last_scan() {
            let info = raw.scan_info(scan)?;
            if info.scan_type != ScanType::Sim
                || info.ms_order != 1
                || !info
                    .scan_ranges()
                    .iter()
                    .any(|&(lo, hi)| range(lo, hi) == wanted)
            {
                continue;
            }
            let packet = raw.with_source(|src| {
                raw.raw.read_scan(src, scan).map_err(|e| {
                    rawbridge_msdata::io::Error::Unsupported(format!(
                        "[Reader_Thermo] scan {scan}: {e}"
                    ))
                })
            })?;
            let sum: f64 = packet
                .peaks
                .iter()
                .filter(|p| p.mz >= low && p.mz <= high)
                .map(|p| f64::from(p.intensity))
                .sum();
            t.push(raw.rt(scan)?);
            v.push(sum);
        }
        Ok((t, v))
    }
}

impl ChromatogramList for ChromatogramListThermo {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            runtime(format!(
                "[ChromatogramList_Thermo::chromatogramIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        self.id_map.get(id).copied().unwrap_or(self.index.len())
    }

    fn chromatogram(&self, index: usize, get_binary_data: bool) -> Result<ChromatogramPtr> {
        self.chromatogram_with_detail(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
        )
    }

    fn chromatogram_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> Result<ChromatogramPtr> {
        let ci = self.index.get(index).ok_or_else(|| {
            runtime(format!(
                "[ChromatogramList_Thermo::chromatogram()] Bad index: {index}"
            ))
        })?;
        let mut result = Chromatogram::default();
        result.identity.index = ci.identity.index;
        result.identity.id = ci.identity.id.clone();
        result.set_cv(ci.chromatogram_type);
        if ci.polarity_type != CVID_Unknown {
            result.set_cv(ci.polarity_type);
        }
        let get_binary_data = detail_level == DetailLevel::FullData;
        let wrap = |e: Error| {
            runtime(format!(
                "[ChromatogramList_Thermo::chromatogram()] Error retrieving chromatogram \"{}\": {e}",
                ci.identity.id
            ))
        };

        if ci.chromatogram_type == MS_TIC_chromatogram {
            if detail_level < DetailLevel::FullMetadata {
                return Ok(Arc::new(result));
            }
            let (t, v, levels) = self.tic(ci.ms1_only).map_err(wrap)?;
            if get_binary_data {
                result
                    .set_time_intensity_arrays(&t, &v, UO_minute, MS_number_of_detector_counts)
                    .map_err(wrap)?;
                let mut ms_level_array = IntegerDataArray::default();
                ms_level_array.set(
                    MS_non_standard_data_array,
                    "ms level",
                    UO_dimensionless_unit,
                );
                ms_level_array.data = levels;
                result
                    .integer_data_array_ptrs
                    .push(Arc::new(ms_level_array));
            } else {
                result.default_array_length = t.len();
            }
        } else if ci.chromatogram_type == MS_SIM_chromatogram {
            let window = &mut result.precursor.isolation_window;
            window.set(MS_isolation_window_target_m_z, ci.q1, MS_m_z);
            window.set(MS_isolation_window_lower_offset, ci.q3_offset, MS_m_z);
            window.set(MS_isolation_window_upper_offset, ci.q3_offset, MS_m_z);
            if detail_level < DetailLevel::FullMetadata {
                return Ok(Arc::new(result));
            }
            let (t, v) = self
                .sim(ci.q1 - ci.q3_offset, ci.q1 + ci.q3_offset)
                .map_err(|e| wrap(Error::runtime(e.to_string())))?;
            if get_binary_data {
                result
                    .set_time_intensity_arrays(&t, &v, UO_minute, MS_number_of_detector_counts)
                    .map_err(wrap)?;
            } else {
                result.default_array_length = t.len();
            }
        }
        Ok(Arc::new(result))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }
}

/// `value` rounded as the filter string prints it.
fn round_to(value: f64, precision: usize) -> rawbridge_msdata::io::Result<f64> {
    crate::adapters::thermo::filter::fixed(value, precision)
        .parse()
        .map_err(|_| {
            rawbridge_msdata::io::Error::Unsupported(format!(
                "unprintable scan range bound {value}"
            ))
        })
}
