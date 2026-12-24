// The MassHunter Data Access (MHDAC) calls that pwiz's Agilent reader makes through
// pwiz_aux/msrc/utility/vendor_api/Agilent (`MassHunterData`), answered from the open decoder
// sage-plus-agilent, a fork of OpenReadout openreadout-agilent-ms (MIT OR Apache-2.0).
// Neither MHDAC nor pwiz's vendor_api wrapper was consulted: what MHDAC reports beyond the decoder's
// values was reconstructed from oracle output (ProteoWizard msconvert 3.0.26121 at ed8dc8a) of the
// pwiz Agilent test data, and every rule is gated to the conditions verified there. The provenance of
// each rule is in docs/differences/reader-agilent.md. The quadrupole profile m/z grid
// (`quad_profile`) follows `AgilentDataset::quad_profile` of openreadout-agilent-ms 0.4.0
// (src/dataset.rs, MIT OR Apache-2.0, Copyright the OpenReadout contributors); sage-plus-agilent
// keeps that method private, so the grid stays here.

//! `MassHunterData`: the vendor-API view of a MassHunter `.d` directory.

use crate::adapters::agilent::detail::*;
use rawbridge_agilent::AgilentDataset;
use rawbridge_agilent::dataset::{Device, devices, tag_text};
use rawbridge_agilent::layout::{
    DadRecord, FORMAT_PEAK, FORMAT_PROFILE, FORMAT_QUAD_PEAK, ScanLayout, ScanRecord, SignalDef,
    dad_values, decode_file_profile, decode_quad_profile, frame_layout_from_xsd, parse_dad_index,
    scan_file_header, signal_block, signal_directory,
};
use rawbridge_core::reader::{Dataset, SpectrumView};
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::model::{
    CVID, MS_absorption_chromatogram, MS_flow_rate_chromatogram, MS_pressure_chromatogram,
    UO_absorbance_unit, UO_microliters_per_minute, UO_pascal,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Offset subtracted from a stored MRM product m/z to give the transition's Q3, as MHDAC reports
/// it (observed on GFb_4Scan_TimeSegs_1530_100ng.d, MRM Neg C5.d and Thyrxox 5 TS Diff Scan B.d).
const MRM_Q3_OFFSET: f64 = 0.004;

fn unsupported(msg: impl Into<String>) -> Error {
    Error::Unsupported(format!("[Reader_Agilent] {}", msg.into()))
}

fn runtime(msg: impl Into<String>) -> rawbridge_msdata::model::Error {
    rawbridge_msdata::model::Error::runtime(msg.into())
}

/// Mass spectrometer model (Devices.xml `ModelNumber`) and writer (Contents.xml
/// `AcqSoftwareVersion`) of each oracle fixture that verifies a mode; any other instrument or
/// writer fails closed for that mode.
type Verified = &'static [(&'static str, &'static str)];
/// 6560 ion mobility: MTBLS427, the pwiz `ImsSynth*.d` fixtures and MSV000090864, positive polarity.
const IMS_VERIFIED: Verified = &[
    ("G6560A", "6560 IM-QTOF B.06.00 (B6032)"),
    (
        "G6560sim",
        "6200 series TOF/6500 series Q-TOF B.06.00 (B6000)",
    ),
    IMS_MULTIPLEXED,
];
/// Also the verified case of a recalibration by IM-MS Reprocessor (frames with a `MassCalOffset`).
/// 6560 multiplexed acquisition that was not demultiplexed (`ImsGateMode` 2, `ImsMuxProcessing` 1),
/// with pump signals, which pwiz does not write next to ion-mobility data: MSV000090864
/// `60- Compound 14_1.d`.
const IMS_MULTIPLEXED: (&str, &str) = (
    "G6560A",
    "6200 series TOF/6500 series Q-TOF B.09.00 (B9044.1 SP1)",
);
/// Q-TOF All Ions (MS1 scans at a collision energy): MTBLS8088 `P_UV2_2_allions.d`, positive.
const ALL_IONS_VERIFIED: Verified = &[("G6546A", "6200 series TOF/6500 series Q-TOF (11.0.221.1)")];
/// Targeted MS/MS (product-ion scans naming themselves): MTBLS1334, negative.
const TARGETED_MSMS_VERIFIED: Verified = &[(
    "G6545B",
    "6200 series TOF/6500 series Q-TOF B.08.00 (B8058.0)",
)];
/// DAD next to pumps, and the DAD's kind-2 curves skipped: MTBLS8088.
const DAD_SIGNALS_VERIFIED: Verified =
    &[("G6546A", "6200 series TOF/6500 series Q-TOF (11.0.221.1)")];

/// Q-TOF DDA acquired as profiles only (no centroid block, no MSPeak.bin): MSV000090781
/// `210923_BlankMeOH_1_10uL_75-100.d`, positive; its Contents.xml names no writer.
const PROFILE_ONLY_VERIFIED: Verified = &[("G6520B", "")];

fn is_verified(list: Verified, model: &str, writer: &str) -> bool {
    list.iter().any(|&(m, w)| m == model && w == writer)
}

/// The round-2 modes this acquisition's instrument and writer are verified for.
#[derive(Clone, Copy, Default)]
struct ModeGates {
    all_ions: bool,
    targeted_msms: bool,
    dad_signals: bool,
    profile_only: bool,
}

impl ModeGates {
    fn of(model: &str, writer: &str) -> Self {
        Self {
            all_ions: is_verified(ALL_IONS_VERIFIED, model, writer),
            targeted_msms: is_verified(TARGETED_MSMS_VERIFIED, model, writer),
            dad_signals: is_verified(DAD_SIGNALS_VERIFIED, model, writer),
            profile_only: is_verified(PROFILE_ONLY_VERIFIED, model, writer),
        }
    }
}

/// A file or directory of `dir` by name, matched case-insensitively (Windows semantics).
pub(crate) fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.exists() {
        return Some(direct);
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name))
        })
}

fn read_text(acq: &Path, name: &str) -> Option<String> {
    let p = find_ci(acq, name)?;
    let b = std::fs::read(p).ok()?;
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b);
    Some(String::from_utf8_lossy(b).into_owned())
}

/// How MHDAC returns a scan's spectrum (`getProfileSpectrumByRow` / `getPeakSpectrumByRow`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockKind {
    /// Triple-quadrupole profile in MSProfile.bin (spectrum format 2, f32 start, f32 step, i32
    /// counts): MSStorageMode_ProfileSpectrum.
    QuadProfile,
    /// Triple-quadrupole point list in MSPeak.bin (format 3, or format 1 of 8 bytes per point):
    /// MSStorageMode_PeakDetectedSpectrum.
    QuadPoints,
    /// Time-of-flight scan whose profile is declared in MSScan.bin but whose MSProfile.bin is not in
    /// the directory: MHDAC returns the MSPeak.bin centroids for both calls.
    TofPeaksNoProfile,
    /// TOF or Q-TOF scan with its profile in MSProfile.bin and its centroids in MSPeak.bin
    /// (MSStorageMode_Mixed); verified on 3T3-L1_LD.d (Q-TOF) and PXD073416 (G6230B TOF).
    TofProfile,
    /// Q-TOF scan whose record holds only a centroid block (no profile was acquired; an
    /// MSProfile.bin may still exist, unreferenced): MHDAC returns the MSPeak.bin centroids and
    /// the file is MSStorageMode_PeakDetectedSpectrum (PXD007772, PXD020215, PXD020434,
    /// PXD032664).
    TofCentroidOnly,
    /// Q-TOF scan whose record holds only a profile block (MSStorageMode_ProfileSpectrum), in a
    /// directory without an MSPeak.bin (MSV000090781).
    TofProfileOnly,
}

/// One MSScan.bin row with the vendor enumerations resolved.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub rec: ScanRecord,
    pub scan_type: MSScanType,
    pub polarity: IonPolarity,
    pub block: BlockKind,
    /// MSScan `ChromScaleFactor` (1 when the layout has none): MHDAC multiplies the scan's TIC and
    /// base peak intensity by it, in spectra and in the TIC chromatogram, but not the precursor
    /// intensity (3T3-L1_LD.d, factors 1.648, 5.363, 2.687).
    pub chrom_scale: f64,
    /// The precursor m/z MHDAC reports (MS/MS rows): MSScan `MzOfInterest`, or for Q-TOF data the
    /// mean over the precursor's group (see [`group_precursors`]).
    pub precursor_mz: f64,
}

/// An SRM transition as MHDAC's `getTransitions()` reports it (MRM only; SIM fails closed).
#[derive(Clone, Debug)]
pub(crate) struct Transition {
    pub q1: f64,
    pub q3: f64,
    pub polarity: IonPolarity,
    pub collision_energy: f64,
    pub start: f64,
    pub end: f64,
    /// Chromatogram (time, intensity) of the transition.
    pub times: Vec<f64>,
    pub intensities: Vec<f32>,
}

/// A device signal (`*.cd`/`*.cg`) that pwiz writes as a chromatogram.
#[derive(Clone, Debug)]
pub(crate) struct Signal {
    /// `deviceName + " " + signalName [+ ": " + signalDescription]`.
    pub id: String,
    /// Chromatogram type and intensity unit (absorption/absorbance for DAD signals).
    pub kind: CVID,
    pub unit: CVID,
    pub times: Vec<f64>,
    pub values: Vec<f32>,
}

/// The DAD spectra of `DADn.sd`/`DADn.sp`.
#[derive(Debug)]
pub(crate) struct DadSpectra {
    pub sp: PathBuf,
    pub records: Vec<DadRecord>,
}

/// pwiz `MassHunterData` for one `.d` directory.
pub(crate) struct MassHunterData {
    ds: Mutex<AgilentDataset>,
    profile_path: Option<PathBuf>,
    profile_compression: i32,
    pub rows: Vec<Row>,
    pub device_type: DeviceType,
    pub device_name: String,
    pub serial_number: String,
    pub ion_modes: Vec<IonizationMode>,
    pub scan_types: u32,
    pub spectra_format: MSStorageMode,
    pub acquisition_time: String,
    /// sample_info.xml "Sample Name", when set.
    pub sample_name: Option<String>,
    pub transitions: Vec<Transition>,
    pub signals: Vec<Signal>,
    pub dad: Option<DadSpectra>,
    /// Ion-mobility frames (Agilent 6560): pwiz then lists drift scans or frames, not `rows`.
    pub ims: Option<ImsData>,
    /// `MassHunterData::getVersion()`.
    pub software_version: String,
}

/// An ion-mobility frame as MIDAC reports it to pwiz.
#[derive(Clone, Debug)]
pub(crate) struct ImsFrame {
    /// Retention time, minutes (`FrameScanTime`).
    pub rt_min: f64,
    /// Frame TIC (`FrameTic`).
    pub tic: f64,
    pub ms_level: i32,
    /// Collision energy, eV (0 for MS1 frames).
    pub collision_energy: f64,
    pub polarity: IonPolarity,
    /// m/z of the frame method's first and last flight-time bins (`MinMsBin`, `MaxMsBin`).
    pub mz_range: (f64, f64),
    /// The frame's non-empty drift scans in drift order: (0-based drift bin, decoder record).
    pub scans: Vec<(i64, usize)>,
    /// Middle of MIDAC's drift-time range, ms: (MaxMsPerFrame - 2) * FrameDtPeriod / 2, from the
    /// frame's own method (ImsSynthCCS.d: 355 to 348 spectra per frame, 29.915 to 29.322 ms).
    pub drift_mid_ms: f64,
}

/// 6560 single-field CCS calibration: pwiz's SpectrumList_IonMobility_Test on ImsSynth_Chrom.d.
const CCS_VERIFIED: Verified = &[(
    "G6560sim",
    "6200 series TOF/6500 series Q-TOF B.06.00 (B6000)",
)];

/// The single-field CCS calibration of a 6560 acquisition (AcqData/OverrideImsCal.xml):
/// drift time = TFix + Beta * CCS * sqrt(m / (m + drift gas mass)) for a singly charged ion of
/// m/z `m`. The equation is the published single-field one; it gives the six CCS values of pwiz's
/// SpectrumList_IonMobility_Test to 1e-5 square angstrom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CcsCalibration {
    gas_mass: f64,
    t_fix: f64,
    beta: f64,
}

impl CcsCalibration {
    /// `None` for anything but the verified layout: file version 1, one single-field calibration
    /// in nitrogen, usable numbers.
    fn parse(xml: &str) -> Option<Self> {
        if tag_text(xml, "FileVersion")? != "1" {
            return None;
        }
        let cal = tag_text(xml, "SingleFieldCcsCalibration")?;
        let gas = cal.split_once("<DriftGas mass=\"")?.1;
        let (mass, rest) = gas.split_once('"')?;
        if !rest.starts_with(">N2</DriftGas>") {
            return None;
        }
        let number = |s: &str| s.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        let c = Self {
            gas_mass: number(mass)?,
            t_fix: number(&tag_text(&cal, "TFix")?)?,
            beta: number(&tag_text(&cal, "Beta")?)?,
        };
        (c.gas_mass > 0.0 && c.beta > 0.0).then_some(c)
    }

    /// Drift time per CCS, less TFix; NaN for the charges and m/z no fixture verifies.
    fn slope(&self, mz: f64, charge: i32) -> f64 {
        if charge != 1 || !(mz.is_finite() && mz > 0.0) {
            return f64::NAN;
        }
        self.beta * (mz / (mz + self.gas_mass)).sqrt()
    }

    pub fn drift_time_to_ccs(&self, drift_time_ms: f64, mz: f64, charge: i32) -> f64 {
        (drift_time_ms - self.t_fix) / self.slope(mz, charge)
    }

    pub fn ccs_to_drift_time(&self, ccs: f64, mz: f64, charge: i32) -> f64 {
        self.t_fix + ccs * self.slope(mz, charge)
    }
}

/// The ion-mobility frames of a 6560 acquisition.
#[derive(Clone, Debug)]
pub(crate) struct ImsData {
    pub frames: Vec<ImsFrame>,
    /// MIDAC's drift time to CCS conversion, where the acquisition has a verified calibration.
    pub ccs: Option<CcsCalibration>,
    /// MIDAC `getDriftBinsPresent()` of the first frame.
    pub drift_bins_per_frame: i64,
}

/// MIDAC's drift bins per frame from a frame method's MaxMsPerFrame: one less, for the
/// frame-summed spectrum (all three pwiz fixtures: 355 - 1). MIDAC holds the count in an int,
/// so a value past i32::MAX is not a 6560 acquisition and fails closed; the bound also keeps
/// frame index * bins + bin (the scanId) inside i64.
pub(crate) fn checked_drift_bins_per_frame(max_ms_per_frame: Option<i64>) -> Result<i64> {
    let n = max_ms_per_frame
        .filter(|&n| n > 1)
        .ok_or_else(|| unsupported("frame method without MaxMsPerFrame"))?;
    if n > i64::from(i32::MAX) {
        return Err(unsupported(format!(
            "MaxMsPerFrame {n} is past what MIDAC holds"
        )));
    }
    Ok(n - 1)
}

impl MassHunterData {
    /// `MassHunterData::create(path)`, with every gate checked up front.
    pub fn open(dir: &Path) -> Result<Self> {
        let acq = find_ci(dir, "AcqData")
            .filter(|p| p.is_dir())
            .ok_or_else(|| unsupported(format!("{} has no AcqData directory", dir.display())))?;
        let scan_path = find_ci(&acq, "MSScan.bin")
            .ok_or_else(|| unsupported("AcqData/MSScan.bin is missing"))?;
        let head = std::fs::read(&scan_path)?;
        let header = scan_file_header(&head)
            .map_err(|e| Error::Malformed(format!("[Reader_Agilent] MSScan.bin: {e}")))?;
        drop(head);

        let ds = AgilentDataset::open(dir)
            .map_err(|e| Error::Malformed(format!("[Reader_Agilent] {e}")))?;
        let (layout, _) = ds.layout();
        let is_ims = layout.ims;
        if !is_ims {
            check_fields(layout, header.layout_version)?;
        }
        let body = std::fs::metadata(&scan_path)?
            .len()
            .saturating_sub(header.first_record as u64);
        if body % layout.record_len(header.block_count as usize) as u64 != 0 {
            return Err(unsupported(
                "MSScan.bin ends inside a scan record: the acquisition is incomplete or its layout is not the one MSScan.xsd describes",
            ));
        }
        if !is_ims && find_ci(&acq, "IMSFrame.bin").is_some() {
            return Err(unsupported(
                "AcqData/IMSFrame.bin next to an MSScan.bin without drift bins is not verified",
            ));
        }
        let scale_field = layout
            .fields
            .iter()
            .position(|f| f.name == "ChromScaleFactor");

        // Devices.xml: the mass spectrometer and the other modules
        let devices_xml = read_text(&acq, "Devices.xml")
            .ok_or_else(|| unsupported("AcqData/Devices.xml is missing"))?;
        let devs = devices(&devices_xml);
        let mut ms_devices = Vec::new();
        for d in &devs {
            let code = d.device_type.unwrap_or(-1);
            if let Some(t) = DeviceType::from_code(code) {
                ms_devices.push((t, d));
            } else if !matches!(code, 14 | 15 | 21 | 22 | 30 | 31 | 35 | 40) {
                // 14 = diode array detector, 15 = variable wavelength detector (VWD), 21 and 22 =
                // autosamplers (HiP-ALS, MicroHiP-ALS), 30, 31 and 35 = pumps (IsoPump, BinPump,
                // LowflowPump), 40 = column compartment: the verified non-MS modules (pwiz
                // fixtures, 3T3-L1_LD.d, PXD007772, PXD020215, PXD032664, PXD073416)
                return Err(unsupported(format!(
                    "Devices.xml device \"{}\" has type code {code}, which is not verified (verified: 4 TOF, 5 triple quadrupole, 6 Q-TOF, 14 DAD, 15 VWD, 21/22 ALS, 30/31/35 pumps, 40 TCC)",
                    d.name
                )));
            }
        }
        let (device_type, ms_device) = match ms_devices.as_slice() {
            [one] => *one,
            [] => return Err(unsupported("Devices.xml names no mass spectrometer")),
            _ => {
                return Err(unsupported(
                    "[createInstrumentConfigurations] Mixed device types not supported.",
                ));
            }
        };
        let ms_model = ms_device.model.clone().unwrap_or_default();
        let writer = read_text(&acq, "Contents.xml")
            .and_then(|c| tag_text(&c, "AcqSoftwareVersion"))
            .unwrap_or_default();
        let gates = ModeGates::of(ms_model.trim(), writer.trim());
        let expected_layout = match device_type {
            DeviceType::TimeOfFlight => 4,
            DeviceType::TandemQuadrupole => 5,
            DeviceType::QuadrupoleTimeOfFlight => 6,
        };
        if is_ims {
            return Self::open_ims(dir, &acq, ds, device_type, &devs, ms_model.trim());
        }
        if header.layout_version != expected_layout || header.block_count < 1 {
            return Err(unsupported(format!(
                "MSScan.bin layout {} with {} spectrum blocks for device type {device_type:?} is not verified",
                header.layout_version, header.block_count
            )));
        }

        let profile_path = find_ci(&acq, "MSProfile.bin")
            .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0));
        let peak_path = find_ci(&acq, "MSPeak.bin");

        if profile_path.is_none() && peak_path.is_none() {
            return Err(unsupported(
                "the directory holds no spectra: AcqData has no MSPeak.bin, and its MSProfile.bin is missing or empty (msconvert fails too)",
            ));
        }

        // MSScan.bin rows
        let mut rows = Vec::with_capacity(ds.records().len());
        let mut ion_modes = Vec::new();
        for r in ds.records() {
            let mut row = classify(
                r,
                device_type,
                profile_path.is_some(),
                peak_path.is_some(),
                &mut ion_modes,
                gates,
            )?;
            if let Some(v) = scale_field.and_then(|k| r.values.get(k).copied()) {
                if !(v.is_finite() && v > 0.0) {
                    return Err(unsupported(format!(
                        "scan {}: ChromScaleFactor {v} is not verified",
                        r.scan_id
                    )));
                }
                row.chrom_scale = v;
            }
            rows.push(row);
        }
        if ion_modes.len() > 1 {
            return Err(unsupported(format!(
                "several ionization modes in one acquisition ({ion_modes:?}) are not verified"
            )));
        }
        if device_type == DeviceType::QuadrupoleTimeOfFlight {
            group_precursors(&mut rows);
        }
        let mut scan_types = 0u32;
        let (mut has_profile, mut has_peak) = (false, false);
        for row in &rows {
            scan_types |= row.scan_type.bit();
            match row.block {
                BlockKind::QuadProfile | BlockKind::TofProfileOnly => has_profile = true,
                BlockKind::QuadPoints | BlockKind::TofCentroidOnly => has_peak = true,
                BlockKind::TofPeaksNoProfile | BlockKind::TofProfile => {
                    has_profile = true;
                    has_peak = true;
                }
            }
        }
        let spectra_format = match (has_profile, has_peak) {
            (true, true) => MSStorageMode::Mixed,
            (true, false) => MSStorageMode::ProfileSpectrum,
            (false, true) => MSStorageMode::PeakDetectedSpectrum,
            (false, false) => MSStorageMode::Unspecified,
        };
        if scan_types & MSScanType::SelectedIon.bit() != 0 {
            return Err(unsupported(
                "SIM scans: the Q1 of MassHunter's SIM transitions is not reproducible from the stored values (unverified)",
            ));
        }

        // Contents.xml AcquiredTime, written as-is with "Z" (pwiz getAcquisitionTime(false))
        let contents = read_text(&acq, "Contents.xml")
            .ok_or_else(|| unsupported("AcqData/Contents.xml is missing"))?;
        let acquired = tag_text(&contents, "AcquiredTime").unwrap_or_default();
        let acquisition_time = start_time_stamp(&acquired)?;

        // sample_info.xml "Sample Name": pwiz writes a Sample (id = the name, empty name attribute,
        // `sample name` cvParam), observed on 3T3-L1_LD.d whose "Sample ID" is blank; a sample
        // with a Sample ID too is unverified
        let mut sample_name = None;
        if let Some(info) = read_text(&acq, "sample_info.xml") {
            let fields = rawbridge_agilent::dataset::sample_fields(&info);
            let field = |name: &str| {
                fields
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.trim().to_string())
                    .filter(|v| !v.is_empty())
            };
            sample_name = field("Sample Name");
            if sample_name.is_some() && field("Sample ID").is_some() {
                return Err(unsupported(
                    "sample_info.xml names a sample and a sample ID: the sampleList pwiz writes for it is unverified",
                ));
            }
        }

        let mut data = MassHunterData {
            profile_compression: ds.header().profile_compression,
            ds: Mutex::new(ds),
            profile_path,
            rows,
            device_type,
            device_name: ms_device.name.clone(),
            serial_number: ms_device.serial.clone().unwrap_or_default(),
            ion_modes,
            scan_types,
            spectra_format,
            acquisition_time,
            sample_name,
            transitions: Vec::new(),
            signals: Vec::new(),
            dad: None,
            ims: None,
            software_version: "8.0".into(),
        };
        data.transitions = data.mrm_transitions()?;
        data.signals = signals(&acq, &devs, gates)?;
        data.dad = dad_spectra(&acq)?;
        Ok(data)
    }

    /// The ion-mobility (6560) view: MIDAC's frames and drift scans, reconstructed from the
    /// decoder's IMSFrame.bin frames and drift-bin records. Verified on the pwiz fixtures
    /// ImsSynthCCS.d, ImsSynthAllIons.d and ImsSynth_Chrom.d (single-gate, unmultiplexed,
    /// uncompressed frames; oracle msconvert 3.0.26121, default and --combineIonMobilitySpectra).
    fn open_ims(
        dir: &Path,
        acq: &Path,
        ds: AgilentDataset,
        device_type: DeviceType,
        devs: &[Device],
        ms_model: &str,
    ) -> Result<Self> {
        if device_type != DeviceType::QuadrupoleTimeOfFlight {
            return Err(unsupported(format!(
                "ion-mobility data from device type {device_type:?} is not verified (verified: Q-TOF)"
            )));
        }
        // MIDAC reports the instrument and software of Contents.xml, and no serial number
        let contents = read_text(acq, "Contents.xml")
            .ok_or_else(|| unsupported("AcqData/Contents.xml is missing"))?;
        let software_version = tag_text(&contents, "AcqSoftwareVersion").unwrap_or_default();
        if !is_verified(IMS_VERIFIED, ms_model, software_version.trim()) {
            return Err(unsupported(format!(
                "ion-mobility data from {ms_model:?} written by {software_version:?} is not verified (verified: {IMS_VERIFIED:?})"
            )));
        }
        let multiplexed = (ms_model, software_version.trim()) == IMS_MULTIPLEXED;
        let (frames, methods) = ds
            .ims_frames()
            .ok_or_else(|| unsupported("ion-mobility index without frames"))?;
        let template =
            ds.records().first().cloned().ok_or_else(|| {
                unsupported("ion-mobility data without drift scans is not verified")
            })?;
        let method_of = |id: i32| methods.iter().find(|m| m.id == id);
        let mut by_frame: BTreeMap<i32, Vec<(i64, usize)>> = BTreeMap::new();
        for (k, r) in ds.records().iter().enumerate() {
            let (Some(f), Some(b)) = (r.frame_id, r.drift_bin) else {
                return Err(unsupported(format!(
                    "scan {}: ion-mobility record without a frame or drift bin",
                    r.scan_id
                )));
            };
            if b < 1 {
                return Err(unsupported(format!(
                    "scan {}: drift bin {b} is not verified",
                    r.scan_id
                )));
            }
            if r.mz_of_interest.is_some_and(|m| m > 0.0) {
                return Err(unsupported(format!(
                    "scan {}: ion-mobility record with an m/z of interest (targeted IM-MS/MS) is not verified",
                    r.scan_id
                )));
            }
            by_frame.entry(f).or_default().push((i64::from(b) - 1, k));
        }
        let first = frames
            .first()
            .ok_or_else(|| unsupported("IMSFrame.bin holds no frame"))?;
        let first_method = method_of(first.method_id)
            .ok_or_else(|| unsupported("the first frame's method is not in IMSFrameMeth.xml"))?;
        // MIDAC's drift bins per frame: MaxMsPerFrame less the frame-summed spectrum (all three
        // fixtures: 355 - 1; the oracle's scanId = frame index * 354 + drift bin)
        let drift_bins_per_frame = checked_drift_bins_per_frame(first_method.max_ms_per_frame)?;
        let drift_period_ms = first_method
            .drift_period_ms
            .ok_or_else(|| unsupported("frame method without FrameDtPeriod"))?;
        // targeted IM-MS/MS: every fixture's isolation m/z is absent or not set
        let isolation = read_text(acq, "IMSFrame.xsd")
            .and_then(|x| frame_layout_from_xsd(&x).ok())
            .and_then(|(fields, _)| fields.iter().position(|f| f.name == "IsolationMz"));
        let mut out = Vec::with_capacity(frames.len());
        let mut seen = std::collections::BTreeSet::new();
        for (i, f) in frames.iter().enumerate() {
            // frames are listed in file order and named 1, 2, ...: the oracle's frame index
            if f.frame_id != i as i32 + 1 || !seen.insert(f.frame_id) {
                return Err(unsupported(format!(
                    "IMSFrame.bin frame {} at position {i}: frames out of order are not verified",
                    f.frame_id
                )));
            }
            if let Some(mz) = isolation
                .and_then(|k| f.values.get(k).copied())
                .filter(|&mz| mz.is_finite() && mz != 0.0)
            {
                return Err(unsupported(format!(
                    "frame {}: isolation m/z {mz} (targeted IM-MS/MS) is not verified",
                    f.frame_id
                )));
            }
            let m = method_of(f.method_id).ok_or_else(|| {
                unsupported(format!(
                    "frame {} uses frame method {}, which IMSFrameMeth.xml does not define",
                    f.frame_id, f.method_id
                ))
            })?;
            checked_drift_bins_per_frame(m.max_ms_per_frame)
                .map_err(|e| unsupported(format!("frame method {}: {e}", m.id)))?;
            let modes = (m.frame_type, m.gate_mode, m.mux_processing, m.trap_mode);
            let gate = if multiplexed { 2 } else { 1 };
            if modes != (Some(1), Some(gate), Some(1), Some(1)) {
                return Err(unsupported(format!(
                    "frame method {}: FrameType/ImsGateMode/ImsMuxProcessing/ImsTrapMode {modes:?} are not verified (verified: sample frames, no demultiplexing, single trap, and single gate or, for {IMS_MULTIPLEXED:?}, multiplexed)",
                    m.id
                )));
            }
            if m.drift_period_ms != Some(drift_period_ms) {
                return Err(unsupported(format!(
                    "frame method {}: a drift-bin width other than the first frame's is not verified",
                    m.id
                )));
            }
            // every IMS fixture is positive
            let polarity = m
                .ion_polarity
                .and_then(IonPolarity::from_code)
                .filter(|&p| p == IonPolarity::Positive)
                .ok_or_else(|| {
                    unsupported(format!(
                        "frame method {}: IonPolarity {:?} is not verified (verified: positive)",
                        m.id, m.ion_polarity
                    ))
                })?;
            let frame_energy = f.frag_energy.unwrap_or(0.0);
            let (ms_level, collision_energy) = match f.frag_class {
                Some(0 | 1) => {
                    if !m.frag_energy_ramp.is_empty()
                        || m.frag_energy.is_some_and(|e| e != 0.0)
                        || frame_energy != 0.0
                    {
                        return Err(unsupported(format!(
                            "frame {}: a collision energy in a low-energy frame is not verified",
                            f.frame_id
                        )));
                    }
                    (1, 0.0)
                }
                // all-ions high-energy frames: MIDAC reports the ramp's last (and largest) energy
                // (ImsSynthAllIons.d: ramp 20, 20, 30 eV over drift bins 0-280, every MS2 scan 30)
                Some(2) => {
                    let last = m.frag_energy_ramp.last().map(|&(_, e)| e);
                    let max = m
                        .frag_energy_ramp
                        .iter()
                        .map(|&(_, e)| e)
                        .fold(f64::NEG_INFINITY, f64::max);
                    match last {
                        Some(e) if e == max && e > 0.0 && frame_energy == 0.0 => (2, e),
                        _ => {
                            return Err(unsupported(format!(
                                "frame {}: high-energy frame energy (ramp {:?}, fixed {:?}, frame {frame_energy}) is not verified (verified: a ramp ending at its largest energy)",
                                f.frame_id, m.frag_energy_ramp, m.frag_energy
                            )));
                        }
                    }
                }
                other => {
                    return Err(unsupported(format!(
                        "frame {}: FragClass {other:?} is not verified",
                        f.frame_id
                    )));
                }
            };
            let (Some(period), Some(lo), Some(hi)) = (m.ms_period_ns, m.min_ms_bin, m.max_ms_bin)
            else {
                return Err(unsupported(format!(
                    "frame method {}: flight-time grid (FrameMsXPeriod, MinMsBin, MaxMsBin) missing",
                    m.id
                )));
            };
            if f.mass_cal_offset.is_some_and(|o| o != 0) && !multiplexed {
                return Err(unsupported(format!(
                    "frame {}: recalibrated ion-mobility data is verified only for {IMS_MULTIPLEXED:?}",
                    f.frame_id
                )));
            }
            let mut probe = template.clone();
            probe.calibration_id = m.mass_cal_id;
            probe.mass_cal_offset = f.mass_cal_offset;
            let cal = ds
                .calibration(&probe)
                .ok_or_else(|| unsupported(format!("frame {}: no mass calibration", f.frame_id)))?;
            let mut scans = by_frame.remove(&f.frame_id).unwrap_or_default();
            scans.sort_unstable();
            if scans.windows(2).any(|w| w[0].0 == w[1].0)
                || scans
                    .last()
                    .is_some_and(|&(b, _)| b >= drift_bins_per_frame)
            {
                return Err(unsupported(format!(
                    "frame {}: drift bins repeated or past {drift_bins_per_frame} are not verified",
                    f.frame_id
                )));
            }
            out.push(ImsFrame {
                rt_min: f.scan_time_min,
                tic: f.tic_stored,
                drift_mid_ms: (m.max_ms_per_frame.unwrap_or(2) - 2) as f64 * drift_period_ms / 2.0,
                ms_level,
                collision_energy,
                polarity,
                mz_range: (cal.mz(lo as f64 * period), cal.mz(hi as f64 * period)),
                scans,
            });
        }
        if let Some((f, _)) = by_frame.into_iter().next() {
            return Err(unsupported(format!(
                "drift scans of frame {f}, which IMSFrame.bin does not hold"
            )));
        }

        let acquired = tag_text(&contents, "AcquiredTime").unwrap_or_default();
        let acquisition_time = start_time_stamp(&acquired)?;
        let device_name = tag_text(&contents, "InstrumentName").unwrap_or_default();
        let mut sample_name = None;
        if let Some(info) = read_text(acq, "sample_info.xml") {
            let fields = rawbridge_agilent::dataset::sample_fields(&info);
            let field = |name: &str| {
                fields
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.trim().to_string())
                    .filter(|v| !v.is_empty())
            };
            sample_name = field("Sample Name");
            if sample_name.is_some() && field("Sample ID").is_some() {
                return Err(unsupported(
                    "sample_info.xml names a sample and a sample ID: the sampleList pwiz writes for it is unverified",
                ));
            }
        }
        let mut signals = signals(acq, devs, ModeGates::default())?;
        if multiplexed {
            signals.retain(|s| s.kind == MS_absorption_chromatogram);
        }
        if !signals.is_empty() || dad_spectra(acq)?.is_some() {
            return Err(unsupported(
                "device signals or DAD spectra next to ion-mobility data are not verified",
            ));
        }
        let _ = dir;
        let profile_path = find_ci(acq, "MSProfile.bin");
        Ok(MassHunterData {
            profile_compression: ds.header().profile_compression,
            ds: Mutex::new(ds),
            profile_path,
            rows: Vec::new(),
            device_type,
            device_name,
            serial_number: String::new(),
            // MIDAC reports no ionization mode: the configuration has no componentList
            ion_modes: Vec::new(),
            scan_types: MSScanType::Scan.bit(),
            spectra_format: MSStorageMode::ProfileSpectrum,
            acquisition_time,
            sample_name,
            transitions: Vec::new(),
            signals: Vec::new(),
            dad: None,
            ims: Some(ImsData {
                frames: out,
                ccs: is_verified(CCS_VERIFIED, ms_model, software_version.trim())
                    .then(|| read_text(acq, "OverrideImsCal.xml"))
                    .flatten()
                    .and_then(|xml| CcsCalibration::parse(&xml)),
                drift_bins_per_frame,
            }),
            software_version,
        })
    }

    /// A drift scan as MIDAC's `getXArray`/`getYArray` give it, reconstructed from the stored bins:
    /// the grid's first bin at zero intensity (unless the first stored bin is bin 0 or 1), then every
    /// stored bin (stored zeros included), a
    /// zero bin before and after each run of non-zero bins where at least two bins are missing,
    /// and nothing after the last stored bin. Also the m/z of the bin after the last stored one
    /// (MIDAC's combined frame data closes each drift scan there) and the drift time.
    /// MTBLS427 (G6560A): a one-bin gap between two non-zero bins gets no zero, a stored zero is
    /// kept, a lone bin gets zeros on both sides; ImsSynth*.d agree.
    #[allow(clippy::type_complexity)]
    pub fn ims_scan(
        &self,
        record: usize,
    ) -> rawbridge_msdata::model::Result<(Vec<f64>, Vec<f32>, f64, f64)> {
        let ds = self.ds.lock().expect("dataset lock");
        let r = ds.records()[record].clone();
        let err = |m: String| runtime(format!("[Reader_Agilent] scan {}: {m}", r.scan_id));
        let (p, cal) = ds
            .ims_profile(record)
            .map_err(|e| err(e.to_string()))?
            .ok_or_else(|| err("no profile block".into()))?;
        let dt = r.drift_time_ms.ok_or_else(|| err("no drift time".into()))?;
        let bins = &p.bins;
        // a scan whose first stored bin is 0 or 1 has no grid-bin zero before it (MTBLS427 scans
        // 716 and 497); from bin 2 on, the grid's first bin and a zero before the run lead
        // (MTBLS427 scan 1579 from bin 2; both fixtures)
        let first = bins.first().map(|&(b, v)| (b, v));
        let lead = match first {
            Some((0 | 1, v)) if v != 0 => false,
            Some((b, v)) if b >= 2 && v != 0 => true,
            _ => {
                return Err(err(format!(
                    "a drift scan whose first stored bin is {first:?} is not verified (verified: a non-zero bin)"
                )));
            }
        };
        if bins.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err(err("stored bins out of order".into()));
        }
        let mut pts: Vec<(u32, i64)> = if lead { vec![(0, 0)] } else { Vec::new() };
        for (k, &(b, v)) in bins.iter().enumerate() {
            if v == 0 {
                pts.push((b, 0));
                continue;
            }
            let prev = k.checked_sub(1).map(|j| bins[j].0);
            if (k > 0 || lead) && prev.is_none_or(|pb| pb + 2 < b) {
                pts.push((b - 1, 0));
            }
            pts.push((b, v));
            if bins.get(k + 1).is_some_and(|&(nb, _)| b + 2 < nb) {
                pts.push((b + 1, 0));
            }
        }
        let mz = |bin: u32| cal.profile_mz(p.step_x.mul_add(f64::from(bin), p.first_x));
        let last = bins.last().expect("checked above").0;
        Ok((
            pts.iter().map(|&(b, _)| mz(b)).collect(),
            pts.iter().map(|&(_, v)| v as f32).collect(),
            mz(last + 1),
            dt,
        ))
    }

    /// The MRM transitions: the MRM rows grouped by time segment, scan method, Q1, collision
    /// energy and polarity; every product (point index) of a group gives one transition per
    /// distinct stored m/z, all with the group's whole chromatogram.
    fn mrm_transitions(&self) -> Result<Vec<Transition>> {
        type Key = (i32, i32, u64, u64, bool);
        let mut groups: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
        for (i, row) in self.rows.iter().enumerate() {
            if row.scan_type != MSScanType::MultipleReaction {
                continue;
            }
            let r = &row.rec;
            let key = (
                r.time_segment_id.unwrap_or(0),
                r.scan_method_id.unwrap_or(0),
                r.mz_of_interest.unwrap_or(0.0).to_bits(),
                r.collision_energy.unwrap_or(0.0).abs().to_bits(),
                row.polarity == IonPolarity::Negative,
            );
            groups.entry(key).or_default().push(i);
        }
        let mut out: Vec<Transition> = Vec::new();
        for rows in groups.values() {
            let first = &self.rows[rows[0]];
            let mut points = Vec::with_capacity(rows.len());
            for &i in rows {
                let (x, y) = self.peaks(i).map_err(|e| unsupported(e.to_string()))?;
                points.push((self.rows[i].rec.scan_time_min, x, y));
            }
            let n = points[0].1.len();
            if n == 0 || points.iter().any(|p| p.1.len() != n) {
                return Err(unsupported(format!(
                    "MRM scan method {:?} has scans with different (or no) product counts; unverified",
                    first.rec.scan_method_id
                )));
            }
            let start = points.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
            let end = points.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
            for k in 0..n {
                let mut variants: Vec<f64> = points.iter().map(|p| p.1[k]).collect();
                variants.sort_by(f64::total_cmp);
                variants.dedup();
                for mz in variants {
                    out.push(Transition {
                        q1: first.rec.mz_of_interest.unwrap_or(0.0),
                        q3: mz - MRM_Q3_OFFSET,
                        polarity: first.polarity,
                        collision_energy: first.rec.collision_energy.unwrap_or(0.0).abs(),
                        start,
                        end,
                        times: points.iter().map(|p| p.0).collect(),
                        intensities: points.iter().map(|p| p.2[k]).collect(),
                    });
                }
            }
        }
        // std::set<Transition> order: Q1, then Q3 (observed); ties and mixed polarities are unverified
        out.sort_by(|a, b| a.q1.total_cmp(&b.q1).then(a.q3.total_cmp(&b.q3)));
        for w in out.windows(2) {
            if w[0].q1 == w[1].q1 && w[0].q3 == w[1].q3 {
                return Err(unsupported(format!(
                    "two MRM transitions Q1={} Q3={} in different scan methods or time segments: their order and merging are unverified",
                    w[0].q1, w[0].q3
                )));
            }
        }
        if out.windows(2).any(|w| w[0].polarity != w[1].polarity) {
            return Err(unsupported(
                "MRM transitions of both polarities: their order is unverified",
            ));
        }
        Ok(out)
    }

    /// The stored point list (or time-of-flight centroids) of row `i`, in m/z order.
    pub fn peaks(&self, i: usize) -> rawbridge_msdata::model::Result<(Vec<f64>, Vec<f32>)> {
        let mut ds = self.ds.lock().expect("dataset lock");
        let sp = ds
            .read_spectrum_view(0, i as u64, SpectrumView::Centroid)
            .map_err(|e| runtime(format!("[Reader_Agilent] {e}")))?;
        if !sp.centroided {
            return Err(runtime(format!(
                "[Reader_Agilent] scan {}: the decoder returned a profile where centroids were expected",
                self.rows[i].rec.scan_id
            )));
        }
        Ok((sp.mz, sp.intensity))
    }

    /// The whole Q-TOF profile of row `i` as MHDAC's `getProfileSpectrumByRow` returns it: every
    /// flight-time bin of the MSProfile.bin block calibrated to m/z, zeros included, plus one more
    /// zero-intensity bin past the last stored one. On 3T3-L1_LD.d the oracle's scan window is
    /// m/z(bin 0) to m/z(bin n) for n stored bins (equal to the block's MaxX), and a scan whose last
    /// stored bin is non-zero ends with that extra zero point. The m/z values are computed on
    /// demand ([`XAxis::Grid`]): the callers drop most of the zero bins (92% of the bins of
    /// MTBLS8088 P_UV2_2_allions.d), and the calibration is the largest cost of reading a scan.
    pub fn tof_profile(&self, i: usize) -> rawbridge_msdata::model::Result<(XAxis, Vec<f32>)> {
        let r = &self.rows[i].rec;
        let blk = r
            .blocks
            .iter()
            .find(|b| b.format_id == FORMAT_PROFILE)
            .ok_or_else(|| runtime("[Reader_Agilent] TOF profile block missing"))?;
        let path = self
            .profile_path
            .as_ref()
            .ok_or_else(|| runtime("[Reader_Agilent] MSProfile.bin is missing"))?;
        let n = usize::try_from(blk.point_count)
            .ok()
            .filter(|&n| n > 0 && n <= 1 << 26)
            .ok_or_else(|| {
                runtime(format!(
                    "[Reader_Agilent] scan {}: bad profile size",
                    r.scan_id
                ))
            })?;
        let bytes = read_block(path, blk.offset, blk.byte_count)?;
        let prof = decode_file_profile(
            &bytes,
            n,
            blk.uncompressed_byte_count,
            self.profile_compression,
        )
        .map_err(|e| runtime(format!("[Reader_Agilent] scan {}: {e}", r.scan_id)))?;
        let cal = self
            .ds
            .lock()
            .expect("dataset lock")
            .calibration(r)
            .ok_or_else(|| {
                runtime(format!(
                    "[Reader_Agilent] scan {}: no mass calibration for the profile",
                    r.scan_id
                ))
            })?;
        // one zero bin past the last stored one only when the last stored bin is non-zero, so the
        // scan window ends at the last stored bin otherwise (TOF PXD073416: 201 of 297 scans end
        // non-zero and reach m/z(bin n), 96 end at m/z(bin n-1); Q-TOF 3T3-L1_LD.d, MTBLS1334,
        // MTBLS8088)
        let extra = prof.counts.last().is_some_and(|&c| c != 0);
        let x = XAxis::Grid {
            calibration: cal,
            first: prof.first_x,
            step: prof.step_x,
            len: n + usize::from(extra),
            last: std::cell::Cell::new(None),
        };
        let mut y: Vec<f32> = prof.counts.iter().map(|&c| c as f32).collect();
        if extra {
            y.push(0.0);
        }
        Ok((x, y))
    }

    /// The MSPeak.bin centroids of a Q-TOF row (`getPeakSpectrumByRow`); empty when the record's
    /// centroid block holds no points.
    pub fn tof_centroids(&self, i: usize) -> rawbridge_msdata::model::Result<(Vec<f64>, Vec<f32>)> {
        let empty = self.rows[i]
            .rec
            .blocks
            .iter()
            .find(|b| b.format_id == FORMAT_PEAK)
            .is_some_and(|b| b.point_count == 0);
        if empty {
            return Ok((Vec::new(), Vec::new()));
        }
        self.peaks(i)
    }

    /// The whole quadrupole profile of row `i` (every bin, zeros included).
    pub fn quad_profile(&self, i: usize) -> rawbridge_msdata::model::Result<(Vec<f64>, Vec<f32>)> {
        let row = &self.rows[i];
        let r = &row.rec;
        let blk = r
            .blocks
            .iter()
            .find(|b| b.format_id == FORMAT_PEAK)
            .ok_or_else(|| runtime("[Reader_Agilent] quadrupole profile block missing"))?;
        let path = self
            .profile_path
            .as_ref()
            .ok_or_else(|| runtime("[Reader_Agilent] MSProfile.bin is missing"))?;
        let n = usize::try_from(blk.point_count)
            .map_err(|_| runtime("[Reader_Agilent] negative point count"))?;
        let bytes = read_block(path, blk.offset, blk.byte_count)?;
        let (first, block_step, counts) = decode_quad_profile(&bytes, n)
            .map_err(|e| runtime(format!("[Reader_Agilent] scan {}: {e}", r.scan_id)))?;
        // The block's own step is stored with a reduced mantissa; the record's SamplingPeriod holds
        // the step as set (openreadout-agilent-ms quad_profile).
        let step = r
            .sampling_period
            .filter(|p| p.is_finite() && *p > 0.0 && (p - block_step).abs() < 1e-3 * block_step)
            .map_or(block_step, |p| {
                format!("{}", p as f32).parse::<f64>().unwrap_or(p)
            });
        // MHDAC returns these m/z values as the f32 grid point converted through 7 significant
        // decimal digits (150.1, not 150.10000610351562), observed on every quadrupole profile of the
        // fixtures, all sampled at 0.1; other sampling steps are unverified
        if step != 0.1 {
            return Err(runtime(format!(
                "[Reader_Agilent] scan {}: quadrupole profile sampled every {step} m/z is not verified (verified: 0.1)",
                r.scan_id
            )));
        }
        let x = (0..n)
            .map(|k| decimal7(step.mul_add(k as f64, first) as f32))
            .collect();
        let y = counts.iter().map(|&c| c as f32).collect();
        Ok((x, y))
    }

    /// `getNonMsSpectrum(row)`: (retention time in minutes, wavelengths, values).
    pub fn non_ms_spectrum(
        &self,
        row: usize,
    ) -> rawbridge_msdata::model::Result<(f64, Vec<f64>, Vec<f32>)> {
        let d = self
            .dad
            .as_ref()
            .ok_or_else(|| runtime("[Reader_Agilent] no DAD spectra"))?;
        let r = d
            .records
            .get(row)
            .ok_or_else(|| runtime(format!("[Reader_Agilent] DAD spectrum {row} out of range")))?;
        let bytes = read_block(&d.sp, i64::from(r.offset), i64::from(r.byte_len))?;
        let values = dad_values(&bytes, r.points)
            .ok_or_else(|| runtime(format!("[Reader_Agilent] DAD spectrum {row} is cut off")))?;
        let wavelengths = (0..r.points)
            .map(|k| r.first_nm + r.step_nm * f64::from(k))
            .collect();
        Ok((
            r.time_min,
            wavelengths,
            values.iter().map(|&v| v as f32).collect(),
        ))
    }

    pub fn non_ms_scan_count(&self) -> usize {
        self.dad.as_ref().map_or(0, |d| d.records.len())
    }
}

/// The m/z values of a spectrum.
pub enum XAxis {
    Values(Vec<f64>),
    /// The flight-time bins `first + step * k` for `k` in `0..len`, calibrated when asked for.
    Grid {
        calibration: rawbridge_agilent::layout::Calibration,
        first: f64,
        step: f64,
        len: usize,
        /// see [`rawbridge_agilent::layout::Calibration::profile_mz_after`]
        last: std::cell::Cell<Option<(f64, f64)>>,
    },
}

impl XAxis {
    pub fn len(&self) -> usize {
        match self {
            XAxis::Values(x) => x.len(),
            XAxis::Grid { len, .. } => *len,
        }
    }

    /// The m/z of point `k`, which must be below [`XAxis::len`].
    pub fn at(&self, k: usize) -> f64 {
        match self {
            XAxis::Values(x) => x[k],
            XAxis::Grid {
                calibration,
                first,
                step,
                last,
                ..
            } => {
                let mut l = last.get();
                let mz = calibration.profile_mz_after(first + step * k as f64, &mut l);
                last.set(l);
                mz
            }
        }
    }

    /// The first and last m/z, `None` without points.
    pub fn ends(&self) -> Option<(f64, f64)> {
        let last = self.len().checked_sub(1)?;
        Some((self.at(0), self.at(last)))
    }

    pub fn to_vec(&self) -> Vec<f64> {
        (0..self.len()).map(|k| self.at(k)).collect()
    }
}

/// An f32 converted to f64 through its 7-significant-digit decimal form (150.1f32 -> 150.1).
fn decimal7(v: f32) -> f64 {
    format!("{:.6e}", f64::from(v))
        .parse()
        .unwrap_or(f64::from(v))
}

fn read_block(path: &Path, offset: i64, len: i64) -> rawbridge_msdata::model::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let (Ok(off), Ok(n)) = (u64::try_from(offset), usize::try_from(len)) else {
        return Err(runtime("[Reader_Agilent] negative block offset or length"));
    };
    let mut f = std::fs::File::open(path)
        .map_err(|e| runtime(format!("[Reader_Agilent] {}: {e}", path.display())))?;
    // `ByteCount` comes from the file: check it against what the file holds before allocating
    let size = f
        .metadata()
        .map_err(|e| runtime(format!("[Reader_Agilent] {}: {e}", path.display())))?
        .len();
    if off.checked_add(n as u64).is_none_or(|end| end > size) {
        return Err(runtime(format!(
            "[Reader_Agilent] {}: block of {n} bytes at offset {off} runs past the end of the file ({size} bytes)",
            path.display()
        )));
    }
    f.seek(SeekFrom::Start(off))
        .map_err(|e| runtime(format!("[Reader_Agilent] {}: {e}", path.display())))?;
    let mut buf = vec![0u8; n];
    f.read_exact(&mut buf)
        .map_err(|e| runtime(format!("[Reader_Agilent] {}: {e}", path.display())))?;
    Ok(buf)
}

/// The record fields each MSScan.bin layout has in every verified file (the layouts of the oracle
/// fixtures and PXD020434, PXD020215, PXD032664, PXD031927). They set the intensities, m/z,
/// precursors or grouping of the scans, so a record without one is refused, not read as 0.
fn check_fields(layout: &ScanLayout, layout_version: i32) -> Result<()> {
    let always = [
        "ScanType",
        "TIC",
        "BasePeakMZ",
        "BasePeakValue",
        "CollisionEnergy",
        "TimeSegmentID",
        "ScanMethodID",
    ];
    let more: &[&str] = match layout_version {
        4 => &["CalibrationID", "MassCalOffset"],
        6 => &[
            "CalibrationID",
            "MassCalOffset",
            "ChromScaleFactor",
            "ChargeState",
            "DataDependentScanParamType.DDScanID",
        ],
        _ => &[],
    };
    match always
        .iter()
        .chain(more)
        .find(|n| layout.field(n).is_none())
    {
        None => Ok(()),
        Some(n) => Err(unsupported(format!(
            "MSScan.xsd: layout {layout_version} without a {n} field is not verified"
        ))),
    }
}

/// Resolve one MSScan.bin record, failing closed on anything outside the verified conditions.
fn classify(
    r: &ScanRecord,
    device_type: DeviceType,
    has_profile_file: bool,
    has_peak_file: bool,
    ion_modes: &mut Vec<IonizationMode>,
    gates: ModeGates,
) -> Result<Row> {
    let id = r.scan_id;
    let scan_type = MSScanType::from_code(r.scan_type).ok_or_else(|| {
        unsupported(format!(
            "scan {id}: MSScan ScanType {} is not verified (verified: 1 scan, 256 MRM, 512 product ion, 2048 neutral loss)",
            r.scan_type
        ))
    })?;
    let polarity = r
        .ion_polarity
        .and_then(IonPolarity::from_code)
        .ok_or_else(|| {
            unsupported(format!(
                "[translateAsPolarityType] scan {id}: IonPolarity {:?} is not verified",
                r.ion_polarity
            ))
        })?;
    let mode = r
        .ion_mode
        .and_then(IonizationMode::from_code)
        .ok_or_else(|| {
            unsupported(format!(
                "scan {id}: IonMode {:?} is not verified (verified: 1 multimode, 32 APCI, 64 ESI, 512 nanoESI)",
                r.ion_mode
            ))
        })?;
    if !ion_modes.contains(&mode) {
        ion_modes.push(mode);
    }
    let expected_level = match scan_type {
        MSScanType::Scan | MSScanType::SelectedIon => 1,
        _ => 2,
    };
    if r.ms_level != expected_level {
        return Err(unsupported(format!(
            "scan {id}: MS level {} with ScanType {} is not verified",
            r.ms_level, r.scan_type
        )));
    }
    if device_type == DeviceType::TimeOfFlight && scan_type != MSScanType::Scan {
        return Err(unsupported(format!(
            "scan {id}: TOF ScanType {} is not verified",
            r.scan_type
        )));
    }
    let ce = r.collision_energy.unwrap_or(0.0);
    // Q-TOF All Ions: MS1 scans at a positive collision energy (MTBLS8088 P_UV2_2_allions.d:
    // G6546A, positive; see ALL_IONS_VERIFIED)
    let all_ions = device_type == DeviceType::QuadrupoleTimeOfFlight
        && scan_type == MSScanType::Scan
        && ce > 0.0
        && gates.all_ions
        && polarity == IonPolarity::Positive;
    if expected_level == 1 && ce != 0.0 && !all_ions {
        return Err(unsupported(format!(
            "scan {id}: MS1 scan with collision energy {ce} (all-ions MS2) is not verified"
        )));
    }
    if ce < 0.0 && polarity == IonPolarity::Positive {
        return Err(unsupported(format!(
            "scan {id}: negative collision energy in a positive scan is not verified"
        )));
    }
    if expected_level == 2 && r.mz_of_interest.is_none_or(|m| m <= 0.0) {
        return Err(unsupported(format!(
            "scan {id}: MS/MS scan without an m/z of interest is not verified"
        )));
    }
    if device_type == DeviceType::QuadrupoleTimeOfFlight
        && !matches!(scan_type, MSScanType::Scan | MSScanType::ProductIon)
    {
        return Err(unsupported(format!(
            "scan {id}: Q-TOF ScanType {} is not verified",
            r.scan_type
        )));
    }
    // data-dependent Q-TOF MS/MS scans name their survey scan and the precursor charge (pwiz writes
    // the precursor spectrumRef and charge state; 3T3-L1_LD.d); elsewhere these fields are unverified
    // survey scans name themselves (3T3-L1_LD.d); so do Targeted MS/MS scans, which pwiz writes
    // without a precursor spectrumRef (MTBLS1334, G6545B); elsewhere an MS/MS scan naming itself
    // is unverified
    if scan_type == MSScanType::ProductIon
        && r.parent_scan_id == Some(id)
        && !(device_type == DeviceType::QuadrupoleTimeOfFlight
            && gates.targeted_msms
            && polarity == IonPolarity::Negative)
    {
        return Err(unsupported(format!(
            "scan {id}: its survey scan (DDScanID) is the scan itself"
        )));
    }
    let dd_ok = device_type == DeviceType::QuadrupoleTimeOfFlight
        && scan_type == MSScanType::ProductIon
        && r.parent_scan_id.is_some_and(|p| p > 0)
        && r.charge_state.is_some_and(|z| z >= 0);
    if !dd_ok
        && (r.parent_scan_id.is_some_and(|p| p > 0 && p != id)
            || r.charge_state.is_some_and(|z| z > 0))
    {
        return Err(unsupported(format!(
            "scan {id}: parent scan or precursor charge fields are not verified"
        )));
    }
    if r.frame_id.is_some() || r.drift_bin.is_some() {
        return Err(unsupported("ion-mobility scans are not supported"));
    }
    let block = match device_type {
        DeviceType::TandemQuadrupole => {
            let [b] = r.blocks.as_slice() else {
                return Err(unsupported(format!(
                    "scan {id}: {} spectrum blocks in a triple-quadrupole record are not verified",
                    r.blocks.len()
                )));
            };
            let n = b.point_count;
            if n <= 0 {
                return Err(unsupported(format!(
                    "scan {id}: empty spectrum is not verified"
                )));
            }
            if b.format_id == FORMAT_PEAK
                && has_profile_file
                && n.checked_mul(4).and_then(|v| v.checked_add(8)) == Some(b.byte_count)
            {
                BlockKind::QuadProfile
            } else if (b.format_id == FORMAT_QUAD_PEAK && b.byte_count == 8 * n
                || b.format_id == FORMAT_PROFILE && b.byte_count == 8 * n)
                && has_peak_file
            {
                BlockKind::QuadPoints
            } else {
                return Err(unsupported(format!(
                    "scan {id}: spectrum format {} with {} bytes for {n} points is not verified",
                    b.format_id, b.byte_count
                )));
            }
        }
        DeviceType::TimeOfFlight | DeviceType::QuadrupoleTimeOfFlight => {
            let profile = r.blocks.iter().find(|b| b.format_id == FORMAT_PROFILE);
            let peak = r.blocks.iter().find(|b| b.format_id == FORMAT_PEAK);
            match (profile, peak) {
                // a scan may hold no centroids next to its profile (MHDAC then returns an empty
                // peak spectrum; 3T3-L1_LD.d, and 57 of 297 TOF scans of PXD073416)
                (Some(p), Some(c)) if p.point_count > 0 && c.point_count >= 0 && has_peak_file => {
                    if has_profile_file {
                        BlockKind::TofProfile
                    } else if c.point_count == 0 {
                        return Err(unsupported(format!(
                            "scan {id}: empty centroid block without an MSProfile.bin is not verified"
                        )));
                    } else if device_type == DeviceType::TimeOfFlight {
                        BlockKind::TofPeaksNoProfile
                    } else {
                        return Err(unsupported(
                            "Q-TOF data without its MSProfile.bin is not verified",
                        ));
                    }
                }
                // Q-TOF DDA acquired as centroids only: the record names no profile block
                (None, Some(c))
                    if device_type == DeviceType::QuadrupoleTimeOfFlight
                        && r.blocks.len() == 1
                        && c.point_count > 0
                        && has_peak_file =>
                {
                    BlockKind::TofCentroidOnly
                }
                // Q-TOF MS1 and MS/MS acquired as profiles only
                (Some(p), None)
                    if device_type == DeviceType::QuadrupoleTimeOfFlight
                        && gates.profile_only
                        && polarity == IonPolarity::Positive
                        && r.blocks.len() == 1
                        && p.point_count > 0
                        && has_profile_file
                        && !has_peak_file =>
                {
                    BlockKind::TofProfileOnly
                }
                _ => {
                    return Err(unsupported(format!(
                        "scan {id}: TOF record without both a profile and a centroid block is not verified (verified: profile + centroids, Q-TOF centroids only, and G6520B profiles only)"
                    )));
                }
            }
        }
    };
    Ok(Row {
        rec: r.clone(),
        scan_type,
        polarity,
        block,
        chrom_scale: 1.0,
        precursor_mz: r.mz_of_interest.unwrap_or(0.0),
    })
}

/// Relative m/z gap below which MHDAC chains two Q-TOF MS/MS precursors into one group.
const PRECURSOR_GROUP_PPM: f64 = 10.0;

/// MHDAC's precursor m/z of Q-TOF MS/MS scans. All MS/MS `MzOfInterest` values of the file, in
/// ascending order, are split wherever a value lies 10 ppm or more above the previous one (relative
/// to that one); every scan reports the mean of its run, whatever its survey scan, time or charge
/// state. Verified on every MS/MS scan of 3T3-L1_LD.d (354, oracle slices), PXD007772 (578),
/// PXD020215 (699), PXD020434 (1296) and PXD032664 (105), and with chosen precursors written into
/// PXD007772: 280 pairs within three last bits of the limit, and chains of up to 5 members in any
/// scan order (scripts/agilent_precursor_groups.py).
fn group_precursors(rows: &mut [Row]) {
    let mut ms2: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].scan_type == MSScanType::ProductIon)
        .collect();
    let mz = |rows: &[Row], i: usize| rows[i].rec.mz_of_interest.unwrap_or(0.0);
    ms2.sort_by(|&a, &b| mz(rows, a).total_cmp(&mz(rows, b)).then(a.cmp(&b)));
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for &i in &ms2 {
        match runs.last_mut() {
            Some(run) if same_precursor_group(mz(rows, run[run.len() - 1]), mz(rows, i)) => {
                run.push(i);
            }
            _ => runs.push(vec![i]),
        }
    }
    for mut run in runs {
        // summed in row order
        run.sort_unstable();
        let mean = run.iter().map(|&j| mz(rows, j)).sum::<f64>() / run.len() as f64;
        for j in run {
            rows[j].precursor_mz = mean;
        }
    }
}

/// Whether MHDAC puts two neighbouring precursor m/z, `lower` first, into one group.
fn same_precursor_group(lower: f64, upper: f64) -> bool {
    (upper - lower) / lower * 1e6 < PRECURSOR_GROUP_PPM
}

/// `encode_xml_datetime(getAcquisitionTime(false))`: Contents.xml `AcquiredTime` written with "Z".
/// Only the zone-less `YYYY-MM-DDTHH:MM:SS` form is verified.
fn start_time_stamp(acquired: &str) -> Result<String> {
    let b = acquired.as_bytes();
    let digits = |r: std::ops::Range<usize>| r.into_iter().all(|i| b[i].is_ascii_digit());
    if b.len() == 19
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && b[10] == b'T'
        && digits(11..13)
        && b[13] == b':'
        && digits(14..16)
        && b[16] == b':'
        && digits(17..19)
    {
        return Ok(format!("{acquired}Z"));
    }
    // already UTC: written as is (PXD007772, PXD020215, PXD020434: "2015-09-16T21:06:54Z")
    if b.len() == 20 && b[19] == b'Z' && start_time_stamp(&acquired[..19]).is_ok() {
        return Ok(acquired.to_string());
    }
    if let Some(utc) = zoned_to_utc(acquired) {
        return Ok(utc);
    }
    Err(unsupported(format!(
        "Contents.xml AcquiredTime {acquired:?} is not in a verified form (YYYY-MM-DDTHH:MM:SS, that with a Z, or that with a fraction and a +HH:MM/-HH:MM offset)"
    )))
}

/// `YYYY-MM-DDTHH:MM:SS[.fraction]±HH:MM` converted to UTC with the fraction dropped:
/// 3T3-L1_LD.d stores 2024-06-26T20:31:03.5335585+09:00 and pwiz writes 2024-06-26T11:31:03Z.
fn zoned_to_utc(t: &str) -> Option<String> {
    let b = t.as_bytes();
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let s = t.get(r)?;
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())?
    };
    if b.len() < 25
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let mut at = 19;
    if b[at] == b'.' {
        at += 1;
        let start = at;
        while at < b.len() && b[at].is_ascii_digit() {
            at += 1;
        }
        if at == start {
            return None;
        }
    }
    if b.len() != at + 6 || !matches!(b[at], b'+' | b'-') || b[at + 3] != b':' {
        return None;
    }
    let sign = if b[at] == b'+' { 1 } else { -1 };
    let (oh, om) = (num(at + 1..at + 3)?, num(at + 4..at + 6)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
        || oh > 14
        || om > 59
    {
        return None;
    }
    let local = days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second;
    let utc = local - sign * (oh * 3600 + om * 60);
    let (days, secs) = (utc.div_euclid(86400), utc.rem_euclid(86400));
    let (y, m, d) = civil_from_days(days);
    Some(format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    ))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse of [`days_from_civil`].
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if m <= 2 {
            yoe + era * 400 + 1
        } else {
            yoe + era * 400
        },
        m,
        d,
    )
}

/// The position in Devices.xml of the device a `<Name><n>.cd` file belongs to: the n-th device of
/// that name (the `.cd` header's own device word is not the DeviceID; DAD1.cd holds 4 where the
/// DAD is device 3 in the pwiz TOF fixture).
fn device_position(devs: &[Device], stem: &str) -> Option<usize> {
    let digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (name, ordinal) = stem.split_at(stem.len() - digits);
    let n: usize = ordinal.parse().ok()?;
    devs.iter()
        .enumerate()
        .filter(|(_, d)| d.name.eq_ignore_ascii_case(name))
        .nth(n.checked_sub(1)?)
        .map(|(i, _)| i)
}

/// The device signals pwiz writes as chromatograms (`getSignals` + `translateAsChromatogramType`),
/// in Devices.xml order of their devices and file order within a device (PXD020215: IsoPump
/// before BinPump; PXD073416: VWD, then BinPump 1 and 2).
fn signals(acq: &Path, devs: &[Device], gates: ModeGates) -> Result<Vec<Signal>> {
    let mut cds: Vec<PathBuf> = std::fs::read_dir(acq)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cd")))
        .collect();
    cds.sort();
    let mut out: Vec<(usize, Signal)> = Vec::new();
    let mut pump: Vec<(usize, Signal)> = Vec::new();
    let mut detector_devices = Vec::new();
    for cd in cds {
        let stem = cd
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let position = device_position(devs, &stem);
        let module: String = stem
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect::<String>()
            .to_ascii_uppercase();
        let cg = find_ci(acq, &format!("{stem}.cg"))
            .ok_or_else(|| unsupported(format!("{stem}.cd has no {stem}.cg")))?;
        let dir = signal_directory(&std::fs::read(&cd)?)
            .map_err(|e| unsupported(format!("{stem}.cd: {e}")))?;
        match module.as_str() {
            // ThermostattedColumnCompartment and the MicroHiP-ALS autosampler temperature:
            // CVID_Unknown, not written (TOF fixture; 3T3-L1_LD.d)
            // and the HiP-ALS autosampler temperature (PXD020215, PXD073416)
            "TCC" | "MICROHIP" | "HIP" => continue,
            "DAD" | "VWD" => {}
            "LOWFLOWPUMP" | "BINPUMP" | "ISOPUMP" => {
                let Some(position) = position else {
                    return Err(unsupported(format!(
                        "{stem}.cd names no device of Devices.xml: its chromatogram order is unverified"
                    )));
                };
                let cg_bytes = std::fs::read(&cg)?;
                for def in &dir.signals {
                    if let Some(s) = pump_signal(&stem, def, &cg_bytes)? {
                        pump.push((position, s));
                    }
                }
                continue;
            }
            _ => {
                return Err(unsupported(format!(
                    "device signals of {stem}.cd are not verified (verified: DAD and VWD detector signals, LowflowPump, BinPump and IsoPump pressure and flow, TCC, HiP-ALS and MicroHiP-ALS readings)"
                )));
            }
        }
        let cg_bytes = std::fs::read(&cg)?;
        for def in &dir.signals {
            // a VWD or DAD also records lamp, reference and temperature curves (kind 2): pwiz
            // writes only its detector signals (PXD073416 VWD: A and B of 11; MTBLS8088 DAD: A;
            // DAD_SIGNALS_VERIFIED). Any other kind but 1 is unverified and reaches dad_signal's
            // Unsupported.
            if def.kind == 2 {
                if module == "DAD" && !gates.dad_signals {
                    return Err(unsupported(format!(
                        "{stem}.cd: DAD curves other than detector signals are not verified for this instrument and writer (verified: {DAD_SIGNALS_VERIFIED:?})"
                    )));
                }
                continue;
            }
            out.push((
                position.unwrap_or(usize::MAX),
                dad_signal(&stem, def, &cg_bytes)?,
            ));
        }
        detector_devices.push(module);
    }
    if detector_devices.len() > 1 || detector_devices.iter().any(|m| m == "DAD") && out.len() > 1 {
        return Err(unsupported(
            "several DAD signals or detectors: their chromatogram order is unverified (verified: one VWD with two signals)",
        ));
    }
    if detector_devices.iter().any(|m| m == "DAD") && !pump.is_empty() && !gates.dad_signals {
        return Err(unsupported(format!(
            "DAD and pump signals in one acquisition: their chromatogram order is verified only for {DAD_SIGNALS_VERIFIED:?}"
        )));
    }
    if !out.is_empty() && !pump.is_empty() && out.iter().any(|(p, _)| *p == usize::MAX) {
        return Err(unsupported(
            "a detector signal file names no device of Devices.xml: its chromatogram order is unverified",
        ));
    }
    out.extend(pump);
    // stable: file order within a device
    out.sort_by_key(|(p, _)| *p);
    Ok(out.into_iter().map(|(_, s)| s).collect())
}

fn dad_signal(stem: &str, def: &SignalDef, cg: &[u8]) -> Result<Signal> {
    if def.kind != 1 {
        return Err(unsupported(format!(
            "{stem} signal {}: kind {} is not verified (verified: 1, detector signal; 2, instrument curve, not written)",
            def.id, def.kind
        )));
    }
    if def.id.is_empty() {
        return Err(unsupported(format!(
            "{stem} signal without a name is not verified"
        )));
    }
    // the values are written as stored, in these units (TOF fixture and MTBLS8088 DAD, PXD073416 VWD)
    if !matches!(def.unit.as_str(), "abs" | "mAU") || def.scale != 1.0 {
        return Err(unsupported(format!(
            "{stem} signal {} in unit {:?} with scale {} is not verified (verified: abs and mAU, scale 1)",
            def.id, def.unit, def.scale
        )));
    }
    let (t0, dt, v) = signal_block(cg, def)
        .ok_or_else(|| unsupported(format!("{stem}.cg: signal {} is cut off", def.id)))?;
    let mut id = format!("{stem} {}", def.id);
    let desc = def.description.trim();
    if !desc.is_empty() {
        id.push_str(": ");
        id.push_str(&def.description);
    }
    Ok(Signal {
        id,
        kind: MS_absorption_chromatogram,
        unit: UO_absorbance_unit,
        times: (0..v.len()).map(|i| t0 + dt * i as f64).collect(),
        values: v.iter().map(|&x| x as f32).collect(),
    })
}

/// A LowflowPump signal: pressure and flow are written (ids, types and units observed on
/// 3T3-L1_LD.d), the solvent ratios, piston directions and tuning curves are not (CVID_Unknown); anything else
/// fails closed.
fn pump_signal(stem: &str, def: &SignalDef, cg: &[u8]) -> Result<Option<Signal>> {
    let desc = def.description.trim();
    // MHDAC scales the stored values: bar to pascal (189.04 -> 18904000.0), and the stored flow
    // by 1e-6 whatever its unit, which pwiz still labels µL/min: LowflowPump µL/min 200 -> 0.0002
    // (3T3-L1_LD.d), BinPump and IsoPump mL/min 0.4 -> 4e-7 (PXD020215, PXD073416)
    let (kind, unit, unit_texts, factor): (_, _, &[&str], _) = match desc {
        "Pressure" => (MS_pressure_chromatogram, UO_pascal, &["bar"], 1e5),
        "Flow" => (
            MS_flow_rate_chromatogram,
            UO_microliters_per_minute,
            &["µL/min", "mL/min"],
            1e-6,
        ),
        "Solvent Ratio A"
        | "Solvent Ratio B"
        | "Direction of Piston A"
        | "Direction of Piston B"
        | "Tuning A"
        | "Tuning B" => return Ok(None),
        _ => {
            return Err(unsupported(format!(
                "{stem} signal {} ({desc:?}) is not verified (verified: Pressure, Flow)",
                def.id
            )));
        }
    };
    if def.id.is_empty() || !unit_texts.contains(&def.unit.as_str()) || def.scale != 1.0 {
        return Err(unsupported(format!(
            "{stem} signal {} ({desc}) in unit {:?} with scale {} is not verified (verified: {unit_texts:?}, scale 1)",
            def.id, def.unit, def.scale
        )));
    }
    let (t0, dt, v) = signal_block(cg, def)
        .ok_or_else(|| unsupported(format!("{stem}.cg: signal {} is cut off", def.id)))?;
    Ok(Some(Signal {
        id: format!("{stem} {}: {}", def.id, def.description),
        kind,
        unit,
        times: (0..v.len()).map(|i| t0 + dt * i as f64).collect(),
        values: v.iter().map(|&x| (x * factor) as f32).collect(),
    }))
}

fn dad_spectra(acq: &Path) -> Result<Option<DadSpectra>> {
    let mut sds: Vec<PathBuf> = std::fs::read_dir(acq)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sd")))
        .collect();
    sds.sort();
    match sds.as_slice() {
        [] => Ok(None),
        [sd] => {
            let stem = sd
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !stem.to_ascii_uppercase().starts_with("DAD") {
                return Err(unsupported(format!(
                    "{stem}.sd spectra are not verified (verified: DAD spectra)"
                )));
            }
            let sp = find_ci(acq, &format!("{stem}.sp"))
                .ok_or_else(|| unsupported(format!("{stem}.sd has no {stem}.sp")))?;
            let records = parse_dad_index(&std::fs::read(sd)?)
                .map_err(|e| unsupported(format!("{stem}.sd: {e}")))?;
            Ok((!records.is_empty()).then_some(DadSpectra { sp, records }))
        }
        _ => Err(unsupported(
            "several DAD spectrum files: their order is unverified",
        )),
    }
}

#[cfg(test)]
mod tests {
    use rawbridge_agilent::layout::{ScanRecord, SpectrumBlock};

    #[test]
    fn ccs_calibration_needs_the_verified_layout() {
        use super::CcsCalibration;
        let xml = "<OverrideImsCalibration><FileVersion>1</FileVersion><SingleFieldCcsCalibration>\
            <DriftGas mass=\"28.006148\">N2</DriftGas><TFix>-0.22205625910733318</TFix>\
            <Beta>0.13744107258824212</Beta></SingleFieldCcsCalibration></OverrideImsCalibration>";
        let c = CcsCalibration::parse(xml).unwrap();
        assert!((c.drift_time_to_ccs(32.62, 922.01, 1) - 242.55569).abs() < 1e-4);
        for (mz, charge) in [(0.0, 1), (-5.0, 1), (f64::NAN, 1), (922.01, 0), (922.01, 2)] {
            assert!(c.drift_time_to_ccs(32.62, mz, charge).is_nan());
            assert!(c.ccs_to_drift_time(242.55569, mz, charge).is_nan());
        }
        for (good, bad) in [
            ("<FileVersion>1", "<FileVersion>2"),
            ("N2", "He"),
            ("28.006148", "0"),
            ("28.006148", "NaN"),
            ("-0.22205625910733318", "inf"),
            ("0.13744107258824212", "0"),
            ("0.13744107258824212", "x"),
            ("SingleFieldCcs", "MultiFieldCcs"),
        ] {
            let text = xml.replace(good, bad);
            assert_eq!(CcsCalibration::parse(&text), None, "{good} -> {bad}");
        }
        assert_eq!(CcsCalibration::parse(""), None);
    }

    /// A Q-TOF product-ion scan naming itself as its survey scan (Targeted MS/MS, MTBLS1334) is
    /// read, whatever the charge; pwiz writes its precursor without a spectrumRef. Only the
    /// verified instrument, writer and polarity (G6545B, B.08.00, negative) are read.
    #[test]
    fn self_referencing_qtof_precursor_is_read() {
        let verified = super::ModeGates::of(
            "G6545B",
            "6200 series TOF/6500 series Q-TOF B.08.00 (B8058.0)",
        );
        for (gates, polarity, ok) in [
            (verified, 1, true),
            (verified, 0, false),
            (super::ModeGates::default(), 1, false),
        ] {
            for charge in [0, 2] {
                let r = ScanRecord {
                    scan_id: 7,
                    ms_level: 2,
                    scan_type: 512,
                    ion_polarity: Some(polarity),
                    ion_mode: Some(64),
                    mz_of_interest: Some(500.0),
                    charge_state: Some(charge),
                    parent_scan_id: Some(7),
                    blocks: vec![
                        SpectrumBlock {
                            format_id: rawbridge_agilent::layout::FORMAT_PROFILE,
                            point_count: 10,
                            ..SpectrumBlock::default()
                        },
                        SpectrumBlock {
                            format_id: rawbridge_agilent::layout::FORMAT_PEAK,
                            point_count: 5,
                            ..SpectrumBlock::default()
                        },
                    ],
                    ..ScanRecord::default()
                };
                let row = super::classify(
                    &r,
                    crate::adapters::agilent::detail::DeviceType::QuadrupoleTimeOfFlight,
                    true,
                    true,
                    &mut Vec::new(),
                    gates,
                );
                assert_eq!(row.is_ok(), ok, "polarity {polarity} charge {charge}");
                if let Ok(row) = row {
                    assert_eq!(row.rec.parent_scan_id, Some(7));
                }
            }
        }
    }

    /// A block length beyond the end of the file is an error before anything is allocated
    /// (an untrusted `ByteCount` of i64::MAX used to abort the process).
    #[test]
    fn block_longer_than_the_file_is_an_error() {
        let dir = std::env::temp_dir().join(format!("agilent-block-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("MSProfile.bin");
        std::fs::write(&path, [0u8; 16]).unwrap();
        for (offset, len) in [(0, i64::MAX), (8, 9)] {
            assert!(
                super::read_block(&path, offset, len).is_err(),
                "offset {offset} len {len}"
            );
        }
        assert_eq!(super::read_block(&path, 8, 8).unwrap().len(), 8);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A synthetic `.cd` descriptor in the layout `rawbridge_agilent::layout::signal_directory`
    /// reads: one signal per `(id, kind)`, each with `count` = 0 at offset 0.
    fn cd_file(signals: &[(&str, i32)]) -> Vec<u8> {
        let pstr = |b: &mut Vec<u8>, s: &str| {
            b.push(s.len() as u8);
            b.extend_from_slice(s.as_bytes());
        };
        let mut b = vec![0u8; rawbridge_agilent::layout::DATA_START];
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&(signals.len() as i32).to_le_bytes());
        for &(id, kind) in signals {
            pstr(&mut b, id);
            pstr(&mut b, "");
            b.extend_from_slice(&kind.to_le_bytes());
            b.extend_from_slice(&0i64.to_le_bytes());
            b.extend_from_slice(&0i32.to_le_bytes());
            b.extend_from_slice(&[0u8; 40]);
            pstr(&mut b, "mAU");
            b.extend_from_slice(&1f64.to_le_bytes());
            b.extend_from_slice(&[0u8; 8]);
        }
        b
    }

    /// DAD and VWD signals: kind 2 (lamp, reference and temperature curves; MTBLS8088,
    /// PXD073416) is not written, as pwiz does; any other kind but 1 is unverified and fails
    /// closed instead of being dropped.
    #[test]
    fn unknown_detector_signal_kind_is_unsupported() {
        let dir = std::env::temp_dir().join(format!("agilent-cd-kind-{}", std::process::id()));
        for (kind, ok) in [(2, true), (0, false), (3, false)] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("VWD1.cd"), cd_file(&[("Lamp", kind)])).unwrap();
            std::fs::write(dir.join("VWD1.cg"), [0u8; 64]).unwrap();
            let got = super::signals(&dir, &[], super::ModeGates::default());
            if ok {
                assert!(got.unwrap().is_empty(), "kind {kind}");
            } else {
                assert!(
                    matches!(got, Err(super::Error::Unsupported(_))),
                    "kind {kind}: {:?}",
                    got.map(|s| s.len())
                );
            }
        }
        // a DAD's kind-2 curves are skipped only for the verified instrument and writer
        let verified =
            super::ModeGates::of("G6546A", "6200 series TOF/6500 series Q-TOF (11.0.221.1)");
        for (gates, ok) in [(verified, true), (super::ModeGates::default(), false)] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("DAD1.cd"), cd_file(&[("Lamp", 2)])).unwrap();
            std::fs::write(dir.join("DAD1.cg"), [0u8; 64]).unwrap();
            let got = super::signals(&dir, &[], gates);
            if ok {
                assert!(got.unwrap().is_empty(), "verified DAD");
            } else {
                assert!(
                    matches!(got, Err(super::Error::Unsupported(_))),
                    "unverified DAD: {:?}",
                    got.map(|s| s.len())
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A detector signal in another unit or with a scale is refused, not written unscaled.
    #[test]
    fn scaled_detector_signal_is_unsupported() {
        let cg = [0u8; 16];
        for (unit, scale, ok) in [
            ("mAU", 1.0, true),
            ("abs", 1.0, true),
            ("mAU", 0.5, false),
            ("nRIU", 1.0, false),
        ] {
            let def = super::SignalDef {
                id: "A".into(),
                kind: 1,
                unit: unit.into(),
                scale,
                ..super::SignalDef::default()
            };
            let got = super::dad_signal("DAD1", &def, &cg);
            assert_eq!(got.is_ok(), ok, "{unit} {scale}");
        }
    }

    /// A record layout without a field the scans are written from is refused; a missing
    /// CollisionEnergy or TIC used to read as 0, a missing MassCalOffset as the default
    /// calibration.
    #[test]
    fn missing_scan_field_is_unsupported() {
        use rawbridge_agilent::layout::{FALLBACK_XSD_V6, scan_layout_from_xsd};
        let layout = scan_layout_from_xsd(FALLBACK_XSD_V6).unwrap();
        assert!(super::check_fields(&layout, 6).is_ok());
        for name in ["TIC", "CollisionEnergy", "MassCalOffset", "ChargeState"] {
            let mut l = layout.clone();
            l.fields.retain(|f| f.name != name);
            assert!(super::check_fields(&l, 6).is_err(), "{name}");
        }
    }

    /// MaxMsPerFrame (IMSFrameMeth.xml) beyond what MIDAC's int holds is unsupported: a huge
    /// value used to overflow the scanId arithmetic.
    #[test]
    fn huge_max_ms_per_frame_is_unsupported() {
        assert_eq!(super::checked_drift_bins_per_frame(Some(355)).unwrap(), 354);
        for bad in [None, Some(1), Some(i64::from(i32::MAX) + 1), Some(i64::MAX)] {
            assert!(
                matches!(
                    super::checked_drift_bins_per_frame(bad),
                    Err(super::Error::Unsupported(_))
                ),
                "{bad:?}"
            );
        }
        assert_eq!(
            super::checked_drift_bins_per_frame(Some(i64::from(i32::MAX))).unwrap(),
            i64::from(i32::MAX) - 1
        );
    }
    use super::*;

    /// Neighbours around the limit, as msconvert groups them (agilent_precursor_groups.py), and the
    /// two pairs that used to be refused: PXD031402 ecoli_4 (9.979 ppm), PXD028577 (10.056 ppm).
    #[test]
    fn precursor_groups_end_at_10_ppm() {
        let above = |ppm: f64| 500.0 * (1.0 + ppm * 1e-6);
        for (ppm, chained) in [
            (0.0, true),
            (9.979, true),
            (9.999_999, true),
            (10.000_001, false),
            (10.056, false),
        ] {
            assert_eq!(same_precursor_group(500.0, above(ppm)), chained, "{ppm}");
        }
    }

    #[test]
    fn decimal7_gives_the_short_decimal() {
        // GFb_4Scan_TimeSegs_1530_100ng.d scanId=1: 150.1, 150.2, 1599.8 in the oracle
        assert_eq!(decimal7(0.1f64.mul_add(1.0, 150.0) as f32), 150.1);
        assert_eq!(decimal7(0.1f64.mul_add(2.0, 150.0) as f32), 150.2);
        assert_eq!(decimal7(0.1f64.mul_add(14498.0, 150.0) as f32), 1599.8);
        assert_eq!(decimal7(1600.0), 1600.0);
    }

    #[test]
    fn acquired_time_forms() {
        assert_eq!(
            start_time_stamp("2007-10-20T20:12:18").unwrap(),
            "2007-10-20T20:12:18Z"
        );
        assert!(start_time_stamp("2005-11-20T5:53:39").is_err());
        // 3T3-L1_LD.d: converted to UTC, fraction dropped
        assert_eq!(
            start_time_stamp("2024-06-26T20:31:03.5335585+09:00").unwrap(),
            "2024-06-26T11:31:03Z"
        );
        assert_eq!(
            start_time_stamp("2024-01-01T05:00:00-08:30").unwrap(),
            "2024-01-01T13:30:00Z"
        );
        assert_eq!(
            start_time_stamp("2024-03-01T01:00:00+02:00").unwrap(),
            "2024-02-29T23:00:00Z"
        );
        assert!(start_time_stamp("2024-06-26T20:31:03.+09:00").is_err());
        // PXD007772, PXD020215, PXD020434: already UTC, written as is
        assert_eq!(
            start_time_stamp("2015-09-16T21:06:54Z").unwrap(),
            "2015-09-16T21:06:54Z"
        );
        assert!(start_time_stamp("2024-06-26T20:31:03.5Z").is_err());
        assert!(start_time_stamp("2024-06-26T2:31:03ZZ").is_err());
    }
}
