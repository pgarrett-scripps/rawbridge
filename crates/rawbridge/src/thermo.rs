//! Thermo `.raw`, read directly through rawbridge-thermo.
//!
//! The file structure (scan index, events, trailers) is parsed once and shared; each reading
//! thread borrows its own file handle from a small pool, so `get` takes `&self` and the run is
//! `Send + Sync` without a lock around the decoding.

use crate::spectrum::{Dissociation, MassAnalyzer, Polarity, Precursor, Spectrum, SpectrumType};
use crate::{Backend, Error, ErrorKind, Remarks, Result, Settings, ThermoSettings};
use crate::{instrument, thermo_terms};
use rawbridge_cv::{CVID, CVID_Unknown, MS_FAIMS_compensation_voltage, MS_PDA};
use rawbridge_thermo::pwiz::{InstrumentModelType, MassAnalyzerType};
use rawbridge_thermo::{
    OpenOptions, PrecursorInfo, RawFileReader, ScanMetadata, ScanMode, scan_metadata,
    try_extract_spectrum_into,
};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub(crate) struct ThermoBackend {
    path: PathBuf,
    raw: RawFileReader,
    settings: ThermoSettings,
    /// [`Settings::decode_ms1`].
    decode_ms1: bool,
    /// `Settings::peak_picking`, for scans the file stores no centroids for.
    #[cfg(feature = "msc")]
    picker: Option<crate::msc::PeakPicker>,
    handles: Mutex<Vec<BufReader<File>>>,
    /// Scan index (0-based, in the file) of each spectrum of the run.
    scans: Vec<u32>,
    /// Scan index of each full MS1 scan, ascending.
    surveys: Vec<u32>,
    /// Scans in the file, by type, and the SIM scans left out.
    by_type: std::collections::BTreeMap<String, usize>,
    sim_left_out: usize,
    /// Spectra of the photodiode array detectors.
    pda_spectra: usize,
    /// The instrument model as pwiz parses it, and the last analyzer of each instrument
    /// configuration msconvert writes for it (for `Spectrum::mass_analyzer`).
    pwiz_model: rawbridge_thermo::pwiz::InstrumentModelType,
    configured_analyzers: Vec<rawbridge_thermo::pwiz::MassAnalyzerType>,
    /// The event whose calibration each scan's profile has, for `profile_calibration = "msconvert"`.
    msconvert_calibration: Option<Vec<u32>>,
    /// The Thermo adapter's spectrum list, for `precursors = "msconvert"`.
    #[cfg(feature = "thermo-msconvert")]
    msconvert: Option<rawbridge_msdata::model::SpectrumListPtr>,
}

/// See [`crate::read_run_info`].
pub(crate) fn read_run_info(path: &Path) -> Result<crate::RunInfo> {
    let mut warnings = Vec::new();
    let head = rawbridge_thermo::read_run_head(path, &mut warnings)
        .map_err(|e| thermo_error(path, None, e))?;
    for warning in warnings {
        crate::print_warning(&warning);
    }
    let mut info = head.info;
    describe_instrument(&mut info, head.model, None, head.has_pda);
    Ok(info)
}

/// Add the instrument as PSI-MS terms, from the tables `rawbridge convert` uses. `first` is the
/// ionization and the analyzer of the first scan, when the scans are read.
fn describe_instrument(
    info: &mut crate::RunInfo,
    model: InstrumentModelType,
    first: Option<(CVID, MassAnalyzerType)>,
    has_pda: bool,
) {
    // msconvert writes "Orbitrap Exploris 480" for an Orbitrap GC
    let written = (model != InstrumentModelType::Orbitrap_GC)
        .then(|| thermo_terms::translate_as_instrument_model(model));
    info.instrument_model_term = written.and_then(instrument::model_term);
    let source = first.map_or(CVID_Unknown, |(ionization, _)| ionization);
    let mut configurations: Vec<Vec<CVID>> = Vec::new();
    for parts in thermo_terms::configurations_of_model(model) {
        // a detector alone has no ion source
        let with_source = parts.first().is_some_and(|&(_, order)| order > 1);
        let source = with_source.then_some(source);
        configurations.push(
            source
                .into_iter()
                .chain(parts.iter().map(|p| p.0))
                .collect(),
        );
    }
    if configurations.is_empty()
        && let Some((ionization, analyzer)) = first
    {
        let parts = thermo_terms::configuration_of_analyzer(analyzer);
        let parts = parts.map_or(Vec::new(), |(analyzer, detector)| vec![analyzer, detector]);
        configurations.push([vec![ionization], parts].concat());
    }
    if has_pda && !configurations.iter().any(|c| c.contains(&MS_PDA)) {
        configurations.push(vec![MS_PDA]);
    }
    info.instrument_configurations = configurations
        .into_iter()
        .filter_map(instrument::configuration)
        .collect();
}

/// A rawbridge-thermo error, kept typed: the source to downcast and its category.
fn thermo_error(path: &Path, index: Option<usize>, e: rawbridge_thermo::Error) -> Error {
    use rawbridge_thermo::ErrorKind as K;
    let kind = match e.kind() {
        K::Io => ErrorKind::Io,
        K::Corrupt => ErrorKind::Corrupt,
        K::Unsupported => ErrorKind::Unsupported,
        K::InvalidInput => ErrorKind::InvalidInput,
        _ => ErrorKind::Other,
    };
    if ends_early(path, &e) {
        return Error::Truncated {
            path: path.to_path_buf(),
            format: crate::Format::Thermo,
            index,
            detail: e.to_string(),
            source: Some(Box::new(e)),
        };
    }
    Error::Decode {
        path: path.to_path_buf(),
        format: crate::Format::Thermo,
        index,
        kind,
        source: Box::new(e),
    }
}

/// Whether `e` is a read past the end of the file, not of a record inside it.
fn ends_early(path: &Path, e: &rawbridge_thermo::Error) -> bool {
    use rawbridge_thermo::Error as E;
    let end = match e.root_cause() {
        E::UnexpectedEof { offset, needed } => offset.saturating_add(*needed as u64),
        E::AllocationTooLarge {
            offset, requested, ..
        } => offset.saturating_add(*requested),
        _ => return false,
    };
    std::fs::metadata(path).is_ok_and(|file| end > file.len())
}

/// The analyzer of the scan at `idx`, as the Thermo adapter has it: the scan event's, with the two
/// kinds of scan whose events have code 6, "any": SRM scans are a triple quadrupole's, LCQ scans an
/// ion trap's.
fn scan_analyzer(raw: &RawFileReader, idx: u32) -> Option<rawbridge_thermo::Analyzer> {
    raw.scan_analyzer(idx as usize).or_else(|| {
        let preamble = &raw.scan_event_at(idx as usize)?.preamble;
        (preamble.scan_type() == Some(rawbridge_thermo::ScanType::Srm)
            && preamble.bytes.get(40) == Some(&6))
        .then_some(rawbridge_thermo::Analyzer::TQMS)
    })
}

impl ThermoBackend {
    pub(crate) fn open(path: &Path, settings: &Settings) -> Result<Self> {
        #[cfg(feature = "msc")]
        let picker = crate::msc::peak_picker(&settings.peak_picking)?;
        // the picker is part of the msconvert layer, which every other format brings in
        #[cfg(not(feature = "msc"))]
        if settings.peak_picking.enabled {
            return Err(Error::FeatureDisabled {
                path: path.to_path_buf(),
                format: crate::Format::Thermo,
                feature: "thermo-msconvert",
            });
        }
        let decode_ms1 = settings.decode_ms1;
        let settings = &settings.thermo;
        let io = |source| Error::Io {
            path: path.to_path_buf(),
            source,
        };
        let mut source = BufReader::new(File::open(path).map_err(io)?);
        let raw = RawFileReader::open_with(&mut source, OpenOptions::default())
            .map_err(|e| thermo_error(path, None, e))?;
        let mut scans = Vec::with_capacity(raw.num_scans as usize);
        let mut by_type = std::collections::BTreeMap::new();
        let mut sim_left_out = 0;
        let mut surveys = Vec::new();
        for idx in 0..raw.num_scans {
            let event = raw.scan_event_at(idx as usize);
            let kind = event.and_then(|e| e.preamble.scan_type());
            if kind == Some(rawbridge_thermo::ScanType::Full)
                && event.and_then(|e| e.preamble.ms_power()) == Some(rawbridge_thermo::MsPower::Ms1)
            {
                surveys.push(idx);
            }
            *by_type
                .entry(kind.map_or_else(|| "unknown".to_string(), |k| format!("{k:?}")))
                .or_default() += 1;
            if !settings.include_sim && kind == Some(rawbridge_thermo::ScanType::Sim) {
                sim_left_out += 1;
                continue;
            }
            scans.push(idx);
        }
        let msconvert_calibration = match settings.profile_calibration {
            crate::ThermoCalibration::Scan => None,
            crate::ThermoCalibration::Msconvert => Some(
                rawbridge_thermo::msconvert_calibration_events(&raw.scan_events),
            ),
        };
        let pda_spectra = pda_spectra(&raw, &mut source);
        let msconvert = match settings.precursors {
            crate::ThermoPrecursors::Reader => None,
            crate::ThermoPrecursors::Msconvert => Some(msconvert_list(path)?),
        };
        #[cfg(not(feature = "thermo-msconvert"))]
        let _: Option<()> = msconvert;
        let pwiz_model = raw.pwiz_instrument_model();
        let first_analyzer =
            rawbridge_thermo::pwiz::mass_analyzer_type(scan_analyzer(&raw, 0), pwiz_model);
        let configured_analyzers =
            rawbridge_thermo::pwiz::configured_analyzers(pwiz_model, first_analyzer);
        Ok(ThermoBackend {
            path: path.to_path_buf(),
            raw,
            settings: settings.clone(),
            decode_ms1,
            #[cfg(feature = "msc")]
            picker,
            handles: Mutex::new(vec![source]),
            scans,
            surveys,
            by_type,
            sim_left_out,
            pda_spectra,
            pwiz_model,
            configured_analyzers,
            msconvert_calibration,
            #[cfg(feature = "thermo-msconvert")]
            msconvert,
        })
    }

    /// The analyzer msconvert writes for spectrum `index`: the scan event's analyzer as pwiz
    /// translates it, when one of the run's instrument configurations ends in it
    /// (`rawbridge_thermo::pwiz`, shared with the Thermo adapter).
    fn mass_analyzer(&self, index: usize) -> Option<MassAnalyzer> {
        use rawbridge_thermo::pwiz::{self, MassAnalyzerType as T};
        let analyzer = scan_analyzer(&self.raw, *self.scans.get(index)?);
        let scan = pwiz::mass_analyzer_type(analyzer, self.pwiz_model);
        Some(
            match pwiz::scan_configuration_analyzer(scan, &self.configured_analyzers) {
                T::Orbitrap => MassAnalyzer::Orbitrap,
                T::Fticr => MassAnalyzer::Fticr,
                T::Tof => MassAnalyzer::Tof,
                T::Astral => MassAnalyzer::Astral,
                T::LinearIonTrap => MassAnalyzer::RadialEjectionLinearIonTrap,
                T::QuadrupoleIonTrap => MassAnalyzer::QuadrupoleIonTrap,
                T::SingleQuadrupole | T::TripleQuadrupole => MassAnalyzer::Quadrupole,
                T::MagneticSector => MassAnalyzer::MagneticSector,
                _ => return None,
            },
        )
    }

    /// As the Thermo adapter, and so msconvert, has it.
    fn spectrum_type(&self, index: usize, ms_level: u8) -> Option<SpectrumType> {
        let event = self.raw.scan_event_at(*self.scans.get(index)? as usize)?;
        Some(match event.preamble.scan_type() {
            Some(rawbridge_thermo::ScanType::Sim) => SpectrumType::Sim,
            Some(rawbridge_thermo::ScanType::Srm) => SpectrumType::Srm,
            _ if ms_level == 1 => SpectrumType::Ms1,
            _ => SpectrumType::Msn,
        })
    }

    fn take_handle(&self) -> Result<BufReader<File>> {
        let pooled = self
            .handles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop();
        match pooled {
            Some(h) => Ok(h),
            None => File::open(&self.path)
                .map(BufReader::new)
                .map_err(|source| Error::Io {
                    path: self.path.clone(),
                    source,
                }),
        }
    }

    fn give_handle(&self, h: BufReader<File>) {
        self.handles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(h);
    }

    fn metadata(&self, index: usize) -> Result<ScanMetadata> {
        let idx = *self.scans.get(index).ok_or(Error::IndexOutOfRange {
            index,
            len: self.len(),
        })?;
        rawbridge_thermo::check_scan_event(&self.raw, idx)
            .map_err(|e| thermo_error(&self.path, Some(index), e))?;
        scan_metadata(&self.raw, idx).ok_or(Error::Spectrum {
            path: self.path.clone(),
            index,
            message: "no scan index entry or scan event".into(),
        })
    }
}

impl ThermoBackend {
    /// A profile scan as msconvert writes it, but for [`ThermoSettings::profile_calibration`]: the stored bins plus the zero-intensity bins
    /// RawFileReader adds around each chunk (`Profile::padded_mz_intensity`, shared with
    /// the Thermo adapter). `None` when the packet has no profile block.
    #[allow(clippy::type_complexity)]
    fn padded_profile(
        &self,
        handle: &mut BufReader<File>,
        meta: &ScanMetadata,
        index: usize,
    ) -> Option<Result<(Vec<f64>, Vec<f64>)>> {
        let packet = match self.raw.read_scan(handle, meta.scan_number) {
            Ok(p) => p,
            Err(e) => return Some(Err(thermo_error(&self.path, Some(index), e))),
        };
        let event = match &self.msconvert_calibration {
            Some(events) => events.get(meta.index).map_or(meta.index, |&e| e as usize),
            None => meta.index,
        };
        let coefficients = self
            .raw
            .scan_events
            .get(event)
            .map_or(&[][..], |e| &e.coefficients[..]);
        packet.profile.as_ref().map(|p| {
            rawbridge_thermo::validate_profile_calibration(coefficients, meta.analyzer)
                .map_err(|e| thermo_error(&self.path, Some(index), e))?;
            p.padded_mz_intensity(coefficients)
                .map_err(|message| Error::Decode {
                    path: self.path.clone(),
                    format: crate::Format::Thermo,
                    index: Some(index),
                    kind: ErrorKind::Corrupt,
                    source: message.into(),
                })
        })
    }
}

impl Backend for ThermoBackend {
    fn len(&self) -> usize {
        self.scans.len()
    }

    fn describe(&self, report: &mut crate::ReadReport) {
        if self.sim_left_out > 0 {
            report.excluded.insert(
                "SIM scans (thermo.include_sim = false; msconvert reports them as chromatograms)"
                    .into(),
                self.sim_left_out,
            );
        }
        if self.pda_spectra > 0 {
            report.excluded.insert(
                "spectra of a photodiode array (PDA) detector (rawbridge convert writes them)"
                    .into(),
                self.pda_spectra,
            );
        }
        let kinds: Vec<String> = self
            .by_type
            .iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect();
        report
            .notes
            .push(format!("Scans in the file by type: {}.", kinds.join(", ")));
        let masters = rawbridge_thermo::check_master_scans(&self.raw);
        if let Some((scan, master)) = masters.first {
            let message = format!(
                "{} MSn scans name a master scan that cannot have triggered them ({} not in this run, {} \
                 not earlier, {} of a higher MS level; first: scan {scan} names {master}). Where the \
                 number is not an earlier scan of the run, the master scan is derived from the scan \
                 events instead. The scan trailers may not line up with the scans",
                masters.total(),
                masters.missing,
                masters.not_earlier,
                masters.higher_level
            );
            crate::print_warning(&message);
            crate::report::add_warnings(report, vec![message]);
        }
    }

    /// Counts the scans by kind. That reads the whole run once more, but only a run that has such
    /// scans pays for it, once.
    fn empty_profile_only(&self) -> String {
        let [mut zoom, mut full, mut sim, mut other, mut msn] = [0usize; 5];
        for (index, &scan) in self.scans.iter().enumerate() {
            // a scan that cannot be read is reported when the caller asks for it
            let Ok((s, Remarks { profile: true, .. })) = self.read(index, true) else {
                continue;
            };
            let kind = self.raw.scan_event_at(scan as usize);
            let count = match kind.and_then(|e| e.preamble.scan_type()) {
                _ if s.ms_level > 1 => &mut msn,
                Some(rawbridge_thermo::ScanType::Zoom) => &mut zoom,
                Some(rawbridge_thermo::ScanType::Full) => &mut full,
                Some(rawbridge_thermo::ScanType::Sim) => &mut sim,
                _ => &mut other,
            };
            *count += 1;
        }
        let kinds = [
            (zoom, "zoom"),
            (full, "full MS1"),
            (sim, "SIM"),
            (other, "other MS1"),
            (msn, "MSn"),
        ];
        let named: Vec<String> = kinds
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, kind)| format!("{n} {kind}"))
            .collect();
        let remedy = "Set peak_picking.enabled to centroid them".to_string();
        #[cfg(feature = "msc")]
        let remedy = match &self.picker {
            Some(picker) => format!(
                "peak_picking is on, but peak_picking.ms_levels = {:?} leaves out their MS level: \
                 include it to centroid them",
                picker.ms_levels
            ),
            None => remedy,
        };
        format!(
            "{} of {} scans are stored as a profile only, without centroids ({}), and are returned \
             without peaks. {remedy}, or set thermo.centroid = false to read profiles",
            kinds.iter().map(|(n, _)| n).sum::<usize>(),
            self.scans.len(),
            named.join(", ")
        )
    }

    fn get(&self, index: usize, peaks: bool) -> Result<(Spectrum, Remarks)> {
        let (mut s, remarks) = self.with_precursors(index, peaks)?;
        self.remove_placeholders(index, &mut s);
        Ok((s, remarks))
    }

    fn info(&self) -> Result<crate::RunInfo> {
        let mut source = self.take_handle()?;
        let mut warnings = Vec::new();
        let mut info = rawbridge_thermo::run_info(&self.raw, &mut source, &mut warnings);
        self.give_handle(source);
        let first = self.raw.scan_event_at(0).map(|event| {
            let ionization = thermo_terms::ionization_type(event.preamble.ionization());
            let analyzer = scan_analyzer(&self.raw, 0);
            (
                thermo_terms::translate_as_ionization_type(ionization),
                rawbridge_thermo::pwiz::mass_analyzer_type(analyzer, self.pwiz_model),
            )
        });
        let has_pda = self.raw.raw_file_info.has_pda();
        describe_instrument(&mut info, self.pwiz_model, first, has_pda);
        let first_scan = self.raw.run_header.sample_info.first_scan_number;
        let faims = (0..self.raw.num_scans)
            .filter_map(|i| self.raw.scan_trailer(first_scan.checked_add(i)?))
            .any(|t| t.faims_voltage_on == Some(true) && t.faims_cv.is_some());
        info.ion_mobility_type = faims.then(|| instrument::term(MS_FAIMS_compensation_voltage));
        for warning in warnings {
            crate::print_warning(&warning);
        }
        Ok(info)
    }

    fn chromatograms(&self) -> Result<Box<dyn crate::chromatogram::Source>> {
        #[cfg(feature = "thermo-msconvert")]
        return msconvert_backend(&self.path)?.chromatograms();
        #[cfg(not(feature = "thermo-msconvert"))]
        Err(msconvert_disabled(&self.path))
    }

    fn native_id(&self, index: usize) -> Option<std::borrow::Cow<'_, str>> {
        let first = self.raw.run_header.sample_info.first_scan_number;
        Some(native_id(first.checked_add(*self.scans.get(index)?)?).into())
    }
}

impl ThermoBackend {
    /// All-ion fragmentation (AIF) selects no ion: the selected m/z is the isolation target, without
    /// a charge, and the window covers the scan window (MetaboLights MTBLS3415) or the range of
    /// the full MS1 scan before it (MTBLS4938: 200-2200, fragments recorded to 1080).
    fn remove_placeholders(&self, index: usize, s: &mut Spectrum) {
        if s.ms_level != 2 {
            return;
        }
        let survey = self.scans.get(index).and_then(|scan| {
            let before = self.surveys.partition_point(|survey| survey < scan);
            let survey = *self.surveys.get(before.checked_sub(1)?)?;
            let entry = self.raw.scan_index.get(survey as usize)?;
            (entry.high_mz > 0.0).then_some((entry.low_mz, entry.high_mz))
        });
        for p in &mut s.precursors {
            let placeholder = p.charge.is_none() && p.selected_mz == p.isolation_target_mz;
            let mut ranges = [s.scan_window, survey].into_iter().flatten();
            if placeholder && ranges.any(|range| p.isolates_all_of(range)) {
                p.selected_mz = None;
            }
        }
    }

    fn with_precursors(&self, index: usize, peaks: bool) -> Result<(Spectrum, Remarks)> {
        #[allow(unused_mut)]
        let (mut s, remarks) = self.read(index, peaks)?;
        s.index = index;
        s.mass_analyzer = self.mass_analyzer(index);
        s.spectrum_type = self.spectrum_type(index, s.ms_level);
        #[cfg(feature = "thermo-msconvert")]
        if let Some(list) = &self.msconvert {
            // By native id: msconvert leaves SIM scans out, so its indices can differ. A scan
            // msconvert does not list keeps the reader's precursors.
            let at = list.find(&s.native_id);
            if at >= list.size() {
                return Ok((s, remarks));
            }
            let m = list
                .spectrum_with_detail(at, rawbridge_msdata::model::DetailLevel::FullMetadata)
                .map_err(|e| Error::Spectrum {
                    path: self.path.clone(),
                    index,
                    message: e.to_string(),
                })?;
            let native = s.precursors.first().and_then(|p| p.collision_energy);
            s.precursors = crate::msc::convert(&m).precursors;
            let scan = *self.scans.get(index).unwrap_or(&u32::MAX);
            let first = self.raw.run_header.sample_info.first_scan_number;
            let trailer = first
                .checked_add(scan)
                .and_then(|n| self.raw.scan_trailer(n));
            for p in &mut s.precursors {
                use Dissociation::{Etd, Hcd, SupplementalHcd};
                // msconvert writes the ETD reaction time as the collision energy of EThcD and ETciD.
                if p.activation.contains(&Etd) {
                    p.collision_energy = native;
                }
                // It writes a normalized collision energy as electronvolts; the trailer knows.
                let hcd = p
                    .activation
                    .iter()
                    .any(|a| matches!(a, Hcd | SupplementalHcd));
                p.collision_energy_is_normalized = hcd
                    && trailer
                        .zip(p.collision_energy)
                        .is_some_and(|(t, energy)| t.is_normalized(energy));
            }
        }
        Ok((s, remarks))
    }

    /// Centroid a scan the file stores no centroids for from its profile, or say that its profile
    /// was left out: picking is off, or off for this MS level. `s` is unchanged when the scan has
    /// no signal.
    fn profile_only(
        &self,
        index: usize,
        meta: &ScanMetadata,
        s: &mut Spectrum,
        remarks: &mut Remarks,
    ) -> Result<()> {
        if self.raw.scan_format.is_flat() {
            return Ok(());
        }
        let mut handle = self.take_handle()?;
        let padded = self.padded_profile(&mut handle, meta, index);
        self.give_handle(handle);
        let Some(profile) = padded else {
            return Ok(());
        };
        let (mz, intensity) = profile?;
        if !intensity.iter().any(|&v| v > 0.0) {
            return Ok(());
        }
        #[cfg(feature = "msc")]
        if let Some(picked) = self
            .picker
            .as_ref()
            .and_then(|p| p.pick(s.ms_level, &mz, &intensity))
        {
            let (mz, intensity) = picked.map_err(|message| Error::Spectrum {
                path: self.path.clone(),
                index,
                message,
            })?;
            s.mz = mz;
            s.intensity = intensity.into_iter().map(|v| v as f32).collect();
            s.centroided = true;
            remarks.picked = true;
            return Ok(());
        }
        #[cfg(not(feature = "msc"))]
        let _ = (mz, s);
        remarks.profile = true;
        Ok(())
    }

    fn read(&self, index: usize, peaks: bool) -> Result<(Spectrum, Remarks)> {
        let meta = self.metadata(index)?;
        let decode = peaks && (self.decode_ms1 || meta.ms_level != 1);
        if !decode {
            let mut s = from_metadata(&meta, meta.scan_mode);
            s.metadata_only = true;
            return Ok((s, Remarks::default()));
        }
        let mut handle = self.take_handle()?;
        if !self.settings.centroid && meta.scan_mode == Some(ScanMode::Profile) {
            let padded = self.padded_profile(&mut handle, &meta, index);
            self.give_handle(handle);
            if let Some(result) = padded {
                let (mz, intensity) = result?;
                let mut s = from_metadata(&meta, meta.scan_mode);
                s.mz = mz;
                s.intensity = intensity.into_iter().map(|v| v as f32).collect();
                return Ok((s, Remarks::default()));
            }
            handle = self.take_handle()?;
        }
        let mut mz = Vec::new();
        let mut intensity = Vec::new();
        let result = try_extract_spectrum_into(
            &self.raw,
            &mut handle,
            meta.index as u32,
            !self.settings.centroid,
            &mut mz,
            &mut intensity,
        );
        // A handle whose read failed may sit at any offset; every read seeks first, so it is
        // still fine to reuse.
        self.give_handle(handle);
        let header = result.map_err(|e| thermo_error(&self.path, Some(index), e))?;
        let mut s = from_metadata(&header.metadata, header.scan_mode);
        s.mz = mz;
        s.intensity = intensity;
        let mut remarks = Remarks {
            peaks: header.dropped_peaks,
            ..Remarks::default()
        };
        if self.settings.centroid && s.mz.is_empty() {
            self.profile_only(index, &meta, &mut s, &mut remarks)?;
        }
        Ok((s, remarks))
    }
}

/// The number of spectra of the run's photodiode array detectors: device type 3 in the controller
/// table (MSV000096510).
fn pda_spectra(raw: &RawFileReader, source: &mut BufReader<File>) -> usize {
    const PDA: u32 = 3;
    let types = &raw.raw_file_info.preamble.controller_types;
    if !types.contains(&PDA) {
        return 0;
    }
    match raw.controllers(source) {
        Ok(controllers) => controllers
            .iter()
            .filter(|c| types.get(c.index) == Some(&PDA) && c.last_scan >= c.first_scan)
            .map(|c| (c.last_scan - c.first_scan) as usize + 1)
            .sum(),
        // no mass spectrum needs it
        Err(e) => {
            crate::print_warning(&format!(
                "the spectra of a photodiode array (PDA) detector are left out and not counted: {e}"
            ));
            0
        }
    }
}

/// msconvert's native id of a scan.
fn native_id(scan_number: u32) -> String {
    format!("controllerType=0 controllerNumber=1 scan={scan_number}")
}

fn from_metadata(m: &ScanMetadata, mode: Option<ScanMode>) -> Spectrum {
    Spectrum {
        index: m.index,
        native_id: native_id(m.scan_number),
        ms_level: u8::try_from(m.ms_level).unwrap_or(u8::MAX),
        spectrum_type: None,
        rt: m.retention_time_min * 60.0,
        polarity: match m.polarity {
            Some(rawbridge_thermo::Polarity::Positive) => Polarity::Positive,
            Some(rawbridge_thermo::Polarity::Negative) => Polarity::Negative,
            _ => Polarity::Unknown,
        },
        centroided: matches!(mode, Some(ScanMode::Centroid)),
        mz: Vec::new(),
        intensity: Vec::new(),
        ion_mobility: None,
        quadrupole_range: None,
        scan_ion_mobility: None,
        ion_mobility_range: None,
        faims_cv: m.faims_cv,
        injection_time_ms: m.ion_injection_time_ms,
        tic: Some(m.total_ion_current),
        base_peak_mz: Some(m.base_peak_mz),
        base_peak_intensity: Some(m.base_peak_intensity),
        scan_window: (m.high_mz > 0.0).then_some((m.low_mz, m.high_mz)),
        filter_string: m.filter.clone(),
        mass_analyzer: None,
        precursors: m.precursor.as_ref().map(precursor).into_iter().collect(),
        metadata_only: false,
    }
}

fn precursor(p: &PrecursorInfo) -> Precursor {
    let half = p.isolation_width.map(|w| w / 2.0);
    Precursor {
        selected_mz: p.selected_mz.or(p.target_mz),
        isolation_target_mz: p.target_mz,
        isolation_lower_offset: half,
        isolation_upper_offset: half,
        charge: p.charge.filter(|&c| c != 0),
        intensity: None,
        ion_mobility: None,
        activation: activation(p),
        collision_energy: p.collision_energy,
        collision_energy_is_normalized: p.ce_is_nce,
        spectrum_ref: p.master_scan_number.map(native_id),
    }
}

/// The dissociation methods of the reader's activation.
fn activation(p: &PrecursorInfo) -> Vec<Dissociation> {
    use rawbridge_thermo::Activation as A;
    match p.activation {
        Some(A::HCD) => vec![Dissociation::Hcd],
        Some(A::CID) => vec![Dissociation::Cid],
        Some(A::ETD) => vec![Dissociation::Etd],
        Some(A::ECD) => vec![Dissociation::Ecd],
        Some(A::ETciD) => vec![Dissociation::Etd, Dissociation::SupplementalCid],
        Some(A::EThcD) => vec![Dissociation::Etd, Dissociation::SupplementalHcd],
        Some(A::UVPD) => vec![Dissociation::Uvpd],
        Some(A::IRMPD) => vec![Dissociation::Irmpd],
        // msconvert writes no term for it
        Some(A::PTR) => vec![Dissociation::Other(
            "proton transfer charge reduction".into(),
        )],
        Some(A::Unknown(code)) => vec![Dissociation::Other(format!(
            "thermo activation code {code}"
        ))],
        Some(_) => vec![Dissociation::Other("thermo activation".into())],
        None => Vec::new(),
    }
}

/// The Thermo adapter as a backend.
#[cfg(feature = "thermo-msconvert")]
fn msconvert_backend(path: &Path) -> Result<crate::msc::MscBackend> {
    crate::msc::MscBackend::open_with_reader(
        path,
        crate::Format::Thermo,
        &crate::adapters::thermo::ReaderThermo,
        &rawbridge_msdata::io::ReaderConfig {
            separate_srm_polarities: true,
            ..Default::default()
        },
        0,
        None,
    )
}

#[cfg(feature = "thermo-msconvert")]
fn msconvert_list(path: &Path) -> Result<rawbridge_msdata::model::SpectrumListPtr> {
    Ok(msconvert_backend(path)?.into_list())
}

#[cfg(not(feature = "thermo-msconvert"))]
fn msconvert_disabled(path: &Path) -> Error {
    Error::FeatureDisabled {
        path: path.to_path_buf(),
        format: crate::Format::Thermo,
        feature: "thermo-msconvert",
    }
}

#[cfg(not(feature = "thermo-msconvert"))]
fn msconvert_list(path: &Path) -> Result<()> {
    Err(msconvert_disabled(path))
}
