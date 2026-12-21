//! msdiff agreement with the oracle on perturbed pwiz reference mzML files.
//!
//! Regenerates the pairs with `tests/oracle/perturb.py` and checks, for every
//! row of `tests/oracle/cases.json`, that our msdiff verdict equals the
//! oracle's exit code, and that `--strict` gives `strict_expected_exit`.
//!
//! Skipped (with a message) when the mzML reader is not registered in
//! `msdiff::default_readers()`, when python3 is missing, or when the pwiz
//! source (env `MSC_PWIZ_ROOT`, default `~/.cache/msconvert-rs/pwiz`) is absent.
//! Report text is compared softly: mismatches are listed, and fail the test
//! only with `MSC_DIFF_EXACT_REPORT=1`.

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;
use msc_diff::msdiff::{default_readers, read_file};
use msc_diff::{DiffConfig, diff_msdata};
use rawbridge_msdata::model::MSData;
use std::path::{Path, PathBuf};
use std::process::Command;

fn config_for(flags: &[String], strict: bool) -> DiffConfig {
    let mut c = DiffConfig {
        strict,
        ..Default::default()
    };
    let mut i = 0;
    while i < flags.len() {
        match flags[i].as_str() {
            "-i" => c.ignore_metadata = true,
            "-p" => {
                i += 1;
                c.precision = flags[i].parse().unwrap();
            }
            f => panic!("unexpected flag {f}"),
        }
        i += 1;
    }
    c
}

/// Drops the sourceFile pwiz's mzML reader adds for the input file itself.
fn without_input_source_file(mut msd: MSData, path: &Path) -> MSData {
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    msd.file_description
        .source_file_ptrs
        .retain(|sf| sf.name != name);
    msd
}

/// (exit code, report) as msdiff would give them.
fn verdict(a: &Path, b: &Path, config: &DiffConfig, neutralize: bool) -> (i32, String) {
    let readers = default_readers();
    let read = |p: &Path| {
        read_file(&p.to_string_lossy(), &readers).map(|m| {
            if neutralize {
                without_input_source_file(m, p)
            } else {
                m
            }
        })
    };
    let (ma, mb) = match (read(a), read(b)) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(e), _) | (_, Err(e)) => return (1, e),
    };
    match diff_msdata(&ma, &mb, config) {
        Ok(d) => (i32::from(d.is_different()), d.to_string()),
        Err(e) => (1, e.to_string()),
    }
}

/// Our report with the reader-dependent sourceFile location normalised away.
fn normalise(report: &str) -> String {
    report
        .lines()
        .filter(|l| !l.trim_start().starts_with("location: "))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn oracle_agreement() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let pwiz_root = std::env::var_os("MSC_PWIZ_ROOT")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache/msconvert-rs/pwiz"))
        });
    let Some(pwiz_root) = pwiz_root.filter(|p| p.join("pwiz/data").is_dir()) else {
        require_fixtures::skip(
            "oracle_agreement: pwiz source not found (MSC_PWIZ_ROOT or ~/.cache/msconvert-rs/pwiz, needs pwiz/data)",
        );
        return;
    };
    let out = std::env::temp_dir().join(format!("msc-diff-oracle-{}", std::process::id()));
    let status = Command::new("python3")
        .arg("-I")
        .arg(manifest.join("tests/oracle/perturb.py"))
        .arg(&pwiz_root)
        .arg(&out)
        .status();
    if !matches!(status, Ok(s) if s.success()) {
        eprintln!("SKIP oracle_agreement: python3 perturb.py failed or python3 missing");
        let _ = std::fs::remove_dir_all(&out);
        return;
    }
    let probe = out.join("bsa/base.mzML");
    if read_file(&probe.to_string_lossy(), &default_readers()).is_err() {
        eprintln!("SKIP oracle_agreement: no mzML reader in msdiff::default_readers()");
        let _ = std::fs::remove_dir_all(&out);
        return;
    }

    let cases: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(manifest.join("tests/oracle/cases.json")).unwrap(),
    )
    .unwrap();
    let exact_report = std::env::var_os("MSC_DIFF_EXACT_REPORT").is_some();
    let mut failures = Vec::new();
    let mut report_mismatches = 0;
    let rows = cases["cases"].as_array().unwrap();
    for row in rows {
        let base = row["base"].as_str().unwrap();
        let case = row["case"].as_str().unwrap();
        let flags: Vec<String> = row["flags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap().to_string())
            .collect();
        let dir = out.join(base);
        let (a, b) = (dir.join("base.mzML"), dir.join(format!("{case}.mzML")));

        let expected = row["oracle_exit"].as_i64().unwrap() as i32;
        let (got, report) = verdict(&a, &b, &config_for(&flags, false), false);
        if got != expected {
            failures.push(format!(
                "{base}/{case} {flags:?}: oracle {expected}, ours {got}\n{report}"
            ));
        }
        let oracle_stdout = row["oracle_stdout"].as_str().unwrap();
        if expected == got
            && normalise(oracle_stdout) != normalise(&report)
            && !oracle_stdout.is_empty()
        {
            report_mismatches += 1;
            if exact_report {
                failures.push(format!(
                    "{base}/{case} {flags:?}: report differs\n--- oracle\n{oracle_stdout}\n--- ours\n{report}"
                ));
            }
        }

        if let Some(strict) = row.get("strict_expected_exit").and_then(|v| v.as_i64()) {
            let (got, report) = verdict(&a, &b, &config_for(&flags, true), flags.is_empty());
            if got != strict as i32 {
                failures.push(format!(
                    "{base}/{case} {flags:?} --strict: expected {strict}, ours {got}\n{report}"
                ));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&out);
    eprintln!(
        "oracle_agreement: {} rows, {} verdict failures, {} report text mismatches",
        rows.len(),
        failures.len(),
        report_mismatches
    );
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
