//! `rawbridge info --json`: one JSON object per file, and a failing exit code for a bad file.

use std::process::Command;

#[test]
fn info_json_is_one_object_per_file() {
    let input = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/mini-parity/inputs/FT-HCD-MSX.mzML"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .args(["info", "--json", input, "no-such-file.raw", input])
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2, "{stdout}");
    assert_eq!(lines[0], lines[1]);
    assert_eq!(lines[0]["file"], input);
    assert_eq!(lines[0]["start_time"], "2019-11-07T13:36:24Z");
    assert_eq!(lines[0]["serial_number"], serde_json::Value::Null);
    assert_eq!(lines[0]["software"][0]["name"], "Xcalibur");
    assert_eq!(lines[0]["acquisition"], "unknown");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("no-such-file.raw"), "{stderr}");
}
