//! Scan metadata and strict spectrum decoding.
use std::io::{Read, Seek};

use crate::error::Result;
use crate::scan_event::{Reaction, ScanEvent};
use crate::types::{Activation, MsPower, Polarity};
use crate::RawFileReader;

/// Precursor metadata for an MS2+ spectrum.
///
/// Built from the per-scan parameter table and/or the scan-event reaction
/// list. `target_mz` is the isolation-window center; `selected_mz` is the
/// monoisotopic-resolved precursor (when available). `collision_energy` is
/// either an absolute eV value or, when `ce_is_nce == true`, a normalized
/// collision energy.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct PrecursorInfo {
    pub target_mz: Option<f64>,
    pub selected_mz: Option<f64>,
    pub isolation_width: Option<f64>,
    pub charge: Option<i32>,
    pub collision_energy: Option<f64>,
    pub ce_is_nce: bool,
    pub master_scan_number: Option<u32>,
    pub activation: Option<Activation>,
    /// Analyzer of this scan, to tell CID from beam-type CID on FTMS
    /// instruments.
    pub analyzer: Option<crate::Analyzer>,
}

/// One fully decoded spectrum with its metadata.
///
/// Returned by [`try_extract_spectrum`] and [`try_iter_spectra`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SpectrumRecord {
    pub index: usize,
    pub scan_number: u32,
    pub ms_level: u32,
    pub is_ms1: bool,
    /// Legacy heuristic: true for a nondependent MS2+ scan.
    /// This does not establish DIA and must not classify acquisition mode.
    pub is_dia: bool,
    /// Whether broadband isolation is enabled for this scan.
    pub is_wideband: bool,
    pub polarity: Option<Polarity>,
    /// Effective scan mode after `include_profile` resolution.
    pub scan_mode: Option<crate::ScanMode>,
    pub filter: Option<String>,
    /// Retention time in minutes.
    pub retention_time_min: f64,
    pub total_ion_current: f64,
    pub base_peak_mz: f64,
    pub base_peak_intensity: f64,
    pub low_mz: f64,
    pub high_mz: f64,
    pub ion_injection_time_ms: Option<f64>,
    pub faims_cv: Option<f64>,
    pub precursor: Option<PrecursorInfo>,
    pub mz: Vec<f64>,
    pub intensity: Vec<f32>,
    /// Peaks dropped because their m/z was not finite and positive or their
    /// intensity was not finite or overflowed f32.
    pub dropped_peaks: usize,
}

/// Per-scan metadata: every field of a [`SpectrumRecord`] except the peak
/// arrays, plus the scan-index fields that locate the scan in the method.
///
/// Returned by [`scan_metadata`]. Reading it touches no scan data packet, so
/// it is cheap enough to build for every scan in a file.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ScanMetadata {
    pub index: usize,
    pub scan_number: u32,
    /// Scan event index, as stored in the scan index. Some files store
    /// `0xFFFF` here.
    pub scan_event: u16,
    /// Scan segment index, as stored in the scan index. Some files store
    /// `0xFFFF` here.
    pub scan_segment: u16,
    /// Size of the scan data packet in bytes, as stored in the scan index.
    pub data_size: u32,
    pub ms_level: u32,
    pub is_ms1: bool,
    /// Legacy heuristic: true for a nondependent MS2+ scan.
    /// This does not establish DIA and must not classify acquisition mode.
    pub is_dia: bool,
    /// Whether broadband isolation is enabled for this scan.
    pub is_wideband: bool,
    pub polarity: Option<Polarity>,
    /// Scan mode as recorded in the scan event.
    pub scan_mode: Option<crate::ScanMode>,
    /// Mass analyzer of this scan.
    pub analyzer: Option<crate::Analyzer>,
    pub filter: Option<String>,
    /// Retention time in minutes.
    pub retention_time_min: f64,
    pub total_ion_current: f64,
    pub base_peak_mz: f64,
    pub base_peak_intensity: f64,
    pub low_mz: f64,
    pub high_mz: f64,
    pub ion_injection_time_ms: Option<f64>,
    pub faims_cv: Option<f64>,
    pub precursor: Option<PrecursorInfo>,
}

fn precursor_masses(
    isolation: Option<f64>,
    monoisotopic: Option<f64>,
    reaction: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    let valid = |x: &f64| x.is_finite() && *x > 0.0;
    let target = isolation.filter(valid).or_else(|| reaction.filter(valid));
    let selected = monoisotopic.filter(valid).or(target);
    (target, selected)
}

/// Whether the event isolates one precursor: a single reaction, or a further
/// one for the supplemental activation of the same ion. A multiplexed scan
/// has one reaction per window.
fn one_precursor(event: &ScanEvent) -> bool {
    event.reactions.first().is_some_and(|first| {
        event
            .reactions
            .iter()
            .all(|r| r.precursor_mz <= 0.0 || r.precursor_mz == first.precursor_mz)
    })
}

/// The reaction of a level-`level` scan's own isolation: the last stage of an
/// MSn chain, the first window of a multiplexed MS2 scan. An event has one
/// reaction per stage, in order.
fn last_stage(event: &ScanEvent, level: u32) -> Option<&Reaction> {
    event.reactions.get(level.checked_sub(2)? as usize)
}

/// Isolation width of the last stage of an MS3 or higher scan, or of a window of
/// a multiplexed MS2 scan. The trailer has the MS2 stage's only ("MS2 Isolation
/// Width:"), and for a multiplexed scan the span of all windows (270.12 for four of
/// 5 m/z in ProteoWizard's FT-HCD-MSX.raw). In format 66 the reaction
/// has it as a double: the first reaction's equals the trailer's (PRIDE
/// PXD021708 and PXD016766, MassIVE MSV000095009, ProteoWizard's
/// IT-HCD-SPS.raw), the second's the method's window for the second isolation
/// (2 m/z in PXD021708, 1850 in MSV000095009). SPS scans have 2 there, also
/// where the method says 3 (PXD016766); msconvert writes that, or the MS2 width
/// where it is larger. In format 64 it is not the method's width (LTQ Velos: 1
/// for 2), so it is not used.
fn last_stage_width(reaction: &Reaction, version: u32) -> Option<f64> {
    let width = reaction.unknown_double;
    (version == 66 && width.is_finite() && width > 0.0).then_some(width)
}

/// Whether the trailer's monoisotopic m/z of an MS3 or higher scan is of the ion `reaction` isolated:
/// ProteoWizard's limits for a narrow window (SpectrumList_Thermo.cpp, "due to Thermo firmware bug").
/// Outside them in 91 of 38,774 MS3 scans of PXD021708.
fn near_isolation(mz: f64, reaction: &Reaction) -> bool {
    (-3.0..=2.5).contains(&(mz - reaction.precursor_mz))
}

/// How far back [`derived_master`] looks for the triggering scan.
const MASTER_SEARCH_SCANS: u32 = 5000;

fn event_level(event: &ScanEvent) -> u32 {
    event.preamble.ms_power().map(ms_level).unwrap_or(1)
}

/// The scan that triggered the level-`level` scan at index `idx` when the
/// trailer names none: the nearest earlier scan one level lower. An MSn
/// scan (n > 2) prefers the nearest MS(n-1) scan of the same cycle whose
/// first reaction isolated the same precursor. An MS2 scan prefers a survey scan
/// over its ion's m/z among those recorded together, with no MSn scan between; a
/// zoom scan is none (PRIDE PXD000187, an LCQ: survey, zoom, MS2).
fn derived_master(events: &[ScanEvent], first_scan: u32, idx: u32, level: u32) -> Option<u32> {
    let parent_level = level.checked_sub(1).filter(|&l| l > 0)?;
    let target = events
        .get(idx as usize)
        .and_then(|e| e.reactions.first())
        .map(|r| r.precursor_mz);
    let mut nearest = None;
    for j in (idx.saturating_sub(MASTER_SEARCH_SCANS)..idx).rev() {
        let event = events.get(j as usize)?;
        let found = event_level(event);
        if found == parent_level {
            if event.preamble.scan_type() == Some(crate::ScanType::Zoom) {
                continue;
            }
            let matches = target.is_none_or(|mz| {
                if parent_level == 1 {
                    let mut ranges = event.fraction_collectors.iter();
                    return ranges.any(|r| (r.low_mz..=r.high_mz).contains(&mz));
                }
                event
                    .reactions
                    .first()
                    .is_some_and(|r| (r.precursor_mz - mz).abs() <= 0.01)
            });
            if matches {
                return first_scan.checked_add(j);
            }
            nearest = nearest.or(first_scan.checked_add(j));
        } else if found < parent_level || (parent_level == 1 && nearest.is_some()) {
            break;
        }
    }
    nearest
}

/// Extract the metadata of the scan at scan-index `idx` (zero-based offset
/// from the first scan), without reading its peak arrays.
///
/// This is the single place where per-scan fields are derived from the scan
/// index, scan event and trailer; [`try_extract_spectrum`] builds on it.
/// Returns `None` if `idx` is out of
/// range. Every scan above MS1 has a precursor: the ion isolated for the scan's
/// last stage, so for an MS3 scan the MS2 fragment. For multiplexed (MSX) and
/// SPS scans it is the first of the ions isolated together, without a charge:
/// the trailer has one charge for all. Every reaction remains available in
/// `raw.scan_events`.
///
/// Activation and collision energy are those of that stage, as msconvert has them;
/// `ce_is_nce` says that the trailer states the energy as a normalized one.
pub fn scan_metadata(raw: &RawFileReader, idx: u32) -> Option<ScanMetadata> {
    if idx >= raw.num_scans {
        return None;
    }
    let first_scan = raw.run_header.sample_info.first_scan_number;
    let scan_number = first_scan.checked_add(idx)?;
    let entry = raw.scan_index.get(idx as usize)?;
    let event = raw.scan_event_at(idx as usize);
    // The trailer values this scan needs, taken out of its record while the
    // file was opened, so the records themselves need not be kept.
    let trailer = raw.scan_trailer(scan_number);

    let is_srm = raw.scan_format.is_flat();
    let level = if is_srm {
        2
    } else {
        event
            .and_then(|e| e.preamble.ms_power())
            .map(ms_level)
            .unwrap_or(1)
    };
    let polarity = event.and_then(|e| e.preamble.polarity());
    let scan_mode = if is_srm {
        Some(crate::ScanMode::Centroid)
    } else {
        event.and_then(|e| e.preamble.scan_mode())
    };
    let filter = raw.scan_filter(scan_number);
    let is_ms1 = !is_srm && level == 1;
    let is_dia = event.is_some_and(|e| e.preamble.is_dia());
    let is_wideband = event.is_some_and(|e| e.preamble.is_wideband());
    let srm_reaction = event.filter(|_| is_srm).and_then(|e| e.reactions.first());

    let precursor = if level > 1 {
        let info = if let Some(reaction) = srm_reaction {
            let (activation, energy) =
                event.map_or((None, None), |e| e.stage_activation(2, raw.version));
            PrecursorInfo {
                target_mz: Some(reaction.precursor_mz),
                selected_mz: Some(reaction.precursor_mz),
                isolation_width: None,
                charge: None,
                collision_energy: energy,
                ce_is_nce: false,
                master_scan_number: None,
                activation,
                analyzer: raw.scan_analyzer(idx as usize),
            }
        } else {
            let reaction = event.and_then(|e| last_stage(e, level));
            // Several ions isolated together: the trailer's isolation width, m/z and charge are not
            // the first one's. The charge of an SPS scan fits its first mass no better than another
            // scan's would (PXD016766: 106 of 1928 above the precursor's mass, 81 to 95 shuffled).
            let multiplexed = level == 2 && !event.is_some_and(one_precursor);
            let several =
                multiplexed || (level > 2 && trailer.is_some_and(|t| t.several_sps_masses));
            let (tm, sm) = precursor_masses(
                trailer
                    .filter(|_| level == 2)
                    .and_then(|t| t.isolation_target_mz),
                trailer
                    .filter(|_| !several)
                    .and_then(|t| t.monoisotopic_mz)
                    .filter(|&mz| level == 2 || reaction.is_some_and(|r| near_isolation(mz, r))),
                reaction.map(|r| match trailer {
                    Some(t) if level == 2 && !multiplexed => t.isolation_center_mz(r.precursor_mz),
                    _ => r.precursor_mz,
                }),
            );
            let iw = if level == 2 && !multiplexed {
                trailer.and_then(|t| t.isolation_width_mz)
            } else {
                reaction.and_then(|r| last_stage_width(r, raw.version))
            };
            let ch = trailer
                .filter(|_| !several)
                .and_then(|t| t.charge_state)
                .filter(|&z| z > 0);
            let (activation, energy) = match event {
                Some(e) if reaction.is_some() => e.stage_activation(level, raw.version),
                // no reaction: the trailer's energy
                _ => (None, trailer.and_then(|t| t.activation_energy)),
            };
            let hcd = matches!(activation, None | Some(Activation::HCD | Activation::EThcD));
            let is_nce = |energy| hcd && trailer.is_some_and(|t| t.is_normalized(energy));
            let master = trailer
                .and_then(|t| t.master_scan_number)
                .filter(|&n| n > 0)
                .map(|n| n as u32)
                .filter(|&n| n >= first_scan && n < scan_number)
                .or_else(|| derived_master(&raw.scan_events, first_scan, idx, level));
            PrecursorInfo {
                target_mz: tm,
                selected_mz: sm,
                isolation_width: iw,
                charge: ch,
                collision_energy: energy,
                ce_is_nce: energy.is_some_and(is_nce),
                master_scan_number: master,
                activation,
                analyzer: raw.scan_analyzer(idx as usize),
            }
        };
        Some(info)
    } else {
        None
    };

    let ion_injection_time_ms = trailer.and_then(|t| t.ion_injection_time_ms);
    let faims_cv = trailer.and_then(|t| {
        (t.faims_voltage_on == Some(true))
            .then_some(t.faims_cv)
            .flatten()
            .filter(|value| value.is_finite())
    });

    Some(ScanMetadata {
        index: idx as usize,
        scan_number,
        scan_event: entry.scan_event,
        scan_segment: entry.scan_segment,
        data_size: entry.data_size,
        ms_level: level,
        is_ms1,
        is_dia,
        is_wideband,
        polarity,
        scan_mode,
        analyzer: raw.scan_analyzer(idx as usize),
        filter,
        retention_time_min: entry.start_time,
        total_ion_current: entry.total_current,
        base_peak_mz: entry.base_mz,
        base_peak_intensity: entry.base_intensity,
        low_mz: entry.low_mz,
        high_mz: entry.high_mz,
        ion_injection_time_ms,
        faims_cv,
        precursor,
    })
}

/// Extract a single spectrum's record from `raw` at scan-index `idx`
/// (zero-based offset from the first scan).
///
/// Returns an error if the scan index is invalid or arrays cannot be read.
/// `include_profile` controls
/// whether profile-mode scans return the raw profile signal or the
/// centroided peak list.
pub fn try_extract_spectrum<R: Read + Seek>(
    raw: &RawFileReader,
    source: &mut R,
    idx: u32,
    include_profile: bool,
) -> Result<SpectrumRecord> {
    let mut mz = Vec::new();
    let mut intensity = Vec::new();
    let header =
        try_extract_spectrum_into(raw, source, idx, include_profile, &mut mz, &mut intensity)?;
    Ok(header.into_record(mz, intensity))
}

/// Everything [`try_extract_spectrum_into`] decodes besides the peak arrays:
/// the scan's metadata, the scan mode the arrays are actually in and how many
/// peaks were dropped. The arrays themselves go to the caller's buffers.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SpectrumHeader {
    pub metadata: ScanMetadata,
    /// Effective scan mode after `include_profile` resolution.
    pub scan_mode: Option<crate::ScanMode>,
    /// Peaks dropped because their m/z was not finite and positive or their
    /// intensity was not finite or overflowed f32.
    pub dropped_peaks: usize,
}

impl SpectrumHeader {
    /// Rejoin this header with the arrays it was decoded into, giving the
    /// [`SpectrumRecord`] [`try_extract_spectrum`] would have returned.
    pub fn into_record(self, mz: Vec<f64>, intensity: Vec<f32>) -> SpectrumRecord {
        let meta = self.metadata;
        SpectrumRecord {
            index: meta.index,
            scan_number: meta.scan_number,
            ms_level: meta.ms_level,
            is_ms1: meta.is_ms1,
            is_dia: meta.is_dia,
            is_wideband: meta.is_wideband,
            polarity: meta.polarity,
            scan_mode: self.scan_mode,
            filter: meta.filter,
            retention_time_min: meta.retention_time_min,
            total_ion_current: meta.total_ion_current,
            base_peak_mz: meta.base_peak_mz,
            base_peak_intensity: meta.base_peak_intensity,
            low_mz: meta.low_mz,
            high_mz: meta.high_mz,
            ion_injection_time_ms: meta.ion_injection_time_ms,
            faims_cv: meta.faims_cv,
            precursor: meta.precursor,
            mz,
            intensity,
            dropped_peaks: self.dropped_peaks,
        }
    }
}

/// Decode the scan at scan-index `idx` into caller-owned buffers, so a loop
/// over many scans allocates its peak arrays once instead of once per scan.
///
/// `mz` and `intensity` are cleared and refilled, keeping their capacity;
/// both are left empty on an error. Everything else the scan decodes to is
/// returned as a [`SpectrumHeader`], which
/// [`SpectrumHeader::into_record`] rejoins with the arrays. The values are
/// exactly those [`try_extract_spectrum`] produces for the same arguments.
pub fn try_extract_spectrum_into<R: Read + Seek>(
    raw: &RawFileReader,
    source: &mut R,
    idx: u32,
    include_profile: bool,
    mz: &mut Vec<f64>,
    intensity: &mut Vec<f32>,
) -> Result<SpectrumHeader> {
    try_extract_spectrum_into_with(
        raw,
        source,
        idx,
        include_profile,
        mz,
        intensity,
        &mut Vec::new(),
    )
}

/// [`try_extract_spectrum_into`] with a byte buffer the caller keeps between
/// scans, so decoding a file front to back allocates neither the peak arrays
/// nor the block buffer per scan. The buffer's contents are not meaningful
/// afterwards.
pub(crate) fn try_extract_spectrum_into_with<R: Read + Seek>(
    raw: &RawFileReader,
    source: &mut R,
    idx: u32,
    include_profile: bool,
    mz: &mut Vec<f64>,
    intensity: &mut Vec<f32>,
    scratch: &mut Vec<u8>,
) -> Result<SpectrumHeader> {
    match fill_arrays(raw, source, idx, include_profile, mz, intensity, scratch) {
        Ok((metadata, scan_mode, dropped_peaks)) => Ok(SpectrumHeader {
            metadata,
            scan_mode,
            dropped_peaks,
        }),
        Err(error) => {
            mz.clear();
            intensity.clear();
            Err(error.with_context(decode_context(raw, idx)))
        }
    }
}

/// Iterate all scans without dropping failures. Each result corresponds to
/// exactly one scan index. Collect into `Result<Vec<_>>` to stop on error.
pub fn try_iter_spectra<'a, R: Read + Seek>(
    raw: &'a RawFileReader,
    source: &'a mut R,
    include_profile: bool,
) -> impl Iterator<Item = Result<SpectrumRecord>> + 'a {
    (0..raw.num_scans).map(move |idx| try_extract_spectrum(raw, source, idx, include_profile))
}

/// Strict arrays with full profile precision, before narrowing to f32 for
/// [`SpectrumRecord`]. Centroid intensities are widened losslessly from f32.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SpectrumArrays {
    pub metadata: ScanMetadata,
    pub mz: Vec<f64>,
    pub intensity: Vec<f64>,
    pub scan_mode: Option<crate::ScanMode>,
    /// Peaks dropped because their m/z was not finite and positive or their
    /// intensity was not finite or overflowed f32.
    pub dropped_peaks: usize,
}

/// Decode validated arrays without narrowing profile intensities. Metadata's
/// recorded scan mode remains available alongside the effective `scan_mode`.
pub fn try_extract_spectrum_arrays<R: Read + Seek>(
    raw: &RawFileReader,
    source: &mut R,
    idx: u32,
    include_profile: bool,
) -> Result<SpectrumArrays> {
    let result = decode_arrays(raw, source, idx, include_profile);
    result.map_err(|error| error.with_context(decode_context(raw, idx)))
}

fn decode_context(raw: &RawFileReader, idx: u32) -> crate::ErrorContext {
    let number = raw
        .run_header
        .sample_info
        .first_scan_number
        .checked_add(idx);
    let mut context = number
        .map(|number| raw.scan_context(number, crate::Operation::DecodeSpectrum))
        .unwrap_or_else(|| crate::ErrorContext::new(crate::Operation::DecodeSpectrum));
    context.scan_index = Some(idx);
    context
}

/// MSn scans whose "Master Scan Number:" trailer cannot be the scan that triggered them; see
/// [`check_master_scans`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MasterScanCheck {
    /// The number is not a scan of this run.
    pub missing: usize,
    /// The number is the scan itself or a later one.
    pub not_earlier: usize,
    /// The scan it names has a higher MS level.
    pub higher_level: usize,
    /// The first such scan: its scan number and the master scan number it states.
    pub first: Option<(u32, i32)>,
}

impl MasterScanCheck {
    /// The number of scans found.
    pub fn total(&self) -> usize {
        self.missing + self.not_earlier + self.higher_level
    }

    /// `scans`: the MS level and the stated master scan number of each scan, from `first_scan` on.
    fn of(first_scan: u32, scans: &[(u32, Option<i32>)]) -> Self {
        let mut check = Self::default();
        for (scan, &(level, master)) in (first_scan..).zip(scans) {
            let Some(master) = master.filter(|&n| level > 1 && n > 0) else {
                continue;
            };
            let named = (master as u32)
                .checked_sub(first_scan)
                .and_then(|i| scans.get(i as usize));
            let count = match named {
                None => &mut check.missing,
                Some(_) if master as u32 >= scan => &mut check.not_earlier,
                Some(&(master_level, _)) if master_level > level => &mut check.higher_level,
                Some(_) => continue,
            };
            *count += 1;
            check.first = check.first.or(Some((scan, master)));
        }
        check
    }
}

/// Check the master scan number of every MSn scan against the scan events: a sign that the trailer
/// records do not line up with the scans. [`scan_metadata`] does not return a number that is not an
/// earlier scan of the run; it derives the master scan from the events then.
///
/// A number of 0 or below means no master scan. A master of the same MS level is right: an ETD scan
/// triggered by an HCD scan of the same precursor names that HCD scan (PRIDE PXD007058).
pub fn check_master_scans(raw: &RawFileReader) -> MasterScanCheck {
    if raw.scan_format.is_flat() {
        return MasterScanCheck::default();
    }
    let first_scan = raw.run_header.sample_info.first_scan_number;
    let scans: Vec<_> = (0..raw.num_scans)
        .map(|idx| {
            let level = raw.scan_event_at(idx as usize).map_or(1, event_level);
            let trailer = first_scan
                .checked_add(idx)
                .and_then(|scan| raw.scan_trailer(scan));
            (level, trailer.and_then(|t| t.master_scan_number))
        })
        .collect();
    MasterScanCheck::of(first_scan, &scans)
}

/// Whether the scan at scan-index `idx` has a scan event this reader understands: a known MS level,
/// and for flat-peak (TSQ) data an SRM scan. [`scan_metadata`] cannot report this: without it such
/// a scan reads as MS1 (or as an SRM scan without a precursor). Decoding a spectrum checks it.
pub fn check_scan_event(raw: &RawFileReader, idx: u32) -> Result<()> {
    let event = raw
        .scan_event_at(idx as usize)
        .ok_or(crate::Error::CorruptData("missing scan event"))?;
    match event.preamble.ms_power() {
        None => {
            return Err(crate::Error::UnsupportedLayout(
                "unknown scan event MS level",
            ))
        }
        Some(MsPower::Undefined) => {
            return Err(crate::Error::CorruptData("undefined scan event MS level"))
        }
        _ => {}
    }
    if raw.scan_format.is_flat()
        && (event.preamble.scan_type() != Some(crate::ScanType::Srm) || event.reactions.is_empty())
    {
        return Err(crate::Error::UnsupportedOperation(
            "flat-peak (TSQ) scan data other than SRM scans",
        ));
    }
    Ok(())
}

fn decode_arrays<R: Read + Seek>(
    raw: &RawFileReader,
    source: &mut R,
    idx: u32,
    include_profile: bool,
) -> Result<SpectrumArrays> {
    let mut mz = Vec::new();
    let mut intensity = Vec::new();
    let (metadata, scan_mode, dropped_peaks) = fill_arrays(
        raw,
        source,
        idx,
        include_profile,
        &mut mz,
        &mut intensity,
        &mut Vec::new(),
    )?;
    Ok(SpectrumArrays {
        metadata,
        mz,
        intensity,
        scan_mode,
        dropped_peaks,
    })
}

/// Decode one scan's metadata and peaks, filling `mz` and `intensity`, which
/// are cleared first and keep their capacity. Returns the metadata, the scan
/// mode the arrays are in and how many peaks were dropped.
fn fill_arrays<R: Read + Seek, I: PeakIntensity>(
    raw: &RawFileReader,
    source: &mut R,
    idx: u32,
    include_profile: bool,
    mz: &mut Vec<f64>,
    intensity: &mut Vec<I>,
    scratch: &mut Vec<u8>,
) -> Result<(ScanMetadata, Option<crate::ScanMode>, usize)> {
    let meta = scan_metadata(raw, idx).ok_or(crate::Error::InvalidScanIndex(idx))?;
    check_scan_event(raw, idx)?;
    let event = raw.scan_event_at(idx as usize);
    mz.clear();
    intensity.clear();
    let (scan_mode, dropped_peaks) = fill_scan_arrays(
        raw,
        source,
        meta.scan_number,
        include_profile,
        event,
        mz,
        intensity,
        scratch,
    )?;
    Ok((meta, scan_mode, dropped_peaks))
}

fn valid_peak(mz: f64, intensity: f64) -> bool {
    mz.is_finite() && mz > 0.0 && intensity.is_finite() && (intensity as f32).is_finite()
}

/// How a validated intensity is stored: `f32` for [`SpectrumRecord`], `f64`
/// for [`SpectrumArrays`]. Only values that pass [`valid_peak`] are stored,
/// so narrowing to f32 never overflows.
trait PeakIntensity: Copy {
    fn from_decoded(value: f64) -> Self;
}

impl PeakIntensity for f64 {
    fn from_decoded(value: f64) -> Self {
        value
    }
}

impl PeakIntensity for f32 {
    fn from_decoded(value: f64) -> Self {
        value as f32
    }
}

/// Append `peaks` to `mz` and `intensity`, skipping those whose m/z is not
/// finite and positive or whose intensity is not finite or overflows f32, so
/// one bad peak does not cost the scan. Returns how many were skipped.
fn extend_valid_peaks<I: PeakIntensity>(
    peaks: impl Iterator<Item = (f64, f64)>,
    mz: &mut Vec<f64>,
    intensity: &mut Vec<I>,
) -> usize {
    let mut dropped = 0;
    for (peak_mz, peak_intensity) in peaks {
        if valid_peak(peak_mz, peak_intensity) {
            mz.push(peak_mz);
            intensity.push(I::from_decoded(peak_intensity));
        } else {
            dropped += 1;
        }
    }
    dropped
}

fn ms_level(power: MsPower) -> u32 {
    match power {
        MsPower::Undefined => 1,
        MsPower::Ms1 => 1,
        MsPower::Ms2 => 2,
        MsPower::Ms3 => 3,
        MsPower::Ms4 => 4,
        MsPower::Ms5 => 5,
        MsPower::Ms6 => 6,
        MsPower::Ms7 => 7,
        MsPower::Ms8 => 8,
    }
}

/// Whether a profile with these conversion coefficients can be put on an m/z axis. Without any, only
/// an ion-trap profile is one already; elsewhere its axis holds frequencies.
///
/// The first coefficient is not part of the m/z formula ([`crate::scan_data::freq_to_mz`]) and may
/// be NaN: it is on dependent scans of PRIDE PXD000117 and PXD000129, which msconvert reads.
pub fn validate_profile_calibration(
    coeffs: &[f64],
    analyzer: Option<crate::Analyzer>,
) -> Result<()> {
    let valid_shape = matches!(coeffs.len(), 4 | 5 | 7)
        || (coeffs.is_empty() && analyzer == Some(crate::Analyzer::ITMS));
    if coeffs.iter().skip(1).any(|value| !value.is_finite()) {
        return Err(crate::Error::CorruptData("nonfinite profile calibration"));
    }
    if !valid_shape {
        return Err(crate::Error::UnsupportedOperation(
            "missing or unsupported profile calibration",
        ));
    }
    Ok(())
}

/// Fill the m/z and intensity arrays for a single scan, appending to `mz`
/// and `intensity`.
///
/// When `include_profile=true` AND the scan packet contains profile data, the
/// profile signal is decoded and stored as the primary arrays (with
/// `effective_scan_mode = Some(ScanMode::Profile)`). Otherwise the centroid
/// peak list is used.
///
/// Returns the scan mode of the stored arrays and how many peaks were
/// dropped, or an error when the scan cannot be read.
#[allow(clippy::too_many_arguments)]
fn fill_scan_arrays<R: Read + Seek, I: PeakIntensity>(
    raw: &RawFileReader,
    source: &mut R,
    scan_number: u32,
    include_profile: bool,
    event: Option<&ScanEvent>,
    mz: &mut Vec<f64>,
    intensity: &mut Vec<I>,
    scratch: &mut Vec<u8>,
) -> Result<(Option<crate::ScanMode>, usize)> {
    let first_scan = raw.run_header.sample_info.first_scan_number;
    let idx = scan_number.saturating_sub(first_scan) as usize;
    let lcq = raw.scan_index.get(idx).is_some_and(|e| e.is_lcq_packet());
    if (include_profile || lcq) && !raw.scan_format.is_flat() {
        let packet = raw.read_scan_with(source, scan_number, scratch)?;
        if let Some(profile) = packet.profile.filter(|_| include_profile) {
            let coeffs = event.map(|e| e.coefficients.as_slice()).unwrap_or(&[]);
            validate_profile_calibration(coeffs, raw.scan_analyzer(idx))?;
            mz.reserve(profile.signal_len());
            intensity.reserve(profile.signal_len());
            let dropped = extend_valid_peaks(profile.mz_intensity_iter(coeffs), mz, intensity);
            return Ok((Some(crate::ScanMode::Profile), dropped));
        }
        let dropped = extend_valid_peaks(
            packet.peaks.iter().map(|p| (p.mz, f64::from(p.intensity))),
            mz,
            intensity,
        );
        check_centroid_order(mz, event)?;
        return Ok((Some(crate::ScanMode::Centroid), dropped));
    }
    if raw.scan_format == crate::scan_format::ScanDataFormat::PacketHeader {
        // Validate and fill the arrays straight from the peak-list block,
        // instead of collecting a `Vec<Peak>` for the scan and copying it
        // out: nothing outside this call needs that Vec. The values are
        // `for_each_peak`'s, the same ones `read_peaks_only` would have put
        // in it, and the validity test is the one `extend_valid_peaks`
        // applies.
        let (block, wide_mz) = raw.read_peaks_only_block_with(source, scan_number, scratch)?;
        let count = block.len() / crate::scan_data::peak_item_size(wide_mz);
        mz.reserve(count);
        intensity.reserve(count);
        let mut dropped = 0;
        crate::scan_data::for_each_peak(block, wide_mz, |peak_mz, raw_intensity| {
            let peak_intensity = f64::from(raw_intensity);
            if valid_peak(peak_mz, peak_intensity) {
                mz.push(peak_mz);
                intensity.push(I::from_decoded(peak_intensity));
            } else {
                dropped += 1;
            }
        });
        check_centroid_order(mz, event)?;
        return Ok((Some(crate::ScanMode::Centroid), dropped));
    }
    let peaks = raw.read_peaks_only_with(source, scan_number, scratch)?;
    let dropped = extend_valid_peaks(
        peaks.iter().map(|p| (p.mz, f64::from(p.intensity))),
        mz,
        intensity,
    );
    Ok((Some(crate::ScanMode::Centroid), dropped))
}

/// How far below the centroid before it a stored centroid may lie. Orbitrap Astral lists have
/// neighbours out of order by up to 0.057 m/z (PRIDE PXD066701), which
/// msconvert writes in stored order.
const MAX_CENTROID_STEP_BACK: f64 = 1.0;

/// Refuse a centroid list whose m/z order shows damaged data. Two scans of a damaged copy of PRIDE
/// PXD015669 QEHF1_10931_JB.raw have m/z values and intensities up to 1e34, which msconvert writes
/// without a message.
///
/// Not checked: SRM scans and scans with several mass ranges (multi-range SIM), whose peaks follow
/// the order of the method's transitions or ranges. TSQ files do not come here: their scan
/// formats are flat. A non-finite m/z does not either, [`valid_peak`] has dropped and counted it.
fn check_centroid_order(mz: &[f64], event: Option<&ScanEvent>) -> Result<()> {
    let in_method_order = event.is_some_and(|event| {
        event.fraction_collectors.len() > 1
            || matches!(
                event.preamble.scan_type(),
                Some(crate::ScanType::Srm | crate::ScanType::Crm)
            )
    });
    if in_method_order {
        return Ok(());
    }
    if mz
        .windows(2)
        .any(|pair| pair[1] < pair[0] - MAX_CENTROID_STEP_BACK)
    {
        return Err(crate::Error::CorruptData(
            "centroid list is not in m/z order",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centroids_out_of_order_are_refused() {
        let check = |mz: &[f64]| check_centroid_order(mz, None);
        // scan 1204 of the damaged file
        assert!(check(&[566.8, 3.906666453443792e30, 1.7654466323662907e22]).is_err());
        assert!(check(&[375.1, 375.1, 566.8]).is_ok());
        assert!(check(&[]).is_ok());
        // PXD066701 500pg__RA8_rep2 scan 17138, as msconvert writes it
        assert!(check(&[559.2518920898438, 559.2518310546875, 559.343994140625]).is_ok());
    }

    #[test]
    fn peaks_in_method_order_are_not_refused() {
        let event = |scan_type: u8, ranges: &[(f64, f64)]| {
            let mut bytes = vec![0u8; 136];
            bytes[7] = scan_type;
            ScanEvent {
                preamble: crate::scan_event::ScanEventPreamble {
                    bytes: bytes.into(),
                },
                reactions: Vec::new(),
                fraction_collectors: ranges
                    .iter()
                    .map(|&(low_mz, high_mz)| crate::scan_event::FractionCollector {
                        low_mz,
                        high_mz,
                    })
                    .collect(),
                coefficients: Vec::new(),
                source_fragmentations: Vec::new(),
            }
        };
        let (one, two) = ((400.0, 900.0), (200.0, 300.0));
        let descending = [850.4, 620.3, 250.1];
        let full = event(0, &[one]);
        assert_eq!(full.preamble.scan_type(), Some(crate::ScanType::Full));
        assert!(check_centroid_order(&descending, Some(&full)).is_err());
        let ranges = event(0, &[one, two]);
        assert!(check_centroid_order(&descending, Some(&ranges)).is_ok());
        let srm = event(3, &[one]);
        assert_eq!(srm.preamble.scan_type(), Some(crate::ScanType::Srm));
        assert!(check_centroid_order(&descending, Some(&srm)).is_ok());
    }

    const MIXED_PEAKS: [(f64, f64); 7] = [
        (100.0, 1.0),
        (-1.0, 2.0),
        (0.0, 3.0),
        (f64::NAN, 4.0),
        (200.0, f64::NAN),
        (300.0, 1e300),
        (f64::INFINITY, 5.0),
    ];

    #[test]
    fn invalid_peaks_are_dropped_not_the_scan() {
        let mut mz = Vec::new();
        let mut intensity: Vec<f64> = Vec::new();
        let dropped = extend_valid_peaks(MIXED_PEAKS.into_iter(), &mut mz, &mut intensity);
        assert_eq!(dropped, 6);
        assert_eq!(mz, [100.0]);
        assert_eq!(intensity, [1.0]);
        let mut mz = Vec::new();
        let mut intensity: Vec<f64> = Vec::new();
        let valid = [(100.0, 0.0), (200.0, 1.0)];
        assert_eq!(
            extend_valid_peaks(valid.into_iter(), &mut mz, &mut intensity),
            0
        );
        assert_eq!(mz.len(), 2);
    }

    #[test]
    fn narrowed_and_full_precision_fills_keep_the_same_peaks() {
        // The record path stores f32 intensities and the arrays path f64;
        // both must keep and drop exactly the same peaks.
        let peaks = [(100.0, 1.5), (-1.0, 2.0), (200.0, 1e300), (300.0, 2.5)];
        let mut wide_mz = Vec::new();
        let mut wide: Vec<f64> = Vec::new();
        let mut narrow_mz = Vec::new();
        let mut narrow: Vec<f32> = Vec::new();
        let wide_dropped = extend_valid_peaks(peaks.into_iter(), &mut wide_mz, &mut wide);
        let narrow_dropped = extend_valid_peaks(peaks.into_iter(), &mut narrow_mz, &mut narrow);
        assert_eq!(wide_dropped, narrow_dropped);
        assert_eq!(wide_mz, narrow_mz);
        assert_eq!(wide.iter().map(|v| *v as f32).collect::<Vec<f32>>(), narrow);
    }

    #[test]
    fn a_refilled_buffer_keeps_its_allocation() {
        // What the into path relies on: clear() keeps capacity, so a second
        // scan of the same size reuses the buffer instead of allocating.
        let mut mz = Vec::new();
        let mut intensity: Vec<f32> = Vec::new();
        extend_valid_peaks(MIXED_PEAKS.into_iter(), &mut mz, &mut intensity);
        mz.clear();
        intensity.clear();
        let capacity = (mz.capacity(), intensity.capacity());
        assert!(capacity.0 > 0 && capacity.1 > 0);
        let dropped = extend_valid_peaks(MIXED_PEAKS.into_iter(), &mut mz, &mut intensity);
        assert_eq!(dropped, 6);
        assert_eq!(mz, [100.0]);
        assert_eq!(intensity, [1.0_f32]);
        assert_eq!((mz.capacity(), intensity.capacity()), capacity);
    }

    #[test]
    fn profile_calibration_rejects_missing_ftms_and_nonfinite_values() {
        assert!(validate_profile_calibration(&[], Some(crate::Analyzer::FTMS)).is_err());
        assert!(validate_profile_calibration(&[], None).is_err());
        let nan = f64::NAN;
        for (coefficients, valid) in [([nan, 0.0, 1.0, 1.0], true), ([0.0, nan, 1.0, 1.0], false)] {
            let result = validate_profile_calibration(&coefficients, Some(crate::Analyzer::FTMS));
            assert_eq!(result.is_ok(), valid);
        }
        assert!(validate_profile_calibration(&[], Some(crate::Analyzer::ITMS)).is_ok());
        assert!(validate_profile_calibration(&[0.0, 1.0], Some(crate::Analyzer::FTMS)).is_err());
        assert!(validate_profile_calibration(
            &[0.0, 0.0, f64::NAN, 1.0],
            Some(crate::Analyzer::FTMS)
        )
        .is_err());
    }

    fn event(level: u8, mz: Option<f64>) -> ScanEvent {
        let mut bytes = vec![0u8; 136];
        bytes[6] = level;
        ScanEvent {
            preamble: crate::scan_event::ScanEventPreamble {
                bytes: bytes.into(),
            },
            reactions: mz
                .into_iter()
                .map(|precursor_mz| crate::scan_event::Reaction {
                    precursor_mz,
                    unknown_double: 0.0,
                    energy: 0.0,
                    unknown_long1: 0,
                    unknown_long2: 0,
                })
                .collect(),
            fraction_collectors: vec![],
            coefficients: vec![],
            source_fragmentations: Vec::new(),
        }
    }

    #[test]
    fn master_scans_that_cannot_be_are_counted() {
        let check = |scans: &[(u32, Option<i32>)]| {
            let c = MasterScanCheck::of(10, scans);
            assert_eq!(c.total() > 0, c.first.is_some());
            ((c.missing, c.not_earlier, c.higher_level), c.first)
        };
        let ms1 = (1, None);
        // before and after the run
        let scans = [ms1, (2, Some(9)), (2, Some(13))];
        assert_eq!(check(&scans), ((2, 0, 0), Some((11, 9))));
        // the scan itself, and a later one
        let scans = [ms1, (2, Some(11)), (2, Some(13)), ms1];
        assert_eq!(check(&scans), ((0, 2, 0), Some((11, 11))));
        // an MS2 scan triggered by an MS3 scan
        let scans = [ms1, (2, Some(10)), (3, Some(11)), (2, Some(12))];
        assert_eq!(check(&scans), ((0, 0, 1), Some((13, 12))));
    }

    #[test]
    fn right_and_absent_master_scans_are_not_counted() {
        let scans = [
            (1, None),
            // HCD of the MS1 scan, then ETD triggered by that HCD (PRIDE PXD007058)
            (2, Some(10)),
            (2, Some(11)),
            // MS3 of the HCD scan and of the MS1 scan
            (3, Some(11)),
            (3, Some(10)),
            // no master scan: DIA, direct infusion, or no such trailer entry
            (2, Some(0)),
            (2, Some(-1)),
            (2, None),
            // the number of an MS1 scan is not used
            (1, Some(9999)),
        ];
        assert_eq!(MasterScanCheck::of(10, &scans), MasterScanCheck::default());
    }

    #[test]
    fn derived_master_follows_the_cycle() {
        // MS1, MS2 500, MS2 600, MS3 of 500, MS3 of 600, MS1, MS2 700
        let events = [
            event(1, None),
            event(2, Some(500.0)),
            event(2, Some(600.0)),
            event(3, Some(500.0)),
            event(3, Some(600.0)),
            event(1, None),
            event(2, Some(700.0)),
            event(3, Some(900.0)),
        ];
        let master = |idx| derived_master(&events, 10, idx, event_level(&events[idx as usize]));
        assert_eq!(master(0), None);
        assert_eq!(master(1), Some(10));
        assert_eq!(master(2), Some(10));
        assert_eq!(master(3), Some(11));
        assert_eq!(master(4), Some(12));
        assert_eq!(master(6), Some(15));
        // No same-precursor MS2 in the cycle: the nearest one.
        assert_eq!(master(7), Some(16));
    }

    #[test]
    fn derived_master_is_a_survey_scan_over_the_ion() {
        let survey = |low_mz: f64, high_mz: f64, scan_type: u8| {
            let mut e = event(1, None);
            std::sync::Arc::make_mut(&mut e.preamble.bytes)[7] = scan_type;
            e.fraction_collectors = vec![crate::scan_event::FractionCollector { low_mz, high_mz }];
            e
        };
        // as PXD000187: survey, zoom of 699.74, its MS2, zoom of 458.96, its MS2; then two surveys
        let events = [
            survey(300.0, 1600.0, 0),
            survey(695.0, 705.0, 1),
            event(2, Some(699.74)),
            survey(454.0, 464.0, 1),
            event(2, Some(458.96)),
            survey(300.0, 700.0, 0),
            survey(700.0, 1600.0, 0),
            event(2, Some(500.0)),
            event(2, Some(900.0)),
            // outside both
            event(2, Some(200.0)),
        ];
        let master = |idx| derived_master(&events, 1, idx, 2);
        assert_eq!([master(2), master(4)], [Some(1), Some(1)]);
        assert_eq!(
            [master(7), master(8), master(9)],
            [Some(6), Some(7), Some(7)]
        );
    }

    #[test]
    fn isolation_target_is_not_inferred_from_monoisotopic_mass() {
        assert_eq!(
            precursor_masses(None, Some(499.8), Some(500.0)),
            (Some(500.0), Some(499.8))
        );
        assert_eq!(
            precursor_masses(None, Some(499.8), None),
            (None, Some(499.8))
        );
        assert_eq!(
            precursor_masses(Some(501.0), Some(f64::NAN), Some(500.0)),
            (Some(501.0), Some(501.0))
        );
    }
}
