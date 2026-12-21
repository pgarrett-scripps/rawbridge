//! CI mini parity set: runs the built `rawbridge convert` on small pwiz-corpus mzML inputs and compares
//! with cached oracle output (ProteoWizard msconvert 3.0.26121 in its Windows docker image).
//!
//! Data: `tests/data/mini-parity` (inputs are pwiz test data, Apache-2.0; exported with
//! `parity/tools/export_mini_parity.py`). Each output file must match in two ways:
//! - Canonical text: identical lines after masking the input location, index offsets,
//!   `indexListOffset`, `fileChecksum`, mzXML `sha1`/`indexOffset`, the MS1/MS2 `CreationDate`
//!   header, and zlib payloads with their lengths (`encodedLength`, `compressedLen`).
//! - Semantics: msc-diff strict (parity tier A) on the decoded documents.
//!
//! zlib payloads are masked because their bytes depend on the flate2 backend the build ends up
//! with: C zlib reproduces pwiz byte for byte (tier B/C in the full matrix), zlib-rs does not.
//! Cells that are tier C in the full matrix and have no zlib payload (MGF) are also checked
//! byte for byte.
//!
//! The candidate runs as the oracle did: cwd holds `in/<input>`, argv `in/<input> -o out ARGS`.

use msc_diff::msdiff::{default_readers, read_file};
use msc_diff::{DiffConfig, diff_msdata};
use rawbridge_msdata::model::MSData;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mini-parity")
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The sourceFile for the input itself gets a location that depends on the working directory
/// (`file:///Z:\in` in the oracle); mask it. The sourceFile the mzML reader appends for the file
/// being read is dropped.
fn neutralise(mut msd: MSData, input: &str, read_path: &Path) -> MSData {
    let own = read_path.file_name().unwrap().to_string_lossy().to_string();
    msd.file_description
        .source_file_ptrs
        .retain(|sf| sf.name != own || sf.name == input);
    for sf in &mut msd.file_description.source_file_ptrs {
        if sf.name == input {
            Arc::make_mut(sf).location = "<IN>".to_string();
        }
    }
    msd
}

/// Parity tier B canonical text: location of the input's sourceFile, index offsets,
/// indexListOffset, fileChecksum and CreationDate masked.
fn canonical(text: &str, input: &str) -> Vec<String> {
    let name_attr = format!("name=\"{input}\"");
    text.split_inclusive('\n')
        .filter_map(|line| {
            let t = line.trim_start();
            if t.starts_with("<offset ")
                || t.starts_with("<indexListOffset>")
                || t.starts_with("<fileChecksum>")
                || t.starts_with("<indexOffset>")
                || t.starts_with("<sha1>")
            {
                return None;
            }
            let line = mask_attr(
                &mask_attr(&mask_zlib(line), "encodedLength"),
                "compressedLen",
            );
            if t.starts_with("H\tCreationDate") {
                return Some("H\tCreationDate <masked>\n".to_string());
            }
            if line.contains(&name_attr) {
                return Some(mask_attr(&line, "location"));
            }
            Some(line)
        })
        .collect()
}

/// Replaces the value of attribute `name` (first occurrence) with `<masked>`.
fn mask_attr(line: &str, name: &str) -> String {
    let key = format!("{name}=\"");
    match line.find(&key) {
        Some(p) => {
            let start = p + key.len();
            let end = start + line[start..].find('"').unwrap_or(line.len() - start);
            format!("{}<masked>{}", &line[..start], &line[end..])
        }
        None => line.to_string(),
    }
}

/// Replaces a zlib stream written as base64 element text (`>eJ...<`) with `<zlib>`.
fn mask_zlib(line: &str) -> String {
    match line.find(">eJ") {
        Some(p) => {
            let start = p + 1;
            let end = line[start..].find('<').map_or(line.len(), |e| start + e);
            format!("{}<zlib>{}", &line[..start], &line[end..])
        }
        None => line.to_string(),
    }
}

fn first_text_difference(a: &[String], b: &[String]) -> Option<String> {
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x != y {
            return Some(format!("line {}: oracle {x:?} candidate {y:?}", i + 1));
        }
    }
    (a.len() != b.len()).then(|| format!("line count oracle {} candidate {}", a.len(), b.len()))
}

#[test]
fn mini_parity() {
    let data = data_dir();
    let cells: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("cells.json")).unwrap()).unwrap();
    let cells = cells["cells"].as_array().unwrap();
    assert!(
        cells.len() >= 20,
        "mini parity set has {} cells",
        cells.len()
    );
    let readers = default_readers();
    let mut failures = Vec::new();

    for (n, cell) in cells.iter().enumerate() {
        let fixture = cell["fixture"].as_str().unwrap();
        let id = cell["cell"].as_str().unwrap();
        let key = format!("{fixture}::{id}");
        let input = cell["input"].as_str().unwrap();
        let args: Vec<&str> = cell["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        let tier = cell["matrix_tier"].as_str().unwrap();

        let scratch = Scratch(
            std::env::temp_dir().join(format!("msc-mini-parity-{}-{n}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&scratch.0);
        std::fs::create_dir_all(scratch.0.join("in")).unwrap();
        std::fs::create_dir_all(scratch.0.join("out")).unwrap();
        std::fs::copy(
            data.join("inputs").join(input),
            scratch.0.join("in").join(input),
        )
        .unwrap();

        let output = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
            .arg("convert")
            .arg(format!("in/{input}"))
            .args(["-o", "out"])
            .args(&args)
            .current_dir(&scratch.0)
            .output()
            .unwrap();
        let expected_code = cell["exit_code"].as_i64().unwrap();
        if i64::from(output.status.code().unwrap_or(-1)) != expected_code {
            failures.push(format!(
                "{key}: exit code {:?}, oracle {expected_code}; stderr: {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
            continue;
        }
        let mut produced: Vec<String> = std::fs::read_dir(scratch.0.join("out"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        produced.sort();
        let mut expected: Vec<String> = cell["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o.as_str().unwrap().to_string())
            .collect();
        expected.sort();
        if produced != expected {
            failures.push(format!("{key}: outputs {produced:?}, oracle {expected:?}"));
            continue;
        }

        for name in &expected {
            let oracle_path = data
                .join("oracle")
                .join(format!("{fixture}__{id}"))
                .join(name);
            let cand_path = scratch.0.join("out").join(name);
            let oracle_bytes = std::fs::read(&oracle_path).unwrap();
            let cand_bytes = std::fs::read(&cand_path).unwrap();
            let a = canonical(&String::from_utf8_lossy(&oracle_bytes), input);
            let b = canonical(&String::from_utf8_lossy(&cand_bytes), input);
            if let Some(d) = first_text_difference(&a, &b) {
                failures.push(format!("{key}/{name}: canonical text differs: {d}"));
            }
            let has_zlib = a.iter().any(|l| l.contains("<zlib>"));
            if tier == "C" && !has_zlib && oracle_bytes != cand_bytes {
                failures.push(format!(
                    "{key}/{name}: not byte-identical (tier C in the full matrix)"
                ));
            }
            let read = |p: &Path| {
                read_file(&p.to_string_lossy(), &readers)
                    .map(|m| neutralise(m, input, p))
                    .unwrap_or_else(|e| panic!("{key}: reading {}: {e}", p.display()))
            };
            let report = diff_msdata(
                &read(&oracle_path),
                &read(&cand_path),
                &DiffConfig::strict(),
            )
            .unwrap();
            if report.is_different() {
                failures.push(format!("{key}/{name}: msc-diff strict differs:\n{report}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} mini parity cells failed:\n{}",
        failures.len(),
        cells.len(),
        failures.join("\n")
    );
}
