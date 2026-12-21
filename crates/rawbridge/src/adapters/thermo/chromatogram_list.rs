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
    /// Non-MS chromatograms: the controller's position in the controller table.
    controller: Option<usize>,
    /// SRM: center of the Q3 range (pwiz `q3`, `filterQ3`).
    q3: f64,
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
        list.create_analog_index()?;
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
            controller: None,
            q3: 0.0,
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

        // for certain filter types, support additional chromatograms (pwiz getFilters(): the
        // distinct filter strings, in RawFileReader's order, which is sorted with numbers
        // compared as numbers: MSV000100659's nine negative tSIM filters come out by ascending
        // m/z, not in acquisition order, and PXD020246's SRM filters list 330.681 before
        // 1008.046, which plain string order would not).
        let mut first_use = std::collections::BTreeMap::new();
        for scan in raw.first_scan()..=raw.last_scan() {
            let filter = raw.scan_info(scan)?.filter()?;
            first_use.entry(filter).or_insert(scan);
        }
        // SIM chromatograms match scans by range only (see `sim`), which is verified on files
        // whose SIM scans all have one polarity
        let mut sim_polarity = None;
        let mut last_sim_low = f64::NEG_INFINITY;
        let mut first_use: Vec<(String, u32)> = first_use.into_iter().collect();
        first_use.sort_by(|a, b| natural_cmp(&a.0, &b.0));
        for (filter, scan) in first_use {
            let info = raw.scan_info(scan)?;
            match info.scan_type {
                ScanType::Srm => {
                    // produce spectra rather than a chromatogram
                    if config.srm_as_spectra {
                        continue;
                    }
                    // q1 and the Q3 ranges as the filter prints them, which is what pwiz
                    // reparses (PXD072595: "SRM SIC 431.923,357.25")
                    let precursor = info.precursors.first().ok_or_else(|| {
                        rawbridge_msdata::io::Error::Unsupported(format!(
                            "[ChromatogramList_Thermo] scan {scan}: SRM scan without a precursor"
                        ))
                    })?;
                    let q1 = round_to(precursor.isolation_mz, raw.filter_mass_precision)?;
                    let polarity_type = translate_polarity(info.polarity_type());
                    let polarity = ChromatogramListBase::polarity_string_for_filter(polarity_type);
                    for (lo, hi) in info.scan_ranges() {
                        let (lo, hi) = (
                            round_to(lo, raw.filter_mass_precision)?,
                            round_to(hi, raw.filter_mass_precision)?,
                        );
                        let scan_range = hi - lo;
                        if scan_range > crate::adapters::thermo::spectrum_list::MAX_SRM_SCAN_RANGE {
                            continue; // too wide
                        }
                        let filter_q3 = (lo + hi) / 2.0;
                        let id = format!(
                            "{polarity}SRM SIC {},{}",
                            format_g_msvc(q1, 10),
                            format_g_msvc(filter_q3, 10)
                        );
                        let ci = self.add_chromatogram(id, MS_SRM_chromatogram);
                        ci.q1 = q1;
                        ci.q3 = filter_q3;
                        ci.polarity_type = polarity_type;
                        ci.q3_offset = scan_range / 2.0;
                        ci.filter = filter.clone();
                    }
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
                    // scans of both) and negative ones (MSV000100659: "- SIM SIC 123.0247").
                    if info.ms_order != 1 {
                        return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                            "[ChromatogramList_Thermo] scan {scan}: SIM chromatograms of MS{} scans are not supported (only MS1 SIM is verified)",
                            info.ms_order
                        )));
                    }
                    let polarity_type = translate_polarity(info.polarity_type());
                    if *sim_polarity.get_or_insert(polarity_type) != polarity_type {
                        return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                            "[ChromatogramList_Thermo] scan {scan}: SIM chromatograms of a file with SIM scans of both polarities are not supported"
                        )));
                    }
                    let low = info.scan_ranges().first().map_or(0.0, |r| r.0);
                    if low < last_sim_low {
                        return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                            "[ChromatogramList_Thermo] scan {scan}: SIM filters whose string order differs from their m/z order are not supported (RawFileReader's filter order is verified only where the two agree)"
                        )));
                    }
                    last_sim_low = low;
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

    /// pwiz `createIndex` for the analog controllers (pwiz `Controller_Analog`, `_ADCard`
    /// and `_UV`): one chromatogram per controller whose axis label names it, numbered within
    /// its controller type. Verified: controller table type 2 ("Pump Pressure 1/2",
    /// PXD015669 and the lumos-dda fixture) and type 4 ("CAD 1", MSV000096510; nothing for the
    /// hcdot-phospho fixture's pumps, labelled "bar"). A file with chromatograms from both types is refused: their order is unseen.
    fn create_analog_index(&mut self) -> rawbridge_msdata::io::Result<()> {
        use crate::adapters::thermo::raw::ControllerType;
        let raw = self.raw.clone();
        let mut written_types = Vec::new();
        for type_ in [ControllerType::Type2, ControllerType::Type4] {
            let mut n = 0;
            for (k, c) in raw.controllers.iter().enumerate() {
                if c.type_ != type_ {
                    continue;
                }
                n += 1;
                let inst = raw.with_source(|src| {
                    raw.raw.controller_instrument(src, k).map_err(|e| {
                        rawbridge_msdata::io::Error::Unsupported(format!(
                            "[ChromatogramList_Thermo] controller {k}: unreadable instrument block: {e}"
                        ))
                    })
                })?;
                if inst.flags != [0, 0, 0] {
                    return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                        "[ChromatogramList_Thermo] controller {k}: instrument flags {:?} are not verified (only zeros are)",
                        inst.flags
                    )));
                }
                let label = inst.axis_label.as_str();
                // pwiz tests UV first: absorbance units and a label that is empty or starts
                // with "UV"; the units field is not decoded, so such a label is refused
                if label.is_empty() || label.starts_with("UV") {
                    return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                        "[ChromatogramList_Thermo] controller {k}: axis label {label:?} may be a UV channel, which is not supported"
                    )));
                }
                let (id, kind) = if label.ends_with("pA") {
                    (format!("CAD {n}"), MS_TIC_chromatogram)
                } else if label.to_lowercase().contains("pressure") {
                    (format!("Pump Pressure {n}"), MS_pressure_chromatogram)
                } else {
                    continue;
                };
                if !written_types.contains(&type_) {
                    written_types.push(type_);
                }
                self.add_chromatogram(id, kind).controller = Some(k);
            }
        }
        if written_types.len() > 1 {
            return Err(rawbridge_msdata::io::Error::Unsupported(
                "[ChromatogramList_Thermo] analog chromatograms from controller table types 2 and 4 in one file are not supported (their order is not verified)".into(),
            ));
        }
        // pwiz Controller_PDA comes after the analog types: "PDA n", the total scan
        // (MSV000096510: TIC, "CAD 1", "PDA 1")
        let mut n = 0;
        for (k, c) in raw.controllers.iter().enumerate() {
            if c.type_ == ControllerType::Pda {
                n += 1;
                self.add_chromatogram(format!("PDA {n}"), MS_absorption_chromatogram)
                    .controller = Some(k);
            }
        }
        Ok(())
    }

    /// PDA "total scan" chromatogram (pwiz `getChromatogramData(Type_TotalScan)`): each scan's
    /// total absorbance over its point count (MSV000096510: 7363.2 over 310 points gives the
    /// oracle's 23.752258).
    fn pda_total_scan(&self, k: usize) -> rawbridge_msdata::io::Result<(Vec<f64>, Vec<f64>)> {
        let raw = &*self.raw;
        raw.with_source(|src| {
            let wrap = |e: rawbridge_thermo::Error| {
                rawbridge_msdata::io::Error::Unsupported(format!(
                    "[ChromatogramList_Thermo] PDA controller {k}: {e}"
                ))
            };
            let index = raw.raw.pda_index(src, k).map_err(wrap)?;
            let mut t = Vec::with_capacity(index.len());
            let mut v = Vec::with_capacity(index.len());
            for info in &index {
                let points = raw
                    .raw
                    .pda_spectrum(src, k, info)
                    .map_err(wrap)?
                    .wavelengths
                    .len();
                t.push(info.time);
                v.push(if points == 0 {
                    0.0
                } else {
                    info.total_absorbance / points as f64
                });
            }
            Ok((t, v))
        })
    }

    /// TIC data: (time, TIC, MS order) of every MS scan (or every MS1 full scan).
    fn tic(&self, ms1_only: bool) -> Result<(Vec<f64>, Vec<f64>, Vec<i64>)> {
        let raw = &*self.raw;
        let mut t = Vec::new();
        let mut v = Vec::new();
        let mut l = Vec::new();
        for (i, entry) in raw.raw.scan_index.iter().enumerate() {
            let scan = raw.first_scan() + i as u32;
            let event = raw
                .raw
                .scan_event_at(i)
                .ok_or_else(|| runtime("scan without a scan event"))?;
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

    /// The reaction energy of the first scan with SRM filter `filter` (pwiz
    /// `getScanInfoFromFilterString(filter)->precursorActivationEnergy(0)`).
    fn srm_energy(&self, filter: &str) -> Result<f64> {
        let raw = &*self.raw;
        for scan in raw.first_scan()..=raw.last_scan() {
            let info = raw.scan_info(scan).map_err(|e| runtime(e.to_string()))?;
            if info.filter().map_err(|e| runtime(e.to_string()))? == filter {
                // pwiz reparses the filter string, which keeps two decimals (PXD020246:
                // 14.557 in the event, 14.56 in the oracle)
                let energy = info.precursors.first().map_or(0.0, |p| p.activation_energy);
                return Ok((energy * 100.0).round() / 100.0);
            }
        }
        Ok(0.0)
    }

    /// SRM chromatogram data: every SRM scan of the same polarity whose precursor and one of
    /// whose Q3 ranges print as the chromatogram's (RawFileReader's partial filter
    /// "<polarity>SRM ms2 <q1> [<q3 range>]"), with the summed intensity of its peaks inside
    /// that range (pwiz `getChromatogramData(Type_MassRange, ...)`).
    fn srm(&self, ci: &IndexEntry) -> rawbridge_msdata::io::Result<(Vec<f64>, Vec<f64>)> {
        let raw = &*self.raw;
        let precision = raw.filter_mass_precision;
        let fixed = |x: f64| crate::adapters::thermo::filter::fixed(x, precision);
        let (low, high) = (ci.q3 - ci.q3_offset, ci.q3 + ci.q3_offset);
        let wanted = (fixed(low), fixed(high));
        let q1 = fixed(ci.q1);
        let mut t = Vec::new();
        let mut v = Vec::new();
        for scan in raw.first_scan()..=raw.last_scan() {
            let info = raw.scan_info(scan)?;
            if info.scan_type != ScanType::Srm
                || translate_polarity(info.polarity_type()) != ci.polarity_type
                || info.precursors.first().map(|p| fixed(p.isolation_mz)) != Some(q1.clone())
                || !info
                    .scan_ranges()
                    .iter()
                    .any(|&(lo, hi)| (fixed(lo), fixed(hi)) == wanted)
            {
                continue;
            }
            // read_scan_peaks: TSQ Quantum files keep flat peak records, not packets
            let peaks = raw.with_source(|src| {
                raw.raw.read_scan_peaks(src, scan).map_err(|e| {
                    rawbridge_msdata::io::Error::Unsupported(format!(
                        "[Reader_Thermo] scan {scan}: {e}"
                    ))
                })
            })?;
            let sum: f64 = peaks
                .iter()
                .filter(|p| p.mz >= low && p.mz <= high)
                .map(|p| f64::from(p.intensity))
                .sum();
            t.push(raw.rt(scan)?);
            v.push(sum);
        }
        Ok((t, v))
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

        if let (Some(k), true) = (
            ci.controller,
            ci.chromatogram_type == MS_absorption_chromatogram,
        ) {
            let (t, v) = self
                .pda_total_scan(k)
                .map_err(|e| wrap(Error::runtime(e.to_string())))?;
            if get_binary_data {
                result
                    .set_time_intensity_arrays(&t, &v, UO_minute, UO_absorbance_unit)
                    .map_err(wrap)?;
            } else {
                result.default_array_length = t.len();
            }
        } else if let Some(k) = ci.controller {
            if detail_level < DetailLevel::FullMetadata {
                return Ok(Arc::new(result));
            }
            let points = self
                .raw
                .with_source(|src| {
                    self.raw.raw.analog_points(src, k).map_err(|e| {
                        rawbridge_msdata::io::Error::Unsupported(format!(
                            "[ChromatogramList_Thermo] controller {k}: {e}"
                        ))
                    })
                })
                .map_err(|e| wrap(Error::runtime(e.to_string())))?;
            let (t, v, unit) = if ci.chromatogram_type == MS_pressure_chromatogram {
                // pwiz: drop each point equal to both neighbours, bar to pascal
                let (mut t, mut v) = (Vec::new(), Vec::new());
                let n = points.len();
                for (i, p) in points.iter().enumerate() {
                    let redundant = i > 0
                        && i + 1 < n
                        && p.value == points[i - 1].value
                        && p.value == points[i + 1].value;
                    if !redundant {
                        t.push(p.time);
                        v.push(p.value * 1e5);
                    }
                }
                if n == 1 {
                    // pwiz writes the first and the last point, the same one here
                    t.push(points[0].time);
                    v.push(points[0].value * 1e5);
                }
                (t, v, UO_pascal)
            } else {
                // pwiz: "Thermo seems to store CAD intensities as attoAmps but shows them as
                // picoAmps in QualBrowser", so it scales by 1e-6
                let t = points.iter().map(|p| p.time).collect::<Vec<_>>();
                let v = points.iter().map(|p| p.value * 1e-6).collect::<Vec<_>>();
                (t, v, UO_picoampere)
            };
            if get_binary_data {
                result
                    .set_time_intensity_arrays(&t, &v, UO_minute, unit)
                    .map_err(wrap)?;
            } else {
                result.default_array_length = t.len();
            }
        } else if ci.chromatogram_type == MS_TIC_chromatogram {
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
        } else if ci.chromatogram_type == MS_SRM_chromatogram {
            result
                .precursor
                .isolation_window
                .set(MS_isolation_window_target_m_z, ci.q1, MS_m_z);
            // the SRM reaction has no activation of its own: pwiz assumes CID, with the
            // reaction's energy and no unit (PXD072595)
            result
                .precursor
                .activation
                .set_cv(MS_collision_induced_dissociation);
            result
                .precursor
                .activation
                .set_value(MS_collision_energy, self.srm_energy(&ci.filter)?);
            let w = &mut result.product.isolation_window;
            w.set(MS_isolation_window_target_m_z, ci.q3, MS_m_z);
            w.set(MS_isolation_window_lower_offset, ci.q3_offset, MS_m_z);
            w.set(MS_isolation_window_upper_offset, ci.q3_offset, MS_m_z);
            if detail_level < DetailLevel::FullMetadata {
                return Ok(Arc::new(result));
            }
            let (t, v) = self
                .srm(ci)
                .map_err(|e| wrap(Error::runtime(e.to_string())))?;
            if get_binary_data {
                result
                    .set_time_intensity_arrays(&t, &v, UO_minute, MS_number_of_detector_counts)
                    .map_err(wrap)?;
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

/// Filter-string order with runs of digits and dots compared as numbers, the order
/// RawFileReader lists filters in (PXD020246 SRM: 330.681 before 1008.046; MSV000100659 SIM by
/// ascending m/z). Text compares ordinally.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn tokens(s: &str) -> Vec<(bool, &str)> {
        let mut out = Vec::new();
        let mut start = 0;
        let mut numeric = None;
        for (i, c) in s.char_indices() {
            let is_num = c.is_ascii_digit() || c == '.';
            if numeric != Some(is_num) {
                if let Some(n) = numeric {
                    out.push((n, &s[start..i]));
                }
                start = i;
                numeric = Some(is_num);
            }
        }
        if let Some(n) = numeric {
            out.push((n, &s[start..]));
        }
        out
    }
    let (ta, tb) = (tokens(a), tokens(b));
    for (x, y) in ta.iter().zip(tb.iter()) {
        let ord = match (x, y) {
            ((true, x), (true, y)) => match (x.parse::<f64>(), y.parse::<f64>()) {
                (Ok(p), Ok(q)) => p.partial_cmp(&q).unwrap_or(Ordering::Equal).then(x.cmp(y)),
                _ => x.cmp(y),
            },
            ((_, x), (_, y)) => x.cmp(y),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    ta.len().cmp(&tb.len())
}

#[cfg(test)]
mod natural_order_tests {
    use super::natural_cmp;
    use std::cmp::Ordering;

    #[test]
    fn numbers_compare_as_numbers() {
        assert_eq!(
            natural_cmp(
                "+ c ESI SRM ms2 330.681 [1.0-2.0]",
                "+ c ESI SRM ms2 1008.046 [1.0-2.0]"
            ),
            Ordering::Less
        );
        assert_eq!(natural_cmp("a 2", "a 2"), Ordering::Equal);
        assert_eq!(natural_cmp("FTMS + p", "ITMS + c"), Ordering::Less);
    }
}
