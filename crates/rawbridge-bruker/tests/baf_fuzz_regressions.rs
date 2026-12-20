//! Fuzz regressions kept in `tests/fixtures/baf/malformed/` (OpenReadout's `whole_baf` target): a
//! bundle holds `analysis.baf` and `Calibrator.ami` separated by `BUNDLE_SEP`. Each must fail
//! cleanly (an `Error`, never a panic or an internal error, exit code 1). Replays what
//! OpenReadout's `crates/openreadout-cli/tests/fuzz_regressions.rs` does for this target, on the
//! public API of this crate.
#![cfg(feature = "baf")]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use rawbridge_bruker::baf::{BrukerBafReader, Error, SpectrumView};

const BUNDLE_SEP: &[u8] = b"\n=====FUZZ-NEXT-FILE=====\n";

fn exercise(dir: &std::path::Path) -> Vec<Error> {
    let _ = BrukerBafReader.sniff(dir);
    let mut ds = match BrukerBafReader.open(dir) {
        Ok(ds) => ds,
        Err(e) => return vec![e],
    };
    let mut errs = Vec::new();
    if let Ok(info) = ds.info() {
        let _ = serde_json::to_string(&info);
    }
    errs.extend(ds.vendor_metadata().err());
    let _ = ds.provenance();
    errs.extend(ds.entries().err());
    errs.extend(ds.check().err());
    errs.extend(ds.read_spectrum(0, 0).err());
    errs.extend(ds.read_spectrum_view(0, 0, SpectrumView::Centroid).err());
    errs
}

#[test]
fn bundle_fixtures_fail_cleanly() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/baf/malformed");
    let mut failures = Vec::new();
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let p = entry.unwrap().path();
        let name = p.file_name().unwrap().to_str().unwrap().to_string();
        if !name.starts_with("bundle-whole_baf-") {
            continue;
        }
        seen += 1;
        let data = std::fs::read(&p).unwrap();
        let mut parts: Vec<&[u8]> = Vec::new();
        let mut rest = &data[..];
        while let Some(i) = rest.windows(BUNDLE_SEP.len()).position(|w| w == BUNDLE_SEP) {
            parts.push(&rest[..i]);
            rest = &rest[i + BUNDLE_SEP.len()..];
        }
        parts.push(rest);
        parts.resize(2, &[]);
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("s.d");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("analysis.baf"), parts[0]).unwrap();
        std::fs::write(d.join("Calibrator.ami"), parts[1]).unwrap();
        match catch_unwind(AssertUnwindSafe(|| exercise(&d))) {
            Err(_) => failures.push(format!("{name}: panicked")),
            Ok(errs) => failures.extend(
                errs.into_iter()
                    .filter(|e| e.exit_code() == 1)
                    .map(|e| format!("{name}: internal error ({e})")),
            ),
        }
    }
    assert!(seen > 0, "no bundle-whole_baf-* fixtures");
    assert!(failures.is_empty(), "{failures:#?}");
}
