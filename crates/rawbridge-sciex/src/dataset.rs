//! An open Sciex `.wiff` (+ `.wiff.scan`): method, sample and scan index read from the compound
//! file at open, scan data read lazily from `.wiff.scan`.
//! Vocabulary and derivation: OpenReadout's `docs/formats/sciex-wiff.md`, `docs/provenance/sciex-wiff.md`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use rawbridge_core::bytes::{le_f64, le_u16, le_u32};
use rawbridge_core::cfb::Cfb;
use rawbridge_core::source::{Fs, Input};
use rawbridge_core::{
    AcquisitionType, Error, Result, RunInfo, SignalChannelInfo, Software, SpectraInfo, Spectrum,
    Trace, TraceInfo,
};
use serde_json::{Value, json};

use crate::FORMAT_ID;
use crate::layout::{
    DeviceChannel, ExperimentHeader, IndexRecord, MassRange, Period, SAMPLE_BLOCK_HEADER,
    SAMPLE_BLOCK_MAGIC, SCAN_FILE_HEADER, SCAN_TYPE_ENHANCED_MS, SCAN_TYPE_ENHANCED_PRODUCT_ION,
    SCAN_TYPE_ENHANCED_RESOLUTION, SCAN_TYPE_MRM, SCAN_TYPE_NEUTRAL_LOSS, SCAN_TYPE_PRECURSOR_ION,
    SCAN_TYPE_PRODUCT_ION, SCAN_TYPE_Q1, SCAN_TYPE_TOF_MS, SCAN_TYPE_TOF_PRODUCT, STREAM_PREAMBLE,
    decode_grid_scan, decode_tdc, dependent_charges, expand_zero_runs, index_trailing, log_fields,
    method_count, method_dir, parse_device_channels, parse_device_data, parse_experiment_header,
    parse_index, parse_mass_ranges, parse_parameter, parse_period, parse_smrm_window_s,
    parse_windows, place, precursor_slot, sample_methods, sample_strings,
    scans_without_charge_record, swath_windows, tdc_step, tof_calibration, tof_mz, utf16_runs,
};

/// Largest stream read whole from the compound file (the scan index is the largest).
const MAX_STREAM: u64 = 1 << 30;
/// Largest scan read from `.wiff.scan`.
const MAX_SCAN: u64 = 1 << 28;
/// Largest number of values one MRM cycle may expand to.
const MAX_ROW: usize = 1 << 22;

/// One experiment of the acquisition method.
#[derive(Debug, Clone, Default)]
pub struct Experiment {
    /// Zero-based experiment number (`ExperimentN`).
    pub number: u32,
    /// `ExperimentHeader`, when present.
    pub header: Option<ExperimentHeader>,
    /// Transitions or mass ranges (`MassRangeEx`).
    pub ranges: Vec<MassRange>,
    /// TDC bins per stored step of the experiment's TOF data (`ExperimentHeaderEx`); 0 when
    /// unknown, and the experiment's TOF scans are then refused.
    pub tdc_step: u64,
    /// Detection window (s) of a scheduled MRM experiment (`sMRM`), when it is scheduled.
    pub scheduled_window_s: Option<u32>,
}

impl Experiment {
    fn scan_type(&self) -> Option<u16> {
        self.header.map(|h| h.scan_type)
    }
    fn polarity(&self) -> &'static str {
        match self.header.map(|h| h.polarity) {
            Some(1) => "negative",
            Some(0) => "positive",
            _ => "unknown",
        }
    }
    fn kind(&self) -> &'static str {
        match self.scan_type() {
            Some(SCAN_TYPE_MRM) => "MRM",
            Some(SCAN_TYPE_TOF_MS) => "TOF MS",
            Some(SCAN_TYPE_TOF_PRODUCT) => "TOF product ion",
            Some(SCAN_TYPE_Q1) => "Q1 scan",
            Some(SCAN_TYPE_PRECURSOR_ION) => "precursor ion",
            Some(SCAN_TYPE_PRODUCT_ION) => "product ion",
            Some(SCAN_TYPE_NEUTRAL_LOSS) => "neutral loss",
            Some(SCAN_TYPE_ENHANCED_PRODUCT_ION) => "enhanced product ion",
            Some(SCAN_TYPE_ENHANCED_MS) => "enhanced MS",
            Some(_) => "other",
            None => "unknown",
        }
    }
    fn ms_level(&self) -> u32 {
        match self.scan_type() {
            Some(SCAN_TYPE_TOF_MS | SCAN_TYPE_ENHANCED_MS | SCAN_TYPE_Q1) => 1,
            _ => 2,
        }
    }
}

/// What the spectra of one index record are made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanKind {
    /// MRM: one spectrum per Q1 among the cycle's scheduled transitions ([`mrm_groups`]).
    Srm,
    /// A TOF scan.
    Tof,
    /// A quadrupole or ion-trap scan stored as counts on an m/z grid.
    Grid,
}

/// The spectra of one index record, numbered from `first`.
#[derive(Debug, Clone, Copy)]
struct RecordSpectra {
    first: u64,
    record: u32,
    kind: ScanKind,
}

/// The spectra of a sample, kept per index record. An MRM cycle can hold a spectrum for each of
/// hundreds of precursors, so the reader works out a spectrum's transitions when it reads the
/// spectrum, and memory grows with the index records rather than with the spectra.
#[derive(Debug, Clone, Default)]
struct SpectrumTable {
    records: Vec<RecordSpectra>,
    len: u64,
}

impl SpectrumTable {
    fn len(&self) -> u64 {
        self.len
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The record that holds spectrum `i`, and the spectrum's position among its spectra.
    fn get(&self, i: u64) -> Option<(&RecordSpectra, usize)> {
        if i >= self.len {
            return None;
        }
        let k = self
            .records
            .partition_point(|r| r.first <= i)
            .checked_sub(1)?;
        let r = self.records.get(k)?;
        Some((r, usize::try_from(i - r.first).ok()?))
    }
}

/// The MRM record read last: its transitions grouped by Q1 and, once read, its values. Readers
/// go through the spectra in order, and all the spectra of a cycle share its record.
#[derive(Debug)]
struct MrmCache {
    run: u32,
    record: u32,
    groups: Vec<Vec<u32>>,
    row: Option<Vec<f32>>,
}

/// One sample (`SampleSubtree/SampleN`): a run.
#[derive(Debug, Clone, Default)]
pub struct Sample {
    /// Sample number (1-based, `SampleN`).
    pub number: u32,
    /// Position of its acquisition method in the dataset's; `None` when the file does not name it.
    method: Option<usize>,
    /// The scan index.
    pub index: Vec<IndexRecord>,
    /// Bytes after the last whole index record.
    pub index_trailing: usize,
    /// Scheduled-MRM windows (start, end) in ms per transition of the first experiment.
    pub windows: Vec<(u32, u32)>,
    /// The same for each experiment after the first.
    later_windows: Vec<Vec<(u32, u32)>>,
    /// The windows come from the method (expected times and detection window), not the sample.
    pub windows_from_method: bool,
    /// Text of the `Log` stream.
    pub log: Option<String>,
    /// Strings of `SampleDABE/DATA` (sample name, id, comment, data file, method, …).
    pub strings: Vec<String>,
    /// Acquisition start (ISO-8601 local clock, with its UTC offset when the compound file gives it) from `SampleTable`.
    pub started_at: Option<String>,
    tof_calibration: Vec<u8>,
    tdc_width_ns: Option<f64>,
    precursors: Vec<u8>,
    /// Precursor charges of data-dependent scans by (cycle, dependent position)
    /// (`DDERealTimeDataEx`).
    charges: BTreeMap<(u32, u32), u16>,
    /// Single-file layout (no `.wiff.scan`): the sample's `Scan` stream inside the `.wiff`,
    /// as its sectors and size; index offsets count from its 32-byte preamble.
    scan_stream: Option<(Vec<u32>, u64)>,
    /// Where the sample's scan data start in `.wiff.scan`: after its block header, the samples'
    /// blocks following each other; `None` when the block header is not where the earlier
    /// samples' data end.
    scan_base: Option<u64>,
    /// Length of its data in the `.wiff.scan`.
    data_len: u64,
    spectra: SpectrumTable,
    /// LC devices recorded with the sample: their channels and values (one per sample time).
    pub devices: Vec<Device>,
}

/// An LC device's channels and, per channel, its values.
pub type Device = (Vec<DeviceChannel>, Vec<Vec<f64>>);

/// Where a method's TOF product ion scans have their precursors.
#[derive(Debug, Default)]
enum ProductPrecursors {
    /// In each sample's `DDERealTimeData`; the header's m/z is a placeholder.
    DataDependent,
    /// In each experiment's header.
    #[default]
    Fixed,
    /// The isolation window of each such experiment (`SWATHMethod`); none when they are unusable.
    Swath(Vec<[f64; 2]>),
}

/// An acquisition method.
#[derive(Debug, Default)]
struct Method {
    /// `MethodSubtree/Method<number>`.
    number: u32,
    experiments: Vec<Experiment>,
    product_precursors: ProductPrecursors,
    /// Its periods; none when their scans cannot be told apart.
    periods: Vec<Period>,
    /// Where the instrument computer kept it.
    path: Option<String>,
}

/// An open `.wiff`.
#[derive(Debug)]
pub struct SciexDataset {
    path: PathBuf,
    /// Where the `.wiff` and `.wiff.scan` are read from.
    fs: Fs,
    scan_path: Option<PathBuf>,
    scan_len: Option<u64>,
    cfb: Cfb,
    methods: Vec<Method>,
    /// Position in `methods` of the one [`vendor_metadata`](Self::vendor_metadata) describes.
    described: usize,
    samples: Vec<Sample>,
    software: Option<String>,
    notes: Vec<String>,
    mrm_cache: Mutex<Option<MrmCache>>,
}

/// Acquisition method `method` (1-based), and what was wrong or left out.
fn read_method<R: Read + Seek>(
    cfb: &Cfb,
    f: &mut R,
    path: &Path,
    method: u32,
) -> (Method, Vec<String>) {
    let mut notes = Vec::new();
    let base = method_dir(cfb, method);
    let base = base.as_str();
    let period_count = cfb
        .entries
        .iter()
        .filter(|e| !e.is_stream)
        .filter_map(|e| e.path.strip_prefix(&format!("{base}/Period")))
        .filter(|rest| !rest.contains('/'))
        .count();
    // Several periods follow each other in the scan index, each with its own experiments, which
    // are numbered through all of them, as ProteoWizard does.
    let mut experiment_dirs: Vec<String> = Vec::new();
    let mut periods = Vec::with_capacity(period_count);
    let mut first_record = Some(0usize);
    for p in 0..period_count {
        let dir = format!("{base}/Period{p}");
        let first_experiment = experiment_dirs.len();
        let dirs = (0..4096u32)
            .map(|n| format!("{dir}/Experiment{n}"))
            .take_while(|dir| {
                let mut entries = cfb.entries.iter();
                entries.any(|e| e.path.eq_ignore_ascii_case(dir))
            });
        experiment_dirs.extend(dirs);
        let count = experiment_dirs.len() - first_experiment;
        let Some(first) = first_record else {
            continue;
        };
        periods.push(Period {
            first_experiment,
            experiments: count,
            first_record: first,
        });
        if p + 1 < period_count {
            first_record = read_stream(cfb, f, path, &format!("{dir}/PeriodStream"))
                .and_then(|b| parse_period(&b))
                .filter(|&(cycles, n)| n == count && cycles > 0)
                .and_then(|(cycles, n)| first.checked_add(cycles.checked_mul(n)?));
        }
    }
    if periods.len() < period_count {
        periods.clear();
        notes.push(format!(
            "no spectra are listed: the method has {period_count} periods, and PeriodStream does not say which scans belong to each"
        ));
    }
    let mut experiments = Vec::new();
    for (n, dir) in (0u32..).zip(&experiment_dirs) {
        let header = read_stream(cfb, f, path, &format!("{dir}/ExperimentHeader"))
            .and_then(|b| parse_experiment_header(&b));
        let expected = header.map_or(1 << 16, |h| h.range_count as usize);
        // Newer files: `MassRangeEx` (4th value: expected retention time of a scheduled
        // transition, dwell time in ms of an unscheduled one; see below). Older Analyst
        // files: `MassRange`, the same records with the dwell time (ms) in that place.
        let ex = read_stream(cfb, f, path, &format!("{dir}/MassRangeEx/MassRangeEx"));
        let from_ex = ex.is_some();
        let mut ranges = match ex {
            Some(b) => parse_mass_ranges(&b, expected),
            None => read_stream(cfb, f, path, &format!("{dir}/MassRange/MassRange"))
                .map(|b| {
                    let mut ranges = parse_mass_ranges(&b, expected);
                    ranges.iter_mut().for_each(value_is_dwell);
                    ranges
                })
                .unwrap_or_default(),
        };
        // Analyst QS (PXD001561, QSTAR Elite): a storage per range. Its masses are not used:
        // the scan window is in `ExperimentHeaderEx`.
        if ranges.is_empty() {
            ranges = range_storages(cfb, f, path, dir, expected);
        }
        if let Some(h) = header
            && ranges.len() != h.range_count as usize
        {
            notes.push(format!(
                "experiment {n}: {} of {} mass ranges parsed",
                ranges.len(),
                h.range_count
            ));
        }
        let tdc_step = read_stream(cfb, f, path, &format!("{dir}/ExperimentHeaderEx"))
            .map_or(0, |b| tdc_step(&b));
        let scheduled_window_s =
            read_stream(cfb, f, path, &format!("{dir}/sMRM")).and_then(|b| parse_smrm_window_s(&b));
        // an MRM experiment that is not scheduled stores each transition's dwell
        // time (ms) where a scheduled one stores its expected retention time. Checked on
        // PressureTrace1.wiff (Analyst 1.7.0, `sMRM` flag 0): 33 transitions of 20 ms plus a
        // 5 ms pause each make the measured 0.825 s cycle.
        if from_ex
            && scheduled_window_s.is_none()
            && header.map(|h| h.scan_type) == Some(SCAN_TYPE_MRM)
        {
            ranges.iter_mut().for_each(value_is_dwell);
        }
        experiments.push(Experiment {
            number: n,
            header,
            ranges,
            tdc_step,
            scheduled_window_s,
        });
    }
    let products = experiments
        .iter()
        .filter(|e| e.scan_type() == Some(SCAN_TYPE_TOF_PRODUCT))
        .count();
    let table = read_stream(cfb, f, path, &format!("{base}/SWATHMethod"));
    let product_precursors = match swath_windows(&table.unwrap_or_default()) {
        Ok(windows) if windows.is_empty() => {
            let dde = format!("{base}/DDE");
            let mut entries = cfb.entries.iter();
            if entries.any(|e| e.path.eq_ignore_ascii_case(&dde)) {
                ProductPrecursors::DataDependent
            } else {
                ProductPrecursors::Fixed
            }
        }
        Ok(windows) if windows.len() == products => ProductPrecursors::Swath(windows),
        unusable => {
            let why = unusable.map_or_else(
                |e| e,
                |w| {
                    format!(
                        "SWATHMethod lists {} windows for {products} product ion experiments",
                        w.len()
                    )
                },
            );
            notes.push(format!(
                "the precursor m/z of the SWATH scans is missing: {why}"
            ));
            ProductPrecursors::Swath(Vec::new())
        }
    };
    let method_path = read_stream(
        cfb,
        f,
        path,
        &format!("MethodSubtree/Method{method}/AcqMethodFileInfoStm"),
    )
    .and_then(|b| {
        utf16_runs(&b, 4).into_iter().next().map(|s| {
            let lower = s.to_ascii_lowercase();
            match lower.find(".dam") {
                Some(i) => s[..i + 4].to_string(),
                None => s,
            }
        })
    });
    let method = Method {
        number: method,
        experiments,
        product_precursors,
        periods,
        path: method_path,
    };
    (method, notes)
}

/// The mass ranges of the experiment in `dir` kept as `MassRangeN` storages, with their
/// parameters only (`MassRangeN/CompoundDepParams/ParameterK/ParameterData`); at most `expected`.
fn range_storages<R: Read + Seek>(
    cfb: &Cfb,
    f: &mut R,
    path: &Path,
    dir: &str,
    expected: usize,
) -> Vec<MassRange> {
    let mut out = Vec::new();
    for n in 0..expected.min(64) {
        let base = format!("{dir}/MassRange{n}");
        if cfb.stream(&format!("{base}/MassRange")).is_none() {
            break;
        }
        let parameters = (0..64)
            .map_while(|k| {
                let name = format!("{base}/CompoundDepParams/Parameter{k}/ParameterData");
                read_stream(cfb, f, path, &name)
            })
            .filter_map(|b| parse_parameter(&b))
            .collect();
        out.push(MassRange {
            expected_rt_min: f32::NAN,
            parameters,
            ..MassRange::default()
        });
    }
    out
}

/// Move a range's 4th value from `expected_rt_min` to the `dwell_ms` parameter.
fn value_is_dwell(r: &mut MassRange) {
    r.parameters.push(("dwell_ms".into(), r.expected_rt_min));
    r.expected_rt_min = f32::NAN;
}

fn read_stream<R: Read + Seek>(cfb: &Cfb, f: &mut R, path: &Path, name: &str) -> Option<Vec<u8>> {
    let e = cfb.stream(name)?;
    if e.size > MAX_STREAM {
        return None;
    }
    cfb.read(f, path, e, MAX_STREAM).ok()
}

/// The `.wiff` a path names: the file itself, or the `.wiff` beside a `.wiff.scan` (name matched
/// case-insensitively: published pairs differ in case, e.g. `X_AQ.wiff` + `X_aq.wiff.scan`).
pub fn wiff_path(fs: &Fs, path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name.to_ascii_lowercase().ends_with(".wiff.scan") {
        let wiff = &name[..name.len() - 5];
        return path
            .parent()
            .and_then(|dir| fs.find_in_dir(dir, wiff))
            .unwrap_or_else(|| path.with_file_name(wiff));
    }
    path.to_path_buf()
}

/// The `.wiff.scan` beside a `.wiff` (name matched case-insensitively).
fn scan_file(fs: &Fs, wiff: &Path) -> Option<PathBuf> {
    let want = format!("{}.scan", wiff.file_name()?.to_string_lossy());
    fs.find_in_dir(wiff.parent()?, &want)
        .filter(|p| fs.is_file(p))
}

/// Sample `n`'s acquisition start in `SampleTable`: one 30-byte record per sample from 0x30
/// (u16 sample count at 0x2A), each starting with its u16 sample number, the start as a u32 at
/// +0x0E. A record whose number is not `n` is not used, except that sample 1 keeps upstream's
/// fixed read at 0x3E (upstream reads sample 1 only; checked on all ten samples of
/// Enolase_repeats_AQv1.4.2.wiff against ProteoWizard).
fn sample_start(table: &[u8], n: u32) -> Option<u32> {
    const FIRST: usize = 0x30;
    const RECORD: usize = 30;
    let at = FIRST + (n as usize).checked_sub(1)? * RECORD;
    let count = le_u16(table, 0x2A).map_or(0, u32::from);
    if n <= count && le_u16(table, at).map(u32::from) == Some(n) {
        return le_u32(table, at + 0x0E);
    }
    (n == 1).then(|| le_u32(table, 0x3E)).flatten()
}

/// The acquisition computer's UTC offset (seconds, a whole quarter hour), from the first
/// sample's start. `SampleTable` holds the local clock stored as seconds since 1970 as if it
/// were UTC (OpenReadout's provenance log). The compound file's storages carry
/// creation times in UTC ([MS-CFB]); the earliest is within a second of the first start, so
/// their difference, rounded to a quarter hour, is the offset. Later samples start after the
/// file was created and use this same offset.
fn utc_offset(first_secs: u32, cfb: &Cfb) -> Option<i64> {
    /// Seconds from 1601-01-01 (FILETIME) to 1970-01-01.
    const EPOCH_DIFF_SECS: i64 = 11_644_473_600;
    if !(631_152_000..4_102_444_800).contains(&u64::from(first_secs)) {
        return None;
    }
    let utc = cfb
        .entries
        .iter()
        .filter(|e| !e.is_stream && e.created > 0)
        .map(|e| i64::try_from(e.created / 10_000_000).unwrap_or(0) - EPOCH_DIFF_SECS)
        .filter(|s| (631_152_000..4_102_444_800).contains(s))
        .min()?;
    let offset = i64::from(first_secs) - utc;
    let quarter = (offset + 450).div_euclid(900) * 900;
    if (offset - quarter).abs() > 120 || quarter.abs() > 14 * 3600 {
        return None;
    }
    Some(quarter)
}

/// A `SampleTable` start as ISO-8601: with the computer's UTC offset (`…+08:00`) when known,
/// otherwise as a local clock with no zone.
fn local_start_to_iso(secs: u32, offset: Option<i64>) -> Option<String> {
    // 1990-01-01 .. 2100-01-01: anything else is not a plausible acquisition time
    if !(631_152_000..4_102_444_800).contains(&u64::from(secs)) {
        return None;
    }
    let clock = rawbridge_core::time::unix_to_iso8601(i64::from(secs), 0);
    let clock = clock.strip_suffix('Z').unwrap_or(&clock).to_string();
    let Some(quarter) = offset else {
        return Some(clock);
    };
    let sign = if quarter < 0 { '-' } else { '+' };
    let q = quarter.abs();
    Some(format!(
        "{clock}{sign}{:02}:{:02}",
        q / 3600,
        (q % 3600) / 60
    ))
}

/// `Analyst 1.7.2` as name and version.
fn software(text: &str) -> Software {
    match text.rsplit_once(' ') {
        Some((name, v)) if v.starts_with(|c: char| c.is_ascii_digit()) => {
            Software::new(name, Some(v.to_string()))
        }
        _ => Software::new(text, None),
    }
}

impl SciexDataset {
    /// Open a `.wiff` (or the `.wiff` beside a `.wiff.scan`).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_input(&Input::local(path.as_ref()))
    }

    /// Open an [`Input`]: a local `.wiff` (or `.wiff.scan`), or one held in memory or by the
    /// host, with its companion in the same namespace.
    pub fn open_input(input: &Input) -> Result<Self> {
        Self::open_input_method(input, 1)
    }

    /// [`SciexDataset::open`] with acquisition method `method` (1-based,
    /// `MethodSubtree/Method<method>`) in [`vendor_metadata`](Self::vendor_metadata) instead of the
    /// first. A `.wiff` may hold several methods, each sample naming its own in
    /// `SampleSubtree/SampleTable`: its spectra are described by that one either way.
    pub fn open_method(path: &Path, method: u32) -> Result<Self> {
        Self::open_input_method(&Input::local(path), method)
    }

    fn open_input_method(input: &Input, method: u32) -> Result<Self> {
        if input
            .path()
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("wiff2"))
        {
            return Err(Error::unsupported(
                FORMAT_ID,
                ".wiff2 (SCIEX OS) files",
                "WIFF2 data are encrypted; this project does not circumvent that. Export mzML from SCIEX OS or convert with the vendor's tools, then open the export.",
            ));
        }
        let fs = input.fs().clone();
        let path = wiff_path(&fs, input.path());
        let mut f = fs.open(&path).map_err(|e| Error::io(&path, e))?;
        let cfb = Cfb::open(&mut f, &path, FORMAT_ID)?;
        let mut notes: Vec<String> = cfb
            .problems
            .iter()
            .map(|p| format!("compound file: {p}"))
            .collect();
        // Each sample names its method; with one method in the file there is nothing to tell.
        let method_count = method_count(&cfb);
        let sample_table = read_stream(&cfb, &mut f, &path, "SampleSubtree/SampleTable");
        let named = sample_table
            .as_deref()
            .filter(|_| method_count > 1)
            .and_then(|b| sample_methods(b, method_count));
        let mut numbers: BTreeSet<u32> = named.iter().flatten().flatten().copied().collect();
        numbers.insert(method);
        let mut methods = Vec::with_capacity(numbers.len());
        for &number in &numbers {
            let (method, said) = read_method(&cfb, &mut f, &path, number);
            methods.push(method);
            notes.extend(said.into_iter().map(|note| {
                if method_count > 1 {
                    format!("method {number}: {note}")
                } else {
                    note
                }
            }));
        }
        let position = |number: u32| methods.iter().position(|m| m.number == number);
        let described = position(method).unwrap_or(0);
        let software = read_stream(&cfb, &mut f, &path, "FileRec_Str").and_then(|b| {
            utf16_runs(&b, 4).into_iter().find_map(|s| {
                let i = s.find("Analyst").or_else(|| s.find("SCIEX OS"))?;
                let t = &s[i..];
                Some(t.split('&').next().unwrap_or(t).trim().to_string())
            })
        });
        let scan_path = scan_file(&fs, &path);
        let scan_len = scan_path
            .as_ref()
            .and_then(|p| fs.metadata(p).ok())
            .map(|m| m.len());
        // Without a `.wiff.scan`, older Analyst (QS) files keep each sample's scans in a `Scan`
        // stream inside the `.wiff`.
        let single_file = scan_path.is_none()
            && cfb
                .stream("SampleSubtree/Sample1/Scan")
                .is_some_and(|e| e.size > STREAM_PREAMBLE as u64);
        if single_file {
        } else if scan_path.is_none() {
            notes.push(format!(
                "no {}.scan beside the .wiff: scan headers (times, MS levels, precursors) are read from the .wiff, peaks and MRM values need the .wiff.scan",
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ));
        }
        let offset = sample_table
            .as_deref()
            .and_then(|t| sample_start(t, 1))
            .and_then(|s| utc_offset(s, &cfb));
        let no_method = Method::default();
        let mut samples = Vec::new();
        for n in 1..=4096u32 {
            let dir = format!("SampleSubtree/Sample{n}");
            if !cfb
                .entries
                .iter()
                .any(|e| e.path.eq_ignore_ascii_case(&dir))
            {
                break;
            }
            let own_method = if method_count > 1 {
                let named = named.as_ref().and_then(|m| *m.get(n as usize - 1)?);
                named.and_then(position)
            } else {
                Some(described)
            };
            if own_method.is_none() {
                notes.push(format!(
                    "sample {n}: SampleTable does not name its acquisition method, one of {method_count}; its spectra are left out"
                ));
            }
            let Method {
                experiments,
                periods,
                ..
            } = own_method.map_or(&no_method, |m| &methods[m]);
            let idx = read_stream(&cfb, &mut f, &path, &format!("{dir}/Idx")).unwrap_or_default();
            let mut index = parse_index(&idx);
            let index_trailing = index_trailing(idx.len());
            if index_trailing != 0 {
                notes.push(format!(
                    "sample {n}: the scan index ends {index_trailing} bytes into a record (truncated); {} whole records are used",
                    index.len()
                ));
            }
            // The next sample's block follows all of this one's data, a cut last cycle included.
            let data_len = data_end(&index);
            // An acquisition that stops part-way through a cycle leaves records of its first
            // experiments only; the vendor's library stops at the last whole cycle, and so do we.
            let last = periods.iter().rfind(|p| p.first_record < index.len());
            let in_cycle = last.map_or(0, |p| p.experiments);
            let partial = last
                .and_then(|p| (index.len() - p.first_record).checked_rem(in_cycle))
                .unwrap_or(0);
            if partial > 0 && index.len() > partial {
                index.truncate(index.len() - partial);
                notes.push(format!(
                    "sample {n}: the last cycle is incomplete ({partial} of {in_cycle} experiments recorded); its records are left out, as the vendor's library leaves them out"
                ));
            }
            // Each experiment's own windows: the sample's, else the method's.
            let mut windows = Vec::with_capacity(experiments.len());
            let mut windows_from_method = false;
            for (k, exp) in experiments.iter().enumerate() {
                let stored = format!("{dir}/SampleDAM/sMRMPro_adw{}/sMRMPro_adw_Times", k + 1);
                let stored = read_stream(&cfb, &mut f, &path, &stored)
                    .map(|b| parse_windows(&b))
                    .filter(|w| !w.is_empty());
                // Windows are matched to transitions by position.
                if let Some(w) = &stored
                    && exp.scan_type() == Some(SCAN_TYPE_MRM)
                    && w.len() < exp.ranges.len()
                {
                    notes.push(format!(
                        "sample {n}: experiment {} has {} windows for {} transitions (sMRMPro_adw_Times is cut short); the transitions without one are left out",
                        k + 1,
                        w.len(),
                        exp.ranges.len()
                    ));
                }
                windows.push(stored.unwrap_or_else(|| {
                    let derived = derived_windows(&experiments[k..]);
                    windows_from_method |= k == 0 && !derived.is_empty();
                    derived
                }));
            }
            let later_windows = windows.split_off(windows.len().min(1));
            let windows = windows.pop().unwrap_or_default();
            let log = read_stream(&cfb, &mut f, &path, &format!("{dir}/Log"))
                .map(|b| utf16_runs(&b, 2).join("\n"));
            let strings = read_stream(&cfb, &mut f, &path, &format!("{dir}/SampleDABE/DATA"))
                .map(|b| sample_strings(&b))
                .unwrap_or_default();
            let started_at = sample_table
                .as_deref()
                .and_then(|t| sample_start(t, n))
                .and_then(|s| local_start_to_iso(s, offset));
            let tof_calibration =
                read_stream(&cfb, &mut f, &path, &format!("{dir}/TOFCalibrationData"))
                    .unwrap_or_default();
            let tdc_width_ns = read_stream(&cfb, &mut f, &path, &format!("{dir}/TDCInfo"))
                .and_then(|b| le_f64(&b, 32))
                .filter(|w| w.is_finite() && *w > 0.0);
            let precursors = read_stream(&cfb, &mut f, &path, &format!("{dir}/DDERealTimeData"))
                .unwrap_or_default();
            let charge_table = format!("{dir}/DDERealTimeDataEx");
            let charge_table = cfb.stream(&charge_table).map(|_| {
                // one that cannot be read lacks every record
                read_stream(&cfb, &mut f, &path, &charge_table).unwrap_or_default()
            });
            let charges = charge_table
                .as_deref()
                .map(|b| dependent_charges(b).into_iter().collect())
                .unwrap_or_default();
            notes.extend(missing_precursors(
                n,
                &index,
                periods,
                experiments,
                &precursors,
                charge_table.as_deref(),
            ));
            let scan_stream = if single_file {
                match cfb.stream(&format!("{dir}/Scan")) {
                    Some(e) => cfb.sectors(e)?.map(|sectors| (sectors, e.size)),
                    None => None,
                }
            } else {
                None
            };
            let mut devices = Vec::new();
            for k in 0..64u32 {
                let ddir = format!("{dir}/Devices/Device_{k}");
                let Some(ch) = read_stream(&cfb, &mut f, &path, &format!("{ddir}/Channel")) else {
                    break;
                };
                let channels = parse_device_channels(&ch);
                let data = read_stream(&cfb, &mut f, &path, &format!("{ddir}/DevData"))
                    .map(|b| parse_device_data(&b, channels.len()))
                    .unwrap_or_default();
                if !channels.is_empty() && data.first().is_some_and(|c| !c.is_empty()) {
                    devices.push((channels, data));
                }
            }
            let mut s = Sample {
                number: n,
                method: own_method,
                index,
                index_trailing,
                windows,
                later_windows,
                windows_from_method,
                log,
                strings,
                started_at,
                tof_calibration,
                tdc_width_ns,
                precursors,
                charges,
                scan_stream,
                data_len,
                scan_base: None,
                spectra: SpectrumTable::default(),
                devices,
            };
            s.spectra = spectrum_table(&s, periods, experiments);
            samples.push(s);
        }
        // `.wiff.scan` holds one block per sample: a 24-byte header, then the scans its index
        // points to (offsets count from the end of that header).
        if let Some(sp) = &scan_path
            && let Ok(mut h) = fs.open(sp)
        {
            let mut pos = SCAN_FILE_HEADER - SAMPLE_BLOCK_HEADER;
            let mut ok = true;
            for s in &mut samples {
                let mut head = [0u8; 12];
                ok = ok
                    && h.seek(SeekFrom::Start(pos)).is_ok()
                    && h.read_exact(&mut head).is_ok()
                    && le_u32(&head, 0) == Some(SAMPLE_BLOCK_MAGIC)
                    && le_u32(&head, 8) == Some(s.number);
                s.scan_base = ok.then_some(pos + SAMPLE_BLOCK_HEADER);
                pos = pos + SAMPLE_BLOCK_HEADER + s.data_len;
            }
            // Files whose first block has no header keep the fixed start of the scan data.
            if let Some(first) = samples.first_mut()
                && first.scan_base.is_none()
            {
                first.scan_base = Some(SCAN_FILE_HEADER);
            }
        }
        if samples.is_empty() {
            return Err(Error::corrupt(
                FORMAT_ID,
                "no SampleSubtree/Sample1 storage: not a WIFF data file",
            ));
        }
        let unsupported: BTreeSet<&str> = methods
            .iter()
            .flat_map(|m| &m.experiments)
            .filter(|e| {
                !matches!(
                    e.scan_type(),
                    Some(
                        SCAN_TYPE_MRM
                            | SCAN_TYPE_TOF_MS
                            | SCAN_TYPE_TOF_PRODUCT
                            | SCAN_TYPE_Q1
                            | SCAN_TYPE_PRECURSOR_ION
                            | SCAN_TYPE_NEUTRAL_LOSS
                            | SCAN_TYPE_PRODUCT_ION
                            | SCAN_TYPE_ENHANCED_PRODUCT_ION
                            | SCAN_TYPE_ENHANCED_MS
                    )
                )
            })
            .map(Experiment::kind)
            .collect();
        if !unsupported.is_empty() {
            notes.push(format!(
                "experiments of scan type(s) {} are listed but their scans are not decoded",
                unsupported.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        Ok(SciexDataset {
            path,
            fs,
            scan_path,
            scan_len,
            cfb,
            methods,
            described,
            samples,
            software,
            notes,
            mrm_cache: Mutex::new(None),
        })
    }

    fn method_of(&self, s: &Sample) -> Option<&Method> {
        self.methods.get(s.method?)
    }

    fn experiment_of(&self, s: &Sample, record: u32) -> Option<(u32, &Experiment)> {
        let method = self.method_of(s)?;
        let (cycle, position) = place(&method.periods, record as usize)?;
        Some((cycle as u32 + 1, method.experiments.get(position)?))
    }

    fn sample(&self, run: u32) -> Result<&Sample> {
        self.samples.get(run as usize).ok_or_else(|| {
            Error::Usage(format!(
                "run {run} does not exist ({} samples)",
                self.samples.len()
            ))
        })
    }

    fn read_scan_bytes(&self, s: &Sample, rec: &IndexRecord) -> Result<Vec<u8>> {
        let len = u64::from(rec.byte_len);
        if let (None, Some((sectors, size))) = (&self.scan_path, &s.scan_stream) {
            if len > MAX_SCAN {
                return Err(Error::unsupported(
                    FORMAT_ID,
                    format!("a scan of {len} bytes"),
                    "Scans above 256 MiB are not read.",
                ));
            }
            let start = STREAM_PREAMBLE as u64 + u64::from(rec.offset);
            let mut f = self
                .fs
                .open(&self.path)
                .map_err(|e| Error::io(&self.path, e))?;
            return self
                .cfb
                .read_range(&mut f, &self.path, sectors, *size, start, len);
        }
        let path = self.scan_path.as_ref().ok_or_else(|| {
            Error::unsupported(
                FORMAT_ID,
                "spectra without the .wiff.scan file",
                "Put the .wiff.scan that belongs to this .wiff beside it (same name plus .scan).",
            )
        })?;
        let len = u64::from(rec.byte_len);
        if len > MAX_SCAN {
            return Err(Error::unsupported(
                FORMAT_ID,
                format!("a scan of {len} bytes"),
                "Scans above 256 MiB are not read.",
            ));
        }
        let base = s.scan_base.ok_or_else(|| {
            Error::unsupported(
                FORMAT_ID,
                format!("the scans of sample {} in the .wiff.scan", s.number),
                "The sample's block in the .wiff.scan is not where the earlier samples' data end; read sample 1, or export mzML from the vendor software.",
            )
        })?;
        let start = base + u64::from(rec.offset);
        let file_len = self.scan_len.unwrap_or(0);
        if start + len > file_len {
            return Err(Error::corrupt_at(
                FORMAT_ID,
                start,
                format!(
                    "scan data of {len} bytes at {start} runs past the end of {} ({file_len} bytes; truncated)",
                    path.display()
                ),
            ));
        }
        let mut f = self.fs.open(path).map_err(|e| Error::io(path, e))?;
        f.seek(SeekFrom::Start(start))
            .map_err(|e| Error::io(path, e))?;
        let mut buf = vec![0u8; len as usize];
        f.read_exact(&mut buf).map_err(|e| Error::io(path, e))?;
        Ok(buf)
    }

    fn spectrum_of(&self, run: u32, index: u64) -> Result<Spectrum> {
        self.spectrum_or_header(run, index, true)
    }

    /// Spectrum `index` of run `run`; with `decode` false only its header: nothing is read from
    /// the `.wiff.scan` (no peaks; an MRM group's TIC and base peak are left out, a TOF scan's
    /// come from the index record).
    fn spectrum_or_header(&self, run: u32, index: u64, decode: bool) -> Result<Spectrum> {
        let s = self.sample(run)?;
        let method = self.method_of(s).ok_or_else(|| {
            Error::unsupported(
                FORMAT_ID,
                format!("sample {} without a known acquisition method", s.number),
                "The file holds several methods and its SampleTable does not name this sample's, so its scans cannot be described.",
            )
        })?;
        let (entry, pos) = s.spectra.get(index).ok_or_else(|| {
            Error::Usage(format!(
                "spectrum {index} does not exist ({} spectra in run {run})",
                s.spectra.len()
            ))
        })?;
        let record = entry.record;
        let rec = s
            .index
            .get(record as usize)
            .ok_or_else(|| Error::corrupt(FORMAT_ID, format!("index record {record} missing")))?;
        let (cycle, exp) = self
            .experiment_of(s, record)
            .ok_or_else(|| Error::corrupt(FORMAT_ID, "no experiment described in the method"))?;
        // MRM cycles are read below, once for all the spectra they hold.
        let bytes = if decode && entry.kind != ScanKind::Srm {
            self.read_scan_bytes(s, rec)?
        } else {
            Vec::new()
        };
        let mut extra = BTreeMap::new();
        extra.insert("cycle".into(), json!(cycle));
        extra.insert("experiment".into(), json!(exp.number + 1));
        extra.insert("scan_type".into(), json!(exp.kind()));
        extra.insert("index_record".into(), json!(record));
        let native = format!(
            "sample={} period=1 cycle={cycle} experiment={}",
            s.number,
            exp.number + 1
        );
        let mut sp = Spectrum {
            index,
            // MRM groups share their cycle's index record: number spectra by position instead.
            scan_number: index + 1,
            ms_level: exp.ms_level(),
            rt_s: Some(rec.time_ms / 1000.0),
            polarity: exp.polarity().into(),
            centroided: false,
            ..Spectrum::default()
        };
        match entry.kind {
            ScanKind::Srm => {
                let n = exp.ranges.len();
                let mut cache = self
                    .mrm_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if !cache
                    .as_ref()
                    .is_some_and(|c| c.run == run && c.record == record)
                {
                    *cache = None;
                }
                let cached = cache.get_or_insert_with(|| MrmCache {
                    run,
                    record,
                    groups: mrm_groups(s, exp, record as usize),
                    row: None,
                });
                let transitions = cached.groups.get(pos).cloned().ok_or_else(|| {
                    Error::corrupt(
                        FORMAT_ID,
                        format!("index record {record} holds no MRM spectrum {pos}"),
                    )
                })?;
                if decode && cached.row.is_none() {
                    let bytes = self.read_scan_bytes(s, rec)?;
                    cached.row =
                        Some(expand_zero_runs(&bytes, (2 * n).min(MAX_ROW)).map_err(|e| {
                            Error::corrupt_at(
                                FORMAT_ID,
                                SCAN_FILE_HEADER + u64::from(rec.offset),
                                e,
                            )
                        })?);
                }
                // A header read has no values: it takes them as 2n zeros.
                let row: &[f32] = match &cached.row {
                    Some(row) if decode => row,
                    _ => &[],
                };
                let row_len = if decode { row.len() } else { 2 * n };
                // A cycle holds the transitions' values after as many leading values (zero in
                // every corpus file: QTRAP 6500/6500+, Analyst 1.6-1.7), or (older Analyst
                // files) the transitions' values alone.
                let base = if row_len == 2 * n {
                    n
                } else if row_len == n {
                    0
                } else {
                    return Err(Error::corrupt_at(
                        FORMAT_ID,
                        SCAN_FILE_HEADER + u64::from(rec.offset),
                        format!(
                            "MRM cycle holds {row_len} values, the method lists {n} transitions (expected {n} or {})",
                            2 * n
                        ),
                    ));
                };
                let mut pts: Vec<(f64, f32, u32)> = transitions
                    .iter()
                    .map(|&t| {
                        let m = &exp.ranges[t as usize];
                        let v = row.get(base + t as usize).copied().unwrap_or(0.0);
                        (f64::from(m.second_mz), v, t)
                    })
                    .collect();
                drop(cache);
                pts.sort_by(|a, b| a.0.total_cmp(&b.0));
                let first = &exp.ranges[transitions[0] as usize];
                let ces: BTreeSet<u32> = transitions
                    .iter()
                    .filter_map(|&t| exp.ranges[t as usize].parameter("CE"))
                    .map(f32::to_bits)
                    .collect();
                sp.precursor_mz = Some(f64::from(first.first_mz));
                sp.activation = Some("CID".into());
                sp.collision_energy = (ces.len() == 1)
                    .then(|| first.parameter("CE").map(f64::from))
                    .flatten();
                sp.centroided = true;
                sp.native_id = Some(format!("{native} transition={}", transitions[0]));
                extra.insert("transitions".into(), json!(transitions));
                extra.insert(
                    "compounds".into(),
                    json!(
                        pts.iter()
                            .map(|p| exp.ranges[p.2 as usize].name.clone())
                            .collect::<Vec<_>>()
                    ),
                );
                if ces.len() > 1 {
                    extra.insert(
                        "collision_energies".into(),
                        json!(
                            pts.iter()
                                .map(|p| exp.ranges[p.2 as usize].parameter("CE"))
                                .collect::<Vec<_>>()
                        ),
                    );
                }
                if decode {
                    let tic: f64 = pts.iter().map(|p| f64::from(p.1)).sum();
                    sp.total_ion_current = Some(tic);
                    if let Some(b) = pts.iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
                        sp.base_peak_mz = Some(b.0);
                        sp.base_peak_intensity = Some(f64::from(b.1));
                    }
                    sp.mz = pts.iter().map(|p| p.0).collect();
                    sp.intensity = pts.iter().map(|p| p.1).collect();
                }
            }
            ScanKind::Tof => {
                let width = s.tdc_width_ns.ok_or_else(|| {
                    Error::unsupported(
                        FORMAT_ID,
                        "TOF data without TDCInfo",
                        "The bin width (TDCInfo stream) is missing, so m/z cannot be computed.",
                    )
                })?;
                // The scan's own calibration, or the file-level one where the file says so.
                let (a, t0) =
                    tof_calibration(&s.tof_calibration, record as usize).ok_or_else(|| {
                        Error::unsupported(
                            FORMAT_ID,
                            "TOF data without a calibration",
                            "The TOFCalibrationData stream holds no calibration for this scan.",
                        )
                    })?;
                let st = exp.tdc_step;
                if st == 0 {
                    return Err(Error::unsupported(
                        FORMAT_ID,
                        "TOF data without a known bin step",
                        "ExperimentHeaderEx holds no verified number of TDC bins per step, so m/z cannot be computed.",
                    ));
                }
                let bins = if decode {
                    decode_tdc(&bytes, st).map_err(|e| {
                        Error::corrupt_at(FORMAT_ID, SCAN_FILE_HEADER + u64::from(rec.offset), e)
                    })?
                } else {
                    Vec::new()
                };
                // Non-empty steps with the empty step on each side of a run, so the profile
                // keeps its shape. A run that starts or ends with a stored zero count needs no
                // empty step on that side.
                let mut mz = Vec::with_capacity(bins.len() * 2);
                let mut it = Vec::with_capacity(bins.len() * 2);
                let mut last: Option<u64> = None;
                for (k, &(bin, count)) in bins.iter().enumerate() {
                    if count > 0 && bin >= st && last.is_none_or(|l| l < bin - st) {
                        mz.push(tof_mz((bin - st) as f64, width, a, t0));
                        it.push(0.0);
                    }
                    mz.push(tof_mz(bin as f64, width, a, t0));
                    it.push(count as f32);
                    last = Some(bin);
                    let next = bins.get(k + 1).map(|b| b.0);
                    if count > 0 && next.is_none_or(|n| n > bin + st) {
                        mz.push(tof_mz((bin + st) as f64, width, a, t0));
                        it.push(0.0);
                        last = Some(bin + st);
                    }
                }
                sp.total_ion_current = Some(rec.tic);
                if rec.base_peak_x > 0.0 {
                    sp.base_peak_mz = Some(tof_mz(rec.base_peak_x, width, a, t0));
                    sp.base_peak_intensity = Some(rec.base_peak_intensity);
                } else if let Some(&(bin, count)) = bins.iter().rev().max_by_key(|&&(_, c)| c) {
                    // no stored position (some product-ion scans): the first bin with the
                    // largest count
                    sp.base_peak_mz = Some(tof_mz(bin as f64, width, a, t0));
                    sp.base_peak_intensity = Some(f64::from(count));
                    extra.insert("tdc_bin_0_mz".into(), json!(tof_mz(0.0, width, a, t0)));
                }
                if exp.scan_type() == Some(SCAN_TYPE_TOF_PRODUCT) {
                    let products: Vec<u32> = method
                        .experiments
                        .iter()
                        .filter(|e| e.scan_type() == Some(SCAN_TYPE_TOF_PRODUCT))
                        .map(|e| e.number)
                        .collect();
                    if let Some(pos) = products.iter().position(|&n| n == exp.number) {
                        if let ProductPrecursors::Swath(windows) = &method.product_precursors {
                            // No ion is selected: the window, and its centre as the precursor
                            // m/z. The header's m/z is another one (MTBLS851: 69.015 for 65 to 90).
                            sp.isolation_window_mz = windows.get(pos).copied();
                            sp.precursor_mz =
                                sp.isolation_window_mz.map(|[lo, hi]| f64::midpoint(lo, hi));
                            extra.insert("data_independent".into(), json!(true));
                        } else {
                            let slot = (cycle as usize - 1) * products.len() + pos;
                            if let Some((p, v)) = precursor_slot(&s.precursors, slot) {
                                sp.precursor_mz = Some(p);
                                extra.insert("precursor_slot_value".into(), json!(v));
                            }
                        }
                    }
                    if s.precursors.is_empty()
                        && matches!(method.product_precursors, ProductPrecursors::Fixed)
                    {
                        sp.precursor_mz = exp.header.and_then(|h| h.fixed_mz).filter(|&m| m > 0.0);
                    }
                    // No field states it: the exports label QSTAR (Analyst QS) product ions
                    // collision-induced dissociation and TripleTOF ones beam-type CID.
                    sp.activation = Some(
                        if self
                            .software
                            .as_deref()
                            .is_some_and(|sw| sw.starts_with("Analyst QS"))
                        {
                            "CID"
                        } else {
                            "HCD"
                        }
                        .into(),
                    );
                    // A product-ion experiment whose method CE is 0 uses a rolling (per
                    // precursor) collision energy that is not stored per scan: none is reported.
                    sp.collision_energy = exp
                        .ranges
                        .first()
                        .and_then(|m| m.parameter("CE"))
                        .map(f64::from)
                        .filter(|&ce| ce != 0.0);
                }
                extra.insert(
                    "calibration".into(),
                    json!({"a": a, "t0": t0, "bin_width_ns": width}),
                );
                sp.native_id = Some(native);
                sp.mz = mz;
                sp.intensity = it;
            }
            ScanKind::Grid => {
                self.fill_grid(
                    s, rec, method, exp, cycle, &bytes, decode, &mut sp, &mut extra,
                )?;
                sp.native_id = Some(native);
            }
        }
        sp.extra = extra;
        Ok(sp)
    }

    /// Fill a grid scan (precursor ion, neutral loss, enhanced MS, enhanced product ion) into
    /// `sp`: the counts on the scan's m/z grid times their segment's scale, with the empty step on
    /// either side of every run of points; precursor, fixed m/z and collision energy from the
    /// method and `DDERealTimeData`.
    #[allow(clippy::too_many_arguments)]
    fn fill_grid(
        &self,
        s: &Sample,
        rec: &IndexRecord,
        method: &Method,
        exp: &Experiment,
        cycle: u32,
        bytes: &[u8],
        decode: bool,
        sp: &mut Spectrum,
        extra: &mut BTreeMap<String, Value>,
    ) -> Result<()> {
        let st = exp.scan_type();
        let fixed = exp.header.and_then(|h| h.fixed_mz).filter(|&m| m > 0.0);
        match st {
            // The fixed m/z is that of a product, not of a precursor.
            Some(SCAN_TYPE_PRECURSOR_ION) => {
                if let Some(m) = fixed {
                    extra.insert("product_mz".into(), json!(m));
                }
            }
            Some(SCAN_TYPE_NEUTRAL_LOSS) => {
                if let Some(m) = fixed {
                    extra.insert("neutral_loss_mz".into(), json!(m));
                }
            }
            // The method fixes the precursor of every scan.
            Some(SCAN_TYPE_PRODUCT_ION) => sp.precursor_mz = fixed,
            Some(SCAN_TYPE_ENHANCED_PRODUCT_ION) => {
                let dependent: Vec<u32> = method
                    .experiments
                    .iter()
                    .filter(|e| {
                        // An enhanced resolution scan is data-dependent too: it takes the
                        // first slot and position of each cycle (PXD001824).
                        matches!(
                            e.scan_type(),
                            Some(SCAN_TYPE_ENHANCED_PRODUCT_ION | SCAN_TYPE_ENHANCED_RESOLUTION)
                        )
                    })
                    .map(|e| e.number)
                    .collect();
                if let Some(pos) = dependent.iter().position(|&n| n == exp.number) {
                    let slot = (cycle as usize - 1) * dependent.len() + pos;
                    if let Some((p, _)) = precursor_slot(&s.precursors, slot) {
                        sp.precursor_mz = Some(p);
                    }
                    sp.precursor_charge = s
                        .charges
                        .get(&(cycle, pos as u32 + 1))
                        .map(|&z| i32::from(z));
                }
            }
            _ => {}
        }
        if sp.ms_level >= 2 {
            // Beam-type CID in the collision cell, as the exports label these scans.
            sp.activation = Some("HCD".into());
            let first = exp.ranges.first();
            sp.collision_energy = first
                .and_then(|m| m.parameter("CE"))
                .map(f64::from)
                .filter(|&ce| ce != 0.0);
            if let Some(spread) = first.and_then(|m| m.parameter("CES")).filter(|&v| v != 0.0) {
                extra.insert("collision_energy_spread".into(), json!(spread));
            }
        }
        sp.total_ion_current = Some(rec.tic);
        if !decode {
            return Ok(());
        }
        let g = decode_grid_scan(bytes).map_err(|e| {
            Error::corrupt_at(FORMAT_ID, SCAN_FILE_HEADER + u64::from(rec.offset), e)
        })?;
        // The grid's range is in the scan itself, which a header read does not open: it goes
        // in `extra`, so headers and spectra agree on `scan_window_mz` (not set).
        if let (Some(a), Some(b)) = (g.segments.first(), g.segments.last()) {
            extra.insert("grid_mz".into(), json!([a.first, b.end]));
        }
        // Empty steps between runs of points are kept (one on each side of a run); the
        // vendor library leaves out the one before the first point and after the last.
        let mut mz = Vec::with_capacity(g.points.len() * 2);
        let mut it = Vec::with_capacity(g.points.len() * 2);
        let mut last: Option<u64> = None;
        let mut base: Option<(f64, f64)> = None;
        for (i, &(k, count)) in g.points.iter().enumerate() {
            if last.is_some_and(|l| l + 1 < k)
                && let Some((m, _)) = g.at(k - 1)
            {
                mz.push(m);
                it.push(0.0);
            }
            let (m, scale) = g.at(k).ok_or_else(|| {
                Error::corrupt_at(
                    FORMAT_ID,
                    SCAN_FILE_HEADER + u64::from(rec.offset),
                    format!("point at step {k} lies past the grid"),
                )
            })?;
            let v = f64::from(count) * scale;
            if base.is_none_or(|b| v > b.1) {
                base = Some((m, v));
            }
            mz.push(m);
            it.push(v as f32);
            last = Some(k);
            let next = g.points.get(i + 1).map(|p| p.0);
            if next.is_some_and(|n| n > k + 1)
                && let Some((m, _)) = g.at(k + 1)
            {
                mz.push(m);
                it.push(0.0);
                last = Some(k + 1);
            }
        }
        sp.base_peak_mz = base.map(|b| b.0);
        sp.base_peak_intensity = base.map(|b| b.1);
        sp.mz = mz;
        sp.intensity = it;
        Ok(())
    }

    fn log_value(&self, s: &Sample, key: &str) -> Option<String> {
        let log = s.log.as_deref()?;
        log_fields(log)
            .into_iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    fn sample_string(s: &Sample, i: usize) -> Option<String> {
        s.strings
            .get(i)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty() && v != "N/A")
    }

    fn spectra_info(&self, s: &Sample) -> SpectraInfo {
        let times: Vec<f64> = s
            .spectra
            .records
            .iter()
            .filter_map(|r| s.index.get(r.record as usize))
            .map(|r| r.time_ms / 1000.0)
            .collect();
        let rt_range_s = if times.is_empty() {
            None
        } else {
            Some([
                times.iter().copied().fold(f64::INFINITY, f64::min),
                times.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            ])
        };
        let levels: BTreeSet<u32> = s
            .spectra
            .records
            .iter()
            .filter_map(|r| self.experiment_of(s, r.record))
            .map(|(_, e)| e.ms_level())
            .collect();
        let mut extra = BTreeMap::new();
        let no_method = Method::default();
        let method = self.method_of(s).unwrap_or(&no_method);
        let mut put = |k: &str, v: Option<String>| {
            if let Some(v) = v {
                extra.insert(k.to_string(), Value::from(v));
            }
        };
        put("sample_name", Self::sample_string(s, 0));
        put("sample_id", Self::sample_string(s, 1));
        put("acquired_at", s.started_at.clone());
        put("instrument_serial", self.log_value(s, "Serial Number"));
        put("method", method.path.clone());
        let pols: BTreeSet<&str> = method
            .experiments
            .iter()
            .map(Experiment::polarity)
            .collect();
        extra.insert("polarities".into(), json!(pols));
        extra.insert(
            "experiments".into(),
            json!(
                method
                    .experiments
                    .iter()
                    .map(|e| json!({
                        "experiment": e.number + 1,
                        "scan_type": e.kind(),
                        "polarity": e.polarity(),
                        "mass_ranges": e.ranges.len(),
                    }))
                    .collect::<Vec<_>>()
            ),
        );
        extra.insert(
            "cycles".into(),
            json!(cycles(&method.periods, s.index.len())),
        );
        if s.windows_from_method {
            extra.insert("scheduled_windows".into(), json!("from the method"));
        }
        extra.insert(
            "stored_spectra".into(),
            json!(if method
                .experiments
                .iter()
                .all(|e| e.scan_type() == Some(SCAN_TYPE_MRM))
            {
                "SRM"
            } else {
                "profile"
            }),
        );
        extra.insert(
            "method_summary".into(),
            json!({
                "instrument_method": method.path,
                "experiments": method.experiments.iter().map(Experiment::kind).collect::<Vec<_>>(),
            }),
        );
        SpectraInfo {
            index: s.number - 1,
            name: Self::sample_string(s, 0).or_else(|| {
                self.path
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
            }),
            scan_count: s.spectra.len(),
            ms_levels: levels.into_iter().collect(),
            rt_range_s,
            extra,
        }
    }

    fn trace_infos(&self) -> Vec<TraceInfo> {
        let chan = |i: u32, name: &str, unit: &str| SignalChannelInfo {
            index: i,
            name: name.into(),
            unit: Some(unit.into()),
            dtype: "float64".into(),
            scale: 1.0,
            offset: 0.0,
            extra: BTreeMap::new(),
        };
        let mut out = Vec::new();
        for s in &self.samples {
            for (k, name) in ["TIC", "BPC"].iter().enumerate() {
                let mut extra = BTreeMap::new();
                extra.insert("sample".into(), json!(s.number));
                extra.insert(
                    "kind".into(),
                    json!(if k == 0 {
                        "total ion current"
                    } else {
                        "base peak"
                    }),
                );
                extra.insert(
                    "source".into(),
                    json!("the scan index (Idx), one point per non-empty scan"),
                );
                extra.insert("irregular_sampling".into(), json!(true));
                out.push(TraceInfo {
                    index: out.len() as u32,
                    name: Some(if self.samples.len() > 1 {
                        format!("{name} (sample {})", s.number)
                    } else {
                        (*name).to_string()
                    }),
                    sample_rate_hz: 0.0,
                    sample_count: self.trace_rows(s).len() as u64,
                    sweep_count: 1,
                    channels: vec![chan(0, "time", "s"), chan(1, "intensity", "counts")],
                    start_s: self.trace_rows(s).first().map(|r| r.time_ms / 1000.0),
                    extra,
                });
            }
        }
        for (s, d, (channels, data)) in self.device_traces() {
            let mut extra = BTreeMap::new();
            extra.insert("sample".into(), json!(s));
            extra.insert("device".into(), json!(d));
            extra.insert(
                "source".into(),
                json!(format!(
                    "SampleSubtree/Sample{s}/Devices/Device_{d} (Channel, DevData)"
                )),
            );
            out.push(TraceInfo {
                index: out.len() as u32,
                name: Some(format!(
                    "LC device {}: {}{}",
                    d + 1,
                    channels
                        .iter()
                        .map(|c| c.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    if self.samples.len() > 1 {
                        format!(" (sample {s})")
                    } else {
                        String::new()
                    }
                )),
                sample_rate_hz: channels[0].rate_hz,
                sample_count: data[0].len() as u64,
                sweep_count: 1,
                channels: channels
                    .iter()
                    .enumerate()
                    .map(|(i, c)| SignalChannelInfo {
                        index: i as u32,
                        name: c.name.clone(),
                        unit: c.unit.clone(),
                        dtype: "float64".into(),
                        scale: 1.0,
                        offset: 0.0,
                        extra: BTreeMap::new(),
                    })
                    .collect(),
                start_s: Some(0.0),
                extra,
            });
        }
        out
    }

    /// The device traces (sample number, device number, channels and values): devices whose
    /// channels share one positive sampling rate.
    fn device_traces(&self) -> Vec<(u32, usize, &Device)> {
        let mut out = Vec::new();
        for s in &self.samples {
            for (d, dev) in s.devices.iter().enumerate() {
                let r = dev.0[0].rate_hz;
                if r.is_finite()
                    && r > 0.0
                    && dev.0.iter().all(|c| c.rate_hz.to_bits() == r.to_bits())
                {
                    out.push((s.number, d, dev));
                }
            }
        }
        out
    }

    /// Index records a TIC/BPC trace holds: every record with data (MRM: every cycle).
    fn trace_rows<'a>(&self, s: &'a Sample) -> Vec<&'a IndexRecord> {
        s.index.iter().filter(|r| r.byte_len > 0).collect()
    }

    /// Base-peak intensity of an index record: the stored value, or for MRM cycles (which store
    /// none) the largest transition value of the cycle.
    fn base_peak_of(&self, s: &Sample, record: u32, r: &IndexRecord) -> Result<f64> {
        if r.base_peak_intensity != 0.0 || r.tic == 0.0 {
            return Ok(r.base_peak_intensity);
        }
        match self.experiment_of(s, record) {
            Some((_, e))
                if matches!(
                    e.scan_type(),
                    Some(
                        SCAN_TYPE_Q1
                            | SCAN_TYPE_PRECURSOR_ION
                            | SCAN_TYPE_NEUTRAL_LOSS
                            | SCAN_TYPE_PRODUCT_ION
                            | SCAN_TYPE_ENHANCED_PRODUCT_ION
                            | SCAN_TYPE_ENHANCED_MS
                    )
                ) =>
            {
                let bytes = self.read_scan_bytes(s, r)?;
                let g = decode_grid_scan(&bytes).map_err(|err| {
                    Error::corrupt_at(FORMAT_ID, SCAN_FILE_HEADER + u64::from(r.offset), err)
                })?;
                Ok(g.points
                    .iter()
                    .filter_map(|&(k, c)| g.at(k).map(|(_, scale)| f64::from(c) * scale))
                    .fold(0.0, f64::max))
            }
            Some((_, e)) if e.scan_type() == Some(SCAN_TYPE_MRM) => {
                let bytes = self.read_scan_bytes(s, r)?;
                let row =
                    expand_zero_runs(&bytes, (2 * e.ranges.len()).min(MAX_ROW)).map_err(|err| {
                        Error::corrupt_at(FORMAT_ID, SCAN_FILE_HEADER + u64::from(r.offset), err)
                    })?;
                Ok(row.iter().copied().fold(0.0f32, f32::max).into())
            }
            _ => Ok(r.base_peak_intensity),
        }
    }
}

/// Windows of a scheduled MRM experiment whose sample stores none (`sMRMPro_adw_Times` absent):
/// each transition's expected retention time ± half the method's detection window, in ms.
/// A transition whose expected time is 0 is not scheduled and is active throughout. Empty when the first experiment is not a scheduled MRM
/// experiment. Analyst judges a window at each transition's own time within the cycle, which the
/// file does not give us, so a cycle at a window's edge may be kept or left out differently.
#[allow(clippy::float_cmp)] // 0.0 is the stored value of an unscheduled transition
fn derived_windows(experiments: &[Experiment]) -> Vec<(u32, u32)> {
    let Some(exp) = experiments.first() else {
        return Vec::new();
    };
    let (Some(SCAN_TYPE_MRM), Some(w)) = (exp.scan_type(), exp.scheduled_window_s) else {
        return Vec::new();
    };
    let half_ms = f64::from(w) * 500.0;
    let mut out = Vec::with_capacity(exp.ranges.len());
    for r in &exp.ranges {
        let rt = f64::from(r.expected_rt_min);
        if !rt.is_finite() || rt < 0.0 {
            return Vec::new();
        }
        // a transition without an expected time is acquired in every cycle
        if rt == 0.0 {
            out.push((0, u32::MAX));
            continue;
        }
        let centre = rt * 60_000.0;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let clamp = |x: f64| x.round().clamp(0.0, f64::from(u32::MAX)) as u32;
        out.push((clamp(centre - half_ms), clamp(centre + half_ms)));
    }
    out
}

/// Whole cycles in the first `records` index records, over all periods.
fn cycles(periods: &[Period], records: usize) -> usize {
    let ends = periods.iter().skip(1).map(|p| p.first_record.min(records));
    periods
        .iter()
        .zip(ends.chain([records]))
        .filter_map(|(p, end)| {
            end.saturating_sub(p.first_record)
                .checked_div(p.experiments)
        })
        .sum()
}

/// Where the data of the scans in `index` end, from the start of the sample's data.
fn data_end(index: &[IndexRecord]) -> u64 {
    index
        .iter()
        .map(|r| u64::from(r.offset) + u64::from(r.byte_len))
        .max()
        .unwrap_or(0)
}

/// What the tables of the data-dependent scans' precursors (`DDERealTimeData`) and charges
/// (`DDERealTimeDataEx`) lack for the scans of sample `n` that hold data, one sentence for each. A
/// complete table has every such scan.
fn missing_precursors(
    n: u32,
    index: &[IndexRecord],
    periods: &[Period],
    experiments: &[Experiment],
    precursors: &[u8],
    charges: Option<&[u8]>,
) -> Vec<String> {
    let mut notes = Vec::new();
    let mut note = |what: &str, table: &str, missing: usize, all: usize| {
        if missing > 0 {
            notes.push(format!(
                "sample {n}: the precursor {what} of {missing} of {all} data-dependent scans is missing ({table} is cut short)"
            ));
        }
    };
    // The scans of the experiments of these types that hold data, as (cycle, position among
    // those experiments), both from 1, and the number of those experiments.
    let scans = |types: &[u16]| {
        let is_dependent = |e: &Experiment| e.scan_type().is_some_and(|t| types.contains(&t));
        let position: Vec<Option<u32>> = experiments
            .iter()
            .scan(0, |count, e| {
                Some(is_dependent(e).then(|| {
                    *count += 1;
                    *count
                }))
            })
            .collect();
        let with_data = index.iter().enumerate().filter(|(_, r)| r.byte_len > 0);
        let scans: Vec<(u32, u32)> = with_data
            .filter_map(|(i, _)| {
                let (cycle, experiment) = place(periods, i)?;
                Some((cycle as u32 + 1, (*position.get(experiment)?)?))
            })
            .collect();
        (scans, position.iter().flatten().count())
    };
    let grid = [
        SCAN_TYPE_ENHANCED_PRODUCT_ION,
        SCAN_TYPE_ENHANCED_RESOLUTION,
    ];
    if !precursors.is_empty() {
        for types in [&[SCAN_TYPE_TOF_PRODUCT][..], &grid] {
            let (scans, count) = scans(types);
            let missing = scans.iter().filter(|&&(cycle, position)| {
                let slot = (cycle as usize - 1) * count + position as usize - 1;
                precursor_slot(precursors, slot).is_none()
            });
            note("m/z", "DDERealTimeData", missing.count(), scans.len());
        }
    }
    if let Some(charges) = charges {
        let (scans, _) = scans(&grid);
        let missing = scans_without_charge_record(charges, &scans);
        note("charge", "DDERealTimeDataEx", missing, scans.len());
    }
    notes
}

/// The spectra of a sample, in index order: one per (cycle, Q1) for MRM experiments (the
/// scheduled transitions only), one per non-empty record for TOF and grid experiments. It needs
/// only the `.wiff`: without the scan data the headers are listed and the peaks are refused.
fn spectrum_table(
    sample: &Sample,
    periods: &[Period],
    experiments: &[Experiment],
) -> SpectrumTable {
    let mut table = SpectrumTable::default();
    let mut q1s = HashSet::new();
    for (i, rec) in sample.index.iter().enumerate() {
        if rec.byte_len == 0 {
            continue;
        }
        let Some(exp) = place(periods, i).and_then(|(_, e)| experiments.get(e)) else {
            continue;
        };
        let i = i as u32;
        let (kind, count) = match exp.scan_type() {
            Some(SCAN_TYPE_MRM) => {
                q1s.clear();
                for_each_scheduled(sample, exp, i as usize, |_, q1| {
                    q1s.insert(q1);
                });
                (ScanKind::Srm, q1s.len() as u32)
            }
            Some(SCAN_TYPE_TOF_MS | SCAN_TYPE_TOF_PRODUCT) => (ScanKind::Tof, 1),
            Some(
                SCAN_TYPE_Q1
                | SCAN_TYPE_PRECURSOR_ION
                | SCAN_TYPE_NEUTRAL_LOSS
                | SCAN_TYPE_PRODUCT_ION
                | SCAN_TYPE_ENHANCED_PRODUCT_ION
                | SCAN_TYPE_ENHANCED_MS,
            ) => (ScanKind::Grid, 1),
            _ => continue,
        };
        if count == 0 {
            continue;
        }
        table.records.push(RecordSpectra {
            first: table.len,
            record: i,
            kind,
        });
        table.len += u64::from(count);
    }
    table
}

/// The transitions of MRM record `i` that its scheduling windows make active, with the bits of
/// their Q1, in transition order.
// Scan times and window bounds are whole milliseconds (u32 in the file), so exact float
// comparison is intended.
#[allow(clippy::float_cmp)]
fn for_each_scheduled(sample: &Sample, exp: &Experiment, i: usize, mut f: impl FnMut(u32, u32)) {
    let Some(rec) = sample.index.get(i) else {
        return;
    };
    let first_time = sample.index.first().map(|first| first.time_ms);
    let time = rec.time_ms;
    let boundary_switch = rec.tic == 0.0 && Some(time) != first_time;
    let windows = match (exp.number as usize).checked_sub(1) {
        None => &sample.windows,
        Some(later) => sample.later_windows.get(later).unwrap_or(&sample.windows),
    };
    for (k, range) in exp.ranges.iter().enumerate() {
        let active = match windows.get(k) {
            Some(&(start, end)) => {
                let (start, end) = (f64::from(start), f64::from(end));
                start <= time && time <= end && !(boundary_switch && (time == start || time == end))
            }
            None => windows.is_empty(),
        };
        if active {
            f(k as u32, range.first_mz.to_bits());
        }
    }
}

/// The active transitions of MRM record `i` grouped by Q1: one group per spectrum, in
/// transition order of each group's first member.
fn mrm_groups(sample: &Sample, exp: &Experiment, i: usize) -> Vec<Vec<u32>> {
    let mut groups: Vec<Vec<u32>> = Vec::new();
    let mut by_q1: HashMap<u32, usize> = HashMap::new();
    for_each_scheduled(sample, exp, i, |k, q1| {
        let g = *by_q1.entry(q1).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        if let Some(group) = groups.get_mut(g) {
            group.push(k);
        }
    });
    groups
}

impl SciexDataset {
    /// Instrument, software, start time and acquisition type, as the file states them. Describes
    /// the first sample only: the others of a file with several samples can differ.
    pub fn info(&self) -> RunInfo {
        self.sample_info(0)
    }

    /// [`info`](Self::info) of the sample at `index`, counted from 0.
    pub fn sample_info(&self, index: usize) -> RunInfo {
        let sample = self.samples.get(index);
        let mut info = RunInfo::default();
        info.instrument_model = sample.and_then(|s| self.log_value(s, "Component ID"));
        info.serial_number = sample.and_then(|s| self.log_value(s, "Serial Number"));
        info.start_time = sample.and_then(|s| s.started_at.clone());
        info.software = self.software.iter().map(|s| software(s)).collect();
        let method = sample.and_then(|s| self.method_of(s));
        let experiments = method.map_or(&[][..], |m| &m.experiments);
        if !experiments.is_empty()
            && experiments
                .iter()
                .all(|e| e.scan_type() == Some(SCAN_TYPE_MRM))
        {
            info.acquisition = AcquisitionType::Srm;
        }
        info
    }

    /// Number of spectra [`read_spectrum`](Self::read_spectrum) gives over all samples; an MRM
    /// cycle is a spectrum per precursor. [`runs`](Self::runs) has the count of each sample. This counts native reads,
    /// not the spectra of the `rawbridge` crate.
    pub fn len(&self) -> usize {
        self.samples.iter().map(|s| s.spectra.len() as usize).sum()
    }

    /// True when there is no spectrum to read.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What was wrong, lost or left out, as far as it is known once the file is open.
    pub fn warnings(&self) -> &[String] {
        &self.notes
    }

    /// One run per sample that holds spectra.
    pub fn runs(&self) -> Vec<SpectraInfo> {
        self.samples
            .iter()
            .filter(|s| !s.spectra.is_empty())
            .map(|s| self.spectra_info(s))
            .collect()
    }

    /// TIC and base peak of each sample, then the signals of LC devices.
    pub fn traces(&self) -> Vec<TraceInfo> {
        self.trace_infos()
    }

    /// The method, sample and stream records of the file as JSON. Of several methods it is the first,
    /// or the one given to [`open_method`](Self::open_method).
    pub fn vendor_metadata(&self) -> Result<Value> {
        let no_method = Method::default();
        let method = self.methods.get(self.described).unwrap_or(&no_method);
        let samples: Vec<Value> = self
            .samples
            .iter()
            .map(|s| {
                json!({
                    "sample": s.number,
                    "strings": s.strings,
                    "started_at": s.started_at,
                    "index_records": s.index.len(),
                    "scheduled_windows": s.windows.len(),
                    "log": s.log,
                    "tdc_bin_width_ns": s.tdc_width_ns,
                })
            })
            .collect();
        Ok(json!({
            "software": self.software,
            "acquisition_method": method.path,
            "periods": method.periods.len(),
            "experiments": method.experiments.iter().map(|e| json!({
                "experiment": e.number + 1,
                "scan_type_code": e.header.map(|h| h.scan_type),
                "scan_type": e.kind(),
                "polarity": e.polarity(),
                "mass_ranges": e.ranges.iter().map(|m| json!({
                    "first_mz": m.first_mz,
                    "second_mz": m.second_mz,
                    "expected_rt_min": m.expected_rt_min,
                    "name": m.name,
                    "parameters": m.parameters.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>(),
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "samples": samples,
            "streams": self.cfb.entries.iter().filter(|e| e.is_stream).map(|e| json!({"path": e.path, "size": e.size})).collect::<Vec<_>>(),
        }))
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
        let n = self.samples.len() * 2;
        let devices = self.device_traces();
        if sweep != 0 || index as usize >= n + devices.len() {
            return Err(Error::Usage(format!(
                "trace {index} sweep {sweep} does not exist ({} traces, one sweep each)",
                n + devices.len()
            )));
        }
        if index as usize >= n {
            let (_, _, (_, data)) = devices[index as usize - n];
            let start = usize::try_from(first_sample).unwrap_or(usize::MAX);
            let take = usize::try_from(max_samples).unwrap_or(usize::MAX);
            return Ok(Trace {
                trace: index,
                sweep,
                first_sample,
                channels: data
                    .iter()
                    .map(|c| c.iter().skip(start).take(take).copied().collect())
                    .collect(),
            });
        }
        let s = &self.samples[index as usize / 2];
        let rows: Vec<(usize, &IndexRecord)> = s
            .index
            .iter()
            .enumerate()
            .filter(|(_, r)| r.byte_len > 0)
            .collect();
        let start = usize::try_from(first_sample).unwrap_or(usize::MAX);
        let take = usize::try_from(max_samples).unwrap_or(usize::MAX);
        let sel: Vec<&(usize, &IndexRecord)> = rows.iter().skip(start).take(take).collect();
        let mut values = Vec::with_capacity(sel.len());
        for &&(i, r) in &sel {
            values.push(if index.is_multiple_of(2) {
                r.tic
            } else {
                self.base_peak_of(s, i as u32, r)?
            });
        }
        Ok(Trace {
            trace: index,
            sweep,
            first_sample,
            channels: vec![
                sel.iter().map(|(_, r)| r.time_ms / 1000.0).collect(),
                values,
            ],
        })
    }

    /// Spectrum `spectrum` (0-based) of run `index` of [`runs`](Self::runs).
    ///
    /// A SWATH scan selects no ion: its `precursor_mz` is the centre of its `isolation_window_mz`,
    /// and `extra["data_independent"]` is true.
    pub fn read_spectrum(&mut self, index: u32, spectrum: u64) -> Result<Spectrum> {
        self.spectrum_of(index, spectrum)
    }

    /// Index of the spectrum with scan number `scan_number` in run `run`.
    pub fn find_spectrum(&mut self, run: u32, scan_number: u64) -> Result<Option<u64>> {
        let Ok(s) = self.sample(run) else {
            return Ok(None);
        };
        // Scan numbers are positions + 1 (see `spectrum_of`).
        Ok((scan_number >= 1 && scan_number <= s.spectra.len()).then(|| scan_number - 1))
    }
}
