// Ported from ProteoWizard pwiz/analysis/dia_umpire/InstrumentParameter.hpp and
// pwiz/analysis/dia_umpire/DiaUmpire.cpp (Config::Config, InstrumentParameter::GetParameterMap)
// at ed8dc8a (Apache-2.0; Java original by Chih-Chiang Tsou, Apache-2.0). See NOTICE.

//! DIA-Umpire parameters (`InstrumentParameter`) and the `.params` file parser (`Config`).

use crate::error::{FilterError, Result};
use rawbridge_msdata::model::lexical::LexicalString;
use rawbridge_msdata::model::{LexicalCast, RealConvertPolicy, to_string_f32};
use std::collections::BTreeMap;

/// pwiz `DiaUmpire::MzRange`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MzRange {
    /// `begin`.
    pub begin: f32,
    /// `end`.
    pub end: f32,
}

impl MzRange {
    /// `MzRange(begin, end)`.
    pub const fn new(begin: f32, end: f32) -> Self {
        MzRange { begin, end }
    }
}

/// pwiz `DiaUmpire::InstrumentParameter` (field names kept from pwiz/Java;
/// `UseOldVersion` and `RT_window_Targeted` are never read in pwiz and are omitted).
#[allow(non_snake_case)]
#[derive(Clone, Debug)]
pub struct InstrumentParameter {
    pub Resolution: i32,
    pub MS1PPM: f32,
    pub MS2PPM: f32,
    pub SN: f32,
    pub MinMSIntensity: f32,
    pub MinMSMSIntensity: f32,
    pub NoPeakPerMin: i32,
    pub MinRTRange: f32,
    pub StartCharge: i32,
    pub EndCharge: i32,
    pub MS2StartCharge: i32,
    pub MS2EndCharge: i32,
    pub MaxCurveRTRange: f32,
    pub RTtol: f32,
    pub MS2SN: f32,
    pub MaxNoPeakCluster: i32,
    pub MinNoPeakCluster: i32,
    pub MaxMS2NoPeakCluster: i32,
    pub MinMS2NoPeakCluster: i32,
    pub Denoise: bool,
    pub EstimateBG: bool,
    pub DetermineBGByID: bool,
    pub RemoveGroupedPeaks: bool,
    pub Deisotoping: bool,
    pub BoostComplementaryIon: bool,
    pub AdjustFragIntensity: bool,
    pub RPmax: i32,
    pub RFmax: i32,
    pub RTOverlap: f32,
    pub CorrThreshold: f32,
    pub DeltaApex: f32,
    pub SymThreshold: f32,
    pub NoMissedScan: i32,
    pub MinPeakPerPeakCurve: i32,
    pub MinMZ: f32,
    pub MinFrag: i32,
    pub MiniOverlapP: f32,
    pub CheckMonoIsotopicApex: bool,
    pub DetectByCWT: bool,
    pub FillGapByBK: bool,
    pub IsoCorrThreshold: f32,
    pub RemoveGroupedPeaksCorr: f32,
    pub RemoveGroupedPeaksRTOverlap: f32,
    pub HighCorrThreshold: f32,
    pub MinHighCorrCnt: i32,
    pub TopNLocal: i32,
    pub TopNLocalRange: i32,
    pub IsoPattern: f32,
    pub StartRT: f32,
    pub EndRT: f32,
    pub TargetIDOnly: bool,
    pub MassDefectFilter: bool,
    pub MinPrecursorMass: f32,
    pub MaxPrecursorMass: f32,
    pub SmoothFactor: i32,
    pub DetectSameChargePairOnly: bool,
    pub MassDefectOffset: f32,
    pub MS2PairTopN: i32,
    pub MS2Pairing: bool,
}

impl Default for InstrumentParameter {
    /// The in-class initialisers of `InstrumentParameter.hpp`.
    fn default() -> Self {
        InstrumentParameter {
            Resolution: 0,
            MS1PPM: 0.0,
            MS2PPM: 0.0,
            SN: 0.0,
            MinMSIntensity: 0.0,
            MinMSMSIntensity: 0.0,
            NoPeakPerMin: 150,
            MinRTRange: 0.0,
            StartCharge: 2,
            EndCharge: 5,
            MS2StartCharge: 2,
            MS2EndCharge: 4,
            MaxCurveRTRange: 2.0,
            RTtol: 0.0,
            MS2SN: 0.0,
            MaxNoPeakCluster: 4,
            MinNoPeakCluster: 2,
            MaxMS2NoPeakCluster: 3,
            MinMS2NoPeakCluster: 2,
            Denoise: true,
            EstimateBG: false,
            DetermineBGByID: false,
            RemoveGroupedPeaks: true,
            Deisotoping: false,
            BoostComplementaryIon: true,
            AdjustFragIntensity: true,
            RPmax: 25,
            RFmax: 300,
            RTOverlap: 0.3,
            CorrThreshold: 0.2,
            DeltaApex: 0.6,
            SymThreshold: 0.3,
            NoMissedScan: 1,
            MinPeakPerPeakCurve: 1,
            MinMZ: 200.0,
            MinFrag: 10,
            MiniOverlapP: 0.2,
            CheckMonoIsotopicApex: false,
            DetectByCWT: true,
            FillGapByBK: true,
            IsoCorrThreshold: 0.2,
            RemoveGroupedPeaksCorr: 0.3,
            RemoveGroupedPeaksRTOverlap: 0.3,
            HighCorrThreshold: 0.7,
            MinHighCorrCnt: 10,
            TopNLocal: 6,
            TopNLocalRange: 100,
            IsoPattern: 0.3,
            StartRT: 0.0,
            EndRT: 9999.0,
            TargetIDOnly: false,
            MassDefectFilter: true,
            MinPrecursorMass: 600.0,
            MaxPrecursorMass: 15000.0,
            SmoothFactor: 5,
            DetectSameChargePairOnly: false,
            MassDefectOffset: 0.1,
            MS2PairTopN: 5,
            MS2Pairing: true,
        }
    }
}

/// pwiz `Proton` (pwiz/utility/chemistry/Chemistry.hpp).
pub const PROTON: f64 = 1.00727646688;
/// `(float) pwiz::chemistry::Proton`.
pub const PROTON_F: f32 = PROTON as f32;

impl InstrumentParameter {
    /// `CalcPPM`: `fabs(a - b) * 1000000 / b` in float.
    pub fn calc_ppm(value_a: f32, value_b: f32) -> f32 {
        (value_a - value_b).abs() * 1_000_000.0 / value_b
    }

    /// `GetMzByPPM` (mixes float and double exactly like the C++).
    pub fn get_mz_by_ppm(value_a: f32, charge: i32, ppm: f32) -> f32 {
        let mw_a = ((value_a * charge as f32) as f64 - charge as f64 * 1.00727) as f32;
        let premass = mw_a - (ppm * mw_a / 1_000_000.0);
        ((premass as f64 + charge as f64 * 1.00727) / charge as f64) as f32
    }

    /// `GetParameterMap()`: name -> value text (pwiz `toString` / `lexical_cast<string>`).
    pub fn parameter_map(&self) -> BTreeMap<String, String> {
        let f = |v: f32| to_string_f32(v, RealConvertPolicy::AutoNotation);
        let i = |v: i32| v.to_string();
        // toString(bool) resolves to toString(int)
        let b_int = |v: bool| if v { "1".to_string() } else { "0".to_string() };
        let b = |v: bool| v.lexical_string();
        let mut r = BTreeMap::new();
        let mut put = |k: &str, v: String| {
            r.insert(k.to_string(), v);
        };
        put("BoostComplementaryIon", b(self.BoostComplementaryIon));
        put("AdjustFragIntensity", b(self.AdjustFragIntensity));
        put("RPmax", i(self.RPmax));
        put("RFmax", i(self.RFmax));
        put("RTOverlap", f(self.RTOverlap));
        put("CorrThreshold", f(self.CorrThreshold));
        put("DeltaApex", f(self.DeltaApex));

        put("SE.Resolution", i(self.Resolution));
        put("SE.MS1PPM", f(self.MS1PPM));
        put("SE.MS2PPM", f(self.MS2PPM));
        put("SE.SN", f(self.SN));
        put("SE.MinMSIntensity", f(self.MinMSIntensity));
        put("SE.MinMSMSIntensity", f(self.MinMSMSIntensity));
        put("SE.NoPeakPerMin", i(self.NoPeakPerMin));
        put("SE.MinRTRange", f(self.MinRTRange));
        put("SE.StartCharge", i(self.StartCharge));
        put("SE.EndCharge", i(self.EndCharge));
        put("SE.MS2StartCharge", i(self.MS2StartCharge));
        put("SE.MS2EndCharge", i(self.MS2EndCharge));
        put("SE.MaxCurveRTRange", f(self.MaxCurveRTRange));
        put("SE.RTtol", f(self.RTtol));
        put("SE.MS2SN", f(self.MS2SN));
        put("SE.MaxNoPeakCluster", i(self.MaxNoPeakCluster));
        put("SE.MinNoPeakCluster", i(self.MinNoPeakCluster));
        put("SE.MaxMS2NoPeakCluster", i(self.MaxMS2NoPeakCluster));
        put("SE.MinMS2NoPeakCluster", i(self.MinMS2NoPeakCluster));
        put("SE.SymThreshold", f(self.SymThreshold));
        put("SE.NoMissedScan", i(self.NoMissedScan));
        put("SE.MinPeakPerPeakCurve", i(self.MinPeakPerPeakCurve));
        put("SE.MinMZ", f(self.MinMZ));
        put("SE.MinFrag", i(self.MinFrag));
        put("SE.MiniOverlapP", f(self.MiniOverlapP));
        put(
            "SE.CheckMonoIsotopicApex",
            b_int(self.CheckMonoIsotopicApex),
        );
        put("SE.IsoCorrThreshold", f(self.IsoCorrThreshold));
        put("SE.RemoveGroupedPeaksCorr", f(self.RemoveGroupedPeaksCorr));
        put(
            "SE.RemoveGroupedPeaksRTOverlap",
            f(self.RemoveGroupedPeaksRTOverlap),
        );
        put("SE.HighCorrThreshold", f(self.HighCorrThreshold));
        put("SE.MinHighCorrCnt", i(self.MinHighCorrCnt));
        put("SE.TopNLocal", i(self.TopNLocal));
        put("SE.TopNLocalRange", i(self.TopNLocalRange));
        put("SE.IsoPattern", f(self.IsoPattern));
        put("SE.StartRT", f(self.StartRT));
        put("SE.EndRT", f(self.EndRT));
        put("SE.TargetIDOnly", b_int(self.TargetIDOnly));
        put("SE.MassDefectFilter", b_int(self.MassDefectFilter));
        put("SE.MinPrecursorMass", f(self.MinPrecursorMass));
        put("SE.MaxPrecursorMass", f(self.MaxPrecursorMass));
        put("SE.SmoothFactor", i(self.SmoothFactor));
        put("SE.MassDefectOffset", f(self.MassDefectOffset));
        put("SE.MS2PairTopN", i(self.MS2PairTopN));
        put("SE.MS2Pairing", b_int(self.MS2Pairing));

        put("SE.Denoise", b(self.Denoise));
        put("SE.EstimateBG", b(self.EstimateBG));
        put("SE.Deisotoping", b(self.Deisotoping));
        put("SE.DetermineBGByID", b(self.DetermineBGByID));
        put("SE.RemoveGroupedPeaks", b(self.RemoveGroupedPeaks));
        put("SE.DetectByCWT", b(self.DetectByCWT));
        put("SE.FillGapByBK", b(self.FillGapByBK));
        put(
            "SE.DetectSameChargePairOnly",
            b(self.DetectSameChargePairOnly),
        );
        r
    }
}

/// pwiz `TargetWindow::Scheme`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowScheme {
    /// `SWATH_Fixed` (`WindowType=SWATH`).
    SwathFixed,
    /// `SWATH_Variable` (`WindowType=V_SWATH`).
    SwathVariable,
}

/// pwiz `MSDataFile::Format` for spill files (only affects pwiz's temporary files).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpillFileFormat {
    /// `Format_mzML`.
    MzMl,
    /// `Format_MZ5` (default).
    Mz5,
}

/// pwiz `DiaUmpire::Config`.
#[derive(Clone, Debug)]
pub struct Config {
    /// `instrumentParameters`.
    pub instrument_parameters: InstrumentParameter,
    /// `diaTargetWindowScheme`; `None` when the params file has no `WindowType`
    /// (pwiz leaves the member uninitialised, so the result is undefined).
    pub dia_target_window_scheme: Option<WindowScheme>,
    /// `diaFixedWindowSize`; `None` when unset (uninitialised in pwiz).
    pub dia_fixed_window_size: Option<i32>,
    /// `diaVariableWindows`.
    pub dia_variable_windows: Vec<MzRange>,
    /// `exportMs1ClusterTable` (`ExportPrecursorPeak`).
    pub export_ms1_cluster_table: bool,
    /// `exportMs2ClusterTable` (`ExportFragmentPeak`).
    pub export_ms2_cluster_table: bool,
    /// `maxThreads` (`Thread`); 0 = default.
    pub max_threads: i32,
    /// `maxNestedThreads` (`NestedThreads`).
    pub max_nested_threads: i32,
    /// `multithreadOverWindows` (`MultithreadOverWindows`).
    pub multithread_over_windows: bool,
    /// `spillFileFormat` (`SpillFileFormat`).
    pub spill_file_format: SpillFileFormat,
}

/// pwiz `getlinePortable` over a whole file: lines split on `\n`, a trailing
/// `\r` removed; no final empty line after a terminating newline.
fn lines_portable(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') || text.is_empty() {
        lines.pop();
    }
    lines
        .into_iter()
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

/// `bal::trim` (C-locale whitespace).
fn trim(s: &str) -> &str {
    crate::args::trim(s)
}

fn cast<T: LexicalCast>(value: &str) -> Result<T> {
    T::lexical_cast(value).map_err(FilterError::from)
}

impl Config {
    /// `Config::Config(paramsFilepath)` from the file's text.
    pub fn parse(text: &str) -> Result<Config> {
        let mut param = InstrumentParameter {
            // default parameters from TTOF5600
            MS1PPM: 30.0,
            MS2PPM: 40.0,
            SN: 2.0,
            MS2SN: 2.0,
            MinMSIntensity: 5.0,
            MinMSMSIntensity: 1.0,
            MinRTRange: 0.1,
            MaxNoPeakCluster: 4,
            MinNoPeakCluster: 2,
            MaxMS2NoPeakCluster: 4,
            MinMS2NoPeakCluster: 2,
            MaxCurveRTRange: 1.5,
            Resolution: 17000,
            RTtol: 0.1,
            Denoise: true,
            EstimateBG: true,
            RemoveGroupedPeaks: true,
            ..Default::default()
        };
        let mut config = Config {
            instrument_parameters: InstrumentParameter::default(),
            dia_target_window_scheme: None,
            dia_fixed_window_size: None,
            dia_variable_windows: Vec::new(),
            export_ms1_cluster_table: false,
            export_ms2_cluster_table: false,
            max_threads: 0,
            max_nested_threads: 0,
            multithread_over_windows: true,
            spill_file_format: SpillFileFormat::Mz5,
        };

        let lines = lines_portable(text);
        let mut li = 0;
        while li < lines.len() {
            let line = lines[li];
            li += 1;
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if line == "==window setting begin" {
                while li < lines.len() {
                    let line = lines[li];
                    li += 1;
                    if line == "==window setting end" {
                        break;
                    }
                    if line.is_empty() {
                        continue;
                    }
                    let tokens: Vec<&str> = line.split('\t').collect();
                    if tokens.len() != 2 {
                        return Err(FilterError::runtime(format!(
                            "Invalid variable window \"{line}\" - expected 2 values (start and end m/z)"
                        )));
                    }
                    config
                        .dia_variable_windows
                        .push(MzRange::new(cast(tokens[0])?, cast(tokens[1])?));
                }
                continue;
            }

            let tokens: Vec<&str> = line.split('=').collect();
            if tokens.len() < 2 {
                continue;
            }
            let mut ty = trim(tokens[0]);
            if let Some(rest) = ty.strip_prefix("para.") {
                ty = rest;
            }
            if let Some(rest) = ty.strip_prefix("SE.") {
                ty = rest;
            }
            let value = trim(tokens[1]).to_ascii_lowercase();
            let v = value.as_str();
            let p = &mut param;
            match ty {
                "ExportPrecursorPeak" => config.export_ms1_cluster_table = cast(v)?,
                "ExportFragmentPeak" => config.export_ms2_cluster_table = cast(v)?,
                "RPmax" => p.RPmax = cast(v)?,
                "RFmax" => p.RFmax = cast(v)?,
                "CorrThreshold" => p.CorrThreshold = cast(v)?,
                "DeltaApex" => p.DeltaApex = cast(v)?,
                "RTOverlap" => p.RTOverlap = cast(v)?,
                "BoostComplementaryIon" => p.BoostComplementaryIon = cast(v)?,
                "AdjustFragIntensity" => p.AdjustFragIntensity = cast(v)?,
                "MS1PPM" => p.MS1PPM = cast(v)?,
                "MS2PPM" => p.MS2PPM = cast(v)?,
                "SN" => p.SN = cast(v)?,
                "MS2SN" => p.MS2SN = cast(v)?,
                "MinMSIntensity" => p.MinMSIntensity = cast(v)?,
                "MinMSMSIntensity" => p.MinMSMSIntensity = cast(v)?,
                "MinRTRange" => p.MinRTRange = cast(v)?,
                "MaxNoPeakCluster" => {
                    p.MaxNoPeakCluster = cast(v)?;
                    p.MaxMS2NoPeakCluster = cast(v)?;
                }
                "MinNoPeakCluster" => {
                    p.MinNoPeakCluster = cast(v)?;
                    p.MinMS2NoPeakCluster = cast(v)?;
                }
                "MinMS2NoPeakCluster" => p.MinMS2NoPeakCluster = cast(v)?,
                "MaxCurveRTRange" => p.MaxCurveRTRange = cast(v)?,
                "Resolution" => p.Resolution = cast(v)?,
                "RTtol" => p.RTtol = cast(v)?,
                "NoPeakPerMin" => p.NoPeakPerMin = cast(v)?,
                "StartCharge" => p.StartCharge = cast(v)?,
                "EndCharge" => p.EndCharge = cast(v)?,
                "MS2StartCharge" => p.MS2StartCharge = cast(v)?,
                "MS2EndCharge" => p.MS2EndCharge = cast(v)?,
                "NoMissedScan" => p.NoMissedScan = cast(v)?,
                "Denoise" => p.Denoise = cast(v)?,
                "EstimateBG" => p.EstimateBG = cast(v)?,
                "RemoveGroupedPeaks" => p.RemoveGroupedPeaks = cast(v)?,
                "MinFrag" => p.MinFrag = cast(v)?,
                "IsoPattern" => p.IsoPattern = cast(v)?,
                "StartRT" => p.StartRT = cast(v)?,
                "EndRT" => p.EndRT = cast(v)?,
                "RemoveGroupedPeaksRTOverlap" => p.RemoveGroupedPeaksRTOverlap = cast(v)?,
                "RemoveGroupedPeaksCorr" => p.RemoveGroupedPeaksCorr = cast(v)?,
                "MinMZ" => p.MinMZ = cast(v)?,
                "MinPrecursorMass" => p.MinPrecursorMass = cast(v)?,
                "MaxPrecursorMass" => p.MaxPrecursorMass = cast(v)?,
                "IsoCorrThreshold" => p.IsoCorrThreshold = cast(v)?,
                "MassDefectFilter" => p.MassDefectFilter = cast(v)?,
                "MassDefectOffset" => p.MassDefectOffset = cast(v)?,
                "WindowType" => {
                    config.dia_target_window_scheme = Some(match v {
                        "swath" => WindowScheme::SwathFixed,
                        "v_swath" => WindowScheme::SwathVariable,
                        _ => {
                            return Err(FilterError::runtime(
                                "only SWATH and V_SWATH modes are supported for WindowType",
                            ));
                        }
                    })
                }
                "WindowSize" => config.dia_fixed_window_size = Some(cast(v)?),
                "Thread" => config.max_threads = cast(v)?,
                "NestedThreads" => config.max_nested_threads = cast(v)?,
                "MultithreadOverWindows" => config.multithread_over_windows = cast(v)?,
                "SpillFileFormat" => {
                    config.spill_file_format = match v {
                        "mzml" => SpillFileFormat::MzMl,
                        "mz5" => SpillFileFormat::Mz5,
                        _ => {
                            return Err(FilterError::runtime(
                                "only mzML and mz5 are supported spill file formats",
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        config.instrument_parameters = param;
        Ok(config)
    }

    /// `Config::Config(paramsFilepath)`.
    pub fn from_file(path: &str) -> Result<Config> {
        let bytes = std::fs::read(path).map_err(|_| {
            FilterError::runtime(format!(
                "[DiaUmpire::Config] file \"{path}\" does not exist"
            ))
        })?;
        Config::parse(&String::from_utf8_lossy(&bytes))
    }
}
