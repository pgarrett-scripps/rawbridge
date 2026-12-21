// Ported from ProteoWizard pwiz/data/msdata/SpectrumInfo.hpp and SpectrumInfo.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Flattened summary of a spectrum. pwiz counterpart: `pwiz::msdata::SpectrumInfo`.

use crate::model::error::Result;
use crate::model::id;
use crate::model::lexical::LexicalCast;
use crate::model::msdata::{MZIntensityPair, Scan, Spectrum};
use rawbridge_cv::{
    CVID, CVID_Unknown, MS_FT_ICR, MS_base_peak_intensity, MS_base_peak_m_z, MS_charge_state,
    MS_filter_string, MS_highest_observed_m_z, MS_ion_injection_time, MS_ion_trap,
    MS_lowest_observed_m_z, MS_mass_analyzer_type, MS_ms_level, MS_orbitrap, MS_peak_intensity,
    MS_preset_scan_configuration, MS_scan_start_time, MS_selected_ion_m_z, MS_total_ion_current,
    MS_zoom_scan, cv_is_a,
};

/// Precursor summary. pwiz: `SpectrumInfo::PrecursorInfo`.
#[derive(Clone, Debug, PartialEq)]
pub struct PrecursorInfo {
    /// pwiz `index` (always 0 after `update`, pwiz TODO).
    pub index: usize,
    /// pwiz `mz`.
    pub mz: f64,
    /// pwiz `intensity`.
    pub intensity: f64,
    /// pwiz `charge` (a double in pwiz).
    pub charge: f64,
}

impl Default for PrecursorInfo {
    fn default() -> Self {
        PrecursorInfo {
            index: usize::MAX,
            mz: 0.0,
            intensity: 0.0,
            charge: 0.0,
        }
    }
}

/// pwiz `SpectrumInfo`.
#[derive(Clone, Debug, PartialEq)]
pub struct SpectrumInfo {
    /// pwiz `index`.
    pub index: usize,
    /// pwiz `id`.
    pub id: String,
    /// pwiz `scanNumber` (`scan=` value of the id).
    pub scan_number: i32,
    /// pwiz `massAnalyzerType`.
    pub mass_analyzer_type: CVID,
    /// pwiz `scanEvent`.
    pub scan_event: i32,
    /// pwiz `msLevel`.
    pub ms_level: i32,
    /// pwiz `isZoomScan`.
    pub is_zoom_scan: bool,
    /// Seconds (pwiz `retentionTime`).
    pub retention_time: f64,
    /// pwiz `filterString`.
    pub filter_string: String,
    /// pwiz `mzLow`.
    pub mz_low: f64,
    /// pwiz `mzHigh`.
    pub mz_high: f64,
    /// pwiz `basePeakMZ`.
    pub base_peak_mz: f64,
    /// pwiz `basePeakIntensity`.
    pub base_peak_intensity: f64,
    /// pwiz `totalIonCurrent`.
    pub total_ion_current: f64,
    /// pwiz `thermoMonoisotopicMZ`.
    pub thermo_monoisotopic_mz: f64,
    /// pwiz `ionInjectionTime`.
    pub ion_injection_time: f64,
    /// pwiz `precursors`.
    pub precursors: Vec<PrecursorInfo>,
    /// pwiz `dataSize`.
    pub data_size: usize,
    /// pwiz `data`.
    pub data: Vec<MZIntensityPair>,
}

impl Default for SpectrumInfo {
    fn default() -> Self {
        SpectrumInfo {
            index: usize::MAX,
            id: String::new(),
            scan_number: 0,
            mass_analyzer_type: CVID_Unknown,
            scan_event: 0,
            ms_level: 0,
            is_zoom_scan: false,
            retention_time: 0.0,
            filter_string: String::new(),
            mz_low: 0.0,
            mz_high: 0.0,
            base_peak_mz: 0.0,
            base_peak_intensity: 0.0,
            total_ion_current: 0.0,
            thermo_monoisotopic_mz: 0.0,
            ion_injection_time: 0.0,
            precursors: Vec::new(),
            data_size: 0,
            data: Vec::new(),
        }
    }
}

impl SpectrumInfo {
    /// pwiz `SpectrumInfo(const Spectrum&)`.
    pub fn from_spectrum(spectrum: &Spectrum) -> Result<Self> {
        let mut s = SpectrumInfo::default();
        s.update(spectrum, false)?;
        Ok(s)
    }

    /// Refills all fields from `spectrum`. pwiz: `SpectrumInfo::update`.
    pub fn update(&mut self, spectrum: &Spectrum, get_binary_data: bool) -> Result<()> {
        *self = SpectrumInfo::default();
        self.id = spectrum.identity.id.clone();
        self.index = spectrum.identity.index;
        self.scan_number = id::value_as::<i32>(&spectrum.identity.id, "scan")?;

        let dummy = Scan::default();
        let scan = spectrum.scan_list.scans.first().unwrap_or(&dummy);
        self.mass_analyzer_type = CVID_Unknown;
        if let Some(ic) = &scan.instrument_configuration_ptr
            && let Ok(analyzer) = ic.component_list.analyzer(0)
        {
            self.mass_analyzer_type = analyzer.cv_param_child(MS_mass_analyzer_type).cvid;
        }
        self.scan_event = scan
            .cv_param(MS_preset_scan_configuration)
            .value_as::<i32>()?;
        self.ms_level = spectrum.cv_param(MS_ms_level).value_as::<i32>()?;
        self.is_zoom_scan = spectrum.has_cv_param(MS_zoom_scan);
        self.retention_time = scan.cv_param(MS_scan_start_time).time_in_seconds()?;
        self.filter_string = scan.cv_param(MS_filter_string).value;
        self.mz_low = spectrum
            .cv_param(MS_lowest_observed_m_z)
            .value_as::<f64>()?;
        self.mz_high = spectrum
            .cv_param(MS_highest_observed_m_z)
            .value_as::<f64>()?;
        self.base_peak_mz = spectrum.cv_param(MS_base_peak_m_z).value_as::<f64>()?;
        self.base_peak_intensity = spectrum
            .cv_param(MS_base_peak_intensity)
            .value_as::<f64>()?;
        self.total_ion_current = spectrum.cv_param(MS_total_ion_current).value_as::<f64>()?;
        self.ion_injection_time = scan.cv_param(MS_ion_injection_time).value_as::<f64>()?;

        let mono = scan.user_param("[Thermo Trailer Extra]Monoisotopic M/Z:");
        if !mono.name.is_empty() {
            self.thermo_monoisotopic_mz = mono.value_as::<f64>()?;
        }

        for p in &spectrum.precursors {
            let mut info = PrecursorInfo {
                index: 0,
                ..Default::default()
            };
            if let Some(si) = p.selected_ions.first() {
                info.mz = si.cv_param(MS_selected_ion_m_z).value_as::<f64>()?;
                info.charge = si.cv_param(MS_charge_state).value_as::<i32>()? as f64;
                info.intensity = si.cv_param(MS_peak_intensity).value_as::<f64>()?;
            }
            self.precursors.push(info);
        }

        self.data_size = spectrum.default_array_length;
        if get_binary_data && !spectrum.binary_data_array_ptrs.is_empty() {
            spectrum.get_mz_intensity_pairs(&mut self.data)?;
        }
        Ok(())
    }

    /// Frees the binary data. pwiz: `clearBinaryData()`.
    pub fn clear_binary_data(&mut self) {
        self.data = Vec::new();
    }

    /// `"IonTrap"`, `"FT"`, `"Orbitrap"` or `"Unknown"`. pwiz: `massAnalyzerTypeAbbreviation()`.
    pub fn mass_analyzer_type_abbreviation(&self) -> &'static str {
        if self.mass_analyzer_type != CVID_Unknown && cv_is_a(self.mass_analyzer_type, MS_ion_trap)
        {
            "IonTrap"
        } else if self.mass_analyzer_type == MS_FT_ICR {
            "FT"
        } else if self.mass_analyzer_type == MS_orbitrap {
            "Orbitrap"
        } else {
            "Unknown"
        }
    }

    /// m/z before the first `@` in the filter string, else 0. pwiz: `mzFromFilterString()`.
    pub fn mz_from_filter_string(&self) -> Result<f64> {
        for token in self.filter_string.split_ascii_whitespace() {
            if let Some(at) = token.find('@') {
                return f64::lexical_cast(&token[..at]);
            }
        }
        Ok(0.0)
    }
}
