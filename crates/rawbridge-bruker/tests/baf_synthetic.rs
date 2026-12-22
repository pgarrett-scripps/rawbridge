//! The synthetic BAF fixture (`oracle/make_baf_fixtures.py`): metadata, the packed profile, the
//! centroids, precursor fields, m/z from the recalibration and from the acquisition
//! calibration, the record walk when the trailer index is gone, and refusals of damaged copies.
#![cfg(feature = "baf")]

use std::path::{Path, PathBuf};

use rawbridge_bruker::baf::BrukerBafReader;
use rawbridge_bruker::baf::SpectrumView;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/baf/baf-synthetic.d")
}

/// The generator's calibration: delay 3000 ns, time base 0.5 ns, t0 2000 ns, Q from the
/// reference 0.01, the residual 1e-3 + 1e-6 m inside [50, 1500].
#[allow(clippy::many_single_char_names)]
fn mz(index: f64, k: f64, q: f64) -> f64 {
    let t = 3000.0 + 0.5 * index;
    let k1 = 1e6 / k.sqrt();
    let x = (-k1 + (k1 * k1 - 4.0 * q * (2000.0 - t)).sqrt()) / (2.0 * q);
    let m = x * x;
    let c = 1e-3 + 1e-6 * m.clamp(50.0, 1500.0);
    let d = if m < 50.0 {
        50.0 - m
    } else if m > 1500.0 {
        m - 1500.0
    } else {
        0.0
    };
    m - c * (-d * d).exp()
}

/// Drift factor of the generator's settings (reference 30/28 °C, gradients 4 and 2 ppm/°C).
fn drift(t1: f64, t2: f64) -> f64 {
    1.0 - 1e-6 * (4.0 * (t1 - 30.0) + 2.0 * (t2 - 28.0))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

#[test]
fn metadata() {
    let ds = BrukerBafReader.open(&fixture()).unwrap();
    let info = ds.info().unwrap();
    assert_eq!(info.format_version.as_deref(), Some("OPENREADOUT-SYNTH"));
    let run = &info.spectra[0];
    assert_eq!(run.scan_count, 2);
    assert_eq!(run.ms_levels, [1, 2]);
    assert_eq!(run.rt_range_s, Some([1.5, 2.25]));
    let i = run.instrument.as_ref().unwrap();
    assert_eq!(i.model.as_deref(), Some("synthetic TOF"));
    assert_eq!(i.software_version.as_deref(), Some("1.2.3"));
    let e = &run.extra;
    assert_eq!(e["acquired_utc"], "2026-10-12T09:15:30.250Z");
    assert_eq!(e["utc_offset_minutes"], 120);
    assert_eq!(e["sample_name"], "Synthetic sample");
    assert_eq!(e["method"], "synthetic.m");
    assert_eq!(e["mz_calibration_source"], "Calibrator.ami");
    assert_eq!(e["profile_coding"], "packed");
    assert_eq!(e["centroid_element_code"], 3);
    assert_eq!(e["index_source"], "trailer index");
}

#[test]
fn spectra_and_recalibrated_mz() {
    let mut ds = BrukerBafReader.open(&fixture()).unwrap();
    let (k_ami, q_ref) = (1.00002e8, 0.01);
    // Spectrum 1: the packed profile, m/z of the recalibration at its temperatures.
    let f1 = drift(30.5, 28.0);
    let p = ds.read_spectrum_view(0, 0, SpectrumView::Primary).unwrap();
    assert!(!p.centroided);
    let want: Vec<f32> = [
        0, 0, 0, 0, 5, 30, 120, 260, 120, 30, 5, 0, 0, 0, 0, 0, 3000, 70000, 2000, 0,
    ]
    .iter()
    .chain([0i32; 20].iter())
    .map(|&v| v as f32)
    .collect();
    assert_eq!(p.intensity, want);
    for (i, &m) in p.mz.iter().enumerate() {
        assert!(
            close(m, mz(i as f64, k_ami * f1, q_ref / f1)),
            "profile point {i}: {m}"
        );
    }
    let c = ds.read_spectrum_view(0, 0, SpectrumView::Centroid).unwrap();
    assert!(c.centroided);
    assert_eq!(c.intensity, [150.0, 260.0, 70000.0]);
    for (&m, idx) in c.mz.iter().zip([7.0, 17.0, 23.5]) {
        assert!(close(m, mz(idx, k_ami * f1, q_ref / f1)));
    }
    assert_eq!(c.total_ion_current, Some(70410.0));
    assert_eq!(c.scan_window_mz, Some([50.0, 1500.0]));
    // Spectrum 2: MS/MS with its precursor fields.
    let f2 = drift(31.0, 28.5);
    let s = ds.read_spectrum(0, 1).unwrap();
    assert_eq!((s.scan_number, s.ms_level, s.rt_s), (2, 2, Some(2.25)));
    assert_eq!(s.precursor_mz, Some(300.25));
    assert_eq!(s.isolation_window_mz, Some([298.75, 301.75]));
    assert_eq!(s.precursor_charge, Some(2));
    assert_eq!(s.activation.as_deref(), Some("CID"));
    assert_eq!(s.collision_energy, Some(20.0));
    assert_eq!(s.native_id.as_deref(), Some("scan=2"));
    assert!(close(s.mz[0], mz(11.25, k_ami * f2, q_ref / f2)));
}

/// A copy of the fixture without `Calibrator.ami` and with `analysis.baf` replaced by `baf`.
fn copy(tag: &str, baf: &[u8], ami: bool) -> PathBuf {
    let d = std::env::temp_dir().join(format!("baf-{tag}-{}.d", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("analysis.baf"), baf).unwrap();
    if ami {
        std::fs::copy(fixture().join("Calibrator.ami"), d.join("Calibrator.ami")).unwrap();
    }
    d
}

#[test]
fn acquisition_calibration_and_record_walk() {
    let baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    // Without Calibrator.ami: the reference K and Q at the spectrum's temperatures.
    let d = copy("acq", &baf, false);
    let mut ds = BrukerBafReader.open(&d).unwrap();
    let info = ds.info().unwrap();
    assert_eq!(
        info.spectra[0].extra["mz_calibration_source"],
        "acquisition"
    );
    let f1 = drift(30.5, 28.0);
    let c = ds.read_spectrum_view(0, 0, SpectrumView::Centroid).unwrap();
    assert!(close(c.mz[0], mz(7.0, 1.0e8 * f1, 0.01 / f1)));
    // Without a pointer to the trailer index the records are walked.
    let mut no_trailer = baf.clone();
    no_trailer[28..36].copy_from_slice(&0u64.to_le_bytes());
    let d = copy("walk", &no_trailer, true);
    let ds = BrukerBafReader.open(&d).unwrap();
    let info = ds.info().unwrap();
    assert_eq!(info.spectra[0].scan_count, 2);
    assert_eq!(info.spectra[0].extra["index_source"], "record walk");
}

#[test]
fn damaged_copies_are_refused() {
    let baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    for (tag, cut) in [
        ("head", 20usize),
        ("mid", baf.len() / 2),
        ("tail", baf.len() - 30),
    ] {
        let d = copy(tag, &baf[..cut], true);
        let res = BrukerBafReader.open(&d).and_then(|mut ds| {
            for k in 0..2 {
                ds.read_spectrum(0, k)?;
            }
            Ok(())
        });
        match res {
            Err(e) => assert!(matches!(e.exit_code(), 4 | 6), "{tag}: {e}"),
            // A cut trailer leaves the spectra readable through the record walk.
            Ok(()) => assert_eq!(tag, "tail"),
        }
    }
    // An unknown calibration kind: the spectrum's m/z are refused (exit 6), the run opens.
    let mut odd = baf.clone();
    let tag = 0xBFA0_0006u32.to_le_bytes();
    let at = odd
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == tag)
        .map(|(i, _)| i)
        .nth(1)
        .unwrap();
    odd[at + 8..at + 10].copy_from_slice(&7u16.to_le_bytes());
    let d = copy("kind", &odd, false);
    let mut ds = BrukerBafReader.open(&d).unwrap();
    assert_eq!(ds.read_spectrum(0, 0).unwrap_err().exit_code(), 6);
}

/// Offsets of `pat` in `b`.
fn all(b: &[u8], pat: &[u8]) -> Vec<usize> {
    (0..b.len().saturating_sub(pat.len() - 1))
        .filter(|&i| &b[i..i + pat.len()] == pat)
        .collect()
}

/// Exit code of opening `d` and reading spectrum `k`: 0 when it reads.
fn read_code(d: &Path, k: u64) -> i32 {
    BrukerBafReader
        .open(d)
        .and_then(|mut ds| ds.read_spectrum(0, k))
        .map_or_else(|e| e.exit_code(), |_| 0)
}

/// The temperature compensation switch decides K: a file without it, or with a value other than
/// 0 and 1, is refused rather than read as "off".
#[test]
fn unknown_compensation_switch_is_refused() {
    let baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let mut unnamed = baf.clone();
    for at in all(&baf, b"TOF_SwitchTempCompensation") {
        unnamed[at] = b'X';
    }
    let mut odd = baf.clone();
    let at = all(&baf, &[22, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(at.len(), 1);
    odd[at[0] + 2] = 7;
    for (tag, b) in [("switch-missing", &unnamed), ("switch-odd", &odd)] {
        for ami in [true, false] {
            assert_eq!(read_code(&copy(tag, b, ami), 0), 6, "{tag} {ami}");
        }
    }
    // Off is a known value: K and Q are the reference's.
    let mut off = baf.clone();
    off[at[0] + 2] = 0;
    assert_eq!(read_code(&copy("switch-off", &off, false), 0), 0);
}

/// The drift reference and the recalibration are chosen for the first spectrum: a spectrum with
/// other time constants (the other polarity of a switching run) must not get them.
#[test]
fn spectrum_with_other_time_constants_is_refused() {
    let mut baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let cal = all(&baf, &0xBFA0_0006u32.to_le_bytes())[2];
    baf[cal + 28..cal + 36].copy_from_slice(&2010.0f64.to_le_bytes());
    for ami in [true, false] {
        let d = copy("t0", &baf, ami);
        assert_eq!(read_code(&d, 0), 0);
        assert_eq!(read_code(&d, 1), 6, "ami {ami}");
    }
}

/// Without a header reference of the spectra's t0 the recalibration cannot be brought to a
/// spectrum's temperatures, unless its K is the first spectrum's (micrOTOF-Q II MTBLS2): the
/// spectra's own K, which hold the drift, then apply.
#[test]
fn recalibration_without_temperatures_is_refused() {
    let baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let d = copy("ami-temps", &baf, true);
    let p = d.join("Calibrator.ami");
    let mut ami = std::fs::read(&p).unwrap();
    let at = all(&ami, &[0xA0, 0xCF]);
    ami[at[0]] = 0;
    std::fs::write(&p, &ami).unwrap();
    assert_eq!(read_code(&d, 0), 6);
    assert_eq!(read_code(&d, 1), 6);
    // K of the two spectra (their calibrations are the second and third in the file).
    let cals = all(&baf, &0xBFA0_0006u32.to_le_bytes());
    let k = |n: usize| {
        let at = cals[n] + 36;
        f64::from_le_bytes(baf[at..at + 8].try_into().unwrap())
    };
    let (k1, k2) = (k(1), k(2));
    assert!(k1 > 0.0 && k2 > 0.0 && !close(k1, k2));
    // The marker cleared above follows 136 bytes of its payload; K is at byte 28.
    let start = at[0] - 136;
    assert_eq!(ami[start..start + 2], 3u16.to_le_bytes());
    ami[start + 28..start + 36].copy_from_slice(&k1.to_le_bytes());
    std::fs::write(&p, &ami).unwrap();
    let mut ds = BrukerBafReader.open(&d).unwrap();
    let c = ds.read_spectrum_view(0, 0, SpectrumView::Centroid).unwrap();
    assert!(close(c.mz[0], mz(7.0, k1, 0.01)));
    let s = ds.read_spectrum(0, 1).unwrap();
    assert!(close(s.mz[0], mz(11.25, k2, 0.01 * k1 / k2)));
}

/// A Calibrator.ami that is there but not read is not the same as none.
#[test]
fn unread_recalibration_is_refused() {
    let baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let d = copy("ami-big", &baf, true);
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(d.join("Calibrator.ami"))
        .unwrap();
    f.set_len((64 << 20) + 1).unwrap();
    assert_eq!(read_code(&d, 0), 6);
}

/// A precursor list too short for its count is damage, not an MS1 spectrum.
#[test]
fn short_precursor_list_is_refused() {
    let mut baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let at = all(&baf, &0xBFA0_0005u32.to_le_bytes());
    // The pointer record holds the same number; the list is the one with a count of 1.
    let at = at
        .into_iter()
        .find(|&i| baf[i + 4..i + 12] == [16, 0, 0, 0, 1, 0, 0, 0])
        .unwrap();
    baf[at + 8] = 0;
    assert!(BrukerBafReader.open(&copy("pre", &baf, true)).is_err());
}

/// A centroid block whose position array has offset 0: the intensities are not positions.
#[test]
fn absent_position_array_is_refused() {
    let mut baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let at = all(&baf, &0xBFA0_1002u32.to_le_bytes())[1];
    // Record start, 52-byte header, line count, then the array offsets. The width array is as
    // long as the intensities, so without the positions the block still parses.
    let offs = at - 4 + 52 + 4;
    baf[offs..offs + 4].fill(0);
    assert_eq!(read_code(&copy("pos", &baf, true), 1), 4);
}
