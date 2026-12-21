// Ported from ProteoWizard pwiz_tools/commandline/msdiff.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! The `msdiff` command-line tool.
//!
//! `msdiff [options] filename1 filename2` reads both files (run 0) through a
//! reader list, diffs them with [`crate::DiffConfig`] and prints the report.
//!
//! Exit codes, as pwiz: 0 when the files are the same, 1 when they differ, and
//! 1 on any error (usage, unreadable file); errors and usage go to stderr.
//!
//! Options (boost::program_options syntax: `-p 1e-3`, `-p1e-3`,
//! `--precision 1e-3`, `--precision=1e-3`, unambiguous long-option prefixes):
//!
//! - `-p`, `--precision <double>`: floating-point precision (default 1e-6).
//! - `-i`, `--ignore`: ignore metadata (`DiffConfig::ignore_metadata`).
//! - `--strict` (msconvert-rs extension, not in pwiz's usage text): stricter
//!   equality for parity tier A (`DiffConfig::strict`).

use crate::{DiffConfig, diff_msdata};
use rawbridge_msdata::io::{ReaderConfig, ReaderList, read_head};
use rawbridge_msdata::model::MSData;
use std::io::Write;

/// pwiz msdiff `Config`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    /// Positional file names.
    pub filenames: Vec<String>,
    /// Diff settings from the options.
    pub diff_config: DiffConfig,
}

/// The usage text pwiz throws when the file count is not 2. The oracle's
/// text ends with a "Build date:" line, which is omitted here.
pub fn usage() -> String {
    String::from(
        "Usage: msdiff [options] filename1 filename2\n\
         Compare two mass spec data files.\n\
         \n\
         Options:\n\
         \x20 -p [ --precision ] arg (=9.9999999999999995e-07)\n\
         \x20                                       : set floating point precision for \n\
         \x20                                       comparing binary data\n\
         \x20 -i [ --ignore ]                       : ignore metadata (compare scan binary \n\
         \x20                                       data and important scan metadata only)\n\
         \n\
         Questions, comments, and bug reports:\n\
         https://github.com/ProteoWizard\n\
         support@proteowizard.org\n\
         \n\
         ProteoWizard release: 3.0.26121\n",
    )
}

enum Opt {
    Precision,
    Ignore,
    Strict,
}

const LONG_OPTIONS: [(&str, Opt); 3] = [
    ("precision", Opt::Precision),
    ("ignore", Opt::Ignore),
    ("strict", Opt::Strict),
];

/// boost `lexical_cast<double>`: the whole token must be a number.
fn parse_double(s: &str) -> Option<f64> {
    let t = s.trim_start();
    if t.is_empty() || t.len() != s.len() {
        return None;
    }
    let (v, n) = rawbridge_msdata::model::lexical::strtod(s);
    if n == s.len() { Some(v) } else { None }
}

/// pwiz `parseCommandLine`; `Err` carries the text msdiff prints to stderr.
pub fn parse_command_line(args: &[String]) -> Result<Config, String> {
    let mut config = Config::default();
    let mut precision_seen = false;
    let mut ignore_seen = false;
    let mut strict_seen = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        let (opt, name, attached): (Opt, &str, Option<String>) =
            if let Some(long) = arg.strip_prefix("--") {
                let (key, value) = match long.split_once('=') {
                    Some((k, v)) => (k, Some(v.to_string())),
                    None => (long, None),
                };
                let matches: Vec<&(&str, Opt)> = LONG_OPTIONS
                    .iter()
                    .filter(|(n, _)| !key.is_empty() && n.starts_with(key))
                    .collect();
                match matches.as_slice() {
                    [(n, Opt::Precision)] => (Opt::Precision, n, value),
                    [(n, Opt::Ignore)] => (Opt::Ignore, n, value),
                    [(n, Opt::Strict)] => (Opt::Strict, n, value),
                    _ => return Err(format!("unrecognised option '{arg}'")),
                }
            } else if arg.len() > 1 && arg.starts_with('-') {
                let mut chars = arg.chars();
                chars.next(); // '-'
                let letter = chars.next();
                let rest = chars.as_str();
                let attached = (!rest.is_empty()).then(|| rest.to_string());
                match letter {
                    Some('p') => (Opt::Precision, "precision", attached),
                    Some('i') if attached.is_none() => (Opt::Ignore, "ignore", None),
                    _ => return Err(format!("unrecognised option '{arg}'")),
                }
            } else {
                config.filenames.push(arg.clone());
                continue;
            };
        match opt {
            Opt::Precision => {
                let value = match attached {
                    Some(v) => v,
                    None if i < args.len() => {
                        i += 1;
                        args[i - 1].clone()
                    }
                    None => {
                        return Err(format!(
                            "the required argument for option '--{name}' is missing"
                        ));
                    }
                };
                if precision_seen {
                    return Err(format!(
                        "option '--{name}' cannot be specified more than once"
                    ));
                }
                precision_seen = true;
                config.diff_config.precision = parse_double(&value).ok_or_else(|| {
                    format!("the argument ('{value}') for option '--{name}' is invalid")
                })?;
            }
            Opt::Ignore => {
                if attached.is_some() {
                    return Err(format!("option '--{name}' does not take any arguments"));
                }
                if ignore_seen {
                    return Err(format!(
                        "option '--{name}' cannot be specified more than once"
                    ));
                }
                ignore_seen = true;
                config.diff_config.ignore_metadata = true;
            }
            Opt::Strict => {
                if attached.is_some() {
                    return Err(format!("option '--{name}' does not take any arguments"));
                }
                if strict_seen {
                    return Err(format!(
                        "option '--{name}' cannot be specified more than once"
                    ));
                }
                strict_seen = true;
                config.diff_config.strict = true;
            }
        }
    }
    if config.filenames.len() != 2 {
        return Err(usage());
    }
    Ok(config)
}

/// pwiz `MSDataFile(filename, &readers)`: first run of the file, read by the
/// first reader that accepts it.
pub fn read_file(path: &str, readers: &ReaderList) -> Result<MSData, String> {
    if !std::path::Path::new(path).exists() {
        return Err(format!(
            "[read_file_header()] Unable to open file {path} (file does not exist)"
        ));
    }
    let head = read_head(path, 512)
        .map_err(|e| format!("[read_file_header()] Unable to open file {path} ({e})"))?;
    let reader = readers
        .identify(path, &head)
        .ok_or_else(|| "[MSDataFile::readFile()] Unsupported file format.".to_string())?;
    reader
        .read(path, &head, 0, &ReaderConfig::default())
        .map_err(|e| e.to_string())
}

/// pwiz `do_diff`: returns 1 if the files differ, else 0.
pub fn do_diff(config: &Config, readers: &ReaderList, out: &mut dyn Write) -> Result<i32, String> {
    let msd1 = read_file(&config.filenames[0], readers)?;
    let msd2 = read_file(&config.filenames[1], readers)?;
    let diff = diff_msdata(&msd1, &msd2, &config.diff_config).map_err(|e| e.to_string())?;
    if diff.is_different() {
        let report = diff.report().map_err(|e| e.to_string())?;
        out.write_all(report.as_bytes())
            .map_err(|e| e.to_string())?;
        Ok(1)
    } else {
        Ok(0)
    }
}

/// pwiz `main`: `args` excludes the program name. Returns the exit code.
pub fn main_with(
    args: &[String],
    readers: &ReaderList,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let result = parse_command_line(args).and_then(|config| do_diff(&config, readers, out));
    match result {
        Ok(code) => code,
        Err(message) => {
            let _ = writeln!(err, "{message}");
            1
        }
    }
}

/// Readers msdiff uses (pwiz `ExtendedReaderList`), in pwiz `DefaultReaderList`
/// identification order: mzML, mzXML, MGF, MS1, MS2. Registry lines are
/// appended here (BTDX, mzMLb, mz5 and the vendor readers are not built yet).
pub fn default_readers() -> ReaderList {
    let mut list = ReaderList::new();
    list.push(Box::new(rawbridge_formats::mzml::read::ReaderMzML));
    list.push(Box::new(rawbridge_formats::mzxml::MzXMLReader));
    list.push(Box::new(rawbridge_formats::mgf::MgfReader));
    list.push(Box::new(rawbridge_formats::ms12::ReaderMS1));
    list.push(Box::new(rawbridge_formats::ms12::ReaderMS2));
    list
}
