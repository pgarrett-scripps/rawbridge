//! `rawbridge`: the rawbridge command line.
//!
//! - `rawbridge convert <msconvert args>`: ProteoWizard msconvert 3.0.26121, same flags and
//!   same output (the code path of the `msconvert-bin` feature binary).
//! - `rawbridge info <file>...`: detected format and spectrum count, via `rawbridge::open`.
//! - `rawbridge info --json <file>...`: instrument, software and start time, one JSON object per
//!   line, via `rawbridge::read_run_info`.
//! - `rawbridge --version`.

use std::ffi::OsString;
use std::io::Write;

const USAGE: &str = "\
rawbridge: open mass-spec instrument files without vendor software

Usage:
  rawbridge convert <msconvert arguments>   convert like ProteoWizard msconvert 3.0.26121
                                            (`rawbridge convert --help` lists the flags)
  rawbridge info <file>...                  detected format and spectrum count
  rawbridge info --json <file>...           instrument, serial number, software and start time,
                                            one JSON object per file and line; reads only the
                                            header of a Thermo file, so its acquisition, ion
                                            source and ion mobility are always unknown
  rawbridge --version                       print the version
  rawbridge --help                          print this help
";

/// One line of `rawbridge info --json`.
#[derive(serde::Serialize)]
struct InfoLine<'a> {
    file: std::borrow::Cow<'a, str>,
    format: String,
    #[serde(flatten)]
    info: rawbridge::RunInfo,
}

fn info_json(path: &OsString) -> Result<String, String> {
    let format = rawbridge::detect(path).map_err(|e| e.to_string())?;
    let line = InfoLine {
        file: path.to_string_lossy(),
        format: format.to_string(),
        info: rawbridge::read_run_info(path).map_err(|e| e.to_string())?,
    };
    serde_json::to_string(&line).map_err(|e| e.to_string())
}

fn info_text(path: &OsString) -> Result<String, String> {
    let run = rawbridge::open(path).map_err(|e| e.to_string())?;
    let (name, format) = (path.to_string_lossy(), run.format());
    Ok(format!("{name}\t{format}\t{} spectra", run.len()))
}

fn info(args: &[OsString]) -> i32 {
    let (json, paths) = match args {
        [first, rest @ ..] if first == "--json" => (true, rest),
        _ => (false, args),
    };
    if paths.is_empty() {
        eprintln!("rawbridge info: give at least one file");
        return 1;
    }
    let mut code = 0;
    let mut out = std::io::stdout().lock();
    for p in paths {
        let line = if json { info_json(p) } else { info_text(p) };
        match line {
            Ok(line) => {
                let _ = writeln!(out, "{line}");
            }
            Err(e) => {
                eprintln!("rawbridge info: {}: {e}", p.to_string_lossy());
                code = 1;
            }
        }
    }
    code
}

fn main() {
    let argv: Vec<OsString> = std::env::args_os().collect();
    let code = match argv.get(1).and_then(|a| a.to_str()) {
        Some("convert") => {
            let mut inner = Vec::with_capacity(argv.len() - 1);
            inner.push(OsString::from("rawbridge convert"));
            inner.extend_from_slice(&argv[2..]);
            rawbridge_cli::msconvert_main(&inner)
        }
        Some("info") => info(&argv[2..]),
        Some("--version" | "-V") => {
            println!("rawbridge {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Some("--help" | "-h" | "help") => {
            print!("{USAGE}");
            0
        }
        Some(other) => {
            eprint!("rawbridge: unknown command '{other}'\n\n{USAGE}");
            1
        }
        None => {
            eprint!("{USAGE}");
            1
        }
    };
    std::process::exit(code);
}
