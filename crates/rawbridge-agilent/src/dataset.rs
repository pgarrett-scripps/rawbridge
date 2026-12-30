//! An open MassHunter `.d` directory: the scan index in memory, spectra read lazily.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use rawbridge_core::bytes::le_f64;
use rawbridge_core::source::{Fs, Input};
use rawbridge_core::{
    AcquisitionType, Error, Result, RunInfo, SignalChannelInfo, Software, SpectraInfo, Spectrum,
    SpectrumView, Trace, TraceInfo,
};
use serde_json::{Value, json};

use crate::FORMAT_ID;
use crate::layout::{
    Calibration, DATA_START, DadRecord, DefaultCalibration, FORMAT_PEAK, FORMAT_PROFILE,
    FORMAT_QUAD_PEAK, FrameMethod, FrameRecord, ImsProfile, ScanFileHeader, ScanLayout, ScanRecord,
    SignalDef, SignalDirectory, UserCalibrations, dad_values, decode_file_profile,
    decode_ims_profile, decode_peaks, decode_quad_profile, default_calibrations,
    frame_layout_from_xsd, frame_methods, mass_cal_values, parse_dad_index, read_frames,
    read_record, scan_file_header, scan_layout_from_xsd, signal_block, signal_directory,
};

/// `ScanType` of a neutral-loss scan (`MzOfInterest` holds the loss).
const SCAN_TYPE_NEUTRAL_LOSS: i32 = 2048;
/// `ScanType` of an MRM scan.
const SCAN_TYPE_MRM: i32 = 256;

/// Largest metadata file read whole (XML, `.cd`, `MSScan.bin` index, `MSMassCal.bin`).
const MAX_INDEX_BYTES: u64 = 1 << 31;

/// The `.d` directory a path names: the directory itself, or the one around `AcqData` or a
/// file inside `AcqData`.
pub fn dataset_dir(path: &Path) -> Option<PathBuf> {
    dataset_dir_in(&Fs::local(), path)
}

/// [`dataset_dir`] in the namespace `fs`.
pub(crate) fn dataset_dir_in(fs: &Fs, path: &Path) -> Option<PathBuf> {
    let p = if fs.is_dir(path) {
        path.to_path_buf()
    } else {
        let parent = path.parent()?;
        if parent.file_name()?.eq_ignore_ascii_case("AcqData") {
            parent.parent()?.to_path_buf()
        } else {
            return None;
        }
    };
    if p.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("AcqData"))
    {
        return p.parent().map(Path::to_path_buf);
    }
    Some(p)
}

/// The `AcqData` directory of a `.d` (the name is matched case-insensitively).
pub fn acq_dir(dir: &Path) -> Option<PathBuf> {
    acq_dir_in(&Fs::local(), dir)
}

/// [`acq_dir`] in the namespace `fs`.
pub(crate) fn acq_dir_in(fs: &Fs, dir: &Path) -> Option<PathBuf> {
    let direct = dir.join("AcqData");
    if fs.is_dir(&direct) {
        return Some(direct);
    }
    fs.read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            fs.is_dir(p)
                && p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("AcqData"))
        })
}

/// A file of `AcqData` by name, matched case-insensitively.
fn find_file(fs: &Fs, acq: &Path, name: &str) -> Option<PathBuf> {
    let direct = acq.join(name);
    if fs.is_file(&direct) {
        return Some(direct);
    }
    fs.read_dir(acq)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| fs.is_file(p) && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)))
}

fn read_all(fs: &Fs, path: &Path) -> Result<Vec<u8>> {
    let len = fs.metadata(path).map_err(|e| Error::io(path, e))?.len();
    if len > MAX_INDEX_BYTES {
        return Err(Error::corrupt(
            FORMAT_ID,
            format!(
                "{} is {len} bytes, larger than any index file",
                path.display()
            ),
        ));
    }
    fs.read(path).map_err(|e| Error::io(path, e))
}

fn read_text(fs: &Fs, acq: &Path, name: &str) -> Option<String> {
    let p = find_file(fs, acq, name)?;
    let b = read_all(fs, &p).ok()?;
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b);
    Some(String::from_utf8_lossy(b).into_owned())
}

/// Text of the first `<tag>…</tag>` in `xml`, trimmed; `None` when absent or empty.
pub fn tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let i = xml.find(&open)? + open.len();
    let j = xml[i..].find(&format!("</{tag}>"))?;
    let t = xml[i..i + j].trim();
    (!t.is_empty()).then(|| unescape(t))
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// One `<Device>` of `Devices.xml`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Device {
    /// `DeviceID` attribute.
    pub id: i32,
    /// Module name (`QTOF`, `TandemQuadrupole`, `DAD`, `BinPump`, …).
    pub name: String,
    /// Model number (`G6540B`, …).
    pub model: Option<String>,
    /// Serial number.
    pub serial: Option<String>,
    /// Device type code.
    pub device_type: Option<i32>,
    /// Driver version.
    pub driver_version: Option<String>,
    /// Firmware version.
    pub firmware_version: Option<String>,
}

/// Parse `Devices.xml`.
pub fn devices(xml: &str) -> Vec<Device> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<Device ") {
        let tail = &rest[i..];
        let end = tail.find("</Device>").unwrap_or(tail.len());
        let body = &tail[..end];
        let id = body
            .split_once("DeviceID=\"")
            .and_then(|(_, r)| r.split_once('"'))
            .and_then(|(v, _)| v.trim().parse().ok())
            .unwrap_or(0);
        out.push(Device {
            id,
            name: tag_text(body, "Name").unwrap_or_default(),
            model: tag_text(body, "ModelNumber"),
            serial: tag_text(body, "SerialNumber"),
            device_type: tag_text(body, "Type").and_then(|v| v.parse().ok()),
            driver_version: tag_text(body, "DriverVersion"),
            firmware_version: tag_text(body, "FirmwareVersion"),
        });
        if end == tail.len() {
            break;
        }
        rest = &tail[end..];
    }
    out
}

/// `(Name, Value)` of each `<Field>` of `sample_info.xml`.
pub fn sample_fields(xml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<Field>") {
        let tail = &rest[i..];
        let end = tail.find("</Field>").unwrap_or(tail.len());
        let body = &tail[..end];
        if let Some(n) = tag_text(body, "Name") {
            out.push((n, tag_text(body, "Value").unwrap_or_default()));
        }
        if end == tail.len() {
            break;
        }
        rest = &tail[end..];
    }
    out
}

/// The device a `DEVn.cd` signal file belongs to. The stem is the module name and its ordinal
/// (`DAD1`, `TCC1`, `BinPump1`), the n-th device of that name in `Devices.xml`. The header word
/// the `.cd` holds is not the `DeviceID` (the ProteoWizard corpus has `DAD1.cd` = 4 where the DAD
/// is device 3, and a `TCC1.cd` = 1, the mass spectrometer's id), so it is used only when the
/// stem names no device.
fn signal_device<'a>(devs: &'a [Device], stem: &str, header_id: i32) -> Option<&'a Device> {
    let digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (name, ordinal) = stem.split_at(stem.len() - digits);
    let ordinal: usize = ordinal.parse().unwrap_or(1);
    ordinal
        .checked_sub(1)
        .and_then(|n| {
            devs.iter()
                .filter(|d| d.name.eq_ignore_ascii_case(name))
                .nth(n)
        })
        .or_else(|| devs.iter().find(|d| d.id == header_id))
}

/// A device signal exposed as a trace.
#[derive(Debug, Clone)]
struct Signal {
    file_stem: String,
    device_id: i32,
    device_name: Option<String>,
    def: SignalDef,
    cg: PathBuf,
}

/// The DAD spectra of one `DADn.sd` index and its `DADn.sp` values, all on one wavelength grid.
#[derive(Debug)]
struct DadSpectra {
    file_stem: String,
    sp: PathBuf,
    records: Vec<DadRecord>,
}

/// The ion-mobility part of a data directory: frames and their methods.
#[derive(Debug)]
struct Ims {
    frames: Vec<FrameRecord>,
    methods: Vec<FrameMethod>,
    /// Frame-summed records (`DriftBin` 0) left out of the spectrum list.
    frame_sums: usize,
}

/// An open MassHunter data directory.
#[derive(Debug)]
pub struct AgilentDataset {
    /// Where the `.d` directory is read from.
    fs: Fs,
    dir: PathBuf,
    header: ScanFileHeader,
    layout: ScanLayout,
    layout_source: &'static str,
    /// Decoded scan records, in file order.
    records: Vec<ScanRecord>,
    peak_path: Option<PathBuf>,
    profile_path: Option<PathBuf>,
    mass_cal: Option<Vec<u8>>,
    user_cal: Option<UserCalibrations>,
    /// The calibration of recalibrated ion-mobility data, see [`frame_calibration`].
    frame_cal: Option<Vec<f64>>,
    /// Whether any ion-mobility frame names an `MSMassCal.bin` record.
    recalibrated_frames: bool,
    defaults: Vec<DefaultCalibration>,
    contents: Option<String>,
    devices: Vec<Device>,
    samples: Vec<(String, String)>,
    method_name: Option<String>,
    signals: Vec<Signal>,
    dad: Vec<DadSpectra>,
    notes: Vec<String>,
    ims: Option<Ims>,
}

/// The one calibration MIDAC uses for all of a recalibrated ion-mobility acquisition: the mean of
/// its frames' `MSMassCal.bin` records, coefficient by coefficient (MSV000090864 `60- Compound
/// 14_1.d`, 29 frames, recalibrated by IM-MS Reprocessor: msconvert's m/z to the last bit).
/// `None`, so that the spectra are refused, unless it is that case: one frame method, a record for
/// every frame, and records that differ in scale and time offset only.
fn frame_calibration(frames: &[FrameRecord], mass_cal: &[u8]) -> Option<Vec<f64>> {
    let records = frames
        .iter()
        .map(|f| {
            let offset = usize::try_from(f.mass_cal_offset?).ok()?;
            mass_cal_values(mass_cal, offset).filter(|v| offset >= DATA_START && v.len() >= 2)
        })
        .collect::<Option<Vec<_>>>()?;
    let mut mean = records.first()?.clone();
    if frames.iter().any(|f| f.method_id != frames[0].method_id)
        || records.iter().any(|r| r[2..] != mean[2..])
    {
        return None;
    }
    for k in 0..2 {
        mean[k] = records.iter().map(|r| r[k]).sum::<f64>() / records.len() as f64;
    }
    Some(mean)
}

/// The MS level of a scan: 2 for a Q-TOF All Ions scan, which is stored as MS1. Ion-mobility records
/// have that of their frame.
fn ms_level_of(r: &ScanRecord) -> u32 {
    if r.frame_id.is_none() && r.is_all_ions() {
        return 2;
    }
    u32::try_from(r.ms_level).unwrap_or(0)
}

impl AgilentDataset {
    /// Open a `.d` directory (or its `AcqData` directory, or a file inside `AcqData`).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_input(&Input::local(path.as_ref()))
    }

    /// Open an [`Input`] (a local path, or a `.d` directory held in memory).
    pub(crate) fn open_input(input: &Input) -> Result<Self> {
        let (path, fs) = (input.path(), input.fs());
        let dir = dataset_dir_in(fs, path).ok_or_else(|| {
            Error::corrupt(
                FORMAT_ID,
                format!("{} is not a MassHunter .d directory", path.display()),
            )
        })?;
        let acq = acq_dir_in(fs, &dir).ok_or_else(|| {
            Error::corrupt(
                FORMAT_ID,
                format!("{} has no AcqData directory", dir.display()),
            )
        })?;
        let scan_path = find_file(fs, &acq, "MSScan.bin").ok_or_else(|| {
            Error::unsupported(
                FORMAT_ID,
                "MassHunter data without MSScan.bin",
                "This .d holds no mass-spectrometer scans (only device signals are read from such directories by the ChemStation reader, if at all).",
            )
        })?;
        let scan = read_all(fs, &scan_path)?;
        let header = scan_file_header(&scan).map_err(|e| Error::corrupt(FORMAT_ID, e))?;
        // Files of one header version have different record layouts (three among the corpus's
        // version-6 files without ion mobility), so a missing schema is not guessed.
        let xsd = read_text(fs, &acq, "MSScan.xsd").ok_or_else(|| {
            Error::unsupported(
                FORMAT_ID,
                "MassHunter data without MSScan.xsd",
                "The schema describes the scan records and differs between acquisition software versions. Copy the whole .d directory.",
            )
        })?;
        let layout = scan_layout_from_xsd(&xsd).map_err(|e| Error::corrupt(FORMAT_ID, e))?;
        let layout_source = "MSScan.xsd";
        let rec_len = layout.record_len(header.block_count as usize);
        let body = (scan.len() - header.first_record as usize) as u64;
        let n = body / rec_len as u64;
        let trailing_bytes = body % rec_len as u64;
        let mut records = Vec::with_capacity(n as usize);
        for i in 0..n as usize {
            let r = read_record(&scan, &header, &layout, i).ok_or_else(|| {
                Error::corrupt_at(
                    FORMAT_ID,
                    header.first_record as u64 + (i * rec_len) as u64,
                    format!("scan record {i} cannot be decoded"),
                )
            })?;
            records.push(r);
        }
        let mut notes = Vec::new();
        if trailing_bytes != 0 {
            notes.push(format!(
                "truncated: MSScan.bin ends {trailing_bytes} bytes into scan record {n}; {n} complete scans are exposed"
            ));
        }
        let ims = if layout.ims {
            Some(Self::load_ims(fs, &acq, &mut records, &mut notes)?)
        } else {
            None
        };
        let mass_cal = find_file(fs, &acq, "MSMassCal.bin").and_then(|p| read_all(fs, &p).ok());
        let recalibrated_frames = ims
            .as_ref()
            .is_some_and(|ims| ims.frames.iter().any(|f| f.mass_cal_offset.is_some()));
        let frame_cal = ims
            .as_ref()
            .and_then(|ims| frame_calibration(&ims.frames, mass_cal.as_deref()?));
        // A calibration saved after the acquisition replaces the acquired one. MHDAC ignores either
        // file without the other.
        let user_cal = match (
            find_file(fs, &acq, "MSUserCalIndex.bin"),
            find_file(fs, &acq, "MSUserCal.bin"),
        ) {
            (Some(index), Some(cal)) => {
                let refuse = |detail: String| {
                    Error::unsupported(
                        FORMAT_ID,
                        format!("this user calibration (MSUserCal.bin): {detail}"),
                        "Restore the original calibration in MassHunter Qualitative Analysis to read the file.",
                    )
                };
                if ims.is_some() {
                    return Err(refuse("ion-mobility data".into()));
                }
                let u = UserCalibrations::parse(&read_all(fs, &index)?, read_all(fs, &cal)?)
                    .map_err(refuse)?;
                if let Some(r) = records.iter().find(|r| u.offset(r.scan_id).is_none()) {
                    return Err(refuse(format!("scan {} is not in its index", r.scan_id)));
                }
                Some(u)
            }
            _ => None,
        };
        let defaults = read_text(fs, &acq, "DefaultMassCal.xml")
            .map(|x| default_calibrations(&x))
            .unwrap_or_default();
        let contents = read_text(fs, &acq, "Contents.xml");
        let devices_xml = read_text(fs, &acq, "Devices.xml");
        let sample_info = read_text(fs, &acq, "sample_info.xml");
        let devs = devices_xml.as_deref().map(devices).unwrap_or_default();
        let samples = sample_info
            .as_deref()
            .map(sample_fields)
            .unwrap_or_default();
        let method_name = read_text(fs, &acq, "AcqMethod.xml")
            .and_then(|x| tag_text(&x, "MethodName"))
            .or_else(|| {
                samples
                    .iter()
                    .find(|(k, _)| k == "Method")
                    .and_then(|(_, v)| {
                        v.rsplit(['\\', '/'])
                            .next()
                            .map(str::to_string)
                            .filter(|s| !s.is_empty())
                    })
            });
        // Device signals: every *.cd with a *.cg beside it.
        let mut signals = Vec::new();
        if let Ok(rd) = fs.read_dir(&acq) {
            let mut cds: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cd")))
                .collect();
            cds.sort();
            for cd in cds {
                let cg = cd.with_extension("cg");
                if !fs.is_file(&cg) {
                    continue;
                }
                let stem = cd
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                match read_all(fs, &cd)
                    .map_err(|e| e.to_string())
                    .and_then(|b| signal_directory(&b))
                {
                    Ok(SignalDirectory {
                        device_id,
                        signals: defs,
                    }) => {
                        let device = signal_device(&devs, &stem, device_id);
                        let name = device.map(|d| d.name.clone());
                        let device_id = device.map_or(device_id, |d| d.id);
                        for def in defs {
                            signals.push(Signal {
                                file_stem: stem.clone(),
                                device_id,
                                device_name: name.clone(),
                                def,
                                cg: cg.clone(),
                            });
                        }
                    }
                    Err(e) => notes.push(format!("{stem}.cd: {e}; its signals are not exposed")),
                }
            }
        }
        // DAD spectra: every DADn.sd with its DADn.sp.
        let mut dad = Vec::new();
        if let Ok(rd) = fs.read_dir(&acq) {
            let mut sds: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sd")))
                .collect();
            sds.sort();
            for sd in sds {
                let sp = sd.with_extension("sp");
                let stem = sd
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !fs.is_file(&sp) {
                    notes.push(format!(
                        "{stem}.sd has no {stem}.sp beside it; its spectra are not exposed"
                    ));
                    continue;
                }
                match read_all(fs, &sd)
                    .map_err(|e| e.to_string())
                    .and_then(|b| parse_dad_index(&b))
                {
                    Ok(records) if records.is_empty() => {}
                    Ok(records) => {
                        let grid =
                            |r: &DadRecord| (r.points, r.first_nm.to_bits(), r.step_nm.to_bits());
                        if records.iter().all(|r| grid(r) == grid(&records[0])) {
                            dad.push(DadSpectra {
                                file_stem: stem,
                                sp,
                                records,
                            });
                        } else {
                            notes.push(format!(
                                "{stem}.sd: its spectra use different wavelength grids; they are not exposed"
                            ));
                        }
                    }
                    Err(e) => notes.push(format!("{stem}.sd: {e}; its spectra are not exposed")),
                }
            }
        }
        let mut ds = AgilentDataset {
            fs: fs.clone(),
            dir,
            header,
            layout,
            layout_source,
            records,
            peak_path: find_file(fs, &acq, "MSPeak.bin"),
            // An empty MSProfile.bin (as some centroid-only directories are deposited) holds no
            // profile, so the scans read from MSPeak.bin as if it were absent.
            profile_path: find_file(fs, &acq, "MSProfile.bin")
                .filter(|p| fs.metadata(p).is_ok_and(|m| m.len() > 0)),
            mass_cal,
            user_cal,
            frame_cal,
            recalibrated_frames,
            defaults,
            contents,
            devices: devs,
            samples,
            method_name,
            signals,
            dad,
            notes,
            ims,
        };
        ds.finish_ims();
        Ok(ds)
    }

    /// Read `IMSFrame.bin` (through `IMSFrame.xsd`) and `IMSFrameMeth.xml`, give every
    /// drift-bin record its frame's time, level, polarity and calibration, and drop the
    /// frame-summed records (`DriftBin` 0) from the scan list.
    fn load_ims(
        fs: &Fs,
        acq: &Path,
        records: &mut Vec<ScanRecord>,
        notes: &mut Vec<String>,
    ) -> Result<Ims> {
        let missing = |what: &str| {
            Error::unsupported(
                FORMAT_ID,
                format!("ion-mobility data without {what}"),
                "The scan index is an ion-mobility index (records per frame and drift bin); its frames and methods are needed to place them. Copy the whole .d directory.",
            )
        };
        let xsd = read_text(fs, acq, "IMSFrame.xsd").ok_or_else(|| missing("IMSFrame.xsd"))?;
        let (fields, rec_len) =
            frame_layout_from_xsd(&xsd).map_err(|e| Error::corrupt(FORMAT_ID, e))?;
        let time_field = fields
            .iter()
            .position(|f| f.name == "FrameScanTime")
            .unwrap_or(usize::MAX);
        let path = find_file(fs, acq, "IMSFrame.bin").ok_or_else(|| missing("IMSFrame.bin"))?;
        let (frames, trailing) = read_frames(&read_all(fs, &path)?, &fields, rec_len)
            .map_err(|e| Error::corrupt(FORMAT_ID, e))?;
        if trailing != 0 {
            notes.push(format!(
                "truncated: IMSFrame.bin ends {trailing} bytes into frame record {}",
                frames.len()
            ));
        }
        let methods = read_text(fs, acq, "IMSFrameMeth.xml")
            .map(|x| frame_methods(&x))
            .ok_or_else(|| missing("IMSFrameMeth.xml"))?;
        let by_id: BTreeMap<i32, usize> = frames
            .iter()
            .enumerate()
            .map(|(i, f)| (f.frame_id, i))
            .collect();
        let before = records.len();
        records.retain(|r| r.drift_bin != Some(0));
        let frame_sums = before - records.len();
        for r in records.iter_mut() {
            let f = r
                .frame_id
                .and_then(|id| by_id.get(&id))
                .map(|&i| &frames[i])
                .ok_or_else(|| {
                    Error::corrupt_at(
                        FORMAT_ID,
                        r.record_offset,
                        format!(
                            "scan {} belongs to frame {:?}, which IMSFrame.bin does not hold",
                            r.scan_id, r.frame_id
                        ),
                    )
                })?;
            let m = methods
                .iter()
                .find(|m| m.id == f.method_id)
                .ok_or_else(|| {
                    Error::corrupt(
                        FORMAT_ID,
                        format!(
                            "frame {} uses frame method {}, which IMSFrameMeth.xml does not define",
                            f.frame_id, f.method_id
                        ),
                    )
                })?;
            if !f.values.get(time_field).is_some_and(|t| t.is_finite()) {
                return Err(Error::corrupt(
                    FORMAT_ID,
                    format!("frame {} has no FrameScanTime", f.frame_id),
                ));
            }
            r.scan_time_min = f.scan_time_min;
            r.ms_level = match f.frag_class {
                Some(0 | 1) => 1,
                Some(2) => 2,
                other => {
                    return Err(Error::unsupported(
                        FORMAT_ID,
                        format!("frame {}: FragClass {other:?}", f.frame_id),
                        "Only frame classes 0 (none), 1 (low energy) and 2 (high energy) have been seen; the MS level of any other is unknown.",
                    ));
                }
            };
            r.scan_type = 1;
            r.ion_polarity = m.ion_polarity;
            r.ion_mode = m.ionization_mode;
            r.calibration_id = m.mass_cal_id;
            r.mass_cal_offset = f.mass_cal_offset;
            r.sampling_period = m.ms_period_ns;
            r.scan_method_id = Some(f.method_id);
            r.time_segment_id = f.time_segment_id;
            r.cycle_number = f.cycle_number;
            r.drift_time_ms = r
                .drift_bin
                .zip(m.drift_period_ms)
                .map(|(d, p)| f64::from(d - 1) * p);
        }
        Ok(Ims {
            frames,
            methods,
            frame_sums,
        })
    }

    /// Ion-mobility records: the scan window and base-peak m/z from the frame method's
    /// flight-time grid and the calibration (the records store bins, not m/z).
    fn finish_ims(&mut self) {
        let Some(ims) = &self.ims else {
            return;
        };
        let base_bin = self
            .layout
            .fields
            .iter()
            .position(|f| f.name == "BaseMsBin");
        let mut fill = Vec::with_capacity(self.records.len());
        for r in &self.records {
            let m = r
                .scan_method_id
                .and_then(|id| ims.methods.iter().find(|m| m.id == id));
            let (Some(cal), Some(m)) = (self.calibration(r), m) else {
                fill.push(None);
                continue;
            };
            let (Some(period), Some(min_bin)) = (m.ms_period_ns, m.min_ms_bin) else {
                fill.push(None);
                continue;
            };
            let window = r.blocks.first().map(|b| {
                let hi = min_bin as f64 + (b.point_count - 1).max(0) as f64;
                [cal.mz(min_bin as f64 * period), cal.mz(hi * period)]
            });
            let base = base_bin
                .and_then(|i| r.values.get(i).copied())
                .filter(|&b| b > 0.0)
                .map(|b| cal.mz(b * period));
            fill.push(Some((window, base)));
        }
        for (r, f) in self.records.iter_mut().zip(fill) {
            if let Some((window, base)) = f {
                if let (Some([lo, hi]), Some(b)) = (window, r.blocks.first_mut()) {
                    b.min_x = Some(lo);
                    b.max_x = Some(hi);
                }
                if let Some(b) = base {
                    r.base_peak_mz = b;
                }
            }
        }
    }

    /// The stored bins of an ion-mobility drift-bin record (`records()[index]`) and its m/z
    /// calibration: `None` for a record without a profile block.
    pub fn ims_profile(&self, index: usize) -> Result<Option<(ImsProfile, Calibration)>> {
        /// The first flight time, the bin width and the header word, without the first bin.
        const GRID_BYTES: usize = 20;
        let r = self
            .records
            .get(index)
            .ok_or_else(|| Error::Usage(format!("no record {index}")))?;
        let Some(b) = r.blocks.first() else {
            return Ok(None);
        };
        if b.uncompressed_byte_count
            .is_some_and(|u| u > 0 && u != b.byte_count)
        {
            return Err(Error::unsupported(
                FORMAT_ID,
                "compressed ion-mobility profile blocks",
                "Only uncompressed drift-bin profiles (MsProfFullByteCount = MsProfByteCount) have been seen and validated.",
            ));
        }
        let path = self
            .profile_path
            .as_ref()
            .ok_or_else(|| Error::corrupt(FORMAT_ID, "MSProfile.bin is missing"))?;
        let mut bytes = Self::read_block_bytes(&self.fs, path, b.offset, b.byte_count)?;
        // Demultiplexed files store an empty drift scan as the grid alone, without the first bin
        // (MSV000103159: 185501 scans, all with a total ion current of 0). With a total ion
        // current the block is cut short.
        if bytes.len() == GRID_BYTES && r.tic == 0.0 {
            bytes.extend_from_slice(&0i32.to_le_bytes());
        }
        let p = decode_ims_profile(&bytes).map_err(|e| {
            Error::unsupported(
                FORMAT_ID,
                format!("scan {}: {e}", r.scan_id),
                "This ion-mobility profile block does not match the validated encoding.",
            )
        })?;
        if i64::from(p.point_count) != b.point_count {
            return Err(Error::corrupt_at(
                FORMAT_ID,
                b.offset as u64,
                format!(
                    "scan {}: profile block holds a {}-bin grid; the index records {}",
                    r.scan_id, p.point_count, b.point_count
                ),
            ));
        }
        let cal = self.calibration(r).ok_or_else(|| {
            Error::unsupported(
                FORMAT_ID,
                "ion-mobility profiles without a calibration",
                "Neither MSMassCal.bin nor DefaultMassCal.xml holds the frame method's calibration.",
            )
        })?;
        Ok(Some((p, cal)))
    }

    /// An ion-mobility drift-bin spectrum: its profile block decoded, non-zero bins and the zero
    /// bins next to them, calibrated to m/z.
    fn ims_spectrum(&self, r: &ScanRecord, index: u64) -> Result<Spectrum> {
        let blk = r.blocks.first();
        let mut sp = self.meta_of(r, index, blk, true, false);
        if blk.is_none() {
            return Ok(sp);
        }
        let Some((p, cal)) = self.ims_profile(index as usize)? else {
            return Ok(sp);
        };
        let mut bins: Vec<(u32, i64)> = Vec::with_capacity(p.bins.len() * 2);
        for (k, &(bin, v)) in p.bins.iter().enumerate() {
            if v == 0 {
                continue;
            }
            if bin > 0 && bins.last().is_none_or(|&(last, _)| last + 1 < bin) {
                bins.push((bin - 1, 0));
            }
            bins.push((bin, v));
            let next_stored = p
                .bins
                .get(k + 1)
                .is_some_and(|&(n, nv)| n == bin + 1 && nv != 0);
            if !next_stored && bin + 1 < p.point_count {
                bins.push((bin + 1, 0));
            }
        }
        sp.mz = bins
            .iter()
            .map(|&(bin, _)| cal.profile_mz(p.step_x.mul_add(f64::from(bin), p.first_x)))
            .collect();
        sp.intensity = bins.iter().map(|&(_, v)| v as f32).collect();
        Ok(sp)
    }

    /// Ion-mobility frames (`IMSFrame.bin`, in file order) and frame methods
    /// (`IMSFrameMeth.xml`), for a 6560 acquisition; `None` otherwise.
    pub fn ims_frames(&self) -> Option<(&[FrameRecord], &[FrameMethod])> {
        self.ims
            .as_ref()
            .map(|i| (i.frames.as_slice(), i.methods.as_slice()))
    }

    /// Decoded scan records in file order.
    pub fn records(&self) -> &[ScanRecord] {
        &self.records
    }

    /// The record layout in use and where it came from.
    pub fn layout(&self) -> (&ScanLayout, &'static str) {
        (&self.layout, self.layout_source)
    }

    /// The header of `MSScan.bin`.
    pub fn header(&self) -> &ScanFileHeader {
        &self.header
    }

    fn ms_device(&self) -> Option<&Device> {
        self.devices.iter().find(|d| {
            let n = d.name.to_ascii_lowercase();
            n.contains("tof") || n.contains("quad") || n == "ms" || n.contains("msd")
        })
    }

    fn contents_tag(&self, tag: &str) -> Option<String> {
        self.contents.as_deref().and_then(|c| tag_text(c, tag))
    }

    fn sample(&self, name: &str) -> Option<String> {
        self.samples
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }

    /// The flight-time → m/z calibration of a scan, if the directory holds one for it.
    ///
    /// A scan with a `MassCalOffset` other than 0 has its own record in `MSMassCal.bin`; when that
    /// record cannot be read there is no calibration (`None`), not the default one. An offset of 0
    /// means the default calibration. A calibration the user saved after the acquisition
    /// (`MSUserCal.bin`) takes the place of both. A default calibration with steps other than the known ones
    /// gives `None` too.
    pub fn calibration(&self, r: &ScanRecord) -> Option<Calibration> {
        let default = r
            .calibration_id
            .and_then(|id| self.defaults.iter().find(|d| d.id == id));
        if default.is_some_and(|d| !d.is_known()) {
            return None;
        }
        if self.recalibrated_frames {
            let v = self.frame_cal.as_ref()?;
            return Calibration::from_values(v, default.map_or(0, |d| d.flags));
        }
        let (offset, records) = match &self.user_cal {
            Some(u) => (Some(u.offset(r.scan_id)?), Some(u.records())),
            None => (r.mass_cal_offset, self.mass_cal.as_deref()),
        };
        match offset {
            None | Some(0) => default.and_then(|d| Calibration::from_values(&d.values, d.flags)),
            Some(off) => {
                let off = usize::try_from(off).ok().filter(|&o| o >= DATA_START)?;
                let v = mass_cal_values(records?, off)?;
                // without the default's use flags, a record with coefficients is refused
                Calibration::from_values(&v, default.map_or(0, |d| d.flags))
            }
        }
    }

    /// Spectra `first..first + max` of a DAD index as trace channels: time (s), then one
    /// channel per wavelength. The spectra are read as one range of `DADn.sp`.
    fn dad_trace(&self, d: &DadSpectra, first: u64, max: u64) -> Result<Vec<Vec<f64>>> {
        let start = usize::try_from(first)
            .unwrap_or(usize::MAX)
            .min(d.records.len());
        let end = start
            .saturating_add(usize::try_from(max).unwrap_or(usize::MAX))
            .min(d.records.len());
        let recs = &d.records[start..end];
        let points = d.records[0].points as usize;
        let mut channels = vec![Vec::with_capacity(recs.len()); points + 1];
        let Some(lo) = recs.iter().map(|r| i64::from(r.offset)).min() else {
            return Ok(channels);
        };
        let hi = recs
            .iter()
            .map(|r| i64::from(r.offset) + i64::from(r.byte_len))
            .max()
            .unwrap_or(lo);
        let bytes = Self::read_block_bytes(&self.fs, &d.sp, lo, hi - lo)?;
        for r in recs {
            let at = usize::try_from(i64::from(r.offset) - lo).unwrap_or(usize::MAX);
            let vals = bytes
                .get(at..)
                .and_then(|b| dad_values(b, r.points))
                .ok_or_else(|| {
                    Error::corrupt_at(
                        FORMAT_ID,
                        u64::from(r.offset),
                        format!("{}.sp: spectrum {} is cut off", d.file_stem, r.number),
                    )
                })?;
            channels[0].push(r.time_min * 60.0);
            for (c, v) in channels[1..].iter_mut().zip(vals) {
                c.push(v);
            }
        }
        Ok(channels)
    }

    fn read_block_bytes(fs: &Fs, path: &Path, offset: i64, len: i64) -> Result<Vec<u8>> {
        let mut f = fs.open(path).map_err(|e| Error::io(path, e))?;
        let file_len = f.metadata().map_err(|e| Error::io(path, e))?.len();
        let (Ok(off), Ok(n)) = (u64::try_from(offset), u64::try_from(len)) else {
            return Err(Error::corrupt(
                FORMAT_ID,
                format!("negative spectrum offset {offset} or length {len}"),
            ));
        };
        if off.checked_add(n).is_none_or(|e| e > file_len) {
            return Err(Error::corrupt_at(
                FORMAT_ID,
                off,
                format!(
                    "spectrum block of {n} bytes at {off} runs past the end of {} ({file_len} bytes)",
                    path.display()
                ),
            ));
        }
        f.seek(SeekFrom::Start(off))
            .map_err(|e| Error::io(path, e))?;
        let mut buf = vec![0u8; n as usize];
        f.read_exact(&mut buf).map_err(|e| Error::io(path, e))?;
        Ok(buf)
    }

    /// Peaks of a centroid/quadrupole block as (m/z, abundance), sorted by m/z.
    fn peaks(
        &self,
        r: &crate::layout::ScanRecord,
        blk: &crate::layout::SpectrumBlock,
    ) -> Result<(Vec<f64>, Vec<f32>)> {
        let path = self
            .peak_path
            .as_ref()
            .ok_or_else(|| Error::corrupt(FORMAT_ID, "MSPeak.bin is missing"))?;
        let n = usize::try_from(blk.point_count)
            .map_err(|_| Error::corrupt(FORMAT_ID, "negative point count"))?;
        let bytes = Self::read_block_bytes(&self.fs, path, blk.offset, blk.byte_count)?;
        let d = decode_peaks(&bytes, n).map_err(|e| {
            Error::unsupported(
                FORMAT_ID,
                e,
                "Only uncompressed peak blocks have been seen in corpus files.",
            )
        })?;
        if n > 0 && Some(bytes.len()) == n.checked_mul(16) && !self.is_gcms_points(blk) {
            return self.wide_tof_peaks(r, d);
        }
        let d = if n > 0 && Some(bytes.len()) == n.checked_mul(8) {
            let d = crate::layout::eight_byte_abundances(&bytes, n, d, blk.max_y);
            // i32 or f32 is told by MaxY alone (every corpus list matches one of the two)
            let top = f64::from(d.y.iter().copied().fold(f32::NEG_INFINITY, f32::max));
            if !blk
                .max_y
                .is_some_and(|m| (top - m).abs() <= 1e-6 * m.abs().max(1.0))
            {
                return Err(Error::unsupported(
                    FORMAT_ID,
                    format!(
                        "scan {}: 8-byte points whose abundances match MaxY {:?} neither as integers nor as floats",
                        r.scan_id, blk.max_y
                    ),
                    "The number type of this point list is unknown, so its abundances are not read.",
                ));
            }
            d
        } else {
            d
        };
        // Stored x is m/z in quadrupole lists, and in files without any flight-time calibration
        // when it equals the block's MinX; otherwise it is a flight time to calibrate.
        let x_is_min =
            d.x.first()
                .zip(blk.min_x)
                .is_some_and(|(x, min)| (x - min).abs() <= 1e-6 * min.abs().max(1.0));
        let uncalibrated =
            self.defaults.is_empty() && r.calibration_id.is_none() && r.mass_cal_offset.is_none();
        let mz: Vec<f64> = if blk.format_id == FORMAT_QUAD_PEAK
            || self.is_quad_points(blk)
            || self.is_gcms_points(blk)
            || x_is_min && uncalibrated
        {
            d.x
        } else if x_is_min {
            return Err(Error::unsupported(
                FORMAT_ID,
                format!(
                    "scan {}: centroids whose first stored x equals MinX in a file with a flight-time calibration",
                    r.scan_id
                ),
                "It is unknown whether the stored values are flight times or m/z.",
            ));
        } else {
            let cal = self.calibration(r).ok_or_else(|| {
                Error::unsupported(FORMAT_ID, "time-of-flight peaks without a calibration", "Neither MSMassCal.bin nor DefaultMassCal.xml holds a calibration for this scan.")
            })?;
            d.x.iter().map(|&t| cal.mz(t)).collect()
        };
        Ok(sort_pairs(mz, d.y))
    }

    /// A centroid list of 16 bytes per point outside GC/MS point lists (a 7200 GC/Q-TOF): f64
    /// flight times and f64 abundances; MinX holds a flight time too, so the stored x is
    /// calibrated. The most intense point must land on the record's base-peak m/z, or the
    /// scan is refused.
    fn wide_tof_peaks(
        &self,
        r: &crate::layout::ScanRecord,
        d: crate::layout::PeakData,
    ) -> Result<(Vec<f64>, Vec<f32>)> {
        let cal = self.calibration(r).ok_or_else(|| {
            Error::unsupported(
                FORMAT_ID,
                "time-of-flight peaks without a calibration",
                "Neither MSMassCal.bin nor DefaultMassCal.xml holds a calibration for this scan.",
            )
        })?;
        let mz: Vec<f64> = d.x.iter().map(|&t| cal.mz(t)).collect();
        let top =
            d.y.iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(k, _)| k);
        if let Some(k) = top
            && r.base_peak_mz > 0.0
            && (mz[k] - r.base_peak_mz).abs() > 1e-4 * r.base_peak_mz
        {
            return Err(Error::unsupported(
                FORMAT_ID,
                format!(
                    "scan {}: 16-byte centroids whose most intense point calibrates to m/z {:.4}, not the stored base peak {:.4}",
                    r.scan_id, mz[k], r.base_peak_mz
                ),
                "This centroid layout has been decoded on one GC/Q-TOF file only; report the file with `openreadout report`.",
            ));
        }
        Ok(sort_pairs(mz, d.y))
    }

    /// Layout-5 files come from triple-quadrupole instruments (collision-induced dissociation).
    fn triple_quad(&self) -> bool {
        self.header.layout_version <= 5
    }

    /// A layout-5 block of spectrum format 1 that holds `8n` bytes in `MSPeak.bin`: an MRM
    /// transition list (f32 m/z × n, then i32 counts × n), not a profile.
    fn is_quad_points(&self, blk: &crate::layout::SpectrumBlock) -> bool {
        blk.format_id == FORMAT_PROFILE
            && self.triple_quad()
            && self.peak_path.is_some()
            && blk.point_count > 0
            && blk.point_count.checked_mul(8) == Some(blk.byte_count)
    }

    /// A block of spectrum format 1 that lies in `MSPeak.bin` because the data directory has no
    /// `MSProfile.bin` (single-quadrupole GC/MS acquisitions): `16n` bytes, f64 m/z × n then
    /// f64 abundances × n.
    fn is_gcms_points(&self, blk: &crate::layout::SpectrumBlock) -> bool {
        blk.format_id == FORMAT_PROFILE
            && self.profile_path.is_none()
            && self.peak_path.is_some()
            && blk.point_count > 0
            && blk.point_count.checked_mul(16) == Some(blk.byte_count)
    }

    /// The record's profile block (when `MSProfile.bin` exists to hold it) and its point list.
    fn blocks_of<'a>(
        &self,
        r: &'a ScanRecord,
    ) -> (
        Option<&'a crate::layout::SpectrumBlock>,
        Option<&'a crate::layout::SpectrumBlock>,
    ) {
        let profile = r.block(FORMAT_PROFILE).filter(|b| {
            b.point_count > 0
                && b.byte_count > 0
                && self.profile_path.is_some()
                && !self.is_quad_points(b)
        });
        let peak = r
            .blocks
            .iter()
            .find(|b| {
                b.format_id == FORMAT_PEAK
                    || b.format_id == FORMAT_QUAD_PEAK
                    || self.is_quad_points(b)
                    || self.is_gcms_points(b)
            })
            .filter(|b| b.byte_count > 0 || b.point_count == 0);
        (profile, peak)
    }

    /// A block of spectrum format 2 that is a quadrupole profile in `MSProfile.bin`: layout-5
    /// (quadrupole) files whose block holds `8 + 4n` bytes (f32 start, f32 step, i32 counts).
    /// A record that also names a profile block (format 1) is a time-of-flight scan: its format 2
    /// block is a centroid list, and one of a single 12-byte point is as long as a one-bin profile.
    fn is_quad_profile(&self, r: &ScanRecord, blk: &crate::layout::SpectrumBlock) -> bool {
        blk.format_id == FORMAT_PEAK
            && r.block(FORMAT_PROFILE).is_none()
            && self.header.layout_version <= 5
            && self.profile_path.is_some()
            && blk.point_count > 0
            && blk
                .point_count
                .checked_mul(4)
                .and_then(|v| v.checked_add(8))
                == Some(blk.byte_count)
    }

    /// A quadrupole profile as (m/z, abundance): non-zero bins and the zero bins next to them.
    ///
    /// The block's own step is stored with a reduced mantissa (0.1 reads as 0.1000061); the scan
    /// record's `SamplingPeriod` holds the step as set (0.1), so bin `k` is `first + k * period`,
    /// rounded to f32 as the vendor's m/z values are. Without a usable period the block's step
    /// is used.
    fn quad_profile(
        &self,
        r: &crate::layout::ScanRecord,
        blk: &crate::layout::SpectrumBlock,
    ) -> Result<(Vec<f64>, Vec<f32>)> {
        let path = self
            .profile_path
            .as_ref()
            .ok_or_else(|| Error::corrupt(FORMAT_ID, "MSProfile.bin is missing"))?;
        let n = usize::try_from(blk.point_count)
            .map_err(|_| Error::corrupt(FORMAT_ID, "negative point count"))?;
        if n > 1 << 26 {
            return Err(Error::corrupt(
                FORMAT_ID,
                format!("profile declares {n} bins"),
            ));
        }
        let bytes = Self::read_block_bytes(&self.fs, path, blk.offset, blk.byte_count)?;
        let (first, block_step, counts) = decode_quad_profile(&bytes, n)
            .map_err(|e| Error::corrupt_at(FORMAT_ID, blk.offset as u64, e))?;
        // The period is stored as an f32 widened to f64; round it back to the nearest short
        // decimal the f32 represents (0.10000000149 -> 0.1).
        let step = r
            .sampling_period
            .filter(|p| p.is_finite() && *p > 0.0 && (p - block_step).abs() < 1e-3 * block_step)
            .map_or(block_step, |p| {
                let short: f64 = format!("{}", p as f32).parse().unwrap_or(p);
                short
            });
        let keep = |i: usize| {
            counts[i] != 0
                || (i > 0 && counts[i - 1] != 0)
                || (i + 1 < counts.len() && counts[i + 1] != 0)
        };
        let mut mz = Vec::new();
        let mut abundance = Vec::new();
        for i in (0..counts.len()).filter(|&i| keep(i)) {
            mz.push(f64::from(step.mul_add(i as f64, first) as f32));
            abundance.push(counts[i] as f32);
        }
        Ok((mz, abundance))
    }

    /// A profile block as (m/z, abundance), keeping non-zero bins and the zero bins next to them.
    fn profile(
        &self,
        r: &crate::layout::ScanRecord,
        blk: &crate::layout::SpectrumBlock,
    ) -> Result<(Vec<f64>, Vec<f32>)> {
        let path = self
            .profile_path
            .as_ref()
            .ok_or_else(|| Error::corrupt(FORMAT_ID, "MSProfile.bin is missing"))?;
        let n = usize::try_from(blk.point_count)
            .map_err(|_| Error::corrupt(FORMAT_ID, "negative point count"))?;
        if n > 1 << 26 {
            return Err(Error::corrupt(
                FORMAT_ID,
                format!("profile declares {n} bins"),
            ));
        }
        let bytes = Self::read_block_bytes(&self.fs, path, blk.offset, blk.byte_count)?;
        let prof = decode_file_profile(
            &bytes,
            n,
            blk.uncompressed_byte_count,
            self.header.profile_compression,
        )
        .map_err(|e| Error::corrupt_at(FORMAT_ID, blk.offset as u64, e))?;
        let cal = self.calibration(r).ok_or_else(|| {
            Error::unsupported(
                FORMAT_ID,
                "profile without a calibration",
                "Neither MSMassCal.bin nor DefaultMassCal.xml holds a calibration for this scan.",
            )
        })?;
        let counts = &prof.counts;
        let keep = |i: usize| {
            counts[i] != 0
                || (i > 0 && counts[i - 1] != 0)
                || (i + 1 < counts.len() && counts[i + 1] != 0)
        };
        let mut mz = Vec::new();
        let mut abundance = Vec::new();
        for i in (0..counts.len()).filter(|&i| keep(i)) {
            mz.push(cal.profile_mz(prof.first_x + prof.step_x * i as f64));
            abundance.push(counts[i] as f32);
        }
        Ok((mz, abundance))
    }

    fn spectrum_of(&self, index: u64, view: SpectrumView) -> Result<Spectrum> {
        let r = usize::try_from(index)
            .ok()
            .and_then(|i| self.records.get(i))
            .ok_or_else(|| {
                Error::Usage(format!(
                    "spectrum {index} does not exist ({} scans)",
                    self.records.len()
                ))
            })?;
        if r.frame_id.is_some() {
            return self.ims_spectrum(r, index);
        }
        let (profile, peak) = self.blocks_of(r);
        // Older quadrupole files store their profile as spectrum format 2 in MSProfile.bin.
        if let Some(b) = peak.filter(|b| self.is_quad_profile(r, b)) {
            let (mz, intensity) = self.quad_profile(r, b)?;
            let mut sp = self.meta_of(r, index, Some(b), true, false);
            sp.mz = mz;
            sp.intensity = intensity;
            return Ok(sp);
        }
        // A profile kept in an MSProfile.bin the directory does not hold (a partial copy) is
        // missing data, not an empty spectrum.
        if peak.is_none()
            && profile.is_none()
            && self.profile_path.is_none()
            && let Some(b) = r
                .block(FORMAT_PROFILE)
                .filter(|b| b.point_count > 0 && b.byte_count > 0)
        {
            return Err(Error::corrupt(
                FORMAT_ID,
                format!(
                    "scan {}: its profile ({} points) is stored in AcqData/MSProfile.bin, which is missing or empty in this data directory",
                    r.scan_id, b.point_count
                ),
            ));
        }
        let use_profile = match view {
            SpectrumView::Centroid => peak.is_none() && profile.is_some(),
            _ => profile.is_some(),
        };
        let (blk, (mz, intensity)) = if use_profile {
            let b = profile.expect("checked");
            (Some(b), self.profile(r, b)?)
        } else if let Some(b) = peak {
            (Some(b), self.peaks(r, b)?)
        } else {
            (None, (Vec::new(), Vec::new()))
        };
        let mrm_points = blk.is_some_and(|b| self.is_quad_points(b));
        let mut sp = self.meta_of(r, index, blk, use_profile, mrm_points);
        if blk.is_some_and(|b| self.is_gcms_points(b)) {
            // these blocks' MinX/MaxX are not m/z (they hold a twentieth of it)
            sp.scan_window_mz = None;
        }
        sp.mz = mz;
        sp.intensity = intensity;
        Ok(sp)
    }

    /// Spectrum metadata of scan record `r` read from block `blk` (arrays left empty).
    fn meta_of(
        &self,
        r: &crate::layout::ScanRecord,
        index: u64,
        blk: Option<&crate::layout::SpectrumBlock>,
        use_profile: bool,
        mrm_points: bool,
    ) -> Spectrum {
        let ms_level = ms_level_of(r);
        let ms2 = ms_level >= 2;
        // MRM scans with an energy per product: it is in the acquisition method, not in the record
        let per_product = self
            .layout
            .fields
            .iter()
            .position(|f| f.name == "IsCollisionEnergyDynamic")
            .and_then(|k| r.values.get(k))
            .is_some_and(|&v| v != 0.0);
        let mut extra = BTreeMap::new();
        extra.insert("scan_type".into(), json!(r.scan_type));
        for (k, v) in [
            ("fragmentor_v", r.fragmentor.map(Value::from)),
            ("ion_mode", r.ion_mode.map(Value::from)),
            ("scan_method", r.scan_method_id.map(Value::from)),
            ("time_segment", r.time_segment_id.map(Value::from)),
            ("cycle", r.cycle_number.map(Value::from)),
        ] {
            if let Some(v) = v {
                extra.insert(k.into(), v);
            }
        }
        if let Some(p) = r.parent_scan_id.filter(|&p| p != r.scan_id && p > 0) {
            extra.insert("parent_scan".into(), json!(p));
        }
        // A neutral-loss scan's m/z of interest is the loss it scans for, not a precursor.
        let neutral_loss = r.scan_type == SCAN_TYPE_NEUTRAL_LOSS;
        if neutral_loss && let Some(m) = r.mz_of_interest.filter(|&m| m > 0.0) {
            extra.insert("neutral_loss_mz".into(), json!(m));
        }
        if let (Some(f), Some(d)) = (r.frame_id, r.drift_bin) {
            extra.insert("frame".into(), json!(f));
            extra.insert("drift_bin".into(), json!(d));
            if let Some(t) = r.drift_time_ms {
                extra.insert("drift_time_ms".into(), json!(t));
            }
        }
        let quad = mrm_points || blk.is_some_and(|b| b.format_id == FORMAT_QUAD_PEAK);
        Spectrum {
            index,
            scan_number: u64::try_from(r.scan_id).unwrap_or(0),
            ms_level,
            rt_s: Some(r.scan_time_min * 60.0),
            polarity: match r.ion_polarity {
                Some(0) => "positive",
                Some(1) => "negative",
                _ => "unknown",
            }
            .into(),
            centroided: !use_profile,
            precursor_mz: r
                .mz_of_interest
                .filter(|&m| ms2 && m > 0.0 && !neutral_loss && !r.is_all_ions()),
            precursor_charge: r.charge_state.filter(|&z| ms2 && z > 0),
            scan_filter: None,
            total_ion_current: Some(r.tic),
            native_id: Some(format!("scanId={}", r.scan_id)),
            base_peak_mz: Some(r.base_peak_mz),
            base_peak_intensity: Some(r.base_peak_value),
            precursor_intensity: None,
            isolation_window_mz: None,
            // Collision cells fragment by beam-type CID (MS:1000422, the term our mzML writer
            // uses for `HCD`), as ProteoWizard labels Q-TOF and triple-quadrupole scans; MRM
            // point lists are labelled CID, as the MRM exports label their transitions.
            activation: ms2.then(|| if quad { "CID" } else { "HCD" }.to_string()),
            // Negative-ion scans store the collision energy with the polarity's sign (-20 where
            // the method sets 20): the energy is its magnitude.
            collision_energy: r
                .collision_energy
                .filter(|_| ms2 && !per_product)
                .map(f64::abs),
            inverse_reduced_mobility: None,
            scan_window_mz: blk
                .and_then(|b| Some([b.min_x?, b.max_x?]))
                .filter(|w| w[1] >= w[0] && w[1] > 0.0),
            extra,
            mz: Vec::new(),
            intensity: Vec::new(),
        }
    }

    fn ms_levels(&self) -> Vec<u32> {
        let s: BTreeSet<u32> = self.records.iter().map(ms_level_of).collect();
        s.into_iter().collect()
    }

    fn spectra_info(&self) -> SpectraInfo {
        let rt = if self.records.is_empty() {
            None
        } else {
            let lo = self
                .records
                .iter()
                .map(|r| r.scan_time_min)
                .fold(f64::INFINITY, f64::min);
            let hi = self
                .records
                .iter()
                .map(|r| r.scan_time_min)
                .fold(f64::NEG_INFINITY, f64::max);
            Some([lo * 60.0, hi * 60.0])
        };
        let dev = self.ms_device();
        let mut extra = BTreeMap::new();
        let mut put = |k: &str, v: Option<String>| {
            if let Some(v) = v {
                extra.insert(k.to_string(), Value::from(v));
            }
        };
        put("sample_name", self.sample("Sample Name"));
        put("sample_id", self.sample("Sample ID"));
        put("vial", self.sample("Sample Position"));
        put("acquired_at", self.contents_tag("AcquiredTime"));
        put("instrument_name", self.contents_tag("InstrumentName"));
        put("instrument_serial", dev.and_then(|d| d.serial.clone()));
        put("ms_device", dev.map(|d| d.name.clone()));
        put("method", self.method_name.clone());
        put("operator", self.sample("OperatorName"));
        let pols: BTreeSet<&str> = self
            .records
            .iter()
            .map(|r| match r.ion_polarity {
                Some(0) => "positive",
                Some(1) => "negative",
                _ => "unknown",
            })
            .collect();
        extra.insert(
            "polarities".into(),
            json!(pols.into_iter().collect::<Vec<_>>()),
        );
        let types: BTreeSet<i32> = self.records.iter().map(|r| r.scan_type).collect();
        extra.insert(
            "scan_types".into(),
            json!(types.into_iter().collect::<Vec<_>>()),
        );
        let data = if self
            .records
            .iter()
            .any(|r| r.block(FORMAT_PROFILE).is_some_and(|b| b.point_count > 0))
        {
            if self.records.iter().any(|r| r.block(FORMAT_PEAK).is_some()) {
                "profile+centroid"
            } else {
                "profile"
            }
        } else {
            "centroid"
        };
        let data = if self.ims.is_some() { "profile" } else { data };
        extra.insert("stored_spectra".into(), json!(data));
        // Scans whose only data is a profile kept in an MSProfile.bin the directory does not
        // hold (a partial copy). A centroid-only acquisition still declares profile blocks; its
        // scans are read from their peak lists.
        if self.profile_path.is_none()
            && self.records.iter().any(|r| {
                let (profile, peak) = self.blocks_of(r);
                profile.is_none()
                    && peak.is_none()
                    && r.block(FORMAT_PROFILE)
                        .is_some_and(|b| b.point_count > 0 && b.byte_count > 0)
            })
        {
            extra.insert("missing_files".into(), json!(["AcqData/MSProfile.bin"]));
        }
        if let Some(ims) = &self.ims {
            extra.insert(
                "ion_mobility".into(),
                json!({
                    "frames": ims.frames.len(),
                    "drift_spectra": self.records.len(),
                    "frame_sum_spectra_not_listed": ims.frame_sums,
                    "drift_time_unit": "ms",
                }),
            );
        }
        extra.insert(
            "method_summary".into(),
            json!({
                "instrument_method": self.sample("Method").or_else(|| self.method_name.clone()),
                "devices": self.devices.iter().map(|d| d.name.clone()).collect::<Vec<_>>(),
            }),
        );
        SpectraInfo {
            index: 0,
            name: self.sample("Sample Name").or_else(|| {
                self.dir
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
            }),
            scan_count: self.records.len() as u64,
            ms_levels: self.ms_levels(),
            rt_range_s: rt,
            extra,
        }
    }

    fn trace_infos(&self) -> Vec<TraceInfo> {
        let chan = |i: u32, name: &str, unit: Option<&str>| SignalChannelInfo {
            index: i,
            name: name.into(),
            unit: unit.map(str::to_string),
            dtype: "float64".into(),
            scale: 1.0,
            offset: 0.0,
            extra: BTreeMap::new(),
        };
        let mut out = Vec::new();
        if !self.records.is_empty() {
            for (i, name) in ["TIC", "BPC"].iter().enumerate() {
                let mut extra = BTreeMap::new();
                extra.insert(
                    "kind".into(),
                    json!(if i == 0 {
                        "total ion current"
                    } else {
                        "base peak"
                    }),
                );
                extra.insert("source".into(), json!("MSScan.bin"));
                extra.insert("irregular_sampling".into(), json!(true));
                if self.ims.is_some() {
                    extra.insert("source".into(), json!("IMSFrame.bin (one point per frame)"));
                }
                out.push(TraceInfo {
                    index: i as u32,
                    name: Some((*name).to_string()),
                    sample_rate_hz: 0.0,
                    sample_count: self.chromatogram_rows().len() as u64,
                    sweep_count: 1,
                    channels: vec![
                        chan(0, "time", Some("s")),
                        chan(1, "intensity", Some("counts")),
                    ],
                    start_s: self.records.first().map(|r| r.scan_time_min * 60.0),
                    extra,
                });
            }
        }
        let first = out.len() as u32;
        for (k, s) in self.signals.iter().enumerate() {
            let step_s = self.signal_step(s) * 60.0;
            let mut extra = BTreeMap::new();
            extra.insert("device_file".into(), json!(format!("{}.cd", s.file_stem)));
            extra.insert("device_id".into(), json!(s.device_id));
            if let Some(n) = &s.device_name {
                extra.insert("device".into(), json!(n));
            }
            extra.insert("signal".into(), json!(s.def.id));
            extra.insert(
                "kind".into(),
                json!(if s.def.kind == 1 {
                    "detector signal"
                } else {
                    "instrument reading"
                }),
            );
            let desc = s.def.description.trim();
            let name = if s.def.id.is_empty() {
                format!("{} {desc}", s.file_stem)
            } else {
                format!("{} {}: {desc}", s.file_stem, s.def.id)
            };
            out.push(TraceInfo {
                index: first + k as u32,
                name: Some(name),
                sample_rate_hz: if step_s > 0.0 { 1.0 / step_s } else { 0.0 },
                sample_count: u64::try_from(s.def.count).unwrap_or(0),
                sweep_count: 1,
                channels: vec![
                    chan(0, "time", Some("s")),
                    chan(1, desc, Some(s.def.unit.as_str()).filter(|u| !u.is_empty())),
                ],
                start_s: Some(self.signal_start(s) * 60.0),
                extra,
            });
        }
        for d in &self.dad {
            let r0 = &d.records[0];
            // the unit of the detector's own signals, when they share one
            let units: BTreeSet<&str> = self
                .signals
                .iter()
                .filter(|s| s.file_stem == d.file_stem && !s.def.unit.is_empty())
                .map(|s| s.def.unit.as_str())
                .collect();
            let unit = (units.len() == 1)
                .then(|| units.into_iter().next())
                .flatten();
            let mut channels = vec![chan(0, "time", Some("s"))];
            for k in 0..r0.points {
                let wl = r0.first_nm + r0.step_nm * f64::from(k);
                let mut c = chan(k + 1, &format!("{wl} nm"), unit);
                c.extra.insert("wavelength_nm".into(), json!(wl));
                channels.push(c);
            }
            let mut extra = BTreeMap::new();
            extra.insert("kind".into(), json!("DAD spectra"));
            extra.insert("device_file".into(), json!(format!("{}.sd", d.file_stem)));
            extra.insert(
                "wavelength_range_nm".into(),
                json!([r0.first_nm, r0.last_nm, r0.step_nm]),
            );
            extra.insert("irregular_sampling".into(), json!(true));
            out.push(TraceInfo {
                index: out.len() as u32,
                name: Some(format!("{} spectra", d.file_stem)),
                sample_rate_hz: 0.0,
                sample_count: d.records.len() as u64,
                sweep_count: 1,
                channels,
                start_s: Some(r0.time_min * 60.0),
                extra,
            });
        }
        out
    }

    /// (time in minutes, TIC, base-peak abundance) per scan, or per frame in ion-mobility data.
    fn chromatogram_rows(&self) -> Vec<(f64, f64, f64)> {
        match &self.ims {
            Some(ims) => ims
                .frames
                .iter()
                .map(|f| (f.scan_time_min, f.tic, f.base_abundance))
                .collect(),
            None => self
                .records
                .iter()
                .map(|r| (r.scan_time_min, r.tic, r.base_peak_value))
                .collect(),
        }
    }

    fn signal_header(fs: &Fs, s: &Signal) -> Option<(f64, f64)> {
        let mut f = fs.open(&s.cg).ok()?;
        f.seek(SeekFrom::Start(u64::try_from(s.def.offset).ok()?))
            .ok()?;
        let mut b = [0u8; 16];
        f.read_exact(&mut b).ok()?;
        Some((le_f64(&b, 0)?, le_f64(&b, 8)?))
    }
    fn signal_start(&self, s: &Signal) -> f64 {
        Self::signal_header(&self.fs, s).map_or(0.0, |h| h.0)
    }
    fn signal_step(&self, s: &Signal) -> f64 {
        Self::signal_header(&self.fs, s).map_or(0.0, |h| h.1)
    }
}

fn sort_pairs(mz: Vec<f64>, y: Vec<f32>) -> (Vec<f64>, Vec<f32>) {
    if mz.windows(2).all(|w| w[0] <= w[1]) {
        return (mz, y);
    }
    let mut idx: Vec<usize> = (0..mz.len()).collect();
    idx.sort_by(|&a, &b| mz[a].total_cmp(&mz[b]));
    (
        idx.iter().map(|&i| mz[i]).collect(),
        idx.iter().map(|&i| y[i]).collect(),
    )
}

impl AgilentDataset {
    /// Instrument, software, start time and acquisition type, as the file states them.
    pub fn info(&self) -> RunInfo {
        let device = self.ms_device();
        let mut info = RunInfo::default();
        info.instrument_model = device.map(|d| d.model.clone().unwrap_or_else(|| d.name.clone()));
        info.serial_number = device.and_then(|d| d.serial.clone());
        info.start_time = self.contents_tag("AcquiredTime");
        info.software = vec![Software::new(
            "MassHunter Data Acquisition",
            self.contents_tag("AcqSoftwareVersion"),
        )];
        if !self.records.is_empty() && self.records.iter().all(|r| r.scan_type == SCAN_TYPE_MRM) {
            info.acquisition = AcquisitionType::Srm;
        }
        info
    }

    /// Number of spectra [`read_spectrum`](Self::read_spectrum) gives: the scan records of
    /// `MSScan.bin`, or the drift bins of ion mobility data. This counts native reads,
    /// not the spectra of the `rawbridge` crate.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// True when there is no spectrum to read.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What was wrong, lost or left out, as far as it is known once the file is open.
    pub fn warnings(&self) -> &[String] {
        &self.notes
    }

    /// The one run of spectra.
    pub fn runs(&self) -> Vec<SpectraInfo> {
        vec![self.spectra_info()]
    }

    /// TIC and base peak, LC-module signals and diode-array spectra.
    pub fn traces(&self) -> Vec<TraceInfo> {
        self.trace_infos()
    }

    /// Samples `first_sample..` (at most `max_samples`) of trace `index` of [`traces`](Self::traces);
    /// `sweep` is 0. The first channel is the time in seconds where a trace has one.
    pub fn read_trace(
        &mut self,
        index: u32,
        sweep: u32,
        first_sample: u64,
        max_samples: u64,
    ) -> Result<Trace> {
        let n_ms = if self.records.is_empty() { 0 } else { 2 };
        let n_signals = n_ms + self.signals.len();
        if sweep != 0 || index as usize >= n_signals + self.dad.len() {
            return Err(Error::Usage(format!(
                "trace {index} sweep {sweep} does not exist ({} traces, one sweep each)",
                n_signals + self.dad.len()
            )));
        }
        if index as usize >= n_signals {
            let d = &self.dad[index as usize - n_signals];
            let channels = self.dad_trace(d, first_sample, max_samples)?;
            return Ok(Trace {
                trace: index,
                sweep,
                first_sample,
                channels,
            });
        }
        let start = usize::try_from(first_sample).unwrap_or(usize::MAX);
        let take = usize::try_from(max_samples).unwrap_or(usize::MAX);
        let channels = if (index as usize) < n_ms {
            let rows: Vec<(f64, f64, f64)> = self
                .chromatogram_rows()
                .into_iter()
                .skip(start)
                .take(take)
                .collect();
            vec![
                rows.iter().map(|r| r.0 * 60.0).collect(),
                rows.iter()
                    .map(|r| if index == 0 { r.1 } else { r.2 })
                    .collect(),
            ]
        } else {
            let s = &self.signals[index as usize - n_ms];
            let cg = read_all(&self.fs, &s.cg)?;
            let (t0, dt, v) = signal_block(&cg, &s.def).ok_or_else(|| {
                Error::corrupt(
                    FORMAT_ID,
                    format!("{}.cg: signal {} is cut off", s.file_stem, s.def.id),
                )
            })?;
            let idx: Vec<usize> = (0..v.len()).skip(start).take(take).collect();
            vec![
                idx.iter().map(|&i| (t0 + dt * i as f64) * 60.0).collect(),
                idx.iter()
                    .map(|&i| v[i] * if s.def.scale == 0.0 { 1.0 } else { s.def.scale })
                    .collect(),
            ]
        };
        Ok(Trace {
            trace: index,
            sweep,
            first_sample,
            channels,
        })
    }

    /// Spectrum `spectrum` (0-based) of run `index` of [`runs`](Self::runs).
    pub fn read_spectrum(&mut self, index: u32, spectrum: u64) -> Result<Spectrum> {
        self.read_spectrum_view(index, spectrum, SpectrumView::Primary)
    }

    /// [`read_spectrum`](Self::read_spectrum), choosing between the stored representations.
    pub fn read_spectrum_view(
        &mut self,
        index: u32,
        spectrum: u64,
        view: SpectrumView,
    ) -> Result<Spectrum> {
        if index != 0 {
            return Err(Error::Usage(format!(
                "run {index} does not exist (MassHunter data has one run, 0)"
            )));
        }
        self.spectrum_of(spectrum, view)
    }

    /// Index of the spectrum with scan number `scan_number` in run `run`.
    pub fn find_spectrum(&mut self, run: u32, scan_number: u64) -> Result<Option<u64>> {
        if run != 0 {
            return Ok(None);
        }
        Ok(Some(
            self.records
                .iter()
                .position(|r| u64::try_from(r.scan_id).ok() == Some(scan_number))
                .map(|i| i as u64)
                .ok_or_else(|| Error::Usage(format!("no scan with scan id {scan_number}")))?,
        ))
    }
}
