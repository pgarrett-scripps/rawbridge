//! The synthetic BAF fixture (`oracle/make_baf_fixtures.py`): metadata, the packed profile, the
//! centroids, precursor fields, m/z from the recalibration and from the acquisition
//! calibration, the record walk when the trailer index is gone, and refusals of damaged copies.
#![cfg(feature = "baf")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rawbridge_bruker::baf::BafDataset;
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
    let ds = BafDataset::open(fixture()).unwrap();
    let info = ds.info();
    let runs = ds.runs();
    let run = &runs[0];
    assert_eq!(run.extra["writer"], "OPENREADOUT-SYNTH");
    assert_eq!(ds.len(), 2);
    assert!(ds.warnings().is_empty());
    assert_eq!(run.scan_count, 2);
    assert_eq!(run.ms_levels, [1, 2]);
    assert_eq!(run.rt_range_s, Some([1.5, 2.25]));
    assert_eq!(info.instrument_model.as_deref(), Some("synthetic TOF"));
    assert_eq!(info.start_time.as_deref(), Some("2026-10-12T09:15:30.250Z"));
    assert_eq!(info.software[0].version.as_deref(), Some("1.2.3"));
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
    let ds = BafDataset::open(fixture()).unwrap();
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

/// A copy of the fixture, with `Calibrator.ami` if `ami`, and with `analysis.baf` replaced by `baf`.
/// Every copy has a folder of its own: tests that run at the same time may use the same `tag`.
fn copy(tag: &str, baf: &[u8], ami: bool) -> PathBuf {
    static COPIES: AtomicU32 = AtomicU32::new(0);
    let n = COPIES.fetch_add(1, Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("baf-{tag}-{}-{n}.d", std::process::id()));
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
    // Without Calibrator.ami: the stored K (at the spectrum's temperatures) and Q.
    let d = copy("acq", &baf, false);
    let ds = BafDataset::open(&d).unwrap();
    let runs = ds.runs();
    assert_eq!(runs[0].extra["mz_calibration_source"], "acquisition");
    let f1 = drift(30.5, 28.0);
    let c = ds.read_spectrum_view(0, 0, SpectrumView::Centroid).unwrap();
    assert!(close(c.mz[0], mz(7.0, 1.0e8 * f1, 0.01)));
    // Without a pointer to the trailer index the records are walked.
    let mut no_trailer = baf.clone();
    no_trailer[28..36].copy_from_slice(&0u64.to_le_bytes());
    let d = copy("walk", &no_trailer, true);
    let ds = BafDataset::open(&d).unwrap();
    let runs = ds.runs();
    assert_eq!(runs[0].scan_count, 2);
    assert!(ds.warnings()[0].contains("trailer index"));
    assert_eq!(runs[0].extra["index_source"], "record walk");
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
        let res = BafDataset::open(&d).and_then(|ds| {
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
    let ds = BafDataset::open(&d).unwrap();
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
    BafDataset::open(d)
        .and_then(|ds| ds.read_spectrum(0, k))
        .map_or_else(|e| e.exit_code(), |_| 0)
}

/// The temperature compensation switch decides K of a recalibration: a file without it, or with a
/// value other than 0 and 1, is refused rather than read as "off". The stored K of an acquisition
/// without one does not need it.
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
        assert_eq!(read_code(&copy(tag, b, true), 0), 6, "{tag}");
        assert_eq!(read_code(&copy(tag, b, false), 0), 0, "{tag}");
    }
    // Off is a known value: K and Q are the recalibration's.
    let mut off = baf.clone();
    off[at[0] + 2] = 0;
    assert_eq!(read_code(&copy("switch-off", &off, true), 0), 0);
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

/// The segments of a run can start their spectra at other delays (maXis MSV000095122: 24064 ns in
/// segment 1, 34848 ns after it). The m/z have the spectrum's own delay and, with a
/// `Calibrator.ami`, its other constants. Another time base stays refused, and another delay does
/// when the spectrum has the other polarity.
#[test]
fn spectrum_with_another_delay_has_its_own_samples() {
    let mut baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let cal = all(&baf, &0xBFA0_0006u32.to_le_bytes())[2];
    let unchanged = baf.clone();
    baf[cal + 12..cal + 20].copy_from_slice(&3500.0f64.to_le_bytes());
    // 500 ns are 1000 samples of 0.5 ns.
    let index = 11.25 + 1000.0;
    let f = drift(31.0, 28.5);
    for (ami, k, q) in [(true, 1.00002e8 * f, 0.01 / f), (false, 1.0e8 * f, 0.01)] {
        let ds = BafDataset::open(copy("delay", &baf, ami)).unwrap();
        let s = ds.read_spectrum(0, 1).unwrap();
        assert!(close(s.mz[0], mz(index, k, q)), "ami {ami}: {}", s.mz[0]);
        assert_eq!(ds.read_spectrum(0, 0).unwrap().mz.len(), 40);
    }
    // Negative: the scan-type bytes are 8 after the retention time (2250 ms) of the record.
    let rt = all(&baf[..cal], &2250u32.to_le_bytes()).pop().unwrap();
    assert_eq!(baf[rt + 8..rt + 12], [0, 2, 2, 0]);
    baf[rt + 8] = 1;
    assert_eq!(read_code(&copy("delay-negative", &baf, false), 1), 6);
    let mut timebase = unchanged;
    timebase[cal + 20..cal + 28].copy_from_slice(&0.25f64.to_le_bytes());
    for ami in [true, false] {
        assert_eq!(read_code(&copy("timebase", &timebase, ami), 1), 6);
    }
}

/// `Calibrator.ami` of the fixture with its bytes edited, on the unchanged acquisition.
fn edited_ami(tag: &str, edit: impl FnOnce(&mut Vec<u8>)) -> PathBuf {
    let d = copy(
        tag,
        &std::fs::read(fixture().join("analysis.baf")).unwrap(),
        true,
    );
    let p = d.join("Calibrator.ami");
    let mut ami = std::fs::read(&p).unwrap();
    edit(&mut ami);
    std::fs::write(&p, &ami).unwrap();
    d
}

/// Offset of the calibration payload in the fixture's `Calibrator.ami`.
const PAYLOAD: usize = 0x45;

/// A recalibration that cannot be applied is refused, never replaced by the acquisition's
/// calibration: another polarity, delay or kind, a part of the layout that is not known, a cut.
#[test]
fn unusable_recalibration_is_refused() {
    type Edit = fn(&mut Vec<u8>);
    let edits: [(&str, Edit); 7] = [
        ("polarity", |a| a[0x2D] = 1),
        ("polarity-2", |a| a[0x2D] = 2),
        ("delay", |a| {
            a[PAYLOAD + 4..PAYLOAD + 12].copy_from_slice(&3100.0f64.to_le_bytes());
        }),
        ("kind", |a| a[PAYLOAD] = 3),
        ("tag", |a| a[0x15] ^= 1),
        ("size", |a| a[0x44] = 0x7F),
        ("cut", |a| a.truncate(PAYLOAD + 100)),
    ];
    for (tag, edit) in edits {
        assert_eq!(read_code(&edited_ami(tag, edit), 0), 6, "{tag}");
    }
}

/// Without any calibration in `Calibrator.ami` the acquisition's applies.
#[test]
fn empty_calibrator_changes_nothing() {
    let d = edited_ami("empty", |a| a[0x21] = 0);
    let s = BafDataset::open(&d).unwrap().read_spectrum(0, 1).unwrap();
    let f = drift(31.0, 28.5);
    assert!(close(s.mz[0], mz(11.25, 1e8 * f, 0.01)));
}

/// The older form of `Calibrator.ami`, with the calibration in force as text (MTBLS2), is not
/// applied by the vendor library either.
#[test]
fn text_calibrator_changes_nothing() {
    let d = edited_ami("text", |a| {
        a[0x10..0x14].copy_from_slice(&1u32.to_le_bytes());
        a[0x39..0x3D].copy_from_slice(&0x2_0000u32.to_le_bytes());
        a[0x3D..0x41].copy_from_slice(&0xBFAB_271Du32.to_le_bytes());
    });
    let s = BafDataset::open(&d).unwrap().read_spectrum(0, 1).unwrap();
    let f = drift(31.0, 28.5);
    assert!(close(s.mz[0], mz(11.25, 1e8 * f, 0.01)));
}

/// One calibration per spectrum, as a lock-mass calibration writes them: each is used as it is.
#[test]
fn per_spectrum_calibrations_are_used_in_order() {
    let baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    // The spectra's own payloads (the second and third in the file), K changed.
    let cals = all(&baf, &0xBFA0_0006u32.to_le_bytes());
    let payload = |n: usize, k: f64| {
        let len = u32::from_le_bytes(baf[cals[n] - 4..cals[n]].try_into().unwrap()) as usize;
        let mut p = baf[cals[n] + 8..cals[n] - 4 + len].to_vec();
        p[28..36].copy_from_slice(&k.to_le_bytes());
        p
    };
    let list = |entries: &[Option<Vec<u8>>]| {
        let mut b = Vec::new();
        let words = |b: &mut Vec<u8>, w: &[u32]| {
            w.iter().for_each(|w| b.extend(w.to_le_bytes()));
        };
        words(&mut b, &[0xBFA0_0001, entries.len() as u32]);
        for e in entries {
            words(&mut b, &[0xBFA4_1C49, 0x3_0001, u32::from(e.is_some())]);
            if let Some(p) = e {
                words(&mut b, &[0xBFA0_0001, p.len() as u32]);
                b.extend(p);
            }
        }
        b
    };
    let (one, two) = (payload(1, 1.0001e8), payload(2, 1.0002e8));
    let read = |entries: &[Option<Vec<u8>>], k: u64| {
        let d = edited_ami("list", |a| a.extend(list(entries)));
        BafDataset::open(&d)
            .unwrap()
            .read_spectrum_view(0, k, SpectrumView::Centroid)
            .map(|s| s.mz[0])
    };
    let both = [Some(one.clone()), Some(two)];
    assert!(close(read(&both, 0).unwrap(), mz(7.0, 1.0001e8, 0.01)));
    assert!(close(read(&both, 1).unwrap(), mz(11.25, 1.0002e8, 0.01)));
    // No lock mass in any spectrum: the polarity's calibration.
    let f = drift(30.5, 28.0);
    let none = read(&[None, None], 0).unwrap();
    assert!(close(none, mz(7.0, 1.00002e8 * f, 0.01 / f)));
    // Spectra after the last lock mass: its calibration, brought from the temperatures it was made
    // at to theirs (MSV000102129).
    let end = [Some(one.clone()), None];
    let f = drift(31.0, 28.5) / f;
    assert!(close(read(&end, 0).unwrap(), mz(7.0, 1.0001e8, 0.01)));
    assert!(close(
        read(&end, 1).unwrap(),
        mz(11.25, 1.0001e8 * f, 0.01 / f)
    ));
    // Not when the last calibrated spectrum has the other polarity, although Calibrator.ami has
    // an entry for the spectrum's: unverified.
    let other_polarity = |negative: usize| {
        let mut baf = baf.clone();
        let spectra: Vec<usize> = rawbridge_bruker::baf::baf::records::walk(&baf, 0, baf.len())
            .unwrap()
            .iter()
            .filter(|r| r.tag == 0xBFA0_2002)
            .map(|r| r.offset)
            .collect();
        for &at in &spectra[2 - negative..] {
            baf[at + 32] = 1;
        }
        let d = copy("lock-polarity", &baf, true);
        let mut ami = std::fs::read(d.join("Calibrator.ami")).unwrap();
        ami[0x2D] = 1;
        ami.extend(list(&end));
        std::fs::write(d.join("Calibrator.ami"), ami).unwrap();
        read_code(&d, 1)
    };
    assert_eq!(other_polarity(2), 0);
    assert_eq!(other_polarity(1), 6);
    // Another number of spectra, or some before a lock mass without one: unverified.
    assert!(read(&both[..1], 0).is_err());
    assert!(read(&[None, Some(one)], 0).is_err());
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
    assert!(BafDataset::open(copy("pre", &baf, true)).is_err());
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

/// Offset of the record of spectrum `id` (record size, tag, header size, segment, id).
fn spectrum_record(baf: &[u8], id: u32) -> usize {
    all(baf, &0xBFA0_2002u32.to_le_bytes())
        .into_iter()
        .map(|i| i - 4)
        .find(|&i| baf[i + 16..i + 20] == id.to_le_bytes())
        .unwrap()
}

/// Broad-band CID (scan mode 5) fragments every ion of the scan range and names no precursor. It
/// is MS2, as in the vendor library, not MS1.
#[test]
fn broad_band_cid_is_ms2() {
    let mut baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let at = spectrum_record(&baf, 1);
    baf[at + 34] = 5;
    let ds = BafDataset::open(copy("bbcid", &baf, true)).unwrap();
    let s = ds.read_spectrum(0, 0).unwrap();
    assert_eq!((s.ms_level, s.precursor_mz), (2, None));
    assert_eq!(s.scan_window_mz, Some([50.0, 1500.0]));
    assert_eq!(s.isolation_window_mz, s.scan_window_mz);
    assert_eq!(ds.runs()[0].ms_levels, [2]);
}

/// An index entry that leads to no record loses a spectrum or its data: the run is refused.
#[test]
fn index_entry_that_leads_nowhere_is_refused() {
    let baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let trailer = usize::try_from(u64::from_le_bytes(baf[28..36].try_into().unwrap())).unwrap();
    let u32_at = |at: usize| u32::from_le_bytes(baf[at..at + 4].try_into().unwrap()) as usize;
    let entries = trailer + u32_at(trailer + 12)..trailer + u32_at(trailer) - 11;
    let mut tried = 0;
    for p in entries.step_by(12) {
        let tag = u32_at(u32_at(p + 4) + 4);
        if ![0xBFA0_2002, 0xBFA0_1001, 0xBFA0_1002].contains(&tag) {
            continue;
        }
        for offset in [baf.len() as u64 + 100, u64::MAX] {
            let mut lost = baf.clone();
            lost[p + 4..p + 12].copy_from_slice(&offset.to_le_bytes());
            let d = copy("lost", &lost, false);
            let e = BafDataset::open(&d).map(|ds| ds.len());
            let e = e.expect_err("opened").to_string();
            assert!(e.contains("trailer index"), "{tag:#x}: {e}");
            tried += 1;
        }
    }
    assert!(tried >= 8, "{tried}");
}

/// A residual polynomial whose m/z range is not a number is damage, in the acquisition's
/// calibration and in `Calibrator.ami`: an error, not a panic.
#[test]
fn residual_range_that_is_not_a_number_is_refused() {
    let nan = f64::NAN.to_le_bytes();
    let baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    for (tag, bounds) in [("both", 0..2), ("low", 0..1), ("high", 1..2)] {
        // the payload follows the calibration record's 12-byte head; its bounds are at 56 + 16
        let at = spectrum_record(&baf, 1);
        let at = at + all(&baf[at..], &0xBFA0_0006u32.to_le_bytes())[0] - 4 + 12;
        assert_eq!(baf[at..at + 4], [3, 0, 1, 0]);
        let mut odd = baf.clone();
        for k in bounds.clone() {
            odd[at + 72 + 8 * k..at + 80 + 8 * k].copy_from_slice(&nan);
        }
        assert_eq!(read_code(&copy("range", &odd, false), 0), 6, "{tag}");
        // `Calibrator.ami` has its block at 68
        let d = edited_ami("range-ami", |a| {
            for k in bounds {
                a[PAYLOAD + 84 + 8 * k..PAYLOAD + 92 + 8 * k].copy_from_slice(&nan);
            }
        });
        assert_eq!(read_code(&d, 0), 6, "{tag}, Calibrator.ami");
    }
}

/// An isolation width the file does not record is left out, not taken as 2.
#[test]
fn unknown_isolation_width_is_left_out() {
    let mut baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let at = spectrum_record(&baf, 2);
    let width = at + all(&baf[at..], &3.0f64.to_le_bytes())[0];
    baf[width..width + 8].fill(0);
    let ds = BafDataset::open(copy("width", &baf, true)).unwrap();
    let s = ds.read_spectrum(0, 1).unwrap();
    assert_eq!(s.precursor_mz, Some(300.25));
    assert_eq!(s.isolation_window_mz, None);
}

/// Constants that give no m/z for a sample are an error, not NaN among the m/z.
#[test]
fn mz_that_is_not_a_number_is_refused() {
    let mut baf = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let at = spectrum_record(&baf, 1);
    let payload = at + all(&baf[at..], &0xBFA0_0006u32.to_le_bytes())[0] - 4 + 12;
    baf[payload + 36..payload + 44].copy_from_slice(&(-1e3f64).to_le_bytes());
    let ds = BafDataset::open(copy("nan", &baf, false)).unwrap();
    for view in [SpectrumView::Primary, SpectrumView::Centroid] {
        let e = ds.read_spectrum_view(0, 0, view).map(|s| s.mz[0]);
        let e = e.expect_err("read").to_string();
        assert!(e.contains("m/z"), "{e}");
    }
}

#[test]
fn a_scan_number_that_is_not_there_is_not_found() {
    let ds = BafDataset::open(fixture()).unwrap();
    assert_eq!(ds.find_spectrum(0, 2).unwrap(), Some(1));
    assert_eq!(ds.find_spectrum(0, 3).unwrap(), None);
    assert_eq!(ds.find_spectrum(0, u64::MAX).unwrap(), None);
    assert_eq!(ds.find_spectrum(1, 2).unwrap(), None);
}

/// One open run serves several threads.
#[test]
fn threads_share_one_dataset() {
    let ds = BafDataset::open(fixture()).unwrap();
    let alone: Vec<_> = (0..2).map(|k| ds.read_spectrum(0, k).unwrap().mz).collect();
    std::thread::scope(|s| {
        for k in 0..2 {
            let (ds, alone) = (&ds, &alone);
            s.spawn(move || assert_eq!(ds.read_spectrum(0, k).unwrap().mz, alone[k as usize]));
        }
    });
}

/// Offset of the statistics (first and last sample, minimum, maximum, sum) of spectrum `id` in the
/// summary table.
fn summary_statistics(baf: &[u8], id: u32) -> usize {
    let table = u32::from_le_bytes(baf[20..24].try_into().unwrap()) as usize;
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([baf[at], baf[at + 1]]));
    let mut p = table + u16_at(table + 8);
    while baf[p + 20..p + 24] != id.to_le_bytes() {
        p += u16_at(p);
    }
    p + 28
}

/// A minimum of -1 marks a spectrum whose stored statistics are of no line: all five are -1
/// without data (PXD013039), maximum and sum are 0 beside a profile without lines (MSV000084322).
/// Neither is the TIC or the base peak intensity.
#[test]
fn statistics_of_no_line_are_no_tic() {
    let fixture = std::fs::read(fixture().join("analysis.baf")).unwrap();
    for (tag, statistics) in [("none", [-1f32; 5]), ("lines", [0.0, 39.0, -1.0, 0.0, 0.0])] {
        let mut baf = fixture.clone();
        let at = summary_statistics(&baf, 1);
        for (k, v) in statistics.iter().enumerate() {
            baf[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
        }
        let ds = BafDataset::open(copy(tag, &baf, true)).unwrap();
        let mut headers = Vec::new();
        ds.visit_scan_headers(0, 0, &mut |s| {
            headers.push((s.total_ion_current, s.base_peak_intensity));
            true
        })
        .unwrap();
        assert_eq!(headers[0], (None, None), "{tag}");
        assert_eq!(headers[1], (Some(49.5), Some(42.0)), "{tag}");
        let s = ds.read_spectrum(0, 0).unwrap();
        assert_eq!(
            (s.total_ion_current, s.base_peak_intensity),
            (None, None),
            "{tag}"
        );
    }
    // A sum that is not a number is damage: the table is left out, with a warning.
    let mut baf = fixture;
    let at = summary_statistics(&baf, 1);
    baf[at + 16..at + 20].copy_from_slice(&f32::NAN.to_le_bytes());
    let ds = BafDataset::open(copy("nan-sum", &baf, true)).unwrap();
    assert!(ds.warnings()[0].contains("not finite"));
    let s = ds.read_spectrum(0, 0).unwrap();
    assert_eq!((s.total_ion_current, s.base_peak_intensity), (None, None));
}

/// An intensity that is not a finite number is damage: an error, not a value among the
/// intensities. In the lines and in both float32 profile codings.
#[test]
fn intensity_that_is_not_a_number_is_refused() {
    let fixture = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let block = |tag: u32| all(&fixture, &tag.to_le_bytes())[0] - 4;
    let u32_at = |at: usize| u32::from_le_bytes(fixture[at..at + 4].try_into().unwrap()) as usize;
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut baf = fixture.clone();
        let at = all(&baf, &70000f32.to_le_bytes());
        let lines = block(0xBFA0_1002);
        let at = at.into_iter().find(|&i| i > lines + 52).unwrap();
        baf[at..at + 4].copy_from_slice(&bad.to_le_bytes());
        let ds = BafDataset::open(copy("line-nan", &baf, true)).unwrap();
        assert!(ds.read_spectrum_view(0, 0, SpectrumView::Primary).is_ok());
        let e = ds.read_spectrum_view(0, 0, SpectrumView::Centroid);
        let e = e.map(|s| s.intensity).expect_err("read");
        assert!(e.to_string().contains("intensity"), "{e}");

        // The packed profile's bytes hold a float32 profile instead.
        let profile = block(0xBFA0_1001);
        let len = u32_at(profile);
        let n = (len - 44) / 4;
        let hdr = len - 4 * n;
        for value in [1.0, bad] {
            let mut baf = fixture.clone();
            baf[profile + 8..profile + 12].copy_from_slice(&(hdr as u32).to_le_bytes());
            baf[profile + 20..profile + 24].copy_from_slice(&[9, 4, 0xFF, 0]);
            baf[profile + 24..profile + 28].copy_from_slice(&(n as u32).to_le_bytes());
            for k in 0..n {
                let v = if k == 5 { value } else { 1.0 };
                let at = profile + hdr + 4 * k;
                baf[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            let ds = BafDataset::open(copy("profile-nan", &baf, true)).unwrap();
            let s = ds.read_spectrum(0, 0);
            if value == 1.0 {
                assert_eq!(s.unwrap().intensity, vec![1.0; n]);
            } else {
                let e = s.map(|s| s.intensity).expect_err("read");
                assert!(e.to_string().contains("intensity"), "{e}");
            }
        }
    }
}

/// A collision energy that is not a number is unknown; a precursor m/z that is none is damage.
#[test]
fn precursor_values_that_are_not_numbers_are_not_returned() {
    let fixture = std::fs::read(fixture().join("analysis.baf")).unwrap();
    let at = spectrum_record(&fixture, 2);
    let end = at + 300;
    let find = |pat: &[u8]| at + all(&fixture[at..end], pat)[0];
    let nan = f64::NAN.to_le_bytes();
    let read = |tag: &str, baf: &[u8]| {
        let ds = BafDataset::open(copy(tag, baf, true)).unwrap();
        ds.read_spectrum(0, 1).unwrap()
    };

    let mut baf = fixture.clone();
    let energy = find(&20f64.to_le_bytes());
    baf[energy..energy + 8].copy_from_slice(&nan);
    let s = read("energy-nan", &baf);
    assert_eq!((s.collision_energy, s.precursor_mz), (None, Some(300.25)));

    let mut baf = fixture.clone();
    let mz = find(&300.25f32.to_le_bytes());
    baf[mz..mz + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(read_code(&copy("precursor-nan", &baf, true), 1), 4);
}
