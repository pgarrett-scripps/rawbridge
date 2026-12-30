// Ported from ProteoWizard pwiz/data/vendor_readers/Thermo/ChromatogramList_Thermo.cpp and
// ChromatogramList_Thermo.hpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// The RawFileReader chromatogram calls are mapped to sums over the MS controller's scans.
// Chromatograms of non-MS controllers (UV, CAD, pump pressure) are not readable with
// rawbridge-thermo and are not produced (docs/differences/reader-thermo.md).

//! Chromatogram list over a Thermo RAW file.

use crate::adapters::thermo::detail::{ScanType, translate_polarity};
use crate::adapters::thermo::raw::{RawFile, ScanInfo};
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::lexical::format_g_msvc;
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::{optional, unreadable_chromatogram};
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
    /// SRM: the reaction energy of the filter's first scan, two decimals (pwiz
    /// `getScanInfoFromFilterString(filter)->precursorActivationEnergy(0)`).
    srm_energy: f64,
}

/// SRM chromatogram series by [`srm_key`], built in one pass over the scans.
type SrmSeries = HashMap<String, (Vec<f64>, Vec<f64>)>;

/// The key of an SRM series: polarity, q1 and the Q3 range as the filter prints them, which is
/// how RawFileReader's partial filter `"<polarity>SRM ms2 <q1> [<q3 range>]"` matches scans
/// (for the polarity see [`srm_series_polarities`]).
fn srm_key(polarity: CVID, q1: &str, low: &str, high: &str) -> String {
    format!("{polarity:?}|{q1}|{low}-{high}")
}

/// The polarities of the SRM series a scan belongs to. pwiz's partial filter starts with "- " for
/// a negative chromatogram and names no polarity for a positive one, so a positive chromatogram
/// also has the negative scans of its transition (Panorama 2233 230905TS-03.raw, TSQ Altis:
/// "- SRM SIC 489.3,454.3" has the 26 negative scans, "SRM SIC 489.3,454.3" the 600 positive ones
/// and the same 26). With `separate` each scan is in the series of its own polarity only.
fn srm_series_polarities(scan: CVID, separate: bool) -> &'static [CVID] {
    match (scan == MS_negative_scan, separate) {
        (true, false) => &[MS_negative_scan, MS_positive_scan],
        (true, true) => &[MS_negative_scan],
        (false, _) => &[MS_positive_scan],
    }
}

/// pwiz `ChromatogramList_Thermo`.
pub struct ChromatogramListThermo {
    base: ChromatogramListBase,
    raw: Arc<RawFile>,
    index: Vec<IndexEntry>,
    id_map: HashMap<String, usize>,
    /// Every SRM series, read on first use (an error is kept as its message).
    srm_series: std::sync::OnceLock<std::result::Result<SrmSeries, String>>,
    /// [`ReaderConfig::separate_srm_polarities`].
    separate_srm_polarities: bool,
}

/// The summed intensity of the points inside `[low, high]`.
fn sum_between(points: &[(f64, f64)], low: f64, high: f64) -> f64 {
    points
        .iter()
        .filter(|(mz, _)| *mz >= low && *mz <= high)
        .map(|(_, intensity)| intensity)
        .sum()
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
            srm_series: std::sync::OnceLock::new(),
            separate_srm_polarities: config.separate_srm_polarities,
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
            srm_energy: 0.0,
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
            // only these give chromatograms; the filters of the others can be as many as scans
            if !matches!(raw.scan_type(scan)?, ScanType::Srm | ScanType::Sim) {
                continue;
            }
            let filter = raw.scan_info(scan)?.filter()?;
            first_use.entry(filter).or_insert(scan);
        }
        // RawFileReader also lists the filters of transitions no scan was recorded for, whose
        // chromatograms are empty (Panorama 2233 230906-04.raw, stopped after 3.7 of 6 minutes:
        // "- SRM SIC 489.3,454.3" with 0 points)
        let mut unrecorded: HashMap<String, ScanInfo<'_>> = raw
            .unrecorded_srm_events()
            .into_iter()
            .filter(|(filter, _)| !first_use.contains_key(filter))
            .collect();
        for filter in unrecorded.keys() {
            first_use.insert(filter.clone(), raw.first_scan());
        }
        // SIM chromatograms match scans by range only (see `sim`), which is verified on files
        // whose SIM scans all have one polarity
        let mut sim_polarities = std::collections::BTreeSet::new();
        for &scan in first_use.values() {
            let info = raw.scan_info(scan)?;
            if info.scan_type == ScanType::Sim && info.ms_order == 1 {
                sim_polarities.insert(translate_polarity(info.polarity_type()));
            }
        }
        let sim_polarities = sim_polarities.len();
        let mut last_sim_low = f64::NEG_INFINITY;
        let mut first_use: Vec<(String, u32)> = first_use.into_iter().collect();
        first_use.sort_by_cached_key(|(filter, _)| filter_order(filter));
        for (filter, scan) in first_use {
            let info = match unrecorded.remove(&filter) {
                Some(info) => info,
                None => raw.scan_info(scan)?,
            };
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
                    // pwiz reparses the filter string, which keeps two decimals (PXD020246:
                    // 14.557 in the event, 14.56 in the oracle) and has no energy when the
                    // activation is unknown (PXD052260, TSQ Quantiva: 25 in the event, 0 in the
                    // oracle); this is the filter's first scan
                    let srm_energy = if precursor.activation_type
                        == crate::adapters::thermo::detail::activation::UNKNOWN
                    {
                        0.0
                    } else {
                        (precursor.activation_energy * 100.0).round() / 100.0
                    };
                    let ranges = info.scan_ranges();
                    // an SRM scan without Q3 ranges would give no chromatogram and no spectrum:
                    // no oracle shows what pwiz does, so it is refused
                    if ranges.is_empty() {
                        return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                            "[ChromatogramList_Thermo] scan {scan}: SRM scan without Q3 ranges"
                        )));
                    }
                    let polarity_type = translate_polarity(info.polarity_type());
                    let polarity = ChromatogramListBase::polarity_string_for_filter(polarity_type);
                    for (lo, hi) in ranges {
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
                        ci.srm_energy = srm_energy;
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
                        raw.warn_first("sim level", || format!(
                            "[ChromatogramList_Thermo] SIM chromatograms of MS{} scans left out (first: scan {scan}): only those of MS1 scans are known",
                            info.ms_order
                        ));
                        continue;
                    }
                    if sim_polarities > 1 {
                        raw.warn_first("sim polarity", || {
                            "[ChromatogramList_Thermo] SIM chromatograms left out: the file has SIM scans of both polarities, and which of them msconvert puts together is not known; simAsSpectra writes the scans as spectra".into()
                        });
                        continue;
                    }
                    let polarity_type = translate_polarity(info.polarity_type());
                    let low = info.scan_ranges().first().map_or(0.0, |r| r.0);
                    if low < last_sim_low {
                        raw.warn_first("sim order", || {
                            "[ChromatogramList_Thermo] msconvert may write the SIM chromatograms in another order: their filter strings do not sort by m/z".into()
                        });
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
    /// hcdot-phospho fixture's pumps, labelled "bar"). Type 2 comes before
    /// type 4 (PXD029252: "Pump Pressure 1", "Pump Pressure 2", "UV 1").
    fn create_analog_index(&mut self) -> rawbridge_msdata::io::Result<()> {
        use crate::adapters::thermo::raw::ControllerType;
        let raw = self.raw.clone();
        for type_ in [ControllerType::Type2, ControllerType::Type4] {
            let mut n = 0;
            for (k, c) in raw.controllers.iter().enumerate() {
                if c.type_ != type_ {
                    continue;
                }
                n += 1;
                // no spectrum needs it: a device that cannot be read is left out
                let channel = raw
                    .with_source(|src| {
                        raw.raw.controller_instrument(src, k).map_err(|e| {
                            rawbridge_msdata::io::Error::Unsupported(format!(
                                "unreadable instrument block: {e}"
                            ))
                        })
                    })
                    .map_err(|e| e.to_string())
                    .and_then(|inst| {
                        if inst.flags != [0, 0, 0] {
                            return Err(format!(
                                "instrument flags {:?} are not known (only zeros are)",
                                inst.flags
                            ));
                        }
                        analog_channel(&inst.axis_label, inst.channel_code)
                    });
                let what = format!("[ChromatogramList_Thermo] chromatogram of the LC device {k}");
                let Some((name, kind)) = optional(&what, channel).flatten() else {
                    continue;
                };
                let id = format!("{name} {n}");
                self.add_chromatogram(id, kind).controller = Some(k);
            }
        }
        // pwiz Controller_PDA comes after the analog types: "PDA n", the total scan
        // (MSV000096510: TIC, "CAD 1", "PDA 1")
        for pda in raw.pda_controllers() {
            let id = format!("PDA {}", pda.number);
            self.add_chromatogram(id, MS_absorption_chromatogram)
                .controller = Some(pda.controller);
        }
        Ok(())
    }

    /// A device's trace whose data cannot be read: empty, with one warning. The spectra are not
    /// affected.
    fn unreadable(&self, ci: &IndexEntry, e: &rawbridge_msdata::io::Error) -> ChromatogramPtr {
        self.base.warn_once(&format!(
            "[ChromatogramList_Thermo] chromatogram \"{}\" has no points, its data cannot be read: {e}",
            ci.identity.id
        ));
        Arc::new(unreadable_chromatogram(
            &ci.identity,
            ci.chromatogram_type,
            e,
        ))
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

    /// SRM chromatogram data: every SRM scan whose precursor and one of whose Q3 ranges print as
    /// the chromatogram's (RawFileReader's partial filter "<polarity>SRM ms2 <q1> [<q3 range>]")
    /// and whose polarity belongs to it ([`srm_series_polarities`]), with the summed intensity of its peaks inside
    /// that range (pwiz `getChromatogramData(Type_MassRange, ...)`). All series come from one
    /// pass over the scans, made on the first request.
    fn srm(&self, ci: &IndexEntry) -> rawbridge_msdata::io::Result<(Vec<f64>, Vec<f64>)> {
        let series = self
            .srm_series
            .get_or_init(|| self.read_srm_series().map_err(|e| e.to_string()))
            .as_ref()
            .map_err(|e| rawbridge_msdata::io::Error::Unsupported(e.clone()))?;
        let precision = self.raw.filter_mass_precision;
        let fixed = |x: f64| rawbridge_thermo::scan_filter::fixed(x, precision);
        // the chromatogram's series: the negative one, or the one of every other id
        let polarity = srm_series_polarities(ci.polarity_type, true)[0];
        let key = srm_key(
            polarity,
            &fixed(ci.q1),
            &fixed(ci.q3 - ci.q3_offset),
            &fixed(ci.q3 + ci.q3_offset),
        );
        Ok(series.get(&key).cloned().unwrap_or_default())
    }

    /// The one pass behind [`Self::srm`]: for each SRM scan and each of its distinct Q3
    /// ranges, the summed intensity inside the range as the chromatogram index computes it
    /// (center and half width from the printed range).
    fn read_srm_series(&self) -> rawbridge_msdata::io::Result<SrmSeries> {
        let raw = &*self.raw;
        let precision = raw.filter_mass_precision;
        let fixed = |x: f64| rawbridge_thermo::scan_filter::fixed(x, precision);
        let mut out = SrmSeries::new();
        for scan in raw.first_scan()..=raw.last_scan() {
            let info = raw.scan_info(scan)?;
            if info.scan_type != ScanType::Srm {
                continue;
            }
            let Some(precursor) = info.precursors.first() else {
                continue;
            };
            let polarities = srm_series_polarities(
                translate_polarity(info.polarity_type()),
                self.separate_srm_polarities,
            );
            let q1 = fixed(round_to(precursor.isolation_mz, precision)?);
            let mut keys: Vec<(String, f64, f64)> = Vec::new();
            for (lo, hi) in info.scan_ranges() {
                let (lo, hi) = (round_to(lo, precision)?, round_to(hi, precision)?);
                let (q3, offset) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
                let (low, high) = (q3 - offset, q3 + offset);
                for &polarity in polarities {
                    let key = srm_key(polarity, &q1, &fixed(low), &fixed(high));
                    if !keys.iter().any(|(k, _, _)| *k == key) {
                        keys.push((key, low, high));
                    }
                }
            }
            if keys.is_empty() {
                continue;
            }
            let points = raw.range_points(scan)?;
            let rt = raw.rt(scan)?;
            for (key, low, high) in keys {
                let sum = sum_between(&points, low, high);
                let (t, v) = out.entry(key).or_default();
                t.push(rt);
                v.push(sum);
            }
        }
        Ok(out)
    }

    /// SIM chromatogram data: the time of every MS1 SIM scan with the scan range
    /// `[low, high]` (compared as the filter string prints it, from any filter: RawFileReader's
    /// partial filter "SIM ms [<low>-<high>]") and the summed intensity of its peaks inside
    /// the range (pwiz `getChromatogramData(Type_MassRange, ...)`; each point equals the
    /// oracle's for LTQ Velos and PXD066444).
    fn sim(&self, low: f64, high: f64) -> rawbridge_msdata::io::Result<(Vec<f64>, Vec<f64>)> {
        let raw = &*self.raw;
        let precision = raw.filter_mass_precision;
        let range = |lo: f64, hi: f64| {
            (
                rawbridge_thermo::scan_filter::fixed(lo, precision),
                rawbridge_thermo::scan_filter::fixed(hi, precision),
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
            let sum = sum_between(&raw.range_points(scan)?, low, high);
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
            let (t, v) = match self.pda_total_scan(k) {
                Ok(points) => points,
                Err(e) => return Ok(self.unreadable(ci, &e)),
            };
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
            let points = self.raw.with_source(|src| {
                self.raw.raw.analog_points(src, k).map_err(|e| {
                    rawbridge_msdata::io::Error::Unsupported(format!("controller {k}: {e}"))
                })
            });
            let points = match points {
                Ok(points) => points,
                Err(e) => return Ok(self.unreadable(ci, &e)),
            };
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
            } else if ci.chromatogram_type == MS_emission_chromatogram {
                // PXD029252: -0.0893 in the file is -89.298 in the oracle
                let t = points.iter().map(|p| p.time).collect::<Vec<_>>();
                let v = points.iter().map(|p| p.value * 1e3).collect::<Vec<_>>();
                (t, v, UO_absorbance_unit)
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
                .set_value(MS_collision_energy, ci.srm_energy);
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

/// The chromatogram pwiz writes for an analog channel, by its axis label and channel code: the name
/// before the number and its type, or `None` for no chromatogram.
///
/// pwiz tests UV first: absorbance units and a label that is empty or starts with "UV". Seen:
/// "UV_VIS_1 mAU" with code 2 ("UV 1", PXD029252 20210203_QExHFX3_RSLC10_DSSO_mainlib_rep1.raw),
/// no label with code 2 ("UV 1", PXD000985) and no label with code 8 (pumps, no chromatogram,
/// PXD001819, PXD000985). Any other such pair is an error, and the channel is left out.
fn analog_channel(
    label: &str,
    code: u32,
) -> std::result::Result<Option<(&'static str, CVID)>, String> {
    if label.is_empty() || label.starts_with("UV") {
        return match (label.is_empty(), code) {
            (true, 8) => Ok(None),
            (_, 2) => Ok(Some(("UV", MS_emission_chromatogram))),
            _ => Err(format!(
                "axis label {label:?} with channel code {code} may be a UV channel; this pair is not verified"
            )),
        };
    }
    Ok(if label.ends_with("pA") {
        Some(("CAD", MS_TIC_chromatogram))
    } else if label.to_lowercase().contains("pressure") {
        Some(("Pump Pressure", MS_pressure_chromatogram))
    } else {
        None
    })
}

/// `value` rounded as the filter string prints it.
fn round_to(value: f64, precision: usize) -> rawbridge_msdata::io::Result<f64> {
    rawbridge_thermo::scan_filter::fixed(value, precision)
        .parse()
        .map_err(|_| {
            rawbridge_msdata::io::Error::Unsupported(format!(
                "unprintable scan range bound {value}"
            ))
        })
}

/// One token of a filter string's sort key: a number (`\d+(\.\d+)?`) or the text between
/// numbers. Text never contains a digit, so its first character decides against every number
/// at once, and the order is total (a `sort_by` comparator need not be).
#[derive(Debug, Clone, PartialEq)]
enum FilterToken {
    Num(f64, String),
    Text(String),
}

impl Eq for FilterToken {}

impl PartialOrd for FilterToken {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for FilterToken {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use FilterToken::{Num, Text};
        match (self, other) {
            (Num(x, xs), Num(y, ys)) => x.total_cmp(y).then_with(|| xs.cmp(ys)),
            (Text(x), Text(y)) => x.cmp(y),
            // as plain strings: a number starts with a digit, text does not
            (Num(_, x), Text(y)) => x.as_str().cmp(y.as_str()),
            (Text(x), Num(_, y)) => x.as_str().cmp(y.as_str()),
        }
    }
}

/// The sort key of a filter string, numbers compared as numbers: the order RawFileReader lists
/// filters in (PXD020246 SRM: 330.681 before 1008.046; MSV000100659 SIM by ascending m/z).
fn filter_sort_key(s: &str) -> Vec<FilterToken> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut text_start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if text_start < start {
                out.push(FilterToken::Text(s[text_start..start].to_string()));
            }
            let num = &s[start..i];
            // digits with at most one inner dot always parse
            out.push(FilterToken::Num(
                num.parse().unwrap_or(f64::NAN),
                num.to_string(),
            ));
            text_start = i;
        } else {
            i += 1;
        }
    }
    if text_start < bytes.len() {
        out.push(FilterToken::Text(s[text_start..].to_string()));
    }
    out
}

/// The order RawFileReader lists a file's filters in: negative polarity first (Panorama 2233
/// 231024-54.raw, TSQ Altis: "- c ESI SRM ms2 489.300 [..]" before "+ c ESI SRM ms2 468.300 [..]";
/// not known for filters that start with an analyzer), then the text before the scan ranges, then the
/// number of ranges, then the ranges (PXD052260, TSQ Quantiva: "485.308 [615.381-615.383]" before
/// "485.308 [516.313-516.315, 743.440-743.442]").
fn filter_order(filter: &str) -> (bool, Vec<FilterToken>, usize, Vec<FilterToken>) {
    let (head, ranges) = filter.split_at(filter.find('[').unwrap_or(filter.len()));
    (
        !filter.starts_with("- "),
        filter_sort_key(head),
        ranges.matches(',').count(),
        filter_sort_key(ranges),
    )
}

#[cfg(test)]
mod natural_order_tests {
    use super::{analog_channel, filter_order, filter_sort_key, srm_series_polarities};
    use rawbridge_msdata::model::{MS_negative_scan, MS_positive_scan};

    /// Panorama 2233 231024-54.raw: one Q3 range in both, the lower Q1 in the positive filter.
    #[test]
    fn negative_filters_come_first() {
        let negative = "- c ESI SRM ms2 489.300 [454.299-454.301]";
        let positive = "+ c ESI SRM ms2 468.300 [184.069-184.071]";
        assert!(filter_order(negative) < filter_order(positive));
    }

    /// msconvert's positive chromatogram has the negative scans too, its negative one no positive
    /// scan.
    #[test]
    fn negative_scans_are_in_the_positive_srm_chromatogram_too() {
        let both = [MS_negative_scan, MS_positive_scan];
        assert_eq!(srm_series_polarities(MS_negative_scan, false), both);
        assert_eq!(srm_series_polarities(MS_negative_scan, true), &both[..1]);
        for separate in [false, true] {
            assert_eq!(
                srm_series_polarities(MS_positive_scan, separate),
                &both[1..]
            );
        }
    }

    #[test]
    fn fewer_scan_ranges_come_first() {
        let one = "+ c NSI SRM ms2 485.308 [615.381-615.383]";
        let two = "+ c NSI SRM ms2 485.308 [516.313-516.315, 743.440-743.442]";
        let next = "+ c NSI SRM ms2 486.263 [357.211-357.213]";
        assert!(filter_order(one) < filter_order(two));
        assert!(filter_order(two) < filter_order(next));
    }

    #[test]
    fn analog_channels_by_label_and_code() {
        let name = |label, code| analog_channel(label, code).map(|c| c.map(|c| c.0));
        assert_eq!(name("UV_VIS_1 mAU", 2), Ok(Some("UV")));
        assert_eq!(name("", 2), Ok(Some("UV")));
        assert_eq!(name("", 8), Ok(None));
        assert_eq!(
            name("LoadingPump_Pressure bar", 3),
            Ok(Some("Pump Pressure"))
        );
        assert_eq!(name("CAD_1 pA", 5), Ok(Some("CAD")));
        assert_eq!(name("ColumnOven_Temp °C", 3), Ok(None));
        for (label, code) in [("", 0), ("", 3), ("UV_VIS_1 mAU", 3), ("UV", 8)] {
            assert!(name(label, code).is_err(), "{label:?} {code}");
        }
    }

    #[test]
    fn numbers_compare_as_numbers() {
        assert!(
            filter_sort_key("+ c ESI SRM ms2 330.681 [1.0-2.0]")
                < filter_sort_key("+ c ESI SRM ms2 1008.046 [1.0-2.0]")
        );
        assert!(filter_sort_key("FTMS + p") < filter_sort_key("ITMS + c"));
    }

    /// The comparator that took "4" < "10" < "3.." < "4" is gone: the key orders these
    /// totally, so sorting cannot panic.
    #[test]
    fn key_order_is_total() {
        let mut v: Vec<&str> = vec!["4", "10", "3..", "4", "3.", ".5", "a1", "a10", "a9.9"];
        v.sort_by_key(|s| filter_sort_key(s));
        for w in v.windows(2) {
            assert!(filter_sort_key(w[0]) <= filter_sort_key(w[1]));
        }
        assert_eq!(v[..3], [".5", "3.", "3.."]);
    }
}

#[cfg(test)]
mod srm_pass_tests {
    use super::*;

    /// SRM chromatograms of PXD020246 (362 of them, 35098 scans) are read in a
    /// bounded number of passes over the scans, not one pass per chromatogram. The index
    /// takes one pass and the SRM series one more; per-chromatogram rescans would need ~12.7M.
    #[test]
    #[ignore = "needs ~/Data/public/rawbridge/thermo/PXD020246/joh_wt2_3-1.RAW"]
    fn srm_chromatograms_take_a_bounded_number_of_passes() {
        let path = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"))
            .join("Data/public/rawbridge/thermo/PXD020246/joh_wt2_3-1.RAW");
        let raw = Arc::new(RawFile::open(&path).expect("open"));
        let scans = (raw.last_scan() - raw.first_scan() + 1) as usize;
        let list =
            ChromatogramListThermo::new(raw.clone(), &ReaderConfig::default()).expect("index");
        assert_eq!(list.size(), 363);
        // the first 20 SRM chromatograms (index 0 is the TIC): one rescan per chromatogram
        // would already be 20 passes
        for i in 0..21 {
            list.chromatogram(i, true).expect("chromatogram");
        }
        let builds = raw.scan_info_build_count();
        assert!(
            builds <= 3 * scans,
            "{builds} scan infos built for {scans} scans: more than three passes"
        );
    }
}
