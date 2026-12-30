// Ported from ProteoWizard pwiz/data/vendor_readers/Waters/SpectrumList_Waters.cpp and
// SpectrumList_Waters.hpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// The MassLynx API calls of the original are answered by `crate::adapters::waters::raw`. Vendor centroiding,
// lockmass correction of centroid data, the DDA processor and SONAR are not reconstructed and fail closed
// (docs/differences/reader-waters.md).

//! Lazy spectrum list over a Waters `.raw` directory.

use crate::adapters::identities::LazyIdentities;
use crate::adapters::waters::detail::{translate_function_type, translate_polarity};
use crate::adapters::waters::raw::RawData;
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::lexical::SetValue;
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::warn;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// m/z, intensity, and drift time or quadrupole lower bound, and quadrupole upper bound.
type CombinedArrays = (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>);

/// Multiplies single-precision m/z by a lock mass factor, in single precision.
fn correct_mz(mz: &mut [f64], factor: Option<f32>) {
    if let Some(factor) = factor {
        for m in mz {
            *m = f64::from((*m * f64::from(factor)) as f32);
        }
    }
}

/// Why neutral loss and gain functions are left out (`left_out`).
const NEUTRAL: &str =
    "Waters neutral loss and neutral gain scans (msconvert writes no spectra for them)";

/// pwiz `SpectrumList_Waters::IndexEntry`, without the ID ([`SpectrumListWaters::native_id`]).
#[derive(Clone, Copy, Debug)]
struct IndexEntry {
    /// 0-based function number.
    function: i32,
    /// Scan (non-IMS) or drift bin (IMS) number, 0-based.
    scan: usize,
    /// Ion-mobility block (the scan of a drift-resolved function); `None` is pwiz's `-1`.
    block: Option<usize>,
    /// `--ddaProcessing`: the last scan merged into this spectrum (`GetDDAScanInfo` endScan);
    /// `None` outside DDA processing.
    last_scan: Option<usize>,
}

/// The spectra of one scan of a function, which follow each other in the list. The index keeps
/// these and not one entry per spectrum: a drift-resolved scan has 200 spectra, and a run can
/// have 12 million.
#[derive(Clone, Copy, Debug)]
struct ScanSpectra {
    /// List index of the first spectrum.
    first: usize,
    /// 0-based function number.
    function: i32,
    /// 0-based scan of the function (the first one with `--ddaProcessing`).
    scan: usize,
    kind: SpectraKind,
}

#[derive(Clone, Copy, Debug)]
enum SpectraKind {
    /// One spectrum: a scan of a function without drift bins.
    Scan,
    /// One spectrum per drift bin.
    DriftBins(usize),
    /// One spectrum of this many drift bins (`--combineIonMobilitySpectra`).
    CombinedDriftBins(usize),
    /// `--ddaProcessing`: one spectrum of the scans up to and including this one.
    Dda(usize),
}

/// pwiz `SpectrumList_Waters`.
pub struct SpectrumListWaters {
    base: SpectrumListBase,
    raw: Arc<RawData>,
    config: ReaderConfig,
    default_ic: Option<InstrumentConfigurationPtr>,
    /// In list order.
    index: Vec<ScanSpectra>,
    size: usize,
    identities: LazyIdentities,
    /// (function, scan) of each entry of `index`, for `find`; made at its first use.
    scan_to_entry: OnceLock<HashMap<(i32, usize), usize>>,
    /// See [`left_out`](Self::left_out).
    left_out: Vec<(String, usize)>,
}

fn runtime(msg: impl Into<String>) -> Error {
    Error::runtime(msg.into())
}

fn io_err(e: rawbridge_msdata::io::Error) -> Error {
    runtime(e.to_string())
}

impl SpectrumListWaters {
    pub(crate) fn new(
        raw: Arc<RawData>,
        config: &ReaderConfig,
    ) -> rawbridge_msdata::io::Result<Self> {
        let left_out = raw.left_out.clone();
        let mut list = SpectrumListWaters {
            base: SpectrumListBase::default(),
            left_out,
            raw,
            config: config.clone(),
            default_ic: None,
            index: Vec::new(),
            size: 0,
            identities: LazyIdentities::new(0),
            scan_to_entry: OnceLock::new(),
        };
        list.create_index()?;
        list.identities = LazyIdentities::new(list.size);
        Ok(list)
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.set_data_processing_ptr(Some(dp));
    }

    pub(crate) fn set_default_instrument_configuration(
        &mut self,
        ic: Option<InstrumentConfigurationPtr>,
    ) {
        self.default_ic = ic;
    }

    /// pwiz `isLockMassFunction`.
    pub fn is_lock_mass_function(&self, function: i32) -> bool {
        self.raw.lockmass_function == Some(function)
    }

    /// Scans of the file that are not in this list, and why: one entry per function, several with
    /// the same reason. Not filled with `--ddaProcessing`, which the library does not offer.
    pub fn left_out(&self) -> &[(String, usize)] {
        &self.left_out
    }

    /// pwiz `hasSonarFunctions`.
    pub fn has_sonar_functions(&self) -> bool {
        self.raw.sonar
    }

    /// pwiz `createIndex`.
    fn create_index(&mut self) -> rawbridge_msdata::io::Result<()> {
        if self.config.dda_processing {
            return self.create_dda_index();
        }
        let raw = self.raw.clone();
        // (retention time, function, scan) in insertion order; a stable sort by time gives
        // the order of pwiz's multimap.
        let mut by_time: Vec<(f32, i32, usize)> = Vec::new();
        let mut bins_of: HashMap<i32, usize> = HashMap::new();
        let mut neutral = Vec::new();
        for f in &raw.functions {
            let function = f.number as i32 - 1;
            // A function without spectra under any setting is counted for that reason, not as lock mass.
            let left_out = match translate_function_type(f.function_type()).map(|(_, t)| t) {
                None => Some("Waters scans of a function type msconvert does not know"),
                Some(t) if t == MS_SRM_spectrum && !self.config.srm_as_spectra => Some(
                    "Waters SRM/MRM scans, read as chromatograms, not spectra (msconvert's default)",
                ),
                Some(t) if t == MS_SIM_spectrum => {
                    Some("Waters SIM scans, read as chromatograms, not spectra (as msconvert does)")
                }
                Some(t)
                    if t == MS_constant_neutral_loss_spectrum
                        || t == MS_constant_neutral_gain_spectrum =>
                {
                    Some(NEUTRAL)
                }
                Some(_)
                    if self.config.ignore_calibration_scans
                        && self.is_lock_mass_function(function) =>
                {
                    Some("Waters lock mass scans (waters.ignore_calibration_scans = true)")
                }
                Some(_) => None,
            };
            if let Some(why) = left_out {
                let scans = raw.scans_in_function(function)?;
                if why == NEUTRAL && scans > 0 {
                    neutral.push(format!("function {} ({scans} scans)", f.number));
                }
                self.left_out.push((why.into(), scans));
                continue;
            }
            if f.drift_bins > 0 {
                bins_of.insert(function, f.drift_bins);
            }
            for i in 0..raw.scans_in_function(function)? {
                by_time.push((raw.retention_time(function, i)?, function, i));
            }
        }
        if !neutral.is_empty() {
            // neither spectra nor chromatograms, and msconvert says nothing
            warn(&format!(
                "[SpectrumList_Waters] neutral loss and neutral gain scans are left out, as in msconvert: {}",
                neutral.join(", ")
            ));
        }
        by_time.sort_by(|a, b| a.0.total_cmp(&b.0));

        for (_, function, scan) in by_time {
            let kind = match bins_of.get(&function) {
                Some(&bins) if self.config.combine_ion_mobility_spectra => {
                    SpectraKind::CombinedDriftBins(bins)
                }
                Some(&bins) => SpectraKind::DriftBins(bins),
                None => SpectraKind::Scan,
            };
            self.push(function, scan, kind)?;
        }
        Ok(())
    }

    fn push(
        &mut self,
        function: i32,
        scan: usize,
        kind: SpectraKind,
    ) -> rawbridge_msdata::io::Result<()> {
        let spectra = match kind {
            SpectraKind::DriftBins(bins) => bins,
            _ => 1,
        };
        self.index.push(ScanSpectra {
            first: self.size,
            function,
            scan,
            kind,
        });
        self.size = self.size.checked_add(spectra).ok_or_else(|| {
            crate::adapters::waters::raw::malformed("[SpectrumList_Waters] too many drift bins")
        })?;
        Ok(())
    }

    /// The scan whose spectra include spectrum `index`, which must be less than `size`.
    fn scan_spectra(&self, index: usize) -> &ScanSpectra {
        &self.index[self.index.partition_point(|s| s.first <= index) - 1]
    }

    /// pwiz `index_[index]`; `index` must be less than `size`.
    fn entry(&self, index: usize) -> IndexEntry {
        let s = self.scan_spectra(index);
        let (scan, block, last_scan) = match s.kind {
            SpectraKind::Scan => (s.scan, None, None),
            SpectraKind::DriftBins(_) => (index - s.first, Some(s.scan), None),
            SpectraKind::CombinedDriftBins(bins) => (bins / 2, Some(s.scan), None),
            SpectraKind::Dda(last) => (s.scan, None, Some(last)),
        };
        IndexEntry {
            function: s.function,
            scan,
            block,
            last_scan,
        }
    }

    /// Native ID of spectrum `index`, which must be less than `size`.
    fn native_id(&self, index: usize) -> String {
        let s = self.scan_spectra(index);
        let function = s.function + 1;
        match s.kind {
            SpectraKind::CombinedDriftBins(_) => format!(
                "merged={} function={function} block={}",
                index + 1,
                s.scan + 1
            ),
            SpectraKind::Dda(last) if last != s.scan => format!(
                "merged={index} function={function} process=0 scans={}-{}",
                s.scan + 1,
                last + 1
            ),
            SpectraKind::DriftBins(bins) => format!(
                "function={function} process=0 scan={}",
                bins * s.scan + (index - s.first) + 1
            ),
            SpectraKind::Scan | SpectraKind::Dda(_) => {
                format!("function={function} process=0 scan={}", s.scan + 1)
            }
        }
    }

    /// The spectrum with native ID `id`: the index its numbers point to, if that spectrum has
    /// exactly this ID.
    fn index_of(&self, id: &str) -> Option<usize> {
        let number = |name| id::value(id, name).ok()?.parse::<usize>().ok();
        let index = if let Some(merged) = number("merged") {
            // counted from 1 with combined ion mobility spectra, from 0 with --ddaProcessing
            if self.config.dda_processing {
                merged
            } else {
                merged.checked_sub(1)?
            }
        } else {
            let function = i32::try_from(number("function")?.checked_sub(1)?).ok()?;
            let scan = number("scan")?.checked_sub(1)?;
            let bins = match self.raw.function(function).ok()?.drift_bins {
                bins if bins > 0 && !self.config.dda_processing => bins,
                _ => 1,
            };
            let entries = self.scan_to_entry.get_or_init(|| {
                let scans = self.index.iter().enumerate();
                scans.map(|(k, s)| ((s.function, s.scan), k)).collect()
            });
            self.index[*entries.get(&(function, scan / bins))?].first + scan % bins
        };
        (index < self.size && self.native_id(index) == id).then_some(index)
    }

    /// pwiz `createDDAIndex`, with the index the MassLynx DDA processor reports
    /// (`GetDDAScanCount`, `GetDDAScanInfo`), reconstructed from pwiz's `-ddaProcessing`
    /// references (ATEHLSTLSEK_LM_684.3469, Minimal_DDA, DDA_IsolationWindow):
    ///
    /// - the lock-mass function is left out (ATEHLSTLSEK function 3);
    /// - survey (MS1) scans stay one spectrum each;
    /// - in an MS/MS function, a run of consecutive scans with the same stored Set Mass becomes
    ///   one spectrum, also across survey scans (Minimal_DDA function 3 scans 1-3 around
    ///   function 1 scan 3; ATEHLSTLSEK function 2 scans 1-5);
    /// - spectra are ordered by the retention time of their first scan; at equal times the
    ///   higher function comes first (DDA_IsolationWindow: function 2 scan 1, then function 1
    ///   scan 1, both at 1.0 min).
    ///
    /// Only the function types of these references are accepted (TOF MS and MS survey, TOF
    /// daughter MS/MS); anything else fails closed.
    fn create_dda_index(&mut self) -> rawbridge_msdata::io::Result<()> {
        let raw = self.raw.clone();
        // (retention time of the first scan, function, first scan, last scan)
        let mut groups: Vec<(f32, i32, usize, usize)> = Vec::new();
        for f in &raw.functions {
            let function = f.number as i32 - 1;
            if self.is_lock_mass_function(function) {
                continue;
            }
            let survey = match f.function_type() {
                0 | 18 => true,
                16 => false,
                // chromatograms only, as without --ddaProcessing
                1 | 9 => continue,
                code if !translate_function_type(code)
                    .is_some_and(|(_, t)| t == MS_MS1_spectrum || t == MS_MSn_spectrum) =>
                {
                    warn(&format!(
                        "[SpectrumList_Waters] --ddaProcessing: function {} ({} scans) holds no mass spectra and is left out",
                        f.number,
                        raw.scans_in_function(function)?
                    ));
                    continue;
                }
                code => {
                    return Err(crate::adapters::waters::raw::unsupported(format!(
                        "[SpectrumList_Waters] --ddaProcessing: function {} has type code {code}; how the MassLynx DDA processor reports it is unverified",
                        f.number
                    )));
                }
            };
            // drift functions: the processor reads the drift-summed DAT scans (HDDDA_Short_noLM)
            let n = raw.scans_in_function(function)?;
            let mut first = 0;
            while first < n {
                let mut last = first;
                if !survey {
                    let set_mass = |scan| -> rawbridge_msdata::io::Result<Option<u32>> {
                        Ok(raw.sts_set_mass(function, scan)?.map(f32::to_bits))
                    };
                    let key = set_mass(first)?;
                    while last + 1 < n && set_mass(last + 1)? == key {
                        last += 1;
                    }
                }
                groups.push((raw.retention_time(function, first)?, function, first, last));
                first = last + 1;
            }
        }
        groups.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        for (_, function, first, last) in groups {
            self.push(function, first, SpectraKind::Dda(last))?;
        }
        Ok(())
    }

    /// pwiz `spectrum(index, detailLevel, msLevelsToCentroid)`: the vendor-centroiding entry
    /// point `SpectrumList_PeakPicker` uses for `peakPicking vendor`. The MassLynx centroider
    /// is not reconstructed: a profile spectrum at a selected MS level fails closed. Centroid
    /// and ion-mobility spectra (which pwiz never vendor-centroids) are returned as stored.
    pub fn spectrum_centroided(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
    ) -> Result<SpectrumPtr> {
        if index >= self.size {
            return Err(runtime(format!(
                "[SpectrumList_Waters::spectrum()] Bad index: {index}"
            )));
        }
        self.build(index, detail_level, ms_levels_to_centroid, None)
            .map(Arc::new)
    }

    /// Take out of the library's spectrum `index` what msconvert writes in place of its own value.
    pub(crate) fn correct(&self, index: usize, s: &mut crate::Spectrum) {
        let ie = self.entry(index);
        let scan = ie.block.unwrap_or(ie.scan);
        if ie.block.is_some() && !self.config.combine_ion_mobility_spectra {
            // that of the whole scan, on each of its drift or SONAR bins
            s.tic = None;
        } else if s.tic.is_some() {
            // rounded to an integer
            s.tic = self.raw.stored_tic(ie.function, scan).map(f64::from);
        }
        // Set masses and energies went through text of six digits. A value that is not such a text
        // of a stored one (the middle of the scan range in MSe) stays.
        let stat = |name| self.raw.stored_stat(ie.function, scan, name).ok().flatten();
        let set_masses = [
            stat("Set Mass"),
            self.raw.stored_daughter_set_mass(ie.function).ok(),
        ];
        let energies = [stat("Collision Energy").map(f32::abs)];
        let restore = |value: &mut Option<f64>, stored: &[Option<f32>]| {
            let mut stored = stored.iter().flatten();
            if let Some(v) = stored.find(|&&v| *value == Some(super::raw::sts_stat_value(v))) {
                *value = Some(f64::from(*v));
            }
        };
        for p in &mut s.precursors {
            restore(&mut p.selected_mz, &set_masses);
            restore(&mut p.isolation_target_mz, &set_masses);
            restore(&mut p.collision_energy, &energies);
        }
    }

    /// Instrument, software, start time and acquisition type.
    pub(crate) fn run_info(&self) -> rawbridge_core::RunInfo {
        use rawbridge_core::AcquisitionType::{Dda, Dia, Unknown};
        let mut info = self.raw.info();
        if info.acquisition != Unknown {
            return info;
        }
        // The high-energy function of an MSe run is MS1 by its type and MS2 by its scans.
        let high_energy = || {
            let is_ms1 = |function| {
                let f = self.raw.function(function).ok();
                let level = f.and_then(|f| translate_function_type(f.function_type()));
                level.is_some_and(|(level, _)| level == 1)
            };
            let first = self.index.iter().find(|s| s.function == 1);
            first.filter(|_| is_ms1(1)).is_some_and(|scan| {
                let s = self.spectrum_with_detail(scan.first, DetailLevel::FastMetadata);
                s.is_ok_and(|s| s.params.cv_param(MS_ms_level).value == "2")
            })
        };
        info.acquisition = if self.raw.has_dda_function()
            || self
                .index
                .iter()
                .any(|s| matches!(s.kind, SpectraKind::Dda(_)))
        {
            Dda
        } else if self.has_sonar_functions() || high_energy() {
            Dia
        } else {
            Unknown
        };
        info
    }

    /// Whether an MS1 function is the high-energy function of an MSe run if its scans have a
    /// collision energy.
    fn may_be_high_energy(&self, function: i32) -> bool {
        function == 1 && !self.is_lock_mass_function(function)
    }

    fn build(
        &self,
        index: usize,
        detail_level: DetailLevel,
        ms_levels_to_centroid: &dyn Fn(i32) -> bool,
        lock_mass: Option<(f64, f64, f64)>,
    ) -> Result<Spectrum> {
        let raw = &*self.raw;
        let ie = self.entry(index);
        let f = raw.function(ie.function).map_err(io_err)?;
        let mut result = Spectrum::default();
        result.identity.index = index;
        result.identity.id = self.native_id(index);
        // ion mobility scans get stats based on block index
        let scan_stat_index = ie.block.unwrap_or(ie.scan);

        result.scan_list.set_cv(MS_no_combination);
        let mut scan = Scan {
            instrument_configuration_ptr: self.default_ic.clone(),
            ..Default::default()
        };

        let (mut ms_level, mut spectrum_type) = translate_function_type(f.function_type())
            .ok_or_else(|| {
                runtime(format!(
                    "[SpectrumList_Waters] function {} has no known type",
                    f.number
                ))
            })?;
        // pwiz writes spectra of type Off and of the voltage and magnetic scans without type or level
        let is_ms = spectrum_type != MS_EMR_spectrum && spectrum_type != CVID_Unknown;
        let x_unit = if is_ms { MS_m_z } else { UO_nanometer };

        let mut collision_energy = 0.0;
        if is_ms
            && let Some(ce) = raw
                .sts_stat(ie.function, scan_stat_index, "Collision Energy")
                .map_err(io_err)?
        {
            collision_energy = ce.abs();
        }

        // heuristic to detect high-energy MSe function (must run for DetailLevel_InstantMetadata
        // so that msLevel is the same at all detail levels)
        if ms_level == 1 && collision_energy > 0.0 && self.may_be_high_energy(ie.function) {
            // pwiz leaves the function-1 collision energy at 0 (its parse is disabled)
            let collision_energy_function1 = 0.0;
            if collision_energy > collision_energy_function1 {
                ms_level = 2;
                spectrum_type = MS_MSn_spectrum;
            }
        }

        if spectrum_type != CVID_Unknown {
            result.set_cv(spectrum_type);
        }
        if is_ms {
            result.set(MS_ms_level, ms_level, CVID_Unknown);
        }
        scan.set(MS_preset_scan_configuration, ie.function + 1, CVID_Unknown);

        if detail_level == DetailLevel::InstantMetadata {
            result.scan_list.scans.push(scan);
            return Ok(result);
        }

        let scan_start_time_in_minutes = f64::from(
            raw.retention_time(ie.function, scan_stat_index)
                .map_err(io_err)?,
        );
        scan.set(MS_scan_start_time, scan_start_time_in_minutes, UO_minute);

        // lockmass m/z 0: RemoveLockMass (the stored m/z)
        let mut lock_factor = None;
        if is_ms {
            result.set_cv(translate_polarity(f.is_negative()));
            if let Some((positive, negative, tolerance)) = lock_mass {
                let reference = if f.is_negative() { negative } else { positive };
                if reference != 0.0 {
                    if spectrum_type == MS_SRM_spectrum {
                        return Err(runtime(format!(
                            "[SpectrumList_Waters] lockmass correction (lockmassRefiner) of MRM function {} is not reconstructed",
                            f.number
                        )));
                    }
                    let factors = raw
                        .lock_mass_factors(ie.function, reference, tolerance)
                        .map_err(io_err)?;
                    lock_factor = Some(factors.at(scan_start_time_in_minutes as f32));
                }
            }
        }

        let is_profile = f.continuum;
        if is_profile {
            // let peakPicker know this was a profile spectrum even if centroiding is requested
            result.set_cv(MS_profile_spectrum);
        } else {
            result.set_cv(MS_centroid_spectrum);
        }

        let do_centroid = ms_levels_to_centroid(ms_level) && is_profile && ie.block.is_none();
        if do_centroid {
            return Err(runtime(format!(
                "[SpectrumList_Waters] vendor centroiding (peakPicking vendor) of Waters profile spectra is not supported: the MassLynx centroider is not reconstructed (spectrum \"{}\")",
                result.identity.id
            )));
        }
        // Drift bins stay profile, as in pwiz (`doCentroid = false`), whose own peak picker takes them.

        // the following metadata values are only set for profile data
        match ie.block {
            Some(block) if !self.config.combine_ion_mobility_spectra => {
                let (_, tics) = raw.times_and_tics(ie.function).map_err(io_err)?;
                let tic = *tics.get(block).ok_or_else(|| {
                    runtime(format!(
                        "[SpectrumList_Waters] function {} has no block {block}",
                        f.number
                    ))
                })?;
                result.set(MS_total_ion_current, tic, CVID_Unknown);
                result.default_array_length = 0;
            }
            _ => {
                let s = ie.block.unwrap_or(ie.scan);
                let stats = raw.index_stats(ie.function, s).map_err(io_err)?;
                if let Some((mass, intensity)) = stats.base_peak {
                    result.set(MS_base_peak_m_z, mass, CVID_Unknown);
                    result.set(MS_base_peak_intensity, intensity, CVID_Unknown);
                }
                result.set(MS_total_ion_current, stats.tic, CVID_Unknown);
                result.default_array_length = stats.peaks;
            }
        }

        let (min_mz, max_mz) = f.mass_range;
        if is_ms {
            scan.scan_windows.push(ScanWindow::new(
                f64::from(min_mz),
                f64::from(max_mz),
                x_unit,
            ));
            // the quadrupole filter range of this spectrum
            if !self.config.combine_ion_mobility_spectra
                && self.has_sonar_functions()
                && let Some((min_quad_mz, max_quad_mz)) = raw.sonar_bin_range(ie.scan)
            {
                scan.user_params.push(UserParam::new(
                    "scanning quadrupole position lower bound",
                    min_quad_mz.set_value_string(),
                    "xsd:float",
                    MS_m_z,
                ));
                scan.user_params.push(UserParam::new(
                    "scanning quadrupole position upper bound",
                    max_quad_mz.set_value_string(),
                    "xsd:float",
                    MS_m_z,
                ));
            }
        }

        if detail_level < DetailLevel::FastMetadata {
            result.scan_list.scans.push(scan);
            return Ok(result);
        }

        // block >= 0 is ion mobility or SONAR
        if ie.block.is_some()
            && !self.has_sonar_functions()
            && let Some(t) = raw.drift_time(ie.function, ie.scan).map_err(io_err)?
        {
            scan.set(MS_ion_mobility_drift_time, t, UO_millisecond);
        }

        if ms_level > 1 && is_ms {
            let mut set_mass = 0.0f64;
            let dda = ie.last_scan.is_some();
            if dda {
                // getDDAPrecursorMasses: the processor's single-precision set mass
                if let Some(v) = raw.sts_set_mass(ie.function, ie.scan).map_err(io_err)? {
                    set_mass = f64::from(v);
                }
            } else if !self.has_sonar_functions()
                && let Some(v) = raw
                    .sts_stat(ie.function, scan_stat_index, "Set Mass")
                    .map_err(io_err)?
            {
                // GetLockMassCorrectedMz: the stored set mass without lockmass correction
                set_mass = v;
            }
            if let Some(factor) = lock_factor {
                set_mass *= f64::from(factor);
                if dda {
                    set_mass = f64::from(set_mass as f32);
                }
            }
            // Daughters (code 6), MRM (code 9) and MS2 (code 11) quadrupole functions: the vendor
            // library reports the function's set mass where the scan statistics hold 0 (160109
            // function 17: 602.795, MRM functions: 0.3; public MTBLS209 QC10 function 10: 50).
            if matches!(f.function_type(), 6 | 9 | 11) && !self.has_sonar_functions() && !dda {
                let function_set_mass = raw.daughter_set_mass(ie.function).map_err(io_err)?;
                if set_mass == 0.0 {
                    set_mass = function_set_mass;
                } else if set_mass != function_set_mass {
                    return Err(runtime(format!(
                        "[SpectrumList_Waters] function {}: scan set mass {set_mass} differs from the function set mass {function_set_mass}; which one the vendor library reports is unverified",
                        f.number
                    )));
                }
            }

            let offsets = if dda {
                raw.dda_isolation_window().map_err(io_err)?
            } else {
                None
            };
            let mut precursor = Precursor::default();
            if spectrum_type == MS_SRM_spectrum {
                // pwiz: the isolation target is the first transition's Q1 of
                // `ReadScan(function, 1, precursorMZs, ...)`; the selected ion is the set mass.
                let q1 = raw
                    .mrm_transitions(ie.function)
                    .map_err(io_err)?
                    .first()
                    .map(|&(q1, _)| q1)
                    .ok_or_else(|| {
                        runtime(format!(
                            "[SpectrumList_Waters] MRM function {} has no transitions",
                            f.number
                        ))
                    })?;
                precursor.isolation_window.set(
                    MS_isolation_window_target_m_z,
                    f64::from(q1),
                    x_unit,
                );
            } else if set_mass == 0.0 {
                set_mass = f64::from((max_mz + min_mz) / 2.0);
                precursor.isolation_window.set(
                    MS_isolation_window_upper_offset,
                    f64::from(max_mz) - set_mass,
                    x_unit,
                );
                precursor.isolation_window.set(
                    MS_isolation_window_lower_offset,
                    f64::from(max_mz) - set_mass,
                    x_unit,
                );
            } else if let Some((lower, upper)) = offsets {
                precursor
                    .isolation_window
                    .set(MS_isolation_window_lower_offset, lower, x_unit);
                precursor
                    .isolation_window
                    .set(MS_isolation_window_upper_offset, upper, x_unit);
            }
            if spectrum_type != MS_SRM_spectrum {
                precursor
                    .isolation_window
                    .set(MS_isolation_window_target_m_z, set_mass, x_unit);
            }

            // AFAIK there is no Waters instrument with a trap collision cell
            precursor
                .activation
                .set_cv(MS_beam_type_collision_induced_dissociation);
            if collision_energy > 0.0 {
                precursor
                    .activation
                    .set(MS_collision_energy, collision_energy, UO_electronvolt);
            }
            precursor.selected_ions.push(SelectedIon::new(set_mass));
            result.precursors.push(precursor);
        }

        if detail_level < DetailLevel::FullMetadata {
            result.scan_list.scans.push(scan);
            return Ok(result);
        }
        result.scan_list.scans.push(scan);

        match ie.block {
            Some(block) if self.config.combine_ion_mobility_spectra => {
                if detail_level == DetailLevel::FullMetadata {
                    return Ok(result);
                }
                let (mut mz, mut intensity, low, high) =
                    self.combined_spectrum_data(ie.function, block)?;
                correct_mz(&mut mz, lock_factor);
                result.swap_mz_intensity_arrays(
                    &mut mz,
                    &mut intensity,
                    MS_number_of_detector_counts,
                    x_unit,
                )?;
                if low.iter().any(|v| v.is_nan()) {
                    // the drift times or quadrupole ranges are unknown
                } else if self.has_sonar_functions() {
                    let mut quad_low = BinaryDataArray::default();
                    quad_low.set(
                        MS_scanning_quadrupole_position_lower_bound_m_z_array,
                        "",
                        MS_m_z,
                    );
                    quad_low.data = low;
                    result.binary_data_array_ptrs.push(Arc::new(quad_low));
                    let mut quad_high = BinaryDataArray::default();
                    quad_high.set(
                        MS_scanning_quadrupole_position_upper_bound_m_z_array,
                        "",
                        MS_m_z,
                    );
                    quad_high.data = high;
                    result.binary_data_array_ptrs.push(Arc::new(quad_high));
                } else {
                    let mut mobility = BinaryDataArray::default();
                    mobility.set(MS_raw_ion_mobility_array, "", UO_millisecond);
                    mobility.data = low;
                    result.binary_data_array_ptrs.push(Arc::new(mobility));
                }
            }
            other => {
                let (masses, intensities) = match other {
                    Some(block) => {
                        let bins = raw.drift_block(ie.function, block).map_err(io_err)?;
                        let points = bins.get(ie.scan).cloned().unwrap_or_default();
                        result.default_array_length = points.0.len();
                        if detail_level == DetailLevel::FullMetadata {
                            return Ok(result);
                        }
                        points
                    }
                    None => {
                        let points = match ie.last_scan {
                            Some(last) => raw
                                .read_dda_scan(ie.function, ie.scan, last, f.continuum)
                                .map_err(io_err)?,
                            None if spectrum_type == MS_SRM_spectrum => {
                                raw.mrm_spectrum(ie.function).map_err(io_err)?
                            }
                            None => raw.read_scan(ie.function, ie.scan).map_err(io_err)?,
                        };
                        result.default_array_length = points.0.len();
                        points
                    }
                };
                if detail_level == DetailLevel::FullData {
                    let mut mz: Vec<f64> = masses.iter().map(|&m| f64::from(m)).collect();
                    correct_mz(&mut mz, lock_factor);
                    let mut it: Vec<f64> = intensities.iter().map(|&i| f64::from(i)).collect();
                    result.swap_mz_intensity_arrays(
                        &mut mz,
                        &mut it,
                        MS_number_of_detector_counts,
                        x_unit,
                    )?;
                }
            }
        }
        Ok(result)
    }

    /// pwiz `getCombinedSpectrumData`: every drift bin's points with the bin's drift time
    /// (ion mobility) or quadrupole range (SONAR, two arrays).
    fn combined_spectrum_data(&self, function: i32, block: usize) -> Result<CombinedArrays> {
        let raw = &*self.raw;
        let sonar = self.has_sonar_functions();
        let bins = raw.drift_block(function, block).map_err(io_err)?;
        let (mut mz, mut intensity, mut low, mut high) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (bin, (masses, intensities)) in bins.iter().enumerate() {
            if masses.is_empty() {
                continue;
            }
            // NaN: unknown, and the array is left out
            let (lo, hi) = if sonar {
                raw.sonar_bin_range(bin)
                    .map_or((f64::NAN, f64::NAN), |(lo, hi)| (lo.into(), hi.into()))
            } else {
                let t = raw.drift_time(function, bin).map_err(io_err)?;
                (t.unwrap_or(f64::NAN), 0.0)
            };
            for (&m, &i) in masses.iter().zip(intensities) {
                if self.config.ignore_zero_intensity_points && i == 0.0 {
                    continue;
                }
                mz.push(f64::from(m));
                intensity.push(f64::from(i));
                low.push(lo);
                if sonar {
                    high.push(hi);
                }
            }
        }
        Ok((mz, intensity, low, high))
    }
}

fn bad_identity(index: usize) -> Error {
    runtime(format!(
        "[SpectrumList_Waters::spectrumIdentity()] Bad index: {index}"
    ))
}

impl SpectrumList for SpectrumListWaters {
    fn size(&self) -> usize {
        self.size
    }

    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.identities
            .get(index, |i| self.native_id(i))
            .ok_or_else(|| bad_identity(index))
    }

    fn make_spectrum_identity(&self, index: usize) -> Result<SpectrumIdentity> {
        self.identities
            .make(index, |i| self.native_id(i))
            .ok_or_else(|| bad_identity(index))
    }

    fn find(&self, id: &str) -> usize {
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

    /// The level of the function type, except where `build` looks at the scan's collision energy.
    fn known_ms_level(&self, index: usize) -> Option<i32> {
        if index >= self.size {
            return None;
        }
        let function = self.scan_spectra(index).function;
        let f = self.raw.function(function).ok()?;
        let (level, spectrum_type) = translate_function_type(f.function_type())?;
        if spectrum_type == MS_EMR_spectrum {
            return Some(0);
        }
        let by_energy = level == 1 && self.may_be_high_energy(function);
        (spectrum_type != CVID_Unknown && !by_energy).then_some(level)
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

    fn peak_picking_note(&self) -> Option<String> {
        let drift = |s: &ScanSpectra| {
            matches!(
                s.kind,
                SpectraKind::DriftBins(_) | SpectraKind::CombinedDriftBins(_)
            )
        };
        self.index.iter().any(drift).then(|| {
            "[SpectrumList_Waters] peak picking on ion-mobility (drift-bin) spectra: their m/z are within a few single-precision steps of pwiz's (at most 0.3 ppm seen) but not bit-identical, so a few peaks can be picked differently from pwiz; other Waters spectra pick as pwiz does".to_string()
        })
    }

    fn calibration_spectra_are_omitted(&self) -> bool {
        self.config.ignore_calibration_scans && self.raw.lockmass_function.is_some()
    }

    fn as_ion_mobility(&self) -> Option<&dyn SpectrumListIonMobility> {
        Some(self)
    }
}

impl SpectrumListIonMobility for SpectrumListWaters {
    fn has_ion_mobility(&self) -> bool {
        self.raw.functions.iter().any(|f| f.drift_bins > 0)
    }
    fn has_combined_ion_mobility(&self) -> bool {
        self.has_ion_mobility() && self.config.combine_ion_mobility_spectra
    }
    /// From the acquisition's own CCS calibration (`mob_cal.csv`), on the verified instrument.
    fn can_convert_ion_mobility_and_ccs(&self) -> bool {
        self.has_ion_mobility() && self.raw.ccs_calibration.is_some()
    }
    /// NaN without a verified calibration, and for charges other than 1 (unverified).
    fn ion_mobility_to_ccs(&self, ion_mobility: f64, mz: f64, charge: i32) -> f64 {
        self.raw
            .ccs_calibration
            .map_or(f64::NAN, |c| c.drift_time_to_ccs(ion_mobility, mz, charge))
    }
    /// NaN as for [`ion_mobility_to_ccs`](SpectrumListIonMobility::ion_mobility_to_ccs).
    fn ccs_to_ion_mobility(&self, ccs: f64, mz: f64, charge: i32) -> f64 {
        self.raw
            .ccs_calibration
            .map_or(f64::NAN, |c| c.ccs_to_drift_time(ccs, mz, charge))
    }
}

/// pwiz `SpectrumList_Waters::spectrum(index, detailLevel, lockmassMzPosScans,
/// lockmassMzNegScans, lockmassTolerance, msLevelsToCentroid)` for `lockmassRefiner`. With
/// both reference m/z at 0 pwiz removes any lockmass correction, which is the stored data.
/// Otherwise the m/z and precursor m/z are multiplied by the lock mass factor at the
/// spectrum's retention time (`RawData::lock_mass_factors`).
impl rawbridge_filters::spectrum::lockmass_refiner::WatersLockmassSpectrumList
    for SpectrumListWaters
{
    fn lockmass_spectrum(
        &self,
        index: usize,
        detail_level: DetailLevel,
        mz_positive_scans: f64,
        mz_negative_scans: f64,
        tolerance: f64,
        ms_levels_to_centroid: &rawbridge_filters::IntegerSet,
    ) -> Result<SpectrumPtr> {
        if index >= self.size {
            return Err(runtime(format!(
                "[SpectrumList_Waters::spectrum()] Bad index: {index}"
            )));
        }
        self.build(
            index,
            detail_level,
            &|level| ms_levels_to_centroid.contains(level),
            Some((mz_positive_scans, mz_negative_scans, tolerance)),
        )
        .map(Arc::new)
    }
}
