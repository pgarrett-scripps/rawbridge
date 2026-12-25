//! `Dataset` for a BAF `.d` directory: one run of spectra (profile and centroid views), m/z from
//! the spectrum's calibration, or from the recalibration in
//! `calibration.sqlite`, else in `Calibrator.ami`, when the directory holds one.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::baf::common::bytes::le_u32;
use crate::baf::common::model::{
    CheckReport, FileInfo, Finding, InstrumentInfo, LsEntry, SpectraInfo, Spectrum, SpectrumView,
};
use crate::baf::common::provenance::{ProvenanceMap, Source};
use crate::baf::common::source::{Fs, Input, SourceFile};
use crate::baf::common::{Error, Result};
use serde_json::{Value, json};

use super::FORMAT_ID;
use super::calibration::{
    Calibration, DriftSettings, PolarityCalibration, Recalibration, ReferenceCalibration,
    TofCalibration, parse_calibrator, parse_payload, parse_reference,
};
use super::records::{
    AcquisitionHeader, Pointers, Segment, SegmentList, SummaryEntry, TAG_ACQUISITION,
    TAG_COMPRESSOR, TAG_LINES, TAG_POINTERS, TAG_PROFILE, TAG_SEGMENT, TAG_SPECTRUM, TAG_SUMMARY,
    TAG_TRAILER, TAG_WRITER, bad, bad_at, cstr, parse_acquisition, parse_pointers, parse_segment,
    parse_summary, parse_trailer,
};
use super::spectrum::{SpectrumRecord, parse_lines, parse_profile, parse_spectrum, variable};

/// Largest record read whole (header records, spectrum records, blocks).
const MAX_RECORD: u64 = 1 << 30;
/// Largest `Calibrator.ami` read.
const MAX_AMI: u64 = 64 << 20;
/// Most top-level records walked when the trailer index cannot be used.
const MAX_RECORDS: usize = 1 << 26;

/// Where a spectrum's records are.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct SpectrumEntry {
    /// The parsed spectrum record.
    pub record: SpectrumRecord,
    /// Offset of the spectrum record.
    pub offset: u64,
    /// Offset of its centroid block.
    pub lines: Option<u64>,
    /// Offset of its profile block.
    pub profile: Option<u64>,
    /// Its summary-table entry.
    pub summary: Option<SummaryEntry>,
}

/// Which calibration gives m/z.
#[derive(Debug)]
enum MzSource {
    /// The calibration state of `calibration.sqlite` that covers every spectrum: one m/z model per
    /// spectrum, used as it is. It takes precedence over `Calibrator.ami`.
    #[cfg(feature = "tdf")]
    State(crate::tdf::CalibrationState),
    /// `Calibrator.ami`'s calibration of each spectrum, used as it is. Spectra after the end of
    /// the list have its last one at their temperatures, with the drift settings of their polarity.
    PerSpectrum(
        Vec<TofCalibration>,
        Vec<(PolarityCalibration, DriftSettings)>,
    ),
    /// `Calibrator.ami`'s calibration of each polarity, at each spectrum's temperatures, with
    /// its drift settings.
    PerPolarity(Vec<(PolarityCalibration, DriftSettings)>),
    /// Each spectrum's own calibration, as it is stored.
    Acquisition,
}

/// An opened BAF directory.
pub struct BafDataset {
    fs: Fs,
    dir: PathBuf,
    baf: PathBuf,
    file: SourceFile,
    len: u64,
    writer: Option<String>,
    compressor: Option<String>,
    header: AcquisitionHeader,
    segments: Vec<Segment>,
    spectra: Vec<SpectrumEntry>,
    references: Vec<ReferenceCalibration>,
    /// Why a `Calibrator.ami` that is there was not read.
    ami_doubt: Option<String>,
    mz_source: MzSource,
    index_source: &'static str,
    has_sqlite: bool,
    profile_coding: Option<&'static str>,
    element_code: Option<u32>,
    notes: Vec<String>,
    problems: Vec<String>,
    by_id: HashMap<u32, usize>,
}

/// The function from sample index to m/z of one spectrum.
enum IndexToMz {
    Own(Calibration),
    #[cfg(feature = "tdf")]
    State(crate::tdf::MzModel),
}

impl IndexToMz {
    fn mz(&self, index: f64) -> Result<f64> {
        match self {
            IndexToMz::Own(c) => Ok(c.mz(index)),
            #[cfg(feature = "tdf")]
            IndexToMz::State(m) => m.mz(index).map_err(|e| state_error(&e)),
        }
    }
}

/// `calibration.sqlite` is there and cannot be used.
fn state_error(e: &dyn std::fmt::Display) -> Error {
    Error::unsupported(
        FORMAT_ID,
        format!("calibration.sqlite: {e}"),
        "The m/z of a recalibrated run would be wrong without it; send the file so it can be checked.",
    )
}

impl std::fmt::Debug for BafDataset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BafDataset")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

/// The `.d` directory and `analysis.baf` an input names (the directory or the file).
pub fn locate(fs: &Fs, path: &Path) -> Option<(PathBuf, PathBuf)> {
    if fs.is_dir(path) {
        let baf = fs.find_in_dir(path, "analysis.baf")?;
        return fs.is_file(&baf).then(|| (path.to_path_buf(), baf));
    }
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    (name == "analysis.baf").then(|| {
        let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
        (dir, path.to_path_buf())
    })
}

fn read_exact(file: &SourceFile, path: &Path, at: u64, n: u64) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; usize::try_from(n).map_err(|_| bad("record too large"))?];
    file.read_exact_at(at, &mut buf).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            bad_at(
                at,
                format!("{}: record runs past the end of the file", path.display()),
            )
        } else {
            Error::io(path, e)
        }
    })?;
    Ok(buf)
}

/// The length and tag of the record at `at`.
fn record_head(file: &SourceFile, path: &Path, at: u64, file_len: u64) -> Result<(u64, u32)> {
    let h = read_exact(file, path, at, 8)?;
    let len = u64::from(le_u32(&h, 0).unwrap_or(0));
    let tag = le_u32(&h, 4).unwrap_or(0);
    if len < 8 || at.saturating_add(len) > file_len || tag & 0xFFFF_0000 != super::records::TAG_BASE
    {
        return Err(bad_at(
            at,
            format!("not a BAF record (length {len}, tag {tag:#010x})"),
        ));
    }
    if len > MAX_RECORD {
        return Err(bad_at(at, format!("record of {len} bytes")));
    }
    Ok((len, tag))
}

fn read_record(file: &SourceFile, path: &Path, at: u64, file_len: u64) -> Result<(u32, Vec<u8>)> {
    let (len, tag) = record_head(file, path, at, file_len)?;
    Ok((tag, read_exact(file, path, at, len)?))
}

impl BafDataset {
    /// Open the `.d` directory (or its `analysis.baf`) named by `input`.
    #[allow(clippy::too_many_lines)]
    pub fn open(input: &Input) -> Result<Self> {
        let (path, fs) = (input.path(), input.fs());
        let (dir, baf) = locate(fs, path).ok_or_else(|| {
            Error::Usage(format!(
                "{} is not a Bruker .d directory with analysis.baf",
                path.display()
            ))
        })?;
        let file = fs.open(&baf).map_err(|e| Error::io(&baf, e))?;
        let len = file.size().map_err(|e| Error::io(&baf, e))?;
        let mut notes = Vec::new();
        let mut problems = Vec::new();
        // Leading records: the pointer record, the writer, the compressor, the header.
        let (tag, first) = read_record(&file, &baf, 0, len)?;
        if tag != TAG_POINTERS {
            return Err(bad_at(
                0,
                format!("the first record is {tag:#010x}, not the BAF pointer record"),
            ));
        }
        let pointers = parse_pointers(&first);
        let mut writer = None;
        let mut compressor = None;
        let mut header = None;
        let mut at = first.len() as u64;
        let mut body_start = None;
        while at < len {
            let (rlen, tag) = record_head(&file, &baf, at, len)?;
            match tag {
                TAG_WRITER => {
                    let r = read_exact(&file, &baf, at, rlen)?;
                    writer = Some(cstr(&r, 8, 40)).filter(|s| !s.is_empty());
                }
                TAG_COMPRESSOR => {
                    let r = read_exact(&file, &baf, at, rlen)?;
                    if r.len() > 36 {
                        compressor = Some(cstr(&r, 36, r.len())).filter(|s| !s.is_empty());
                    }
                }
                TAG_ACQUISITION => {
                    let r = read_exact(&file, &baf, at, rlen)?;
                    header = Some(parse_acquisition(&r)?);
                }
                TAG_SEGMENT | TAG_SPECTRUM | TAG_PROFILE | TAG_LINES | TAG_SUMMARY
                | TAG_TRAILER => {
                    body_start = Some(at);
                    break;
                }
                _ => {}
            }
            at += rlen;
        }
        let header = header.ok_or_else(|| bad("no acquisition header record"))?;
        // Record offsets: from the trailer index when the pointer record leads to one,
        // otherwise by walking the chain.
        let mut offsets: BTreeMap<u32, BTreeMap<u32, u64>> = BTreeMap::new();
        let mut summary: Vec<SummaryEntry> = Vec::new();
        let mut index_source = "trailer index";
        let trailer_ok = match pointers {
            Some(Pointers {
                trailer,
                summary: sum,
                ..
            }) if trailer > 0 && trailer < len => match read_record(&file, &baf, trailer, len) {
                Ok((TAG_TRAILER, rec)) => {
                    for (id, off) in parse_trailer(&rec) {
                        if off.saturating_add(8) <= len
                            && let Ok((_, t)) = record_head(&file, &baf, off, len)
                        {
                            offsets.entry(t).or_default().insert(id, off);
                        }
                    }
                    if let Ok((TAG_SUMMARY, srec)) = read_record(&file, &baf, sum, len) {
                        match parse_summary(&srec) {
                            Ok(s) => summary = s,
                            Err(e) => problems.push(format!("summary table: {e}")),
                        }
                    }
                    !offsets.get(&TAG_SPECTRUM).is_none_or(BTreeMap::is_empty)
                }
                _ => false,
            },
            _ => false,
        };
        if !trailer_ok {
            index_source = "record walk";
            offsets.clear();
            let mut at = body_start.unwrap_or(len);
            let mut seen = 0usize;
            while at < len {
                let (rlen, tag) = record_head(&file, &baf, at, len)?;
                if matches!(tag, TAG_SEGMENT | TAG_SPECTRUM | TAG_PROFILE | TAG_LINES) {
                    let id_at = if matches!(tag, TAG_SEGMENT | TAG_SPECTRUM) {
                        16
                    } else {
                        12
                    };
                    let r = read_exact(&file, &baf, at + id_at, 4)?;
                    offsets
                        .entry(tag)
                        .or_default()
                        .insert(le_u32(&r, 0).unwrap_or(0), at);
                } else if tag == TAG_SUMMARY {
                    let r = read_exact(&file, &baf, at, rlen)?;
                    summary = parse_summary(&r).unwrap_or_default();
                }
                at += rlen;
                seen += 1;
                if seen > MAX_RECORDS {
                    return Err(bad("more records than accepted"));
                }
            }
            notes.push("no usable trailer index (an acquisition that did not finish?): the records were walked one by one".into());
        }
        let mut segments = Vec::new();
        for (_, &off) in offsets.get(&TAG_SEGMENT).into_iter().flatten() {
            let (_, r) = read_record(&file, &baf, off, len)?;
            segments.push(parse_segment(&r)?);
        }
        let by_summary: HashMap<u32, SummaryEntry> =
            summary.into_iter().map(|e| (e.id, e)).collect();
        let lines = offsets.get(&TAG_LINES).cloned().unwrap_or_default();
        let profiles = offsets.get(&TAG_PROFILE).cloned().unwrap_or_default();
        let mut spectra = Vec::new();
        for (&id, &off) in offsets.get(&TAG_SPECTRUM).into_iter().flatten() {
            let (_, r) = read_record(&file, &baf, off, len)?;
            let record = parse_spectrum(&r)?;
            if record.id != id {
                problems.push(format!(
                    "the index names spectrum {id} at {off}, the record says {}",
                    record.id
                ));
            }
            spectra.push(SpectrumEntry {
                lines: lines.get(&record.id).copied(),
                profile: profiles.get(&record.id).copied(),
                summary: by_summary.get(&record.id).cloned(),
                offset: off,
                record,
            });
        }
        spectra.sort_by_key(|s| s.record.id);
        let by_id = spectra
            .iter()
            .enumerate()
            .map(|(k, s)| (s.record.id, k))
            .collect();
        let references: Vec<ReferenceCalibration> = header
            .reference_calibrations
            .iter()
            .filter_map(|p| parse_reference(p))
            .collect();
        let mut ds = BafDataset {
            fs: fs.clone(),
            has_sqlite: fs.find_in_dir(&dir, "analysis.sqlite").is_some(),
            dir,
            baf,
            file,
            len,
            writer,
            compressor,
            header,
            segments,
            spectra,
            references,
            ami_doubt: None,
            mz_source: MzSource::Acquisition,
            index_source,
            profile_coding: None,
            element_code: None,
            notes,
            problems,
            by_id,
        };
        // The first profile block's coding and the first centroid block's element code.
        if let Some(off) = ds.spectra.iter().find_map(|s| s.profile) {
            let h = read_exact(&ds.file, &ds.baf, off, 24)?;
            ds.profile_coding = Some(match (h.get(21), h.get(22)) {
                (Some(4), _) => "float32",
                (Some(1), Some(&crate::baf::baf::spectrum::ZLIB_CODING)) => "zlib float32",
                (Some(1), _) => "packed",
                _ => "unknown",
            });
        }
        if let Some(off) = ds.spectra.iter().find_map(|s| s.lines) {
            let h = read_exact(&ds.file, &ds.baf, off, 24)?;
            ds.element_code = le_u32(&h, 20);
        }
        ds.mz_source = match ds.calibration_state(fs)? {
            Some(state) => state,
            None => ds.recalibration(fs),
        };
        match &ds.mz_source {
            #[cfg(feature = "tdf")]
            MzSource::State(s) => ds.notes.push(format!(
                "m/z: calibration state {} ({}) of calibration.sqlite, a recalibration with one calibration per spectrum; vendor exports of recalibrated runs use it",
                s.id(),
                s.source()
            )),
            MzSource::PerSpectrum(..) => ds.notes.push("m/z: the recalibration stored in Calibrator.ami, one calibration per spectrum (a lock-mass calibration by the vendor's processing software); vendor exports of recalibrated runs use it".into()),
            MzSource::PerPolarity(_) => ds.notes.push("m/z: the recalibration stored in Calibrator.ami (applied by the vendor's processing software), scaled to each spectrum's detector temperatures; vendor exports of recalibrated runs use it".into()),
            MzSource::Acquisition => ds.notes.push("m/z: each spectrum's acquisition calibration, as stored".into()),
        }
        Ok(ds)
    }

    fn first_tof(&self) -> Option<TofCalibration> {
        let p = self.spectra.first()?.record.calibration.as_deref()?;
        match parse_payload(p) {
            Ok(Calibration::Tof(c)) => Some(c),
            _ => None,
        }
    }

    /// [`Self::drift_switches`] where a calibration needs them: FT-ICR ones have no temperatures.
    fn switches_for(
        &self,
        list: &[PolarityCalibration],
    ) -> std::result::Result<(bool, bool), String> {
        if list
            .iter()
            .all(|p| matches!(p.constants, Calibration::Ft(_)))
        {
            return Ok((false, false));
        }
        self.drift_switches()
    }

    /// Whether drift compensation is on, and whether it uses only the first temperature.
    fn drift_switches(&self) -> std::result::Result<(bool, bool), String> {
        // A switch every segment list that has it agrees on, 0 or 1.
        let h = &self.header;
        let switch = |name: &str| -> std::result::Result<Option<bool>, String> {
            let Some((id, def)) = h
                .variable_id(name)
                .and_then(|id| Some((id, h.variables.get(&id)?)))
            else {
                return Ok(None);
            };
            let mut found = None;
            for raw in self
                .segments
                .iter()
                .flat_map(|g| &g.lists)
                .filter_map(|l| l.values.get(&id))
            {
                let on = match def.decode(*raw) {
                    Some(0.0) => false,
                    Some(1.0) => true,
                    v => return Err(format!("{name} is {v:?}, not 0 or 1")),
                };
                if *found.get_or_insert(on) != on {
                    return Err(format!("{name} differs between segment lists"));
                }
            }
            Ok(found)
        };
        Ok((
            switch("TOF_SwitchTempCompensation")?
                .ok_or("no TOF_SwitchTempCompensation in the segments")?,
            // Files without the variable (maXis 4G PXD013039) use both sensors.
            switch("TOF_UseOnlyOneTemperature")?.unwrap_or(false),
        ))
    }

    /// The state of `calibration.sqlite` to apply, by the rule of
    /// [`CalibrationState`](crate::tdf::CalibrationState), which pwiz follows for BAF too: the
    /// highest `Id` that covers every spectrum, whatever `Calibrator.ami` holds.
    fn calibration_state(&self, fs: &Fs) -> Result<Option<MzSource>> {
        let Some(path) = fs.find_in_dir(&self.dir, "calibration.sqlite") else {
            return Ok(None);
        };
        // An empty file is an empty database.
        let size = fs.metadata(&path).map_err(|e| state_error(&e))?.len();
        if size == 0 {
            return Ok(None);
        }
        #[cfg(feature = "tdf")]
        if fs.is_local() {
            let ids = self.spectra.iter().map(|s| u64::from(s.record.id));
            let limits = crate::tdf::MetadataLimits::default();
            return crate::tdf::CalibrationState::open_file(&path, limits, ids, false)
                .map(|s| s.map(MzSource::State))
                .map_err(|e| state_error(&e));
        }
        Err(state_error(
            &"it is read only from a local directory, with feature `tdf`",
        ))
    }

    /// The calibrations with the drift settings that bring them to a spectrum's temperatures.
    fn with_settings(
        &self,
        list: Vec<PolarityCalibration>,
    ) -> std::result::Result<Vec<(PolarityCalibration, DriftSettings)>, String> {
        let (enabled, one_sensor) = self.switches_for(&list)?;
        let with_settings = |p: PolarityCalibration| {
            let settings = DriftSettings {
                reference: p.reference,
                gradient: p.gradient,
                enabled,
                one_sensor,
            };
            (p, settings)
        };
        Ok(list.into_iter().map(with_settings).collect())
    }

    fn recalibration(&mut self, fs: &Fs) -> MzSource {
        let Some(p) = fs.find_in_dir(&self.dir, "Calibrator.ami") else {
            return MzSource::Acquisition;
        };
        let size = fs.metadata(&p).map_or(0, |m| m.len());
        if size > MAX_AMI {
            self.ami_doubt = Some(format!("Calibrator.ami of {size} bytes was not read"));
            return MzSource::Acquisition;
        }
        let a = match fs.read(&p) {
            Ok(a) => a,
            Err(e) => {
                self.ami_doubt = Some(format!("Calibrator.ami: {e}"));
                return MzSource::Acquisition;
            }
        };
        match parse_calibrator(&a) {
            Ok(Recalibration::PerSpectrum(list)) if list.len() == self.spectra.len() => {
                MzSource::PerSpectrum(list, Vec::new())
            }
            Ok(Recalibration::LockMassLost {
                calibrated,
                without,
                polarities,
            }) if calibrated.len() + without == self.spectra.len() => {
                match self.with_settings(polarities) {
                    Ok(p) => MzSource::PerSpectrum(calibrated, p),
                    Err(e) => {
                        self.ami_doubt = Some(e);
                        MzSource::Acquisition
                    }
                }
            }
            Ok(
                Recalibration::PerSpectrum(list)
                | Recalibration::LockMassLost {
                    calibrated: list, ..
                },
            ) => {
                self.ami_doubt = Some(format!(
                    "Calibrator.ami holds calibrations for {} spectra of {}",
                    list.len(),
                    self.spectra.len()
                ));
                MzSource::Acquisition
            }
            Ok(Recalibration::PerPolarity(list)) if list.is_empty() => {
                self.notes
                    .push("Calibrator.ami holds no calibration".into());
                MzSource::Acquisition
            }
            Ok(Recalibration::PerPolarity(list)) => match self.with_settings(list) {
                Ok(list) => MzSource::PerPolarity(list),
                Err(e) => {
                    self.ami_doubt = Some(e);
                    MzSource::Acquisition
                }
            },
            Ok(Recalibration::Text) if self.first_tof().is_none() => {
                self.ami_doubt =
                    Some("the older form of Calibrator.ami is unverified for FT-ICR".into());
                MzSource::Acquisition
            }
            Ok(Recalibration::Text) => {
                self.notes.push("Calibrator.ami holds an older form of recalibration, which vendor exports do not use; the acquisition calibration applies".into());
                MzSource::Acquisition
            }
            Err(e) => {
                self.ami_doubt = Some(e.to_string());
                MzSource::Acquisition
            }
        }
    }

    /// The calibration that gives spectrum `k`'s m/z.
    // The reference is the one written with exactly the spectrum's t0: an exact comparison.
    #[allow(clippy::float_cmp)]
    fn calibration_of(&self, k: usize) -> Result<IndexToMz> {
        let s = &self.spectra[k].record;
        let payload = s.calibration.as_deref().ok_or_else(|| {
            Error::unsupported(
                FORMAT_ID,
                format!("spectrum {} without a calibration", s.id),
                "Its m/z cannot be computed; intensities are in `info --view full` only.",
            )
        })?;
        let own = parse_payload(payload).map_err(|e| {
            Error::unsupported(
                FORMAT_ID,
                format!("spectrum {}: {e}", s.id),
                "Only time-of-flight calibrations of kinds 3 and 10 and the FT-ICR calibration are known; send the file so its calibration can be checked.",
            )
        })?;
        let doubt = |what: String| {
            Error::unsupported(
                FORMAT_ID,
                format!("spectrum {}: {what}", s.id),
                "Its m/z would be a guess; send the file so its calibration can be checked.",
            )
        };
        let same = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs();
        // Calibrator.ami recalibrates the samples of this digitizer setting only.
        let other_samples = || {
            doubt(
                "Calibrator.ami is for another delay, time base or transform than the spectrum's"
                    .into(),
            )
        };
        let negative = s.scan_type[0] == 1;
        let polarity_entry = |list: &'_ [(PolarityCalibration, DriftSettings)]| {
            list.iter()
                .find(|(p, _)| p.negative == negative)
                .cloned()
                .ok_or_else(|| doubt("Calibrator.ami holds no calibration for its polarity".into()))
        };
        let Calibration::Tof(own) = own else {
            return match &self.mz_source {
                // pwiz's use of a state for FT-ICR was not verified.
                #[cfg(feature = "tdf")]
                MzSource::State(_) => Err(state_error(&"a recalibrated FT-ICR acquisition")),
                // Used as it is (MSV000088013).
                MzSource::PerPolarity(list) => {
                    let (p, _) = polarity_entry(list)?;
                    match (&p.constants, &own) {
                        (Calibration::Ft(c), Calibration::Ft(o))
                            if c.n_fft == o.n_fft && same(c.f_high, o.f_high) =>
                        {
                            Ok(IndexToMz::Own(p.constants.clone()))
                        }
                        _ => Err(other_samples()),
                    }
                }
                MzSource::PerSpectrum(..) => Err(other_samples()),
                MzSource::Acquisition => match &self.ami_doubt {
                    Some(e) => Err(doubt(e.clone())),
                    None => Ok(IndexToMz::Own(own)),
                },
            };
        };
        // Polarity switching (other time constants within a run) is unverified. (Two
        // spectra of MTBLS7727 differ from it in the last bit of the delay.) Only the delay can
        // differ: segments of one polarity can start their spectra at other times (MSV000095122).
        let first = self
            .first_tof()
            .ok_or_else(|| doubt("the first spectrum has another calibration".into()))?;
        let same_delay = same(own.delay_ns, first.delay_ns);
        let same_polarity = s.scan_type[0] == self.spectra[0].record.scan_type[0];
        if own.kind != first.kind
            || !(same_delay || same_polarity)
            || !same(own.timebase_ns, first.timebase_ns)
            || !same(own.t0_ns, first.t0_ns)
        {
            return Err(doubt(
                "its calibration has another kind, time base or t0 than the first spectrum's, or another delay and polarity (a polarity-switching run?)".into(),
            ));
        }
        // Compared with msconvert for a recalibration per polarity and for none.
        if !same_delay
            && !matches!(
                self.mz_source,
                MzSource::PerPolarity(_) | MzSource::Acquisition
            )
        {
            return Err(doubt(
                "its delay is not the first spectrum's, in a run with a calibration per spectrum"
                    .into(),
            ));
        }
        #[cfg(feature = "tdf")]
        if let MzSource::State(state) = &self.mz_source {
            return state
                .mz_model(u64::from(s.id))
                .map(IndexToMz::State)
                .map_err(|e| state_error(&e));
        }
        if let Some(e) = &self.ami_doubt {
            return Err(doubt(e.clone()));
        }
        let same_samples = |c: &TofCalibration| {
            same(c.delay_ns, own.delay_ns) && same(c.timebase_ns, own.timebase_ns)
        };
        let factor = |settings: &DriftSettings, temperatures: Option<(f64, f64)>| {
            let f = match temperatures {
                Some(t) => settings.factor(t),
                None if !settings.enabled => 1.0,
                None => f64::NAN,
            };
            if f.is_finite() && f > 0.0 {
                return Ok(f);
            }
            Err(doubt(
                "the recalibration cannot be brought to its temperatures, which are not stored"
                    .into(),
            ))
        };
        let calibration = match &self.mz_source {
            MzSource::PerSpectrum(list, polarities) => {
                let mut c = match list.get(k).or(list.last()) {
                    Some(c) if same_samples(c) => c.clone(),
                    _ => return Err(other_samples()),
                };
                if k >= list.len() {
                    // After the last lock mass, as msconvert has it (compact MSV000102129).
                    let last = list.len().checked_sub(1).map(|k| &self.spectra[k].record);
                    if last.is_none_or(|l| l.scan_type[0] != s.scan_type[0]) {
                        return Err(doubt(
                            "it follows the last lock mass, which is of a spectrum of the other polarity".into(),
                        ));
                    }
                    let (_, settings) = polarity_entry(polarities)?;
                    let f =
                        factor(&settings, own.temperatures)? / factor(&settings, c.temperatures)?;
                    c.k *= f;
                    c.q /= f;
                }
                c
            }
            MzSource::PerPolarity(list) => {
                let (p, settings) = polarity_entry(list)?;
                // Made on the first segment's samples; the delay is the spectrum's own.
                let mut c = match p.constants {
                    Calibration::Tof(c)
                        if same(c.delay_ns, first.delay_ns)
                            && same(c.timebase_ns, own.timebase_ns) =>
                    {
                        c
                    }
                    _ => return Err(other_samples()),
                };
                if !same_delay {
                    c.delay_ns = own.delay_ns;
                }
                let f = factor(&settings, own.temperatures)?;
                c.k *= f;
                c.q /= f;
                c
            }
            // The stored K and Q hold the drift compensation of the acquisition software. In some
            // spectra they belong to the temperatures of the spectrum before (up to 4e-8 from the
            // constants at their own); the vendor library uses them as they are.
            _ => own,
        };
        Ok(IndexToMz::Own(Calibration::Tof(calibration)))
    }

    fn defs_value(&self, k: usize, name: &str) -> Option<f64> {
        let h = &self.header;
        variable(
            &self.spectra[k].record.variables,
            &h.variables,
            h.variable_id(name),
        )
    }

    /// The scan window of spectrum `k`: `Mode_ScanBegin`/`Mode_ScanEnd` from its segment's
    /// variable list (TOF files), else `MW_low`/`MW_high` from the spectrum's own variables or
    /// its segment's list (FT-ICR files such as the apex-Qe `CsI_Pos_0_G1_000003.d`, whose
    /// segment has no lists). The values are returned as stored; Bruker's BAF2SQL reports
    /// `MW_low` 346.508 as 347.
    fn scan_window(&self, k: usize) -> Option<[f64; 2]> {
        self.segment_window(k, "Mode_ScanBegin", "Mode_ScanEnd")
            .or_else(|| {
                Some([
                    self.defs_value(k, "MW_low")?,
                    self.defs_value(k, "MW_high")?,
                ])
            })
            .or_else(|| self.segment_window(k, "MW_low", "MW_high"))
    }

    /// Variables `begin` and `end` from the variable list of spectrum `k`'s segment.
    fn segment_window(&self, k: usize, begin: &str, end: &str) -> Option<[f64; 2]> {
        let s = &self.spectra[k].record;
        let h = &self.header;
        let (b, e) = (h.variable_id(begin)?, h.variable_id(end)?);
        let seg = self.segments.iter().find(|g| g.number == s.segment)?;
        let lists = seg
            .lists
            .iter()
            .find(|l| l.scan_type == s.scan_type)
            .map_or(&seg.lists[..], std::slice::from_ref);
        // No list has the scan type of MS/MS spectra: the lists must then agree.
        let window = |l: &SegmentList| -> Option<[f64; 2]> {
            Some([
                h.variables.get(&b)?.decode(*l.values.get(&b)?)?,
                h.variables.get(&e)?.decode(*l.values.get(&e)?)?,
            ])
        };
        let first = window(lists.first()?)?;
        lists
            .iter()
            .all(|l| window(l) == Some(first))
            .then_some(first)
    }

    /// Fail when any spectrum's m/z calibration is not known, as reading that spectrum would.
    #[doc(hidden)]
    pub fn check_calibrations(&self) -> Result<()> {
        (0..self.spectra.len()).try_for_each(|k| self.calibration_of(k).map(drop))
    }

    /// The header fields of spectrum `k` (no peaks).
    #[allow(clippy::many_single_char_names)]
    fn header_of(&self, k: usize) -> Spectrum {
        let e = &self.spectra[k];
        let s = &e.record;
        let mut sp = Spectrum {
            index: k as u64,
            scan_number: u64::from(s.id),
            ms_level: s.ms_level(),
            rt_s: Some(f64::from(s.rt_ms) * 0.001),
            polarity: match s.scan_type[0] {
                0 => "positive",
                1 => "negative",
                _ => "unknown",
            }
            .into(),
            native_id: Some(format!("scan={}", s.id)),
            ..Spectrum::default()
        };
        if let Some(&p) = s.precursors.last() {
            let p = f64::from(p);
            sp.precursor_mz = Some(p);
            let res = self.defs_value(k, "Quadrupole_IsolationResolution_Act");
            let half = res.filter(|v| *v > 0.0).map_or(1.0, |v| v / 2.0);
            sp.isolation_window_mz = Some([p - half, p + half]);
            sp.collision_energy = self.defs_value(k, "Collision_Energy_Act");
            let h = &self.header;
            if let Some(id) = h.variable_id("MSMS_FragmentationMode_Act")
                && let (Some(def), Some(raw)) = (h.variables.get(&id), s.variables.get(&id))
                && let Some(v) = def.decode(*raw)
            {
                sp.activation = def.text_of(v).map(|t| t.to_ascii_uppercase());
            }
            // 0 = not determined; the vendor library reports any other value as the charge.
            if let Some(c) = self.defs_value(k, "MSMS_PreCursorChargeState")
                && c > 0.0
                && c.fract() == 0.0
                && c <= f64::from(i32::MAX)
            {
                sp.precursor_charge = Some(c as i32);
            }
            if s.precursors.len() > 1 {
                sp.extra.insert(
                    "precursors".into(),
                    json!(
                        s.precursors
                            .iter()
                            .map(|&v| f64::from(v))
                            .collect::<Vec<_>>()
                    ),
                );
            }
        }
        sp.scan_window_mz = self.scan_window(k);
        if let Some(sm) = &e.summary {
            sp.total_ion_current = Some(f64::from(sm.stats[4]));
            sp.base_peak_intensity = Some(f64::from(sm.stats[3]));
        }
        sp.centroided = e.profile.is_none();
        sp.extra.insert("segment".into(), json!(s.segment));
        sp.extra
            .insert("scan_mode_code".into(), json!(s.scan_type[2]));
        sp
    }

    fn spectrum_of(&mut self, k: usize, view: SpectrumView) -> Result<Spectrum> {
        let mut sp = self.header_of(k);
        let e = self.spectra[k].clone();
        let cal = self.calibration_of(k)?;
        let use_profile = view == SpectrumView::Primary && e.profile.is_some();
        if use_profile {
            let off = e.profile.unwrap_or_default();
            let (_, r) = read_record(&self.file, &self.baf, off, self.len)?;
            let (id, v) = parse_profile(&r)?;
            if id != e.record.id {
                return Err(bad_at(
                    off,
                    format!(
                        "profile block of spectrum {id} where {} was expected",
                        e.record.id
                    ),
                ));
            }
            sp.mz = (0..v.len())
                .map(|i| cal.mz(i as f64))
                .collect::<Result<_>>()?;
            sp.intensity = v.iter().map(|&x| x as f32).collect();
            sp.centroided = false;
        } else if let Some(off) = e.lines {
            let (_, r) = read_record(&self.file, &self.baf, off, self.len)?;
            let b = parse_lines(&r)?;
            if b.id != e.record.id {
                return Err(bad_at(
                    off,
                    format!(
                        "centroid block of spectrum {} where {} was expected",
                        b.id, e.record.id
                    ),
                ));
            }
            sp.mz = b
                .position
                .iter()
                .map(|&x| cal.mz(x))
                .collect::<Result<_>>()?;
            sp.intensity = b.intensity.iter().map(|&x| x as f32).collect();
            sp.centroided = true;
            if sp.total_ion_current.is_none() {
                sp.total_ion_current = Some(f64::from(b.stats[4]));
                sp.base_peak_intensity = Some(f64::from(b.stats[3]));
            }
        } else {
            sp.centroided = true;
        }
        if sp.mz.windows(2).any(|w| w[1] < w[0]) {
            let mut idx: Vec<usize> = (0..sp.mz.len()).collect();
            idx.sort_by(|&a, &b| sp.mz[a].total_cmp(&sp.mz[b]));
            sp.mz = idx.iter().map(|&i| sp.mz[i]).collect();
            sp.intensity = idx.iter().map(|&i| sp.intensity[i]).collect();
        }
        if let Some((i, _)) = sp
            .intensity
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
        {
            sp.base_peak_mz = sp.mz.get(i).copied();
        }
        Ok(sp)
    }

    fn spectra_info(&self) -> SpectraInfo {
        let levels: BTreeSet<u32> = self.spectra.iter().map(|s| s.record.ms_level()).collect();
        let rts: Vec<f64> = self
            .spectra
            .iter()
            .map(|s| f64::from(s.record.rt_ms) * 0.001)
            .collect();
        let h = &self.header;
        let mut extra = BTreeMap::new();
        if let Some((t, off)) = &h.started_utc {
            extra.insert("acquired_utc".into(), json!(format!("{t}Z")));
            extra.insert("utc_offset_minutes".into(), json!(off));
        }
        for (k, key) in [(5, "method"), (8, "sample_name")] {
            if let Some(v) = h.string(k) {
                extra.insert(key.into(), json!(v));
            }
        }
        if let Some(n) = &h.analysis_name {
            extra.insert("analysis_name".into(), json!(n));
        }
        extra.insert("writer".into(), json!(self.writer));
        extra.insert("compressor".into(), json!(self.compressor));
        extra.insert("segments".into(), json!(self.segments.len()));
        extra.insert(
            "profile_spectra".into(),
            json!(self.spectra.iter().filter(|s| s.profile.is_some()).count()),
        );
        extra.insert("calibration".into(), json!(self.first_calibration_name()));
        extra.insert(
            "mz_calibration_source".into(),
            json!(match self.mz_source {
                #[cfg(feature = "tdf")]
                MzSource::State(_) => "calibration.sqlite",
                MzSource::PerSpectrum(..) | MzSource::PerPolarity(_) => "Calibrator.ami",
                MzSource::Acquisition => "acquisition",
            }),
        );
        extra.insert("index_source".into(), json!(self.index_source));
        if let Some(c) = self.profile_coding {
            extra.insert("profile_coding".into(), json!(c));
        }
        if let Some(c) = self.element_code {
            extra.insert("centroid_element_code".into(), json!(c));
        }
        let pols: BTreeSet<&str> = self
            .spectra
            .iter()
            .map(|s| match s.record.scan_type[0] {
                0 => "positive",
                1 => "negative",
                _ => "unknown",
            })
            .collect();
        extra.insert("polarities".into(), json!(pols));
        extra.insert("analysis_sqlite".into(), json!(self.has_sqlite));
        SpectraInfo {
            index: 0,
            name: h.analysis_name.clone(),
            scan_count: self.spectra.len() as u64,
            ms_levels: levels.into_iter().collect(),
            rt_range_s: (!rts.is_empty()).then(|| {
                [
                    rts.iter().copied().fold(f64::INFINITY, f64::min),
                    rts.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                ]
            }),
            instrument: Some(InstrumentInfo {
                manufacturer: Some("Bruker".into()),
                model: h.string(1).map(|s| s.trim().to_string()),
                software: h.string(3).map(str::to_string),
                software_version: h.string(4).map(str::to_string),
                detector: None,
            }),
            extra,
        }
    }

    fn first_calibration_name(&self) -> Option<String> {
        let p = self.spectra.first()?.record.calibration.as_deref()?;
        Some(match parse_payload(p) {
            Ok(c) => c.name(),
            Err(e) => format!("not read ({e})"),
        })
    }

    fn check_impl(&mut self, full: bool) -> CheckReport {
        let mut r = CheckReport::new(self.dir.display().to_string(), FORMAT_ID);
        r.performed("analysis.baf: pointer record, acquisition header, segments and every spectrum record, located through the trailer index (or by walking the records)");
        for p in self.problems.clone() {
            r.push(Finding::warning("index", p));
        }
        let missing = self.spectra.iter().filter(|s| s.lines.is_none()).count();
        if missing > 0 {
            r.push(Finding::warning(
                "missing_blocks",
                format!("{missing} spectra have no centroid block"),
            ));
        }
        let ids: Vec<u32> = self.spectra.iter().map(|s| s.record.id).collect();
        if ids.windows(2).any(|w| w[0].checked_add(1) != Some(w[1])) {
            r.push(Finding::warning("gaps", "spectrum ids are not consecutive"));
        }
        r.performed(
            "summary table: retention time and segment of every spectrum agree with its record",
        );
        let disagree = self
            .spectra
            .iter()
            .filter(|s| {
                s.summary
                    .as_ref()
                    .is_some_and(|m| m.rt_ms != s.record.rt_ms || m.segment != s.record.segment)
            })
            .count();
        if disagree > 0 {
            r.push(Finding::error(
                "summary_mismatch",
                format!("{disagree} spectra disagree with the summary table"),
            ));
        }
        r.performed("calibration: every spectrum's calibration is of a known kind");
        let unknown = (0..self.spectra.len())
            .filter(|&k| self.calibration_of(k).is_err())
            .count();
        if unknown > 0 {
            r.push(Finding::warning(
                "calibration",
                format!(
                    "{unknown} spectra have a calibration that is not read (their m/z are refused)"
                ),
            ));
        }
        if full {
            r.performed(
                "every spectrum: the centroid and profile blocks decode to their declared counts",
            );
            let mut bad_blocks = 0usize;
            for k in 0..self.spectra.len() {
                for view in [SpectrumView::Centroid, SpectrumView::Primary] {
                    if let Err(e) = self.spectrum_of(k, view) {
                        if matches!(e, Error::Unsupported { .. }) {
                            continue;
                        }
                        bad_blocks += 1;
                        if bad_blocks <= 3 {
                            r.push(Finding::error("bad_block", e.to_string()));
                        }
                    }
                }
            }
            if bad_blocks > 3 {
                r.push(Finding::error(
                    "bad_block",
                    format!("{bad_blocks} blocks do not decode"),
                ));
            }
        }
        r
    }
}

/// What OpenReadout's `Dataset` trait offers, as inherent methods (the trait is not carried).
impl BafDataset {
    /// Header-only summary of the directory: one run of spectra.
    pub fn info(&self) -> Result<FileInfo> {
        Ok(FileInfo {
            path: self.dir.display().to_string(),
            size_bytes: self.len,
            format: FORMAT_ID.into(),
            format_version: self.writer.clone(),
            spectra: vec![self.spectra_info()],
            notes: self.notes.clone(),
        })
    }

    /// The vendor's own metadata: header strings, variable definitions, segments, calibrations.
    pub fn vendor_metadata(&self) -> Result<Value> {
        let h = &self.header;
        let names = [
            "source_path",
            "instrument",
            "operator",
            "acquisition_software",
            "acquisition_software_version",
            "method",
            "version",
            "role",
            "sample_name",
        ];
        let strings: serde_json::Map<String, Value> = h
            .strings
            .iter()
            .enumerate()
            .filter(|(k, _)| *k != 2)
            .map(|(k, v)| {
                (
                    names
                        .get(k)
                        .map_or_else(|| format!("string_{k}"), |s| (*s).to_string()),
                    json!(v),
                )
            })
            .collect();
        let segments: Vec<Value> = self
            .segments
            .iter()
            .map(|g| {
                json!({"number": g.number, "lists": g.lists.iter().map(|l| {
                    let vals: serde_json::Map<String, Value> = l.values.iter().filter_map(|(id, raw)| {
                        let d = h.variables.get(id)?;
                        Some((d.name.clone(), json!(d.decode(*raw))))
                    }).collect();
                    json!({"scan_type": l.scan_type, "values": vals})
                }).collect::<Vec<_>>()})
            })
            .collect();
        Ok(json!({
            "writer": self.writer,
            "compressor": self.compressor,
            "acquired_utc": h.started_utc.as_ref().map(|(t, _)| format!("{t}Z")),
            "utc_offset_minutes": h.started_utc.as_ref().map(|(_, o)| o),
            "strings": strings,
            "variable_definitions": h.variables_json(),
            "segments": segments,
            "reference_calibrations": self.references.iter().map(|r| json!({
                "t0_ns": r.t0_ns, "k": r.k, "q": r.q, "reference_temperatures": [r.reference.0, r.reference.1],
                "gradients_ppm_per_degree": [r.gradient.0, r.gradient.1],
            })).collect::<Vec<_>>(),
            "drift_compensation": self.drift_switches().ok().map(|(enabled, one_sensor)| json!({"enabled": enabled, "one_sensor": one_sensor})),
        }))
    }

    /// Where each summary field came from.
    pub fn provenance(&self) -> ProvenanceMap {
        let mut p = ProvenanceMap::new();
        for k in [
            "spectra[0].scan_count",
            "spectra[0].ms_levels",
            "spectra[0].rt_range_s",
            "spectra[0].instrument",
            "spectra[0].extra",
        ] {
            p.insert(k.into(), Source::Inferred);
        }
        p
    }

    /// The structural elements of the directory: the file and its spectrum records.
    pub fn entries(&self) -> Result<Vec<LsEntry>> {
        let rel = |p: &Path| p.strip_prefix(&self.dir).unwrap_or(p).display().to_string();
        let mut out = vec![LsEntry {
            kind: "file".into(),
            name: rel(&self.baf),
            offset: None,
            size: Some(self.len),
            image: None,
            details: json!({"index": self.index_source}),
        }];
        for (k, s) in self.spectra.iter().enumerate().take(2000) {
            out.push(LsEntry {
                kind: "spectrum".into(),
                name: format!("spectrum {}", s.record.id),
                offset: Some(s.offset),
                size: None,
                image: None,
                details: json!({"index": k, "ms_level": s.record.ms_level(), "rt_ms": s.record.rt_ms,
                                "lines_at": s.lines, "profile_at": s.profile}),
            });
        }
        Ok(out)
    }

    /// Integrity check that also decodes every block.
    pub fn check(&mut self) -> Result<CheckReport> {
        Ok(self.check_impl(true))
    }

    /// Integrity check of the headers and index only.
    pub fn check_headers(&mut self) -> Result<CheckReport> {
        Ok(self.check_impl(false))
    }

    /// Spectrum `spectrum` (zero-based) of run `index` (always 0), primary view.
    pub fn read_spectrum(&mut self, index: u32, spectrum: u64) -> Result<Spectrum> {
        self.read_spectrum_view(index, spectrum, SpectrumView::Primary)
    }

    /// Spectrum `spectrum` of run `index` in the given view.
    pub fn read_spectrum_view(
        &mut self,
        index: u32,
        spectrum: u64,
        view: SpectrumView,
    ) -> Result<Spectrum> {
        if index != 0 {
            return Err(Error::Usage(format!(
                "run {index} does not exist (a BAF .d holds one run, 0)"
            )));
        }
        let k = usize::try_from(spectrum)
            .ok()
            .filter(|&k| k < self.spectra.len())
            .ok_or_else(|| {
                Error::Usage(format!(
                    "spectrum {spectrum} out of range (0..{})",
                    self.spectra.len()
                ))
            })?;
        self.spectrum_of(k, view)
    }

    /// MS level of every spectrum of run `run`.
    pub fn spectrum_ms_levels(&mut self, run: u32) -> Result<Option<Vec<u32>>> {
        Ok((run == 0).then(|| self.spectra.iter().map(|s| s.record.ms_level()).collect()))
    }

    /// Zero-based index of the spectrum whose id is `scan_number`.
    pub fn find_spectrum(&mut self, run: u32, scan_number: u64) -> Result<Option<u64>> {
        if run != 0 {
            return Ok(None);
        }
        let id = u32::try_from(scan_number).ok();
        Ok(Some(
            id.and_then(|id| self.by_id.get(&id).copied())
                .map(|k| k as u64)
                .ok_or_else(|| Error::Usage(format!("no spectrum with id {scan_number}")))?,
        ))
    }

    /// Call `visit` with each spectrum's header (no arrays) from index `first` until it returns
    /// false.
    pub fn visit_scan_headers(
        &mut self,
        run: u32,
        first: u64,
        visit: &mut dyn FnMut(Spectrum) -> bool,
    ) -> Result<bool> {
        if run != 0 {
            return Err(Error::Usage(format!(
                "run {run} out of range (a BAF .d holds one run)"
            )));
        }
        for k in (first as usize)..self.spectra.len() {
            if !visit(self.header_of(k)) {
                break;
            }
        }
        Ok(true)
    }

    /// The files of the directory this reader reads.
    pub fn member_files(&self) -> Vec<PathBuf> {
        let mut out = vec![self.baf.clone()];
        for n in ["Calibrator.ami", "analysis.baf_idx", "analysis.baf_xtr"] {
            if let Some(p) = self.fs.find_in_dir(&self.dir, n) {
                out.push(p);
            }
        }
        out
    }
}
