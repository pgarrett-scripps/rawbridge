//! Corrupt metadata must be rejected without unwinding. Downstream binaries built
//! with `panic = "abort"` cannot catch a panic inside the SQLite engine, so these
//! tests re-run themselves in a child process whose panic hook aborts, which is
//! what such a binary does, and require the child to exit cleanly with an error.
#![cfg(feature = "tdf")]

use rawbridge_bruker::tdf::{MetadataDatabase, TdfReader};
use std::path::{Path, PathBuf};
use std::process::Command;

const CHILD: &str = "RAWBRIDGE_TDF_ABORT_CHILD";

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tdf/tables.d")
}

/// Copy the fixture with the Frames table's sqlite_master root page set to -32.
fn corrupt_copy(dir: &Path) {
    let mut bytes = std::fs::read(fixture().join("analysis.tdf")).unwrap();
    let record = b"tableFramesFrames\x04CREATE";
    let at = bytes
        .windows(record.len())
        .position(|w| w == record)
        .expect("the Frames schema record")
        + b"tableFramesFrames".len();
    bytes[at] = 0xE0; // root page 4 -> -32 (serial type 1, a signed byte)
    std::fs::write(dir.join("analysis.tdf"), bytes).unwrap();
    std::fs::copy(
        fixture().join("analysis.tdf_bin"),
        dir.join("analysis.tdf_bin"),
    )
    .unwrap();
}

/// In the child: abort on any panic, as `panic = "abort"` does, run `body` and
/// print its error. In the parent: re-run this test alone and check the child.
fn run_as_abort_child(test: &str, body: impl FnOnce(&Path) -> Result<(), String>) {
    if std::env::var_os(CHILD).is_some() {
        std::panic::set_hook(Box::new(|info| {
            eprintln!("panic under abort hook: {info}");
            std::process::abort();
        }));
        let dir = tempfile::tempdir().unwrap();
        corrupt_copy(dir.path());
        match body(dir.path()) {
            Ok(()) => println!("CHILD-RESULT: opened without error"),
            Err(error) => println!("CHILD-RESULT: error: {error}"),
        }
        return;
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "child aborted ({}); stdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    let result = stdout
        .lines()
        // libtest prints "test <name> ... " first, so the marker is mid-line.
        .find_map(|l| l.split_once("CHILD-RESULT: ").map(|(_, r)| r))
        .unwrap_or_else(|| panic!("child did not run the body; stdout:\n{stdout}"));
    assert!(
        result.contains("error:") && result.contains("root page"),
        "unexpected child result: {result}"
    );
}

#[test]
fn corrupt_root_page_through_metadata_database_does_not_abort() {
    run_as_abort_child(
        "corrupt_root_page_through_metadata_database_does_not_abort",
        |dir| {
            let db = MetadataDatabase::open(dir.join("analysis.tdf")).map_err(|e| e.to_string())?;
            db.table("Frames").map(drop).map_err(|e| e.to_string())
        },
    );
}

#[test]
fn corrupt_root_page_through_tdf_reader_does_not_abort() {
    run_as_abort_child(
        "corrupt_root_page_through_tdf_reader_does_not_abort",
        |dir| {
            let reader = TdfReader::open(dir).map_err(|e| e.to_string())?;
            let ids: Vec<_> = reader.frames().map(|f| f.id).collect();
            for id in ids {
                reader.read_frame(id).map_err(|e| e.to_string())?;
            }
            Ok(())
        },
    );
}
