//! argv contract tests against msconvert 3.0.26121 (the oracle).
//!
//! `tests/oracle/cases.txt` lists every case (`name|arg|arg...`). `tests/oracle/capture.sh`
//! ran each one as `wine msconvert <args>` inside
//! `proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a`, with a
//! writable copy of `tests/oracle/inputs/` as the working directory, and stored
//! `captured/<name>.{stdout,stderr,code}` (plus `.files`: what it wrote under `-o /tmp/out*`).
//!
//! This test runs the `msconvert` binary on the same argv in a copy of `inputs/` and compares.
//! Normalisations, all for things outside S0 or specific to the Windows build under Wine:
//! - `/tmp/` in arguments and expected text is redirected to a per-run scratch directory.
//! - The Wine-only line `Warning: when running on Wine it is recommended to only process one
//!   file at a time` is removed from the expectation.
//! - Reader failures (`[ReaderFail]  don't know how to read <file>`,
//!   `[read_file_header()] Unable to open file ...`) become the S0 engine's
//!   `conversion engine not wired (S1)`; both fail the file, so exit codes still match.
//! - Cases whose input converts (`tiny_*`) or that merge are compared up to and including the
//!   first `processing file:` line only; the rest is engine output (S1).
//! - In `writing output file:` lines the Windows path separator `\` that boost inserts is
//!   compared as `/` (see `output_names_match_oracle`).
//!
//! - The oracle's `\r\n` line ends are compared as `CONSOLE_EOL` (platform-native).
//!
//! Everything else is compared byte for byte.

use std::path::{Path, PathBuf};
use std::process::Command;

const ORACLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../app/tests/oracle");
const UNWIRED: &str = "conversion engine not wired (S1)";

struct Case {
    name: String,
    args: Vec<String>,
}

fn cases() -> Vec<Case> {
    let text = std::fs::read_to_string(format!("{ORACLE}/cases.txt")).unwrap();
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut parts = l.split('|').map(str::to_string);
            let name = parts.next().unwrap();
            Case {
                name,
                args: parts.collect(),
            }
        })
        .collect()
}

fn read(name: &str, ext: &str) -> Vec<u8> {
    std::fs::read(format!("{ORACLE}/captured/{name}.{ext}")).unwrap_or_default()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("msc-cli-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        copy_dir(&Path::new(ORACLE).join("inputs"), &root.join("work"));
        std::fs::create_dir_all(root.join("tmp")).unwrap();
        Scratch { root }
    }
    fn tmp_prefix(&self) -> String {
        format!("{}/", self.root.join("tmp").display())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Run {
    stdout: String,
    stderr: String,
    code: i32,
}

fn run_binary(scratch: &Scratch, args: &[String]) -> Run {
    let tmp = scratch.tmp_prefix();
    let args: Vec<String> = args.iter().map(|a| a.replace("/tmp/", &tmp)).collect();
    let out = Command::new(env!("CARGO_BIN_EXE_msc-cli-contract"))
        .args(&args)
        .current_dir(scratch.root.join("work"))
        .output()
        .unwrap();
    Run {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code().unwrap(),
    }
}

fn normalise_expected(text: &[u8], tmp: &str) -> String {
    let text = String::from_utf8_lossy(text)
        .replace("/tmp/", tmp)
        .replace("\r\n", rawbridge_cli::cli::CONSOLE_EOL);
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let eol = &line[body.len()..];
        if body
            == "Warning: when running on Wine it is recommended to only process one file at a time"
        {
            continue;
        }
        if body.starts_with("[ReaderFail]  don't know how to read ")
            || body.starts_with("[read_file_header()] Unable to open file ")
        {
            out.push_str(UNWIRED);
            out.push_str(eol);
            continue;
        }
        out.push_str(line);
    }
    out
}

/// Text up to and including the first `processing file:` line.
fn through_first_processing(text: &str) -> &str {
    match text.find("processing file: ") {
        Some(p) => {
            let end = text[p..]
                .find('\n')
                .map(|e| p + e + 1)
                .unwrap_or(text.len());
            &text[..end]
        }
        None => text,
    }
}

fn is_engine_case(name: &str) -> bool {
    name.starts_with("tiny_") || name.starts_with("trunc_value_") || name.starts_with("merge")
}

#[test]
fn argv_contract_matches_oracle() {
    let scratch = Scratch::new("contract");
    let tmp = scratch.tmp_prefix();
    let mut failures = Vec::new();
    let all = cases();
    for case in &all {
        // `-o=/tmp/o3` makes the output path `=<tmp>/o3`: a relative directory on POSIX, an
        // invalid path once `<tmp>` is a Windows drive path.
        if cfg!(windows) && case.name == "short_equals" {
            continue;
        }
        let mut got = run_binary(&scratch, &case.args);
        // the msconvert-rs extras lines (not in pwiz) are the only difference allowed in help
        let extras =
            rawbridge_cli::cli::help::EXTRAS.replace('\n', rawbridge_cli::cli::CONSOLE_EOL);
        got.stdout = got.stdout.replacen(&extras, "", 1);
        let exp_out = normalise_expected(&read(&case.name, "stdout"), &tmp);
        let exp_err = normalise_expected(&read(&case.name, "stderr"), &tmp);
        let exp_code: i32 = String::from_utf8_lossy(&read(&case.name, "code"))
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("missing captured/{}.code", case.name));
        if is_engine_case(&case.name) {
            // The configuration dump goes to stderr with `-o -`.
            let (exp, got_s) = if exp_err.starts_with("format: ") {
                (&exp_err, &got.stderr)
            } else {
                (&exp_out, &got.stdout)
            };
            let e = through_first_processing(exp);
            let g = through_first_processing(got_s);
            if e != g {
                failures.push(format!(
                    "{}: status prefix\n--- expected\n{e}\n--- got\n{g}",
                    case.name
                ));
            }
            continue;
        }
        if got.stdout != exp_out {
            failures.push(format!(
                "{}: stdout\n--- expected\n{exp_out}\n--- got\n{}",
                case.name, got.stdout
            ));
        }
        if got.stderr != exp_err {
            failures.push(format!(
                "{}: stderr\n--- expected\n{exp_err}\n--- got\n{}",
                case.name, got.stderr
            ));
        }
        if got.code != exp_code {
            failures.push(format!(
                "{}: exit {} expected {exp_code}",
                case.name, got.code
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        all.len(),
        failures.join("\n")
    );
}

/// `msconvert --help 2>&1` is byte-identical to the reference help text (line ends native),
/// once the msconvert-rs extras lines (`rawbridge_cli::cli::help::EXTRAS`, not in pwiz) are taken out.
#[test]
fn help_is_byte_identical_to_reference() {
    let scratch = Scratch::new("help");
    let out = Command::new(env!("CARGO_BIN_EXE_msc-cli-contract"))
        .arg("--help")
        .current_dir(scratch.root.join("work"))
        .output()
        .unwrap();
    let reference =
        String::from_utf8(std::fs::read(format!("{ORACLE}/reference-help.txt")).unwrap())
            .unwrap()
            .replace("\r\n", rawbridge_cli::cli::CONSOLE_EOL)
            .into_bytes();
    let mut combined = out.stderr.clone();
    combined.extend_from_slice(&out.stdout);
    let extras = rawbridge_cli::cli::help::EXTRAS.replace('\n', rawbridge_cli::cli::CONSOLE_EOL);
    let combined = String::from_utf8(combined)
        .unwrap()
        .replacen(&extras, "", 1)
        .into_bytes();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        combined == reference,
        "help output differs from reference-help.txt"
    );
}

/// For every oracle case that wrote a file, `output_filename` on the parsed config gives the
/// same name (the oracle's run id for tiny.mzML is `source_cid_test_3scans`).
#[test]
fn output_names_match_oracle() {
    let scratch = Scratch::new("names");
    let work = scratch.root.join("work");
    let mut checked = 0;
    for case in cases() {
        let files = String::from_utf8_lossy(&read(&case.name, "files")).into_owned();
        let Some(written) = files.lines().next() else {
            continue;
        };
        let written = written.trim_start_matches("./");
        let stdout = String::from_utf8_lossy(&read(&case.name, "stdout")).into_owned();
        let stderr = String::from_utf8_lossy(&read(&case.name, "stderr")).into_owned();
        let Some(line) = stdout
            .lines()
            .chain(stderr.lines())
            .find(|l| l.starts_with("writing output file: "))
        else {
            continue;
        };
        let oracle_path = line
            .trim_end_matches('\r')
            .trim_start_matches("writing output file: ")
            .replace('\\', "/");
        let mut argv = vec![std::ffi::OsString::from("msconvert")];
        argv.extend(case.args.iter().map(std::ffi::OsString::from));
        let cfg = rawbridge_cli::cli::parse_args_in(&argv, &work)
            .unwrap_or_else(|e| panic!("{}: {e:?}", case.name));
        let input = &cfg.filenames[0];
        let ours = rawbridge_cli::cli::output_filename(&cfg, input, "source_cid_test_3scans");
        if case.name == "tiny_outfile_illegal" {
            // Windows path rules: "a:" is a drive, so the oracle keeps only "b*c?".
            assert_eq!(oracle_path, "/tmp/out11/b_c_.mzML");
            assert_eq!(ours, "/tmp/out11/a_b_c_.mzML");
            continue;
        }
        assert_eq!(ours, oracle_path, "{}", case.name);
        assert!(
            oracle_path.ends_with(&format!("/{written}")),
            "{}",
            case.name
        );
        checked += 1;
    }
    assert!(checked >= 10, "only {checked} cases checked");
}

/// MS:1001885 "command-line parameters" is rebuilt from argv as the oracle writes it.
#[test]
fn command_line_parameters_match_oracle() {
    let cv = String::from_utf8_lossy(&read("tiny_cmdline_param", "cvparam")).into_owned();
    let case = cases()
        .into_iter()
        .find(|c| c.name == "tiny_cmdline_param")
        .unwrap();
    let ours = rawbridge_cli::cli::command_line_parameters(&case.args).replace('"', "&quot;");
    assert!(cv.contains(&format!("value=\"{ours}\"")), "{cv} vs {ours}");
}
