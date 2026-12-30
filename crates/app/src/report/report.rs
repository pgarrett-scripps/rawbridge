//! The report document and the recorder that fills it while msconvert runs.

use crate::cli::run::SharedBuffer;
use crate::cli::{Config, Console, ConvertError, Engine};
use crate::convert::ConvertObserver;
use crate::report::list::{Collector, StatsSpectrumList};
use crate::report::stats::{RunStats, StatsJson};
use crate::report::sys::{self, RssScope};
use rawbridge_msdata::io::Format;
use rawbridge_msdata::model::cv::try_cv_term_info;
use rawbridge_msdata::model::{
    MS_instrument_model, MS_instrument_serial_number, MS_mass_spectrometer_file_format, MSData,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Schema identifier written as `"schema"`.
pub const SCHEMA: &str = "msconvert-report/1";

#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct Report {
    pub schema: &'static str,
    pub msconvert_version: String,
    pub started: String,
    pub finished: String,
    pub args: Vec<String>,
    pub files: Vec<FileEntry>,
    /// `--merge` only: the merged output.
    pub merged: Option<MergedEntry>,
    pub totals: Totals,
}

#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct InputJson {
    pub path: String,
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
    /// Reader `getType()` that identified the input (`Thermo RAW`, `mzML`, ...).
    pub format: Option<String>,
    pub vendor: Option<String>,
    /// The source file's mass spectrometer file format CV term.
    pub file_format_term: Option<String>,
    pub instrument_model: Option<String>,
    pub instrument_serial: Option<String>,
}

#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct OutputJson {
    pub path: String,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct ErrorJson {
    /// `user` (aborts the run), `failed` (file counted as failed, conversion continues),
    /// `fatal` (unexpected error, aborts).
    pub kind: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct FileEntry {
    pub input: InputJson,
    pub outputs: Vec<OutputJson>,
    /// `ok`, `error`, or `skipped` (not processed because an earlier file aborted the run).
    pub status: &'static str,
    pub error: Option<ErrorJson>,
    /// What this file adds to msconvert's exit code: 0 ok, 1 failed or aborted.
    pub exit_code: i32,
    pub wall_time_s: Option<f64>,
    pub peak_rss_bytes: Option<u64>,
    pub peak_rss_scope: Option<&'static str>,
    /// Statistics of the spectra and chromatograms written; `null` if no run was written.
    pub stats: Option<StatsJson>,
    pub filters: FiltersJson,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct MergedEntry {
    pub outputs: Vec<OutputJson>,
    pub status: &'static str,
    pub error: Option<ErrorJson>,
    pub wall_time_s: f64,
    pub peak_rss_bytes: Option<u64>,
    pub peak_rss_scope: &'static str,
    pub stats: Option<StatsJson>,
    pub filters: FiltersJson,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
pub struct FiltersJson {
    pub spectrum: Vec<String>,
    pub chromatogram: Vec<String>,
}

#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct Totals {
    pub files: usize,
    pub ok: usize,
    pub error: usize,
    pub skipped: usize,
    pub spectra: u64,
    pub chromatograms: u64,
    pub output_bytes: u64,
    pub wall_time_s: f64,
    pub peak_rss_bytes: Option<u64>,
    /// The exit code msconvert returned (unchanged by `--report`).
    pub exit_code: i32,
    /// Text written to stderr outside any file (argument errors, output directory errors).
    pub warnings: Vec<String>,
}

/// `Thermo RAW` -> `Thermo`; open formats have no vendor.
pub fn vendor_of(type_name: &str) -> Option<&'static str> {
    let t = type_name.to_ascii_lowercase();
    [
        ("thermo", "Thermo Fisher Scientific"),
        ("bruker", "Bruker"),
        ("agilent", "Agilent"),
        ("waters", "Waters"),
        ("sciex", "SCIEX"),
        ("abi", "SCIEX"),
        ("shimadzu", "Shimadzu"),
    ]
    .iter()
    .find(|(k, _)| t.starts_with(k))
    .map(|(_, v)| *v)
}

/// Splits captured stderr into non-empty lines (`\r` progress fragments become lines too).
pub fn warning_lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .split(['\n', '\r'])
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Per-run information gathered by the observer.
#[derive(Default)]
struct Current {
    format: Option<&'static str>,
    file_format_term: Option<String>,
    instrument_model: Option<String>,
    instrument_serial: Option<String>,
    collectors: Vec<(Arc<Collector>, u64)>,
    outputs: Vec<String>,
}

impl Current {
    /// `format`: that of the output.
    fn stats(&self, format: Format) -> Option<RunStats> {
        if self.collectors.is_empty() {
            return None;
        }
        let mut st = RunStats::default();
        for (c, chroms) in &self.collectors {
            let mut s = c.stats();
            s.chromatograms = if holds_chromatograms(format) {
                *chroms
            } else {
                0
            };
            st.merge(&s);
        }
        Some(st)
    }
}

/// Whether a writer of `format` writes the chromatograms of a run.
fn holds_chromatograms(format: Format) -> bool {
    !matches!(
        format,
        Format::MzXML | Format::Mgf | Format::Ms1 | Format::Cms1 | Format::Ms2 | Format::Cms2
    )
}

/// [`ConvertObserver`] filling the entry of the file being converted.
#[derive(Default)]
pub struct Recorder {
    current: Mutex<Current>,
    /// Merge mode: identified formats and read errors per input.
    merge_inputs: Mutex<Vec<MergeInput>>,
}

/// `--merge`: how reading one input went.
struct MergeInput {
    input: String,
    format: Option<&'static str>,
    error: Option<String>,
}

impl Recorder {
    fn lock(&self) -> std::sync::MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn reset(&self) -> Current {
        std::mem::take(&mut *self.lock())
    }
}

fn term_name(p: &rawbridge_msdata::model::CVParam) -> String {
    try_cv_term_info(p.cvid).map_or_else(|| format!("{:?}", p.cvid), |i| i.name.to_string())
}

impl ConvertObserver for Recorder {
    fn identified(&self, input: &str, type_name: &'static str) {
        self.lock().format = Some(type_name);
        let mut m = self.merge_inputs.lock().unwrap_or_else(|e| e.into_inner());
        m.push(MergeInput {
            input: input.to_string(),
            format: Some(type_name),
            error: None,
        });
    }

    fn read_failed(&self, input: &str, error: &rawbridge_msdata::io::Error) {
        let mut m = self.merge_inputs.lock().unwrap_or_else(|e| e.into_inner());
        match m
            .iter_mut()
            .rev()
            .find(|e| e.input == input && e.error.is_none())
        {
            Some(e) => e.error = Some(error.to_string()),
            None => m.push(MergeInput {
                input: input.to_string(),
                format: None,
                error: Some(error.to_string()),
            }),
        }
    }

    fn before_write(&self, _input: Option<&str>, msd: &mut MSData) {
        let mut cur = self.lock();
        if cur.file_format_term.is_none() {
            cur.file_format_term = msd
                .file_description
                .source_file_ptrs
                .iter()
                .find_map(|sf| {
                    sf.params
                        .cv_param_child_ref(MS_mass_spectrometer_file_format)
                })
                .map(term_name);
        }
        if cur.instrument_model.is_none() || cur.instrument_serial.is_none() {
            for ic in &msd.instrument_configuration_ptrs {
                if cur.instrument_model.is_none()
                    && let Some(p) = ic.params.cv_param_child_ref(MS_instrument_model)
                {
                    cur.instrument_model = Some(if p.cvid == MS_instrument_model {
                        p.value.clone()
                    } else {
                        term_name(p)
                    })
                    .filter(|s| !s.is_empty());
                }
                if cur.instrument_serial.is_none()
                    && let Some(p) = ic.params.cv_param_ref(MS_instrument_serial_number)
                    && !p.value.is_empty()
                {
                    cur.instrument_serial = Some(p.value.clone());
                }
            }
        }
        let chromatograms = msd
            .run
            .chromatogram_list_ptr
            .as_ref()
            .map_or(0, |c| c.size() as u64);
        if let Some(list) = msd.run.spectrum_list_ptr.take() {
            let (wrapped, collector) = StatsSpectrumList::wrap(list);
            msd.run.spectrum_list_ptr = Some(wrapped);
            cur.collectors.push((collector, chromatograms));
        } else {
            cur.collectors.push((Collector::new(0), chromatograms));
        }
    }

    fn written(&self, _input: Option<&str>, output: &str) {
        self.lock().outputs.push(output.to_string());
    }
}

/// Options taken off the command line before pwiz parsing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReportOptions {
    /// `--report PATH` (`-` is stdout).
    pub path: Option<String>,
    /// `--report-hash`
    pub hash: bool,
}

/// Removes `--report PATH`, `--report=PATH` and `--report-hash` from `argv` (argv\[0\] is
/// kept). The rest is passed to pwiz's parser unchanged, so outputs, including the
/// MS:1001885 command line, are the same as without the flags. `Err` for `--report` without
/// a value.
pub fn extract_args(
    argv: &[std::ffi::OsString],
) -> Result<(Vec<std::ffi::OsString>, ReportOptions), String> {
    let mut out = Vec::with_capacity(argv.len());
    let mut opts = ReportOptions::default();
    let mut it = argv.iter().enumerate();
    while let Some((i, a)) = it.next() {
        let s = a.to_str();
        if i == 0 {
            out.push(a.clone());
        } else if s == Some("--report-hash") {
            opts.hash = true;
        } else if s == Some("--report") {
            match it.next() {
                Some((_, v)) => {
                    opts.path = Some(
                        v.to_str()
                            .ok_or("[msconvert] --report path is not valid UTF-8")?
                            .to_string(),
                    )
                }
                None => return Err("[msconvert] --report requires a path (or - for stdout)".into()),
            }
        } else if let Some(v) = s.and_then(|s| s.strip_prefix("--report=")) {
            if v.is_empty() {
                return Err("[msconvert] --report requires a path (or - for stdout)".into());
            }
            opts.path = Some(v.to_string());
        } else {
            out.push(a.clone());
        }
    }
    Ok((out, opts))
}

/// The run being reported: wraps the conversion [`Engine`] and records one entry per file.
pub struct ReportingEngine<'a> {
    inner: &'a dyn Engine,
    recorder: Arc<Recorder>,
    hash: bool,
    tee: Mutex<Option<crate::report::tee::StderrTee>>,
    files: Mutex<Vec<FileEntry>>,
    merged: Mutex<Option<MergedEntry>>,
    preamble_warnings: Mutex<Vec<String>>,
    started: String,
    clock: Instant,
}

impl<'a> ReportingEngine<'a> {
    /// `inner` must have `recorder` installed as its observer.
    pub fn new(inner: &'a dyn Engine, recorder: Arc<Recorder>, hash: bool) -> Self {
        ReportingEngine {
            inner,
            recorder,
            hash,
            tee: Mutex::new(crate::report::tee::StderrTee::start()),
            files: Mutex::new(Vec::new()),
            merged: Mutex::new(None),
            preamble_warnings: Mutex::new(Vec::new()),
            started: sys::now_rfc3339(),
            clock: Instant::now(),
        }
    }

    fn filters(config: &Config) -> FiltersJson {
        FiltersJson {
            spectrum: config.filters.clone(),
            chromatogram: config.chromatogram_filters.clone(),
        }
    }

    /// Starts capturing stderr for one unit of work. Returns the console tap used where the
    /// fd-level tee is unavailable.
    fn begin_capture(&self, console: &mut Console) -> Option<SharedBuffer> {
        let mut tee = self.tee.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = tee.as_mut() {
            let before = warning_lines(&t.take());
            self.preamble_warnings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend(before);
            None
        } else {
            let tap = SharedBuffer::default();
            console.set_stderr_tap(Some(tap.clone()));
            Some(tap)
        }
    }

    fn end_capture(&self, console: &mut Console, tap: Option<SharedBuffer>) -> Vec<String> {
        match tap {
            Some(tap) => {
                console.set_stderr_tap(None);
                warning_lines(&tap.bytes())
            }
            None => {
                let mut tee = self.tee.lock().unwrap_or_else(|e| e.into_inner());
                tee.as_mut()
                    .map(|t| warning_lines(&t.take()))
                    .unwrap_or_default()
            }
        }
    }

    fn input_json(&self, path: &str, cur: &Current) -> InputJson {
        let p = Path::new(path);
        InputJson {
            path: path.to_string(),
            size_bytes: sys::path_size(p),
            sha256: if self.hash { sys::sha256_file(p) } else { None },
            format: cur.format.map(str::to_string),
            vendor: cur.format.and_then(vendor_of).map(str::to_string),
            file_format_term: cur.file_format_term.clone(),
            instrument_model: cur.instrument_model.clone(),
            instrument_serial: cur.instrument_serial.clone(),
        }
    }

    fn outputs_json(outputs: &[String]) -> Vec<OutputJson> {
        outputs
            .iter()
            .map(|o| OutputJson {
                path: o.clone(),
                size_bytes: if o == "-" {
                    None
                } else {
                    sys::path_size(Path::new(o))
                },
            })
            .collect()
    }

    /// Finishes the report: `args` are the original arguments (without argv\[0\]), `exit_code`
    /// msconvert's return value. Restores stderr.
    pub fn finish(self, args: Vec<String>, config: Option<&Config>, exit_code: i32) -> Report {
        let tail = self
            .tee
            .into_inner()
            .unwrap_or_else(|e| e.into_inner())
            .map(|t| t.finish())
            .unwrap_or_default();
        let mut warnings = self
            .preamble_warnings
            .into_inner()
            .unwrap_or_else(|e| e.into_inner());
        warnings.extend(warning_lines(&tail));
        let mut files = self.files.into_inner().unwrap_or_else(|e| e.into_inner());
        let merged = self.merged.into_inner().unwrap_or_else(|e| e.into_inner());

        // files the run never reached (an earlier user error aborted it)
        if let Some(config) = config
            && !config.merge
        {
            for name in config.filenames.iter().skip(files.len()) {
                files.push(FileEntry {
                    input: InputJson {
                        path: name.clone(),
                        size_bytes: sys::path_size(Path::new(name)),
                        sha256: None,
                        format: None,
                        vendor: None,
                        file_format_term: None,
                        instrument_model: None,
                        instrument_serial: None,
                    },
                    outputs: Vec::new(),
                    status: "skipped",
                    error: None,
                    exit_code: 0,
                    wall_time_s: None,
                    peak_rss_bytes: None,
                    peak_rss_scope: None,
                    stats: None,
                    filters: Self::filters(config),
                    warnings: Vec::new(),
                });
            }
        }

        let count = |s: &str| files.iter().filter(|f| f.status == s).count();
        let mut spectra = 0;
        let mut chromatograms = 0;
        let mut output_bytes = 0;
        let all_stats = files
            .iter()
            .filter_map(|f| f.stats.as_ref())
            .chain(merged.iter().filter_map(|m| m.stats.as_ref()));
        for s in all_stats {
            spectra += s.spectra.total;
            chromatograms += s.chromatograms;
        }
        for o in files
            .iter()
            .flat_map(|f| &f.outputs)
            .chain(merged.iter().flat_map(|m| &m.outputs))
        {
            output_bytes += o.size_bytes.unwrap_or(0);
        }
        let totals = Totals {
            files: files.len(),
            ok: count("ok"),
            error: count("error"),
            skipped: count("skipped"),
            spectra,
            chromatograms,
            output_bytes,
            wall_time_s: self.clock.elapsed().as_secs_f64(),
            peak_rss_bytes: files
                .iter()
                .filter_map(|f| f.peak_rss_bytes)
                .chain(merged.iter().filter_map(|m| m.peak_rss_bytes))
                .chain(sys::peak_rss(RssScope::Process))
                .max(),
            exit_code,
            warnings,
        };
        Report {
            schema: SCHEMA,
            msconvert_version: version(),
            started: self.started,
            finished: sys::now_rfc3339(),
            args,
            files,
            merged,
            totals,
        }
    }
}

/// `rawbridge <crate version> (ProteoWizard 3.0.26121 compatible)`.
pub fn version() -> String {
    format!(
        "rawbridge {} (ProteoWizard 3.0.26121 compatible)",
        env!("CARGO_PKG_VERSION")
    )
}

fn error_json(e: &ConvertError) -> ErrorJson {
    let (kind, message) = match e {
        ConvertError::User(m) => ("user", m),
        ConvertError::Failed(m) => ("failed", m),
        ConvertError::Fatal(m) => ("fatal", m),
    };
    ErrorJson {
        kind,
        message: message.clone(),
    }
}

impl Engine for ReportingEngine<'_> {
    fn convert_file(
        &self,
        input: &str,
        config: &Config,
        written: &mut Vec<PathBuf>,
        console: &mut Console,
    ) -> Result<(), ConvertError> {
        let tap = self.begin_capture(console);
        self.recorder.reset();
        self.recorder
            .merge_inputs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let scope = sys::reset_peak_rss();
        let t0 = Instant::now();
        let result = self.inner.convert_file(input, config, written, console);
        let wall = t0.elapsed().as_secs_f64();
        let rss = sys::peak_rss(scope);
        let warnings = self.end_capture(console, tap);
        let cur = self.recorder.reset();
        let entry = FileEntry {
            input: self.input_json(input, &cur),
            outputs: Self::outputs_json(&cur.outputs),
            status: if result.is_ok() { "ok" } else { "error" },
            error: result.as_ref().err().map(error_json),
            exit_code: i32::from(result.is_err()),
            wall_time_s: Some(wall),
            peak_rss_bytes: rss,
            peak_rss_scope: Some(scope.as_str()),
            stats: cur.stats(config.write_config.format).map(|s| s.to_json()),
            filters: Self::filters(config),
            warnings,
        };
        self.files
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(entry);
        result
    }

    fn merge_files(
        &self,
        inputs: &[String],
        config: &Config,
        console: &mut Console,
    ) -> Result<usize, ConvertError> {
        let tap = self.begin_capture(console);
        self.recorder.reset();
        self.recorder
            .merge_inputs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let scope = sys::reset_peak_rss();
        let t0 = Instant::now();
        let result = self.inner.merge_files(inputs, config, console);
        let wall = t0.elapsed().as_secs_f64();
        let rss = sys::peak_rss(scope);
        let warnings = self.end_capture(console, tap);
        let cur = self.recorder.reset();
        let per_input = std::mem::take(
            &mut *self
                .recorder
                .merge_inputs
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        let mut files = self.files.lock().unwrap_or_else(|e| e.into_inner());
        for input in inputs {
            let rec = per_input.iter().find(|r| &r.input == input);
            let format = rec.and_then(|r| r.format);
            let read_error = rec.and_then(|r| r.error.clone());
            let p = Path::new(input);
            files.push(FileEntry {
                input: InputJson {
                    path: input.clone(),
                    size_bytes: sys::path_size(p),
                    sha256: if self.hash { sys::sha256_file(p) } else { None },
                    format: format.map(str::to_string),
                    vendor: format.and_then(vendor_of).map(str::to_string),
                    file_format_term: None,
                    instrument_model: None,
                    instrument_serial: None,
                },
                outputs: Vec::new(),
                status: if read_error.is_some() { "error" } else { "ok" },
                exit_code: i32::from(read_error.is_some()),
                error: read_error.map(|message| ErrorJson {
                    kind: "failed",
                    message,
                }),
                wall_time_s: None,
                peak_rss_bytes: None,
                peak_rss_scope: None,
                stats: None,
                filters: Self::filters(config),
                warnings: Vec::new(),
            });
        }
        *self.merged.lock().unwrap_or_else(|e| e.into_inner()) = Some(MergedEntry {
            outputs: Self::outputs_json(&cur.outputs),
            status: if result.is_ok() { "ok" } else { "error" },
            error: result.as_ref().err().map(error_json),
            wall_time_s: wall,
            peak_rss_bytes: rss,
            peak_rss_scope: scope.as_str(),
            stats: cur.stats(config.write_config.format).map(|s| s.to_json()),
            filters: Self::filters(config),
            warnings,
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn extract_removes_only_report_flags() {
        let (rest, o) = extract_args(&os(&[
            "msconvert",
            "a.raw",
            "--report",
            "r.json",
            "--mgf",
            "--report-hash",
            "-o",
            "out",
        ]))
        .unwrap();
        assert_eq!(rest, os(&["msconvert", "a.raw", "--mgf", "-o", "out"]));
        assert_eq!(o.path.as_deref(), Some("r.json"));
        assert!(o.hash);

        let (rest, o) = extract_args(&os(&["msconvert", "--report=-", "x.mzML"])).unwrap();
        assert_eq!(rest, os(&["msconvert", "x.mzML"]));
        assert_eq!(o.path.as_deref(), Some("-"));

        let (rest, o) = extract_args(&os(&["msconvert", "x.mzML", "--zlib"])).unwrap();
        assert_eq!(rest, os(&["msconvert", "x.mzML", "--zlib"]));
        assert_eq!(o, ReportOptions::default());

        assert!(extract_args(&os(&["msconvert", "x", "--report"])).is_err());
        assert!(extract_args(&os(&["msconvert", "x", "--report="])).is_err());
    }

    #[test]
    fn vendors_and_warnings() {
        assert_eq!(vendor_of("Thermo RAW"), Some("Thermo Fisher Scientific"));
        assert_eq!(vendor_of("Sciex WIFF2"), Some("SCIEX"));
        assert_eq!(vendor_of("mzML"), None);
        assert_eq!(
            warning_lines(b"a\r\n\nb  \rc"),
            vec!["a".to_string(), "b".to_string(), "c".to_string()]
        );
    }
}
