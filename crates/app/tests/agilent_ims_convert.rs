// `rawbridge convert` on Agilent 6560 ion-mobility runs, compared with msconvert's output
// (3.0.26121 at ed8dc8a). The reader's own tests (crates/rawbridge/tests/agilent_ims.rs) ask for
// full spectra only; the command also reads metadata alone, which used to fail.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use std::path::PathBuf;
use std::process::Command;

fn dir(var: &str, default: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(default)))
}

#[test]
fn ims_runs_convert() {
    let (Some(corpus), Some(public)) = (
        dir(
            "AGILENT_PUBLIC_CORPUS",
            ".cache/msconvert-rs/fixtures/Reader_Agilent_Test.data",
        ),
        dir("RAWBRIDGE_PUBLIC_DATA", "Data/public/rawbridge/agilent"),
    ) else {
        require_fixtures::skip("no HOME");
        return;
    };
    let out = std::env::temp_dir().join(format!("rawbridge-ims-{}", std::process::id()));
    for name in ["ImsSynthCCS", "ImsSynthAllIons", "ImsSynth_Chrom"] {
        for (mode, flag) in [
            ("default", None),
            ("combine", Some("--combineIonMobilitySpectra")),
        ] {
            let input = corpus.join(format!("{name}.d"));
            let oracle = public.join(format!("oracle/ims/{mode}/{name}.mzML"));
            if !input.is_dir() || !oracle.is_file() {
                require_fixtures::skip(format!(
                    "{} or {} is missing",
                    input.display(),
                    oracle.display()
                ));
                continue;
            }
            let run = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
                .arg("convert")
                .arg(&input)
                .args(["--mzML", "-o"])
                .arg(&out)
                .args(flag)
                .output()
                .unwrap();
            assert!(
                run.status.success(),
                "{name} {mode}: {}",
                String::from_utf8_lossy(&run.stderr)
            );
            // The spectrum list: byte for byte by default. A combined frame's m/z array differs from
            // MIDAC's in the zero-intensity point that closes each drift scan (at most 1.1e-9
            // relative), so there the encoded arrays are left to the reader's tests. zlib streams
            // equal pwiz's only with C zlib (feature `pwiz-zlib-bytes`).
            let arrays = mode == "default" && cfg!(feature = "pwiz-zlib-bytes");
            let list = |p: PathBuf| -> Vec<String> {
                let t = std::fs::read_to_string(p).unwrap();
                let (a, b) = (
                    t.find("<spectrum ").unwrap(),
                    t.find("</spectrumList>").unwrap(),
                );
                t[a..b]
                    .lines()
                    .map(str::trim)
                    .filter(|l| arrays || !l.starts_with("<binary"))
                    .map(String::from)
                    .collect()
            };
            let (ours, theirs) = (list(out.join(format!("{name}.mzML"))), list(oracle));
            let first = ours.iter().zip(&theirs).find(|(a, b)| a != b);
            assert_eq!(first, None, "{name} {mode}: first different line");
            assert_eq!(ours.len(), theirs.len(), "{name} {mode}");
        }
    }
    let _ = std::fs::remove_dir_all(&out);
}
