// Ported from ProteoWizard pwiz_tools/commandline/msconvert.cpp at ed8dc8a (Apache-2.0). See NOTICE.
//! `Config::outputFilename` (msconvert.cpp:82-118) with POSIX `boost::filesystem` (v3) path
//! semantics, and the same-file check of `processFile` (msconvert.cpp:1083-1087).

use crate::cli::config::Config;
use std::path::{Path, PathBuf};

/// `path(s).filename()` (boost::filesystem v3, POSIX): the last component; `.` for a path that
/// ends in a separator (other than the root).
fn filename(s: &str) -> &str {
    if s.is_empty() {
        return "";
    }
    if s.bytes().all(|b| b == b'/') {
        return "/";
    }
    if s.ends_with('/') {
        return ".";
    }
    match s.rfind('/') {
        Some(p) => &s[p + 1..],
        None => s,
    }
}

/// `bfs::extension(p)`: from the last `.` of the file name, empty for `.`, `..` or no dot.
pub fn extension(s: &str) -> &str {
    let name = filename(s);
    if name == "." || name == ".." {
        return "";
    }
    match name.rfind('.') {
        Some(p) => &name[p..],
        None => "",
    }
}

/// `bfs::basename(p)` (= `p.stem()`): the file name without its extension.
pub fn basename(s: &str) -> &str {
    let name = filename(s);
    if name == "." || name == ".." {
        return name;
    }
    match name.rfind('.') {
        Some(p) => &name[..p],
        None => name,
    }
}

/// `bfs::path(a) / b` for a relative `b` (v3 `operator/=`).
fn join(dir: &str, name: &str) -> String {
    if name.is_empty() {
        return dir.to_string();
    }
    let mut out = dir.to_string();
    if !name.starts_with('/') && !out.is_empty() && !out.ends_with('/') {
        out.push('/');
    }
    out.push_str(name);
    out
}

/// Extensions removed from a run id or `--outfile` before the output extension is added.
const KNOWN_EXTENSIONS: &[&str] = &[
    ".mzml", ".mzxml", ".xml", ".mgf", ".ms1", ".cms1", ".ms2", ".cms2", ".mzmlb", ".mz5",
];

/// `Config::outputFilename(filename, msd)`: the path a run is written to.
///
/// `input_filename` is the input as given (used only when the run id is empty); `run_id` is
/// `msd.run.id` (for `--merge`, msconvert passes `"merged-spectra"` as the input filename).
/// The result is `outputPath / (name + extension)` where the name is `--outfile` if set, else
/// the run id, else the input's stem; a known data-file extension is stripped from it (and
/// with it any directory part), and Windows-illegal characters become `_`.
pub fn output_filename(config: &Config, input_filename: &str, run_id: &str) -> String {
    let mut run_id = run_id.to_string();
    if !config.output_file.is_empty() {
        run_id = config.output_file.clone();
    }
    if run_id.is_empty() {
        run_id = basename(input_filename).to_string();
    } else {
        let ext = extension(&run_id).to_lowercase();
        // ".mzpeak" (a rawbridge extra) is stripped only when writing mzPeak, so pwiz's
        // names are unchanged for every pwiz format
        let mzpeak =
            ext == ".mzpeak" && config.write_config.format == rawbridge_msdata::io::Format::MzPeak;
        if KNOWN_EXTENSIONS.contains(&ext.as_str()) || mzpeak {
            run_id = basename(&run_id).to_string();
        }
    }
    const ILLEGAL: &str = "\\/*:?<>|\"";
    let run_id: String = run_id
        .chars()
        .map(|c| {
            if (c as u32) < 0x20 || c as u32 == 0x7F || ILLEGAL.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    join(
        &config.output_path,
        &format!("{run_id}{}", config.extension),
    )
}

/// `filename == outputFilename || bfs::equivalent(filename, outputFilename)`, skipped for
/// http inputs. If true, msconvert stops with the user error
/// `[msconvert] Output filepath is the same as input filepath`.
pub fn output_is_input(input_filename: &str, output_filename: &str) -> bool {
    if crate::cli::parse::is_http(input_filename) {
        return false;
    }
    if input_filename == output_filename {
        return true;
    }
    same_file(Path::new(input_filename), Path::new(output_filename))
}

/// What `output_filename` would replace of the files this command reads (all inputs, except the
/// one it is converted from, for which there is [`output_is_input`]) and of those it has written:
/// the reason not to write it, for the user. msconvert replaces them without a word.
pub fn output_replaces(
    config: &Config,
    output_filename: &str,
    written: &[PathBuf],
) -> Option<String> {
    let output = Path::new(output_filename);
    // a file that is not there replaces nothing
    std::fs::metadata(output).ok()?;
    let is = |path: &str| !crate::cli::parse::is_http(path) && same_file(Path::new(path), output);
    let what = if let Some(input) = config.filenames.iter().find(|i| is(i)) {
        format!("would replace the input {input}")
    } else if written.iter().any(|w| same_file(w, output)) {
        "was already written by this command, from another run".to_string()
    } else if config.report_path.as_deref().is_some_and(is) {
        "is the report of this command".to_string()
    } else {
        return None;
    };
    Some(format!(
        "[msconvert] Output file {output_filename} {what}; it is left as it is. Use -o or --outfile to give another name."
    ))
}

#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(out: &str, ext: &str, outfile: &str) -> Config {
        Config {
            output_path: out.into(),
            extension: ext.into(),
            output_file: outfile.into(),
            ..Config::default()
        }
    }

    #[test]
    fn from_run_id() {
        let c = cfg(".", ".mzML", "");
        assert_eq!(
            output_filename(&c, "tiny.mzML", "source_cid_test_3scans"),
            "./source_cid_test_3scans.mzML"
        );
        assert_eq!(output_filename(&c, "x.raw", "a.b"), "./a.b.mzML");
        assert_eq!(output_filename(&c, "x.raw", "run.mzXML"), "./run.mzML");
        assert_eq!(output_filename(&c, "x.raw", "run.MZML"), "./run.mzML");
        // directory part goes with a known extension, otherwise '/' becomes '_'
        assert_eq!(
            output_filename(&c, "x.raw", "C:/A/Data.d"),
            "./C__A_Data.d.mzML"
        );
        assert_eq!(output_filename(&c, "x.raw", "dir/run.mgf"), "./run.mzML");
    }

    #[test]
    fn from_input_when_run_id_empty() {
        let c = cfg("/tmp/o/", ".mgf.gz", "");
        assert_eq!(
            output_filename(&c, "/data/in/sample.raw", ""),
            "/tmp/o/sample.mgf.gz"
        );
        assert_eq!(
            output_filename(&c, "merged-spectra", ""),
            "/tmp/o/merged-spectra.mgf.gz"
        );
    }

    #[test]
    fn outfile_overrides() {
        // oracle cases tiny_outfile_noext, tiny_outfile_ext_case, tiny_outfile_dir,
        // tiny_cmdline_param
        let c = cfg("/tmp/o", ".mzML", "my.run.raw");
        assert_eq!(
            output_filename(&c, "tiny.mzML", "r"),
            "/tmp/o/my.run.raw.mzML"
        );
        let c = cfg("/tmp/o", ".x", "NAME.MZML");
        assert_eq!(output_filename(&c, "tiny.mzML", "r"), "/tmp/o/NAME.x");
        let c = cfg("/tmp/o", ".mzML", "sub/name.mzXML");
        assert_eq!(output_filename(&c, "tiny.mzML", "r"), "/tmp/o/name.mzML");
        let c = cfg("/tmp/o", ".mzML", "x y;z");
        assert_eq!(output_filename(&c, "tiny.mzML", "r"), "/tmp/o/x y;z.mzML");
        // POSIX semantics: ':' is not a drive separator (the Wine oracle gives b_c_.mzML)
        let c = cfg("/tmp/o", ".mzML", "a:b*c?.mzXML");
        assert_eq!(output_filename(&c, "tiny.mzML", "r"), "/tmp/o/a_b_c_.mzML");
    }

    #[test]
    fn stdout_and_control_chars() {
        let c = cfg("-", ".mzML", "");
        assert_eq!(output_filename(&c, "a", "r\tx\u{7f}"), "-/r_x_.mzML");
    }

    #[test]
    fn same_path() {
        assert!(output_is_input("./tiny.mzML", "./tiny.mzML"));
        assert!(!output_is_input("http://x/a.raw", "http://x/a.raw"));
    }
}
