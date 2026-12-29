//! `--report` (an extra, not in pwiz): on every mini parity cell, the output files, console
//! text and exit code must be the same with and without `--report`, and the report must
//! validate against `docs/report.schema.json`.

use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mini-parity")
}

fn schema() -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/report.schema.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("msc-report-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("in")).unwrap();
        Scratch(p)
    }
    fn input(&self, name: &str) {
        std::fs::copy(
            data_dir().join("inputs").join(name),
            self.0.join("in").join(name),
        )
        .unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn msconvert(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .arg("convert")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

/// A minimal JSON Schema (2020-12) validator for the keywords docs/report.schema.json uses.
/// Unknown keywords fail the test, so the schema cannot silently use one this ignores.
fn validate(root: &Value, schema: &Value, v: &Value, at: &str, errors: &mut Vec<String>) {
    let Some(obj) = schema.as_object() else {
        if schema == &Value::Bool(false) {
            errors.push(format!("{at}: not allowed"));
        }
        return;
    };
    for (k, s) in obj {
        match k.as_str() {
            "$schema" | "$id" | "title" | "description" | "$defs" => {}
            "$ref" => {
                let r = s.as_str().unwrap();
                let mut target = root;
                for part in r.trim_start_matches("#/").split('/') {
                    target = &target[part];
                }
                assert!(!target.is_null(), "unresolved $ref {r}");
                validate(root, target, v, at, errors);
            }
            "type" => {
                let types: Vec<&str> = match s {
                    Value::String(t) => vec![t.as_str()],
                    Value::Array(a) => a.iter().map(|t| t.as_str().unwrap()).collect(),
                    _ => panic!("bad type"),
                };
                let ok = types.iter().any(|t| match *t {
                    "object" => v.is_object(),
                    "array" => v.is_array(),
                    "string" => v.is_string(),
                    "number" => v.is_number(),
                    "integer" => v.is_u64() || v.is_i64(),
                    "boolean" => v.is_boolean(),
                    "null" => v.is_null(),
                    other => panic!("unknown type {other}"),
                });
                if !ok {
                    errors.push(format!("{at}: {v} is not of type {s}"));
                }
            }
            "const" => {
                if v != s {
                    errors.push(format!("{at}: {v} != const {s}"));
                }
            }
            "enum" => {
                if !s.as_array().unwrap().contains(v) {
                    errors.push(format!("{at}: {v} not in {s}"));
                }
            }
            "required" => {
                if let Some(o) = v.as_object() {
                    for r in s.as_array().unwrap() {
                        if !o.contains_key(r.as_str().unwrap()) {
                            errors.push(format!("{at}: missing {r}"));
                        }
                    }
                }
            }
            "properties" => {
                if let Some(o) = v.as_object() {
                    for (name, sub) in s.as_object().unwrap() {
                        if let Some(x) = o.get(name) {
                            validate(root, sub, x, &format!("{at}/{name}"), errors);
                        }
                    }
                }
            }
            "additionalProperties" => {
                if let Some(o) = v.as_object() {
                    let declared = obj.get("properties").and_then(Value::as_object);
                    for (name, x) in o {
                        if declared.is_none_or(|d| !d.contains_key(name)) {
                            validate(root, s, x, &format!("{at}/{name}"), errors);
                        }
                    }
                }
            }
            "propertyNames" => {
                if let Some(o) = v.as_object() {
                    for name in o.keys() {
                        validate(
                            root,
                            s,
                            &Value::String(name.clone()),
                            &format!("{at}/<{name}>"),
                            errors,
                        );
                    }
                }
            }
            "items" => {
                if let Some(a) = v.as_array() {
                    for (i, x) in a.iter().enumerate() {
                        validate(root, s, x, &format!("{at}/{i}"), errors);
                    }
                }
            }
            "oneOf" => {
                let passing = s
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|sub| {
                        let mut e = Vec::new();
                        validate(root, sub, v, at, &mut e);
                        e.is_empty()
                    })
                    .count();
                if passing != 1 {
                    errors.push(format!("{at}: {passing} oneOf branches match {v}"));
                }
            }
            "minimum" => {
                if let Some(x) = v.as_f64()
                    && x < s.as_f64().unwrap()
                {
                    errors.push(format!("{at}: {x} < minimum {s}"));
                }
            }
            "maximum" => {
                if let Some(x) = v.as_f64()
                    && x > s.as_f64().unwrap()
                {
                    errors.push(format!("{at}: {x} > maximum {s}"));
                }
            }
            "pattern" => {
                if let Some(x) = v.as_str()
                    && !Regex::new(s.as_str().unwrap()).unwrap().is_match(x)
                {
                    errors.push(format!("{at}: {x:?} does not match {s}"));
                }
            }
            other => panic!("validator does not implement keyword {other}"),
        }
    }
}

fn assert_valid(report: &Value) {
    let schema = schema();
    let mut errors = Vec::new();
    validate(&schema, &schema, report, "", &mut errors);
    assert!(
        errors.is_empty(),
        "report does not match the schema:\n{}\n{report:#}",
        errors.join("\n")
    );
}

/// The MS1/MS2 header carries the creation time; everything else must match byte for byte.
fn comparable(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        if !line.starts_with(b"H\tCreationDate") {
            out.extend_from_slice(line);
        }
    }
    out
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn report_leaves_outputs_unchanged_and_matches_schema() {
    let cells: Value =
        serde_json::from_str(&std::fs::read_to_string(data_dir().join("cells.json")).unwrap())
            .unwrap();
    let mut failures = Vec::new();
    for (n, cell) in cells["cells"].as_array().unwrap().iter().enumerate() {
        let input = cell["input"].as_str().unwrap();
        let args: Vec<&str> = cell["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        let key = format!("{}::{}", cell["fixture"], cell["cell"]);
        let s = Scratch::new(&format!("cell{n}"));
        s.input(input);
        let in_arg = format!("in/{input}");
        // Same cwd, input and -o for both runs: mzML records the input's absolute location
        // and the command line (MS:1001885), which must come out the same.
        let mut plain: Vec<&str> = vec![&in_arg, "-o", "out"];
        plain.extend(&args);
        let mut reported: Vec<&str> = vec![&in_arg, "-o", "out", "--report", "report.json"];
        reported.extend(&args);
        let a = msconvert(&s.0, &plain);
        std::fs::rename(s.0.join("out"), s.0.join("plain")).unwrap();
        let b = msconvert(&s.0, &reported);

        if a.status.code() != b.status.code() {
            failures.push(format!("{key}: exit {:?} vs {:?}", a.status, b.status));
        }
        if a.stdout != b.stdout {
            failures.push(format!("{key}: stdout differs"));
        }
        if a.stderr != b.stderr {
            failures.push(format!("{key}: stderr differs"));
        }
        let names = files_in(&s.0.join("plain"));
        if names != files_in(&s.0.join("out")) || names.is_empty() {
            failures.push(format!("{key}: output files differ: {names:?}"));
            continue;
        }
        for name in &names {
            let x = std::fs::read(s.0.join("plain").join(name)).unwrap();
            let y = std::fs::read(s.0.join("out").join(name)).unwrap();
            if comparable(&x) != comparable(&y) {
                failures.push(format!("{key}/{name}: not byte-identical with --report"));
            }
        }

        let report: Value =
            serde_json::from_str(&std::fs::read_to_string(s.0.join("report.json")).unwrap())
                .unwrap();
        assert_valid(&report);
        let f = &report["files"][0];
        assert_eq!(report["files"].as_array().unwrap().len(), 1, "{key}");
        assert_eq!(f["status"], "ok", "{key}");
        assert_eq!(f["input"]["format"], "mzML", "{key}");
        assert_eq!(f["input"]["vendor"], Value::Null, "{key}");
        let size = std::fs::metadata(s.0.join("in").join(input)).unwrap().len();
        assert_eq!(f["input"]["size_bytes"], size, "{key}");
        // output_filename uses the platform separator
        assert_eq!(
            f["outputs"][0]["path"].as_str().unwrap().replace('\\', "/"),
            format!("out/{}", names[0]),
            "{key}"
        );
        let out_size = std::fs::metadata(s.0.join("out").join(&names[0]))
            .unwrap()
            .len();
        assert_eq!(f["outputs"][0]["size_bytes"], out_size, "{key}");
        let st = &f["stats"]["spectra"];
        let total = st["total"].as_u64().unwrap();
        assert!(total > 0, "{key}");
        let by_level: u64 = st["by_ms_level"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap())
            .sum();
        assert_eq!(by_level, total, "{key}");
        assert_eq!(
            st["centroid"].as_u64().unwrap() + st["profile"].as_u64().unwrap(),
            total,
            "{key}"
        );
        // DDA_IsolationWindow.mzML has only empty arrays: no m/z range
        let mz = &f["stats"]["mz"];
        assert_eq!(mz.is_null(), input == "DDA_IsolationWindow.mzML", "{key}");
        if !mz.is_null() {
            assert!(mz["min"].as_f64().unwrap() <= mz["max"].as_f64().unwrap());
        }
        assert!(f["stats"]["rt_seconds"]["max"].as_f64().is_some(), "{key}");
        let spectrum_filters: Vec<&str> = args
            .windows(2)
            .filter(|w| w[0] == "--filter")
            .map(|w| w[1])
            .collect();
        assert_eq!(
            f["filters"]["spectrum"],
            serde_json::json!(spectrum_filters)
        );
        assert_eq!(report["totals"]["exit_code"], 0);
        assert_eq!(report["args"][3], "--report", "{key}");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn failed_file_is_recorded_and_exit_code_kept() {
    let s = Scratch::new("fail");
    s.input("BSA-FT-ETD.mzML");
    std::fs::write(s.0.join("in/junk.txt"), "not a mass spectrometry file\n").unwrap();
    let args = ["in/junk.txt", "in/BSA-FT-ETD.mzML", "-o", "out", "--mgf"];
    let plain = msconvert(&s.0, &args);
    let mut with: Vec<&str> = args.to_vec();
    with.extend(["--report", "r.json", "--report-hash"]);
    let rep = msconvert(&s.0, &with);
    assert_eq!(plain.status.code(), Some(1));
    assert_eq!(rep.status.code(), plain.status.code());
    assert_eq!(rep.stdout, plain.stdout);
    assert_eq!(rep.stderr, plain.stderr);

    let report: Value =
        serde_json::from_str(&std::fs::read_to_string(s.0.join("r.json")).unwrap()).unwrap();
    assert_valid(&report);
    let files = report["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["status"], "error");
    assert_eq!(files[0]["exit_code"], 1);
    assert_eq!(files[0]["error"]["kind"], "failed");
    let msg = files[0]["error"]["message"].as_str().unwrap();
    assert!(
        String::from_utf8_lossy(&plain.stdout).contains(msg),
        "error text {msg:?} is not what msconvert printed"
    );
    assert_eq!(files[1]["status"], "ok");
    assert_eq!(
        files[1]["input"]["sha256"],
        rawbridge_cli::report::sys::sha256_file(&s.0.join("in/BSA-FT-ETD.mzML")).unwrap()
    );
    assert_eq!(report["totals"]["error"], 1);
    assert_eq!(report["totals"]["ok"], 1);
    assert_eq!(report["totals"]["exit_code"], 1);
}

#[test]
fn report_to_stdout_and_merge() {
    let s = Scratch::new("stdout");
    s.input("BSA-FT-ETD.mzML");
    s.input("BSA-FT-HCD.mzML");
    let args = [
        "in/BSA-FT-ETD.mzML",
        "in/BSA-FT-HCD.mzML",
        "--merge",
        "-o",
        "out",
        "--mgf",
    ];
    let plain = msconvert(&s.0, &args);
    let mut with: Vec<&str> = args.to_vec();
    with.extend(["--report", "-"]);
    let rep = msconvert(&s.0, &with);
    assert_eq!(rep.status.code(), plain.status.code());
    assert!(rep.stdout.starts_with(&plain.stdout));
    let json = &rep.stdout[plain.stdout.len()..];
    let report: Value = serde_json::from_slice(json).unwrap();
    assert_valid(&report);
    assert_eq!(report["files"].as_array().unwrap().len(), 2);
    let merged = &report["merged"];
    assert_eq!(merged["status"], "ok");
    let out = merged["outputs"][0]["path"].as_str().unwrap();
    assert_eq!(
        files_in(&s.0.join("out")),
        vec![
            out.replace('\\', "/")
                .trim_start_matches("out/")
                .to_string()
        ]
    );
    assert_eq!(merged["outputs"].as_array().unwrap().len(), 1);
    assert!(merged["stats"]["spectra"]["total"].as_u64().unwrap() > 0);
}

#[test]
fn report_stdout_conflicts_with_data_stdout() {
    let s = Scratch::new("conflict");
    s.input("BSA-FT-ETD.mzML");
    let out = msconvert(&s.0, &["in/BSA-FT-ETD.mzML", "-o", "-", "--report", "-"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--report -"));

    // a file report with -o - is fine and the data on stdout is unchanged
    let plain = msconvert(&s.0, &["in/BSA-FT-ETD.mzML", "-o", "-", "--mgf"]);
    let rep = msconvert(
        &s.0,
        &["in/BSA-FT-ETD.mzML", "-o", "-", "--mgf", "--report=r.json"],
    );
    assert_eq!(rep.stdout, plain.stdout);
    let report: Value =
        serde_json::from_str(&std::fs::read_to_string(s.0.join("r.json")).unwrap()).unwrap();
    assert_valid(&report);
    assert_eq!(report["files"][0]["outputs"][0]["path"], "-");
}

#[test]
fn threaded_writer_gives_the_same_stats() {
    let s = Scratch::new("threads");
    s.input("BSA-FT-ETD.mzML");
    let stats = |threads: &str, rep: &str| {
        let out = msconvert(
            &s.0,
            &[
                "in/BSA-FT-ETD.mzML",
                "-o",
                "out",
                "--threads",
                threads,
                "--report",
                rep,
            ],
        );
        assert_eq!(out.status.code(), Some(0));
        let r: Value =
            serde_json::from_str(&std::fs::read_to_string(s.0.join(rep)).unwrap()).unwrap();
        assert_valid(&r);
        r["files"][0]["stats"].clone()
    };
    let one = stats("1", "r1.json");
    let many = stats("4", "r4.json");
    assert_eq!(one, many);
    assert!(one["spectra"]["total"].as_u64().unwrap() > 0);
}

/// A report path that names an input, or any other file that is not an earlier report, is
/// refused before anything is created.
#[test]
fn report_never_replaces_other_files() {
    let s = Scratch::new("clobber");
    s.input("BSA-FT-ETD.mzML");
    let input = s.0.join("in/BSA-FT-ETD.mzML");
    let data = std::fs::read(&input).unwrap();
    let mut paths = vec![
        "in/BSA-FT-ETD.mzML",
        "in/../in/BSA-FT-ETD.mzML",
        "hard.json",
    ];
    std::fs::hard_link(&input, s.0.join("hard.json")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("in/BSA-FT-ETD.mzML", s.0.join("soft.json")).unwrap();
        paths.push("soft.json");
    }
    let refused = |args: &[&str]| {
        let out = msconvert(&s.0, args);
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {err}");
        assert!(err.contains("--report"), "{args:?}: {err}");
        assert!(
            std::fs::read(&input).unwrap() == data,
            "{args:?} changed the input"
        );
        assert!(!s.0.join("out").exists(), "{args:?} converted");
    };
    for path in &paths {
        refused(&["in/BSA-FT-ETD.mzML", "-o", "out", "--report", path]);
        // also when the command line has another error
        refused(&[
            "in/BSA-FT-ETD.mzML",
            "missing.mzML",
            "-o",
            "out",
            "--report",
            path,
        ]);
        refused(&["in/*.mzML", "missing.mzML", "-o", "out", "--report", path]);
    }

    // the other half of an input, a list of inputs
    std::fs::write(s.0.join("in/a.wiff.scan"), b"scans").unwrap();
    refused(&[
        "in/BSA-FT-ETD.mzML",
        "-o",
        "out",
        "--report",
        "in/a.wiff.scan",
    ]);
    assert_eq!(std::fs::read(s.0.join("in/a.wiff.scan")).unwrap(), b"scans");
    std::fs::write(s.0.join("files.txt"), "in/BSA-FT-ETD.mzML\n").unwrap();
    refused(&["-f", "files.txt", "-o", "out", "--report", "files.txt"]);

    // a folder is an input too: no file in it is replaced or added
    let folder = s.0.join("run.d");
    std::fs::create_dir_all(folder.join("AcqData")).unwrap();
    std::fs::write(folder.join("AcqData/MSScan.bin"), b"scan").unwrap();
    for path in [
        "run.d/AcqData/MSScan.bin",
        "run.d/new.json",
        "run.d/AcqData/new.json",
    ] {
        refused(&["run.d", "-o", "out", "--report", path]);
    }
    assert_eq!(
        std::fs::read(folder.join("AcqData/MSScan.bin")).unwrap(),
        b"scan"
    );
    assert!(!folder.join("new.json").exists());
    assert!(!folder.join("AcqData/new.json").exists());

    // an earlier report and an empty file are replaced
    std::fs::write(s.0.join("r.json"), b"").unwrap();
    for _ in 0..2 {
        let args = ["in/BSA-FT-ETD.mzML", "-o", "out", "--report", "r.json"];
        assert_eq!(msconvert(&s.0, &args).status.code(), Some(0));
        let r = std::fs::read_to_string(s.0.join("r.json")).unwrap();
        assert_valid(&serde_json::from_str(&r).unwrap());
    }
}
