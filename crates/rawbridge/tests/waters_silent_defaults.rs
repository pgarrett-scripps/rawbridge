//! A value the Waters reader takes from the file and that decides m/z, intensity, drift time or
//! precursor must not fall back to a default when it is missing or unexpected: each case below
//! damages one value of a pwiz fixture, and reading it (index, every spectrum and chromatogram)
//! must fail. The unchanged copies must still read. No file in the corpus holds any of these.
#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::adapters::waters::ReaderWaters;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use std::path::{Path, PathBuf};

fn copy(name: &str, tag: &str) -> Option<PathBuf> {
    let src = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data")
        .join(name);
    if !src.exists() {
        require_fixtures::skip(format!("missing {}", src.display()));
        return None;
    }
    let dir = std::env::temp_dir().join(format!("rb-waters-sd-{}-{tag}.raw", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(&src).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            std::fs::write(dir.join(p.file_name().unwrap()), std::fs::read(&p).unwrap()).unwrap();
        }
    }
    Some(dir)
}

/// Everything msconvert reads from `dir`: the first error, if any.
fn read_all(dir: &Path, config: &ReaderConfig) -> Result<(), String> {
    let msd = ReaderWaters
        .read(dir.to_str().unwrap(), &[], 0, config)
        .map_err(|e| e.to_string())?;
    let spectra = msd.run.spectrum_list_ptr.as_ref().unwrap();
    for i in 0..spectra.size() {
        spectra.spectrum(i, true).map_err(|e| e.to_string())?;
    }
    let chromatograms = msd.run.chromatogram_list_ptr.as_ref().unwrap();
    for i in 0..chromatograms.size() {
        chromatograms
            .chromatogram(i, true)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `fixture` reads unchanged and fails with `want` in the error once `damage` ran on its copy.
fn refused(
    fixture: &str,
    tag: &str,
    config: &ReaderConfig,
    want: &str,
    damage: impl FnOnce(&Path),
) {
    let Some(dir) = copy(fixture, tag) else {
        return;
    };
    let before = read_all(&dir, config);
    damage(&dir);
    let after = read_all(&dir, config);
    std::fs::remove_dir_all(&dir).unwrap();
    before.unwrap_or_else(|e| panic!("{tag}: the unchanged copy fails: {e}"));
    let e = after.expect_err(&format!(
        "{tag}: the damaged copy was read without an error"
    ));
    assert!(e.contains(want), "{tag}: {e}");
}

fn edit(path: PathBuf, f: impl FnOnce(&mut Vec<u8>)) {
    let mut b = std::fs::read(&path).unwrap();
    f(&mut b);
    std::fs::write(path, b).unwrap();
}

/// Rewrites the header's `Cal Function 1` line; `None` removes it.
fn cal_line(dir: &Path, value: Option<&str>) {
    edit(dir.join("_HEADER.TXT"), |b| {
        let text: String = b.iter().map(|&c| char::from(c)).collect();
        let mut seen = false;
        let out: Vec<String> = text
            .split("\r\n")
            .filter_map(|l| {
                if l.starts_with("$$ Cal Function 1:") {
                    seen = true;
                    return value.map(|v| format!("$$ Cal Function 1: {v}"));
                }
                Some(l.to_string())
            })
            .collect();
        assert!(seen, "no Cal Function 1 line");
        *b = out.join("\r\n").chars().map(|c| c as u8).collect();
    });
}

/// Offset of the `.STS` descriptor of the field `name`.
fn sts_field(b: &[u8], name: &str) -> usize {
    let n = u16::from_le_bytes([b[6], b[7]]) as usize;
    (0..n)
        .map(|i| 32 + 48 * i)
        .find(|&d| b[d + 6..d + 38].starts_with(name.as_bytes()))
        .expect("the field is described")
}

const MSE: &str = "MSe_Short.raw";
/// Function 2 is a TOF MS/MS function with five scans; centroid 12-byte values.
const DDA: &str = "ATEHLSTLSEK_LM_785.8426.raw";

#[test]
fn a_calibration_line_that_cannot_be_applied_is_refused() {
    let cfg = ReaderConfig::default();
    let want = "Cal Function 1";
    for (tag, value) in [
        ("cal-type", Some("-1.0e-3,9.99e-1,T2")),
        ("cal-number", Some("-1.0e-3,9.99x-1,T1")),
        ("cal-empty", Some(",T0")),
        ("cal-constant", Some("0.0,T0")),
        ("cal-missing", None),
    ] {
        refused(MSE, tag, &cfg, want, |d| cal_line(d, value));
    }
    refused(MSE, "cal-no-header", &cfg, want, |d| {
        std::fs::remove_file(d.join("_HEADER.TXT")).unwrap();
    });
}

#[test]
fn an_unreadable_sidecar_is_refused() {
    // Over the reader's 16 MiB limit for text sidecars.
    let pad = |b: &mut Vec<u8>| b.resize((16 << 20) + 1, b' ');
    let cfg = ReaderConfig::default();
    refused(MSE, "big-header", &cfg, "sidecar", |d| {
        edit(d.join("_HEADER.TXT"), pad);
    });
    read_with_warning(MSE, "big-extern", &["_extern.inf is not used"], |d| {
        edit(d.join("_extern.inf"), pad);
    });
}

#[test]
fn scans_with_other_index_flags_than_the_first_are_refused() {
    let cfg = ReaderConfig::default();
    // The second 30-byte record of function 2: stored-calibrated bit flipped, or another bit.
    for (tag, bit) in [("flag-calibrated", 0x100u32), ("flag-other", 0x40)] {
        refused(DDA, tag, &cfg, "index flags", |d| {
            edit(d.join("_FUNC002.IDX"), |b| {
                let w = u32::from_le_bytes(b[34..38].try_into().unwrap()) ^ (bit << 22);
                b[34..38].copy_from_slice(&w.to_le_bytes());
            });
        });
    }
}

#[test]
fn an_index_that_does_not_step_through_the_data_is_refused() {
    refused(
        DDA,
        "idx-offset",
        &ReaderConfig::default(),
        "_FUNC002.IDX",
        |d| {
            // scan 2 points one 12-byte value too far
            edit(d.join("_FUNC002.IDX"), |b| {
                let at = u64::from_le_bytes(b[52..60].try_into().unwrap()) + 12;
                b[52..60].copy_from_slice(&at.to_le_bytes());
            });
        },
    );
}

#[test]
fn scan_statistics_that_cannot_be_read_are_refused() {
    let dda = ReaderConfig {
        dda_processing: true,
        ..Default::default()
    };
    for (mode, cfg) in [("", ReaderConfig::default()), ("-dda", dda)] {
        let tag = |t: &str| format!("{t}{mode}");
        let sts = |d: &Path| d.join("_FUNC002.STS");
        let want = "_FUNC002.STS";
        refused(DDA, &tag("sts-missing"), &cfg, want, |d| {
            std::fs::remove_file(sts(d)).unwrap();
        });
        refused(DDA, &tag("sts-header"), &cfg, want, |d| {
            edit(sts(d), |b| b[4..6].copy_from_slice(&0u16.to_le_bytes()));
        });
        refused(DDA, &tag("sts-short"), &cfg, want, |d| {
            edit(sts(d), |b| {
                let n = b.len() - 8;
                b.truncate(n);
            });
        });
        refused(DDA, &tag("sts-kind"), &cfg, want, |d| {
            edit(sts(d), |b| {
                let at = sts_field(b, "Set Mass");
                b[at + 2..at + 4].copy_from_slice(&7u16.to_le_bytes());
            });
        });
        refused(DDA, &tag("sts-renamed"), &cfg, want, |d| {
            edit(sts(d), |b| {
                let at = sts_field(b, "Set Mass");
                b[at + 6..at + 14].copy_from_slice(b"Sat Mess");
            });
        });
        refused(DDA, &tag("sts-nan"), &cfg, want, |d| {
            edit(sts(d), |b| {
                let at = sts_field(b, "Set Mass");
                let header = u16::from_le_bytes([b[0], b[1]]) as usize;
                let v = header + u16::from_le_bytes([b[at + 4], b[at + 5]]) as usize;
                b[v..v + 4].copy_from_slice(&f32::NAN.to_le_bytes());
            });
        });
    }
    // MSe: the collision energy of function 2 decides between MS1 and MS2.
    refused(
        MSE,
        "sts-mse",
        &ReaderConfig::default(),
        "_FUNC002.STS",
        |d| std::fs::remove_file(d.join("_FUNC002.STS")).unwrap(),
    );
}

#[test]
fn value_bits_of_unknown_meaning_are_refused() {
    let cfg = ReaderConfig::default();
    refused(DDA, "bits-12", &cfg, "bits of unknown meaning", |d| {
        edit(d.join("_FUNC002.DAT"), |b| b[3] |= 0x80);
    });
    refused(MSE, "bits-8", &cfg, "bits of unknown meaning", |d| {
        edit(d.join("_FUNC001.DAT"), |b| b[2] |= 0x20);
    });
}

#[test]
fn an_unknown_sonar_mode_is_refused() {
    refused(
        "SONAR_Short.raw",
        "sonar",
        &ReaderConfig::default(),
        "UseSONARMode",
        |d| {
            edit(d.join("_extern.inf"), |b| {
                let text: String = b.iter().map(|&c| char::from(c)).collect();
                let out = text.replace("UseSONARMode\t\t\t\t\tTRUE", "UseSONARMode\t\t\t\t\t1");
                assert_ne!(out, text);
                *b = out.chars().map(|c| c as u8).collect();
            });
        },
    );
}

/// The spectra do not need the values damaged here: the copy reads, with exactly these warnings.
fn read_with_warning(fixture: &str, tag: &str, want: &[&str], damage: impl FnOnce(&Path)) {
    let Some(dir) = copy(fixture, tag) else {
        return;
    };
    damage(&dir);
    let (result, warnings) =
        rawbridge_msdata::warning::collect(|| read_all(&dir, &ReaderConfig::default()));
    std::fs::remove_dir_all(&dir).unwrap();
    result.unwrap_or_else(|e| panic!("{tag}: {e}"));
    assert_eq!(warnings.len(), want.len(), "{tag}: {warnings:?}");
    for (w, part) in warnings.iter().zip(want) {
        assert!(w.contains(part), "{tag}: {warnings:?}");
    }
}

/// Rewrites every scan's value of a statistics field.
fn set_stat(dir: &Path, function: u32, name: &str, value: impl Fn(usize) -> f32) {
    edit(dir.join(format!("_FUNC{function:03}.STS")), |b| {
        let at = sts_field(b, name);
        let header = u16::from_le_bytes([b[0], b[1]]) as usize;
        let record = u16::from_le_bytes([b[4], b[5]]) as usize;
        let offset = u16::from_le_bytes([b[at + 4], b[at + 5]]) as usize;
        for (scan, r) in b[header..].chunks_exact_mut(record).enumerate() {
            r[offset..offset + 4].copy_from_slice(&value(scan).to_le_bytes());
        }
    });
}

/// Points and quadrupole bounds of every spectrum.
fn sonar_spectra(dir: &Path, config: &ReaderConfig) -> Vec<(Vec<f64>, Vec<f64>, usize)> {
    let msd = ReaderWaters
        .read(dir.to_str().unwrap(), &[], 0, config)
        .unwrap();
    let list = msd.run.spectrum_list_ptr.as_ref().unwrap();
    (0..list.size())
        .map(|i| {
            let s = list.spectrum(i, true).unwrap();
            let data = |a: Option<_>| -> Vec<f64> {
                a.map_or_else(
                    Vec::new,
                    |a: rawbridge_msdata::model::BinaryDataArrayPtr| a.data.clone(),
                )
            };
            let bounds = s.scan_list.scans[0].user_params.len()
                + s.binary_data_array_ptrs.len().saturating_sub(2);
            (
                data(s.get_mz_array()),
                data(s.get_intensity_array()),
                bounds,
            )
        })
        .collect()
}

/// msconvert 3.0.26121 reads the same spectra without `_sonar.inf`, with bounds from memory it
/// never set (0 or 1.17549e-38); they are left out here.
#[test]
fn unknown_quadrupole_ranges_are_left_out() {
    for combine in [false, true] {
        let cfg = ReaderConfig {
            combine_ion_mobility_spectra: combine,
            ..Default::default()
        };
        let Some(dir) = copy("SONAR_Short.raw", &format!("no-sonar-{combine}")) else {
            return;
        };
        let with = sonar_spectra(&dir, &cfg);
        std::fs::remove_file(dir.join("_sonar.inf")).unwrap();
        let (without, warnings) = rawbridge_msdata::warning::collect(|| sonar_spectra(&dir, &cfg));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(with.len(), without.len());
        for (a, b) in with.iter().zip(&without) {
            assert_eq!((&a.0, &a.1), (&b.0, &b.1));
            assert_eq!((a.2, b.2), (2, 0));
        }
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("_sonar.inf"), "{warnings:?}");
    }
}

#[test]
fn unknown_drift_times_are_left_out() {
    const HDMSE: &str = "HDMSe_Short_noLM.raw";
    read_with_warning(
        HDMSE,
        "no-pusher",
        &["function 1: a scan has no Pusher"],
        |d| {
            set_stat(d, 1, "Pusher Frequency", |_| 0.0);
        },
    );
}

#[test]
fn a_function_without_scans_or_points_is_read_past() {
    const NFDM: &str = "091204_NFDM_008.raw";
    read_with_warning(NFDM, "no-scans", &["function 2 has no scans"], |d| {
        edit(d.join("_FUNC002.IDX"), Vec::clear);
        edit(d.join("_FUNC002.DAT"), Vec::clear);
    });
    read_with_warning(NFDM, "no-points", &[], |d| {
        edit(d.join("_FUNC002.DAT"), Vec::clear);
        edit(d.join("_FUNC002.IDX"), |b| {
            for r in b.as_chunks_mut::<22>().0 {
                r[0..6].copy_from_slice(&[0; 6]);
                r[6] &= 0xC0;
            }
        });
    });
}

#[test]
fn a_reference_function_without_calibration_is_left_out() {
    read_with_warning(
        MSE,
        "ref-cal",
        &["function 3 (lock mass reference, 1 scans)"],
        |d| {
            edit(d.join("_HEADER.TXT"), |b| {
                let text: String = b.iter().map(|&c| char::from(c)).collect();
                let out = text.replace("$$ Cal Function 3:", "$$ Cal Function 9:");
                assert_ne!(out, text);
                *b = out.chars().map(|c| c as u8).collect();
            });
        },
    );
}

#[test]
fn a_path_with_other_than_ascii_characters_is_read() {
    let Some(dir) = copy(MSE, "ascii") else {
        return;
    };
    let accented = dir.with_file_name(format!("rb-waters-Größe-{}.raw", std::process::id()));
    std::fs::rename(&dir, &accented).unwrap();
    let result = read_all(&accented, &ReaderConfig::default());
    std::fs::remove_dir_all(&accented).unwrap();
    result.unwrap();
}
