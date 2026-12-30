//! The driver loop (`go`) against oracle captures of conversions, with a scripted engine that
//! replays what pwiz's `processFile` printed. Checks the per-file failure count, user-error
//! abort, status stream routing for `-o -`, and the exact console bytes around the engine.
//! Same normalisations as `oracle_contract.rs` (Wine warning line dropped, `\` in
//! `writing output file:` read as `/`, `/tmp/` redirected).

use rawbridge_cli::cli::{
    Config, Console, ConvertError, Engine, output_filename, parse_args_in, run_with_console,
};
use std::ffi::OsString;
use std::path::PathBuf;

const ORACLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/oracle");

/// What the scripted engine does for one input.
enum Script {
    /// A run converts: checksum line, writing line, trailing newline.
    Converts,
    /// The reader fails.
    ReaderFails,
    /// A filter is a user error (thrown before any status line).
    UserError(&'static str),
    /// A filter throws a runtime error for run 1.
    RunFails(&'static str),
    /// Output path equals input path.
    SamePath,
}

/// Scripted behaviour per input; inputs are relative to the `PathBuf` base directory.
struct Scripted(PathBuf, Vec<(&'static str, Script)>);

impl Engine for Scripted {
    fn convert_file(
        &self,
        input: &str,
        config: &Config,
        _: &mut Vec<PathBuf>,
        console: &mut Console,
    ) -> Result<(), ConvertError> {
        let script = &self.1.iter().find(|(n, _)| *n == input).unwrap().1;
        let out = output_filename(config, input, "source_cid_test_3scans");
        match script {
            Script::Converts => {
                console.status("calculating source file checksums\n");
                console.status(&format!("\nwriting output file: {out}\n"));
                console.status("\n");
                Ok(())
            }
            Script::ReaderFails => Err(ConvertError::Failed(format!(
                "[ReaderFail]  don't know how to read {input}"
            ))),
            Script::UserError(m) => Err(ConvertError::User(m.to_string())),
            Script::RunFails(m) => {
                console.stderr(&format!("Error writing run 1:\n{m}\n"));
                console.status("\n");
                Err(ConvertError::Failed(format!(
                    "Conversion failed for 1 runs in {input}."
                )))
            }
            Script::SamePath => {
                console.status("calculating source file checksums\n");
                console.status(&format!("\nwriting output file: {out}\n"));
                let base = &self.0;
                let (i, o) = (base.join(input), base.join(&out));
                if rawbridge_cli::cli::output_is_input(i.to_str().unwrap(), o.to_str().unwrap()) {
                    return Err(ConvertError::User(
                        "[msconvert] Output filepath is the same as input filepath".into(),
                    ));
                }
                panic!("expected {input} and {out} to be the same file");
            }
        }
    }

    fn merge_files(
        &self,
        _: &[String],
        _: &Config,
        _: &mut Console,
    ) -> Result<usize, ConvertError> {
        unreachable!()
    }
}

fn expected(name: &str, ext: &str, tmp: &str) -> String {
    let raw = std::fs::read(format!("{ORACLE}/captured/{name}.{ext}")).unwrap();
    let text = String::from_utf8_lossy(&raw).replace("\r\n", rawbridge_cli::cli::CONSOLE_EOL);
    // Fold the oracle's `\` in output paths to `/` before substituting the scratch prefix,
    // so a Windows scratch path keeps its own separators.
    text.split_inclusive('\n')
        .filter(|l| !l.starts_with("Warning: when running on Wine"))
        .map(|l| {
            if l.starts_with("writing output file: ") {
                l.replace('\\', "/")
            } else {
                l.to_string()
            }
        })
        .map(|l| l.replace("/tmp/", tmp))
        .collect()
}

#[test]
fn driver_loop_matches_oracle() {
    let work = std::env::temp_dir().join(format!("msc-cli-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(work.join("tmp")).unwrap();
    std::fs::copy(format!("{ORACLE}/inputs/tiny.mzML"), work.join("tiny.mzML")).unwrap();
    std::fs::copy(format!("{ORACLE}/inputs/a.txt"), work.join("a.txt")).unwrap();
    let tmp = format!("{}/", work.join("tmp").display());

    let cases: Vec<(&str, Scripted)> = vec![
        (
            "tiny_default",
            Scripted(work.clone(), vec![("tiny.mzML", Script::Converts)]),
        ),
        (
            "tiny_and_missing",
            Scripted(
                work.clone(),
                vec![
                    ("tiny.mzML", Script::Converts),
                    ("a.txt", Script::ReaderFails),
                ],
            ),
        ),
        (
            "tiny_filter_unknown",
            Scripted(
                work.clone(),
                vec![(
                    "tiny.mzML",
                    Script::UserError("[SpectrumListFactory] Unknown wrapper: bogusFilter 1\n"),
                )],
            ),
        ),
        (
            "tiny_filter_two_unknown",
            Scripted(
                work.clone(),
                vec![(
                    "tiny.mzML",
                    Script::UserError(
                        "[SpectrumListFactory] Unknown wrapper: bogusA\n[SpectrumListFactory] Unknown wrapper: bogusB\n",
                    ),
                )],
            ),
        ),
        (
            "tiny_filter_bad_arg",
            Scripted(
                work.clone(),
                vec![(
                    "tiny.mzML",
                    Script::RunFails(
                        "invalid syntax \"abc\" for IntegerSet interval; should be [Start,End], Start-End, Start- or just Start, where Start and End are integers\n",
                    ),
                )],
            ),
        ),
        (
            "tiny_runindex_nomatch",
            Scripted(
                work.clone(),
                vec![(
                    "tiny.mzML",
                    Script::UserError("[msconvert] No runs correspond to the specified indices"),
                )],
            ),
        ),
        (
            "tiny_same_path",
            Scripted(work.clone(), vec![("tiny.mzML", Script::SamePath)]),
        ),
        (
            "tiny_stdout",
            Scripted(work.clone(), vec![("tiny.mzML", Script::Converts)]),
        ),
    ];

    let all_cases = std::fs::read_to_string(format!("{ORACLE}/cases.txt")).unwrap();
    for (name, engine) in cases {
        let line = all_cases
            .lines()
            .find(|l| l.split('|').next() == Some(name))
            .unwrap();
        let mut argv = vec![OsString::from("msconvert")];
        argv.extend(
            line.split('|')
                .skip(1)
                .map(|a| OsString::from(a.replace("/tmp/", &tmp))),
        );
        let config = parse_args_in(&argv, &work).unwrap();
        let (mut console, out, err) = Console::capture(config.output_path == "-");
        let code = run_with_console(&config, &engine, &mut console);

        let exp_code: i32 = std::fs::read_to_string(format!("{ORACLE}/captured/{name}.code"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(code, exp_code, "{name}: exit code");
        if config.output_path == "-" {
            // Status lines went to stderr; stdout would carry the mzML (engine, S1).
            assert_eq!(err.text(), expected(name, "stderr", &tmp), "{name}: stderr");
            assert_eq!(out.text(), "", "{name}: stdout");
        } else {
            assert_eq!(out.text(), expected(name, "stdout", &tmp), "{name}: stdout");
            assert_eq!(err.text(), expected(name, "stderr", &tmp), "{name}: stderr");
        }
    }
    std::fs::remove_dir_all(&work).unwrap();
}

/// The S0 placeholder engine fails every file, so the exit code is the file count.
#[test]
fn unwired_engine_fails_each_file() {
    let config = Config {
        filenames: vec!["x.raw".into(), "y.raw".into()],
        output_path: "-".into(),
        ..Config::default()
    };
    let (mut console, out, err) = Console::capture(true);
    let code = run_with_console(&config, &rawbridge_cli::cli::UnwiredEngine, &mut console);
    assert_eq!(code, 2);
    assert_eq!(out.text(), "");
    assert!(err.text().contains(
        &"processing file: x.raw\nconversion engine not wired (S1)\nError processing file x.raw\n\n".replace('\n', rawbridge_cli::cli::CONSOLE_EOL)
    ));
    let merged = Config {
        merge: true,
        ..config
    };
    let (mut console, _, err) = Console::capture(true);
    assert_eq!(
        run_with_console(&merged, &rawbridge_cli::cli::UnwiredEngine, &mut console),
        2
    );
    assert!(
        err.text().contains(
            &"Error reading file y.raw:\nconversion engine not wired (S1)\n"
                .replace('\n', rawbridge_cli::cli::CONSOLE_EOL)
        )
    );
}

/// Engine that fails every file, or whose merge step throws.
struct AlwaysFails;

impl Engine for AlwaysFails {
    fn convert_file(
        &self,
        _: &str,
        _: &Config,
        _: &mut Vec<PathBuf>,
        _: &mut Console,
    ) -> Result<(), ConvertError> {
        Err(ConvertError::Failed("bad".into()))
    }
    fn merge_files(
        &self,
        _: &[String],
        _: &Config,
        _: &mut Console,
    ) -> Result<usize, ConvertError> {
        Err(ConvertError::Failed("merge threw".into()))
    }
}

#[test]
fn merge_error_counts_every_input_without_report_block() {
    let config = Config {
        filenames: vec!["a".into(), "b".into(), "c".into()],
        output_path: "-".into(),
        merge: true,
        ..Config::default()
    };
    let (mut console, _, err) = Console::capture(true);
    assert_eq!(run_with_console(&config, &AlwaysFails, &mut console), 3);
    let err = err.text();
    assert!(err.ends_with(&format!(
        "Error merging files: merge threw{}",
        rawbridge_cli::cli::CONSOLE_EOL
    )));
    assert!(!err.contains("Please report"));
}

#[test]
fn exit_code_is_clamped_to_255() {
    let config = Config {
        filenames: (0..300).map(|i| format!("f{i}")).collect(),
        output_path: "-".into(),
        ..Config::default()
    };
    let (mut console, _, _) = Console::capture(true);
    assert_eq!(run_with_console(&config, &AlwaysFails, &mut console), 255);
}

#[test]
fn worker_thread_rules() {
    use rawbridge_cli::cli::{use_worker_threads, use_worker_threads_for_merge};
    let with = |st| Config {
        single_threaded: st,
        ..Config::default()
    };
    assert!(use_worker_threads(&with(None), None));
    assert!(use_worker_threads(&with(None), Some(true)));
    assert!(!use_worker_threads(&with(None), Some(false)));
    assert!(!use_worker_threads(&with(Some(true)), Some(true)));
    assert!(use_worker_threads(&with(Some(false)), Some(false)));
    // merge ignores the wrapper (pwiz reads the original config)
    assert!(use_worker_threads_for_merge(&with(None)));
    assert!(!use_worker_threads_for_merge(&with(Some(true))));
}

#[test]
fn console_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Console>();
}
