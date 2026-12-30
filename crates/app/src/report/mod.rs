//! `--report <PATH>`: a JSON run report (an extra, not in pwiz msconvert).
//!
//! The report flags are taken off the command line before pwiz's parser sees it
//! ([`extract_args`]), so everything msconvert writes (output files, the MS:1001885 command
//! line, console text, exit code) is what the same command without them produces. Statistics
//! are collected from the spectra the writer pulls and writes ([`list::StatsSpectrumList`]), with no
//! second pass over the data. Format: `docs/report.schema.json`.

pub mod list;
#[allow(clippy::module_inception)] // was the crate rawbridge-msc-report's module `report`
pub mod report;
pub mod stats;
pub mod sys;
pub mod tee;

pub use report::{Recorder, Report, ReportOptions, ReportingEngine, SCHEMA, extract_args, version};

use crate::cli::{Console, Engine, emit_outcome, parse_args};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

/// Where the report goes.
enum Sink {
    Stdout,
    File(std::fs::File, String),
}

fn report_error(message: &str) -> i32 {
    let _ = writeln!(std::io::stderr(), "{message}");
    1
}

/// Refuses a report path that would destroy data: an existing file that is not an earlier
/// report (an input under any name, its companion files, a file list), and any file in an input
/// folder. Empty files and devices are fine.
fn check_path(path: &Path, inputs: &[String]) -> Result<(), String> {
    if let Ok(m) = std::fs::metadata(path)
        && m.is_file()
        && m.len() > 0
    {
        let mut head = Vec::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(200).read_to_end(&mut head))
            .map_err(|e| format!("cannot read the existing file: {e}"))?;
        let head = String::from_utf8_lossy(&head);
        if !head.trim_start().starts_with('{') || !head.contains("\"msconvert-report/") {
            return Err("this file exists and is not a report; it is left as it is".into());
        }
    }
    // the folder the report goes to: that of the file itself, or of the new one
    let folder = std::fs::canonicalize(path)
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| {
            let parent = path.parent()?;
            let here = parent.as_os_str().is_empty();
            std::fs::canonicalize(if here { Path::new(".") } else { parent }).ok()
        });
    for input in inputs {
        if let (Some(folder), Ok(input_folder)) = (&folder, std::fs::canonicalize(input))
            && input_folder.is_dir()
            && folder.starts_with(input_folder)
        {
            return Err(format!("this path is inside the input {input}"));
        }
    }
    Ok(())
}

/// msconvert's `main` with a report: `original` is the full argv, `opts` what
/// [`extract_args`] took from it and `argv` the rest. `make_engine` builds the conversion
/// engine with the given observer installed. Returns the exit code, which is msconvert's.
///
/// Errors that only the report can cause (`--report -` together with `-o -`, a report path
/// that cannot be created or that would replace other data) exit 1 before anything is converted.
pub fn run_reported(
    original: &[OsString],
    argv: &[OsString],
    opts: &ReportOptions,
    make_engine: impl FnOnce(Arc<Recorder>) -> Box<dyn Engine>,
) -> i32 {
    let args: Vec<String> = original
        .iter()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let path = opts.path.clone().unwrap_or_else(|| "-".to_string());
    let parsed = parse_args(argv);
    if path == "-"
        && let Ok(c) = &parsed
        && c.output_path == "-"
    {
        return report_error(
            "[msconvert] --report - writes the report to stdout, which -o - already uses for the converted data; give --report a file path",
        );
    }
    let sink = if path == "-" {
        Sink::Stdout
    } else {
        let inputs = parsed.as_ref().map_or(&[][..], |c| &c.filenames);
        if let Err(why) = check_path(Path::new(&path), inputs) {
            return report_error(&format!("[msconvert] --report {path}: {why}"));
        }
        match std::fs::File::create(&path) {
            Ok(f) => Sink::File(f, path.clone()),
            Err(e) => {
                return report_error(&format!("[msconvert] cannot create report {path}: {e}"));
            }
        }
    };

    let recorder = Arc::new(Recorder::default());
    let engine = make_engine(recorder.clone());
    let reporting = ReportingEngine::new(engine.as_ref(), recorder, opts.hash);
    let (code, config) = match parsed {
        Err(outcome) => {
            emit_outcome(&outcome, &mut Console::stdio(false));
            (outcome.exit_code, None)
        }
        Ok(mut config) => {
            config.report_path = (path != "-").then(|| path.clone());
            if !config.parse_notices.is_empty() {
                Console::stdio(false).stdout(&config.parse_notices);
            }
            (crate::cli::run(&config, &reporting), Some(config))
        }
    };
    let report = reporting.finish(args, config.as_ref(), code);
    let mut json = match serde_json::to_string_pretty(&report) {
        Ok(j) => j,
        Err(e) => {
            report_error(&format!("[msconvert] cannot serialise report: {e}"));
            return code;
        }
    };
    json.push('\n');
    let written = match sink {
        Sink::Stdout => {
            let mut out = std::io::stdout().lock();
            out.write_all(json.as_bytes()).and_then(|_| out.flush())
        }
        Sink::File(mut f, p) => f
            .write_all(json.as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(|e| std::io::Error::new(e.kind(), format!("{p}: {e}"))),
    };
    if let Err(e) = written {
        report_error(&format!("[msconvert] cannot write report: {e}"));
    }
    code
}
