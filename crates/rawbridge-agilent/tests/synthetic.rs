//! A tiny synthetic MassHunter directory built byte by byte from the layouts in
//! `docs/formats/agilent-masshunter.md`: two Q-TOF scans (centroid flight times calibrated
//! through `DefaultMassCal.xml`, one MS/MS scan) and one pump signal.

use std::path::{Path, PathBuf};

use rawbridge_agilent::core::{FormatReader, Registry, SpectrumView};
use rawbridge_agilent::{AgilentMsReader, FORMAT_ID};

const XSD: &str = r#"<?xml version="1.0"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
<xs:complexType name="ScanRecordType"><xs:sequence>
<xs:element name="ScanID" type="xs:int"/><xs:element name="ScanTime" type="xs:double"/>
<xs:element name="MSLevel" type="xs:int"/><xs:element name="TIC" type="xs:double"/>
<xs:element name="CalibrationID" type="xs:int"/><xs:element name="IonPolarity" type="xs:int"/>
<xs:element name="CollisionEnergy" type="xs:double"/><xs:element name="MzOfInterest" type="xs:double"/>
<!-- <xs:element name="Commented" type="xs:double"/> -->
<xs:element name="SpectrumParamValues" type="SpectrumParamsType" maxOccurs="unbounded"/>
</xs:sequence></xs:complexType>
<xs:complexType name="SpectrumParamsType"><xs:sequence>
<xs:element name="SpectrumFormatID" type="xs:int"/><xs:element name="SpectrumOffset" type="xs:long"/>
<xs:element name="ByteCount" type="xs:int"/><xs:element name="PointCount" type="xs:int"/>
<xs:element name="MinX" type="xs:double"/><xs:element name="MaxX" type="xs:double"/>
</xs:sequence></xs:complexType>
</xs:schema>"#;

const CAL: &str = r#"<DefaultMassCalibration><DefaultCalibrations>
<DefaultCalibration DefaultCalibrationID="1">
<Step Number="1"><CalibrationFormula>Traditional</CalibrationFormula><ValueUseFlags>0</ValueUseFlags>
<Values><Value Number="1">0.0005</Value><Value Number="2">1000</Value></Values></Step>
<Step Number="2"><CalibrationFormula>Polynomial</CalibrationFormula><ValueUseFlags>2</ValueUseFlags>
<Values><Value Number="1">20000</Value><Value Number="2">40000</Value><Value Number="3">1e-6</Value></Values></Step>
</DefaultCalibration></DefaultCalibrations></DefaultMassCalibration>"#;

fn header(tag: u16) -> Vec<u8> {
    let mut b = vec![0u8; 0x44];
    b[..2].copy_from_slice(&tag.to_le_bytes());
    b
}

fn mz(t: f64) -> f64 {
    let r = 0.0005 * (t - 1000.0);
    r * r - 1e-6 * t.clamp(20000.0, 40000.0)
}

fn build(root: &Path) -> PathBuf {
    let d = root.join("synthetic.d");
    let acq = d.join("AcqData");
    std::fs::create_dir_all(&acq).unwrap();
    // peaks: n f64 flight times, then n f32 abundances
    let mut peak = header(0x0103);
    let scans: [(&[f64], &[f32]); 2] = [
        (&[21000.0, 30000.0, 41000.0], &[10.0, 20.0, 5.0]),
        (&[25000.0], &[7.0]),
    ];
    let mut blocks = Vec::new();
    for (x, y) in scans {
        let off = peak.len() as i64;
        for v in x {
            peak.extend_from_slice(&v.to_le_bytes());
        }
        for v in y {
            peak.extend_from_slice(&v.to_le_bytes());
        }
        blocks.push((
            off,
            (x.len() * 12) as i32,
            x.len() as i32,
            mz(x[0]),
            mz(*x.last().unwrap()),
        ));
    }
    std::fs::write(acq.join("MSPeak.bin"), &peak).unwrap();
    let mut scan = header(0x0101);
    scan.resize(0x5C, 0);
    for (at, v) in [(0x44usize, 1i32), (0x48, 6), (0x4C, 1), (0x58, 0x5C)] {
        scan[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (k, (off, bytes, n, lo, hi)) in blocks.iter().enumerate() {
        scan.extend_from_slice(&(100 + k as i32).to_le_bytes()); // ScanID
        scan.extend_from_slice(&(0.5 * (k + 1) as f64).to_le_bytes()); // ScanTime (min)
        scan.extend_from_slice(&(1 + k as i32).to_le_bytes()); // MSLevel
        scan.extend_from_slice(&35.0f64.to_le_bytes()); // TIC
        scan.extend_from_slice(&1i32.to_le_bytes()); // CalibrationID
        scan.extend_from_slice(&0i32.to_le_bytes()); // IonPolarity: positive
        scan.extend_from_slice(&(20.0 * k as f64).to_le_bytes()); // CollisionEnergy
        scan.extend_from_slice(&(if k == 1 { 150.5f64 } else { 0.0 }).to_le_bytes());
        scan.extend_from_slice(&2i32.to_le_bytes()); // centroid block
        scan.extend_from_slice(&off.to_le_bytes());
        scan.extend_from_slice(&bytes.to_le_bytes());
        scan.extend_from_slice(&n.to_le_bytes());
        scan.extend_from_slice(&lo.to_le_bytes());
        scan.extend_from_slice(&hi.to_le_bytes());
    }
    std::fs::write(acq.join("MSScan.bin"), &scan).unwrap();
    std::fs::write(acq.join("MSScan.xsd"), XSD).unwrap();
    std::fs::write(acq.join("DefaultMassCal.xml"), CAL).unwrap();
    std::fs::write(
        acq.join("Devices.xml"),
        "<Devices><Device DeviceID=\"1\"><Name>QTOF</Name><ModelNumber>G0000X</ModelNumber><SerialNumber>SN1</SerialNumber></Device><Device DeviceID=\"3\"><Name>BinPump</Name></Device></Devices>",
    )
    .unwrap();
    std::fs::write(acq.join("Contents.xml"), "<Contents><AcquiredTime>2020-01-02T03:04:05Z</AcquiredTime><AcqSoftwareVersion>test 1.0</AcqSoftwareVersion></Contents>").unwrap();
    // one pump signal: descriptor + data block (start 0 min, step 0.01 min, 3 values)
    let mut cd = header(0x0200);
    for v in [1i32, 3, 1] {
        cd.extend_from_slice(&v.to_le_bytes());
    }
    cd.extend_from_slice(&[1, b'A', 9]);
    cd.extend_from_slice(b" Pressure");
    cd.extend_from_slice(&2i32.to_le_bytes());
    cd.extend_from_slice(&0x44i64.to_le_bytes());
    cd.extend_from_slice(&3i32.to_le_bytes());
    cd.extend_from_slice(&[0u8; 40]);
    cd.extend_from_slice(&[3, b'b', b'a', b'r']);
    cd.extend_from_slice(&1.0f64.to_le_bytes());
    cd.extend_from_slice(&[0u8; 8]);
    std::fs::write(acq.join("BinPump1.cd"), &cd).unwrap();
    let mut cg = header(0x0201);
    for v in [0.0f64, 0.01, 100.0, 101.0, 102.0] {
        cg.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(acq.join("BinPump1.cg"), &cg).unwrap();
    d
}

fn scratch(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("openreadout-agilent-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn reads_scans_spectra_and_signals() {
    let root = scratch("read");
    let d = build(&root);
    let reg = Registry::new().with(Box::new(AgilentMsReader));
    let (det, mut ds) = reg.open(&d).unwrap();
    assert_eq!(det.format_id, FORMAT_ID);
    let info = ds.info().unwrap();
    let run = &info.spectra[0];
    assert_eq!(run.scan_count, 2);
    assert_eq!(run.ms_levels, [1, 2]);
    assert_eq!(
        run.instrument.as_ref().unwrap().model.as_deref(),
        Some("G0000X")
    );
    assert_eq!(run.extra["instrument_serial"], "SN1");
    let sp = ds.read_spectrum_view(0, 0, SpectrumView::Centroid).unwrap();
    assert_eq!(sp.scan_number, 100);
    assert_eq!(sp.polarity, "positive");
    assert!(sp.centroided);
    assert_eq!(sp.mz.len(), 3);
    for (got, t) in sp.mz.iter().zip([21000.0, 30000.0, 41000.0]) {
        assert!((got - mz(t)).abs() < 1e-12, "{got} vs {}", mz(t));
    }
    let ms2 = ds.read_spectrum(0, 1).unwrap();
    assert_eq!(ms2.ms_level, 2);
    assert_eq!(ms2.precursor_mz, Some(150.5));
    assert_eq!(ms2.collision_energy, Some(20.0));
    assert!((ms2.rt_s.unwrap() - 60.0).abs() < 1e-9);
    // TIC, BPC, then the pump signal
    assert_eq!(info.traces.len(), 3);
    let tr = ds.read_trace(2, 0, 0, 10).unwrap();
    assert_eq!(tr.channels[1], [100.0, 101.0, 102.0]);
    assert!((tr.channels[0][2] - 1.2).abs() < 1e-9);
    assert!(ds.check().unwrap().ok);
    // a file inside AcqData opens the same directory
    assert!(
        AgilentMsReader
            .sniff(&[], &d.join("AcqData").join("MSScan.bin"))
            .is_some()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn truncated_index_and_data_are_reported() {
    let root = scratch("trunc");
    let d = build(&root);
    let scan = d.join("AcqData").join("MSScan.bin");
    let len = std::fs::metadata(&scan).unwrap().len();
    let f = std::fs::OpenOptions::new().write(true).open(&scan).unwrap();
    f.set_len(len - 10).unwrap();
    let peak = d.join("AcqData").join("MSPeak.bin");
    let f = std::fs::OpenOptions::new().write(true).open(&peak).unwrap();
    f.set_len(0x44 + 20).unwrap();
    let mut ds = AgilentMsReader.open(&d).unwrap();
    assert_eq!(ds.info().unwrap().spectra[0].scan_count, 1);
    let rep = ds.check().unwrap();
    assert!(!rep.ok);
    assert!(rep.findings.iter().any(|f| f.code == "truncated"));
    assert!(ds.read_spectrum(0, 0).is_err());
    let _ = std::fs::remove_dir_all(root);
}

/// The device id word of a `.cd` header is not the `DeviceID` of `Devices.xml`: in the
/// ProteoWizard corpus `DAD1.cd` holds 4 where the DAD is device 3, and one `TCC1.cd` holds 1,
/// the mass spectrometer's id. The file stem (module name and ordinal) names the device.
#[test]
fn signal_device_follows_the_file_stem_not_the_header_word() {
    for (word, case) in [(4i32, "absent"), (1, "other")] {
        let root = scratch(&format!("signal-device-{case}"));
        let d = build(&root);
        let cd_path = d.join("AcqData").join("BinPump1.cd");
        let mut cd = std::fs::read(&cd_path).unwrap();
        // header (0x44 bytes), then a word, then the device id word
        cd[0x48..0x4C].copy_from_slice(&word.to_le_bytes());
        std::fs::write(&cd_path, &cd).unwrap();
        let ds = AgilentMsReader.open(&d).unwrap();
        let info = ds.info().unwrap();
        let extra = &info.traces[2].extra;
        assert_eq!(extra["device_file"], "BinPump1.cd");
        assert_eq!(
            extra.get("device").and_then(|v| v.as_str()),
            Some("BinPump"),
            "header word {word}"
        );
        assert_eq!(extra["device_id"], 3, "header word {word}");
        let _ = std::fs::remove_dir_all(root);
    }
}

/// Open a synthetic directory after `edit` changed its `AcqData`, and read both spectra: `None`
/// for one that is refused (or for both when the directory does not open).
fn read_edited(name: &str, edit: impl Fn(&Path)) -> [Option<Vec<f64>>; 2] {
    let root = scratch(name);
    let d = build(&root);
    edit(&d.join("AcqData"));
    let out = match AgilentMsReader.open(&d) {
        Ok(mut ds) => [0, 1].map(|i| ds.read_spectrum(0, i).ok().map(|s| s.mz)),
        Err(_) => [None, None],
    };
    let _ = std::fs::remove_dir_all(root);
    out
}

fn rewrite(p: &Path, from: &str, to: &str) {
    let t = std::fs::read_to_string(p).unwrap();
    assert!(t.contains(from), "{from}");
    std::fs::write(p, t.replace(from, to)).unwrap();
}

/// A default calibration that cannot be read as the verified one (Traditional, then a polynomial
/// whose coefficients match its use flags) refuses the spectra; it used to drop or zero the
/// polynomial, or to return flight times as m/z.
#[test]
fn unreadable_default_calibration_is_refused() {
    assert!(read_edited("cal-ok", |_| {}).iter().all(Option::is_some));
    for (k, (from, to)) in [
        ("<ValueUseFlags>2<", "<ValueUseFlags>x<"),
        ("<ValueUseFlags>2<", "<ValueUseFlags>6<"),
        (">1e-6<", ">1,5e-6<"),
        (">0.0005<", ">0,0005<"),
        (">Polynomial<", ">Reflectron<"),
        ("DefaultCalibrationID=\"1\"", "DefaultCalibrationID=\"9\""),
    ]
    .into_iter()
    .enumerate()
    {
        let got = read_edited(&format!("cal-{k}"), |a| {
            rewrite(&a.join("DefaultMassCal.xml"), from, to);
        });
        assert_eq!(got, [None, None], "{from} -> {to}");
    }
    let got = read_edited("cal-none", |a| {
        std::fs::remove_file(a.join("DefaultMassCal.xml")).unwrap();
    });
    assert_eq!(got, [None, None], "no DefaultMassCal.xml");
}

/// A scan that names its own calibration record (`MassCalOffset` other than 0) is refused when
/// `MSMassCal.bin` does not hold it; it used to get the default calibration. 0 is the default.
#[test]
fn unreadable_scan_calibration_is_refused() {
    let edit = |a: &Path| {
        // the collision energy's bytes as an offset: 0 in scan 0, past any file in scan 1
        rewrite(
            &a.join("MSScan.xsd"),
            r#"name="CollisionEnergy" type="xs:double""#,
            r#"name="MassCalOffset" type="xs:long""#,
        );
    };
    let [first, second] = read_edited("masscal", edit);
    assert!(first.is_some());
    assert_eq!(second, None, "no MSMassCal.bin");
    let [first, second] = read_edited("masscal-short", |a| {
        edit(a);
        std::fs::write(a.join("MSMassCal.bin"), header(0x0104)).unwrap();
    });
    assert!(first.is_some());
    assert_eq!(second, None, "offset past MSMassCal.bin");
}

/// A calibration saved after the acquisition (`MSUserCal.bin` with its index) replaces the
/// acquired one, scan by scan; offset 0 is the default calibration. msconvert gives the same m/z
/// (docs/differences/reader-agilent.md, "User calibrations").
#[test]
fn user_calibration_replaces_the_acquired_one() {
    // `offsets`: per scan; one record, the default calibration with twice the m/z
    let write = |a: &Path, scans: &[(i32, i64)]| {
        let mut index = header(0x0111);
        index.resize(68, 0);
        index.extend(1i32.to_le_bytes());
        index.extend((scans.len() as i32).to_le_bytes());
        for (scan, offset) in scans {
            index.extend(scan.to_le_bytes());
            index.extend(0f64.to_le_bytes());
            index.extend(offset.to_le_bytes());
        }
        std::fs::write(a.join("MSUserCalIndex.bin"), index).unwrap();
        let mut cal = header(0x0112);
        cal.resize(68, 0);
        cal.extend(1i32.to_le_bytes());
        cal.extend(5i32.to_le_bytes());
        for v in [0.0005 * 2f64.sqrt(), 1000.0, 20000.0, 40000.0, 2e-6] {
            cal.extend(v.to_le_bytes());
        }
        std::fs::write(a.join("MSUserCal.bin"), cal).unwrap();
    };
    let ids: Vec<i32> = {
        let root = scratch("usercal-ids");
        let ds = rawbridge_agilent::AgilentDataset::open(&build(&root)).unwrap();
        let ids = ds.records().iter().map(|r| r.scan_id as i32).collect();
        let _ = std::fs::remove_dir_all(root);
        ids
    };
    let acquired = read_edited("usercal-none", |_| {});
    let both = read_edited("usercal-both", |a| write(a, &[(ids[0], 72), (ids[1], 72)]));
    for (old, new) in acquired.iter().zip(&both) {
        let (old, new) = (old.as_ref().unwrap(), new.as_ref().unwrap());
        assert!(!old.is_empty() && old.len() == new.len());
        for (o, n) in old.iter().zip(new) {
            assert!((n / o - 2.0).abs() < 1e-12, "{o} -> {n}");
        }
    }
    let one = read_edited("usercal-one", |a| write(a, &[(ids[0], 72), (ids[1], 0)]));
    assert_eq!(one, [both[0].clone(), acquired[1].clone()]);
    // MHDAC ignores either file without the other
    for f in ["MSUserCalIndex.bin", "MSUserCal.bin"] {
        let got = read_edited("usercal-half", |a| {
            write(a, &[(ids[0], 72), (ids[1], 72)]);
            std::fs::remove_file(a.join(f)).unwrap();
        });
        assert_eq!(got, acquired, "without {f}");
    }
    // a scan that is not listed, listed twice, or whose record is not in the file
    for scans in [
        &[(ids[0], 72)][..],
        &[(ids[0], 72), (ids[0], 72), (ids[1], 72)],
        &[(ids[0], 72), (ids[1], 4000)],
        &[(ids[0], 72), (ids[1], -1)],
    ] {
        let got = read_edited("usercal-bad", |a| write(a, scans));
        assert_eq!(got, [None, None], "{scans:?}");
    }
    let got = read_edited("usercal-count", |a| {
        write(a, &[(ids[0], 72), (ids[1], 72)]);
        let p = a.join("MSUserCalIndex.bin");
        let mut b = std::fs::read(&p).unwrap();
        b[72..76].copy_from_slice(&i32::MAX.to_le_bytes());
        std::fs::write(p, b).unwrap();
    });
    assert_eq!(got, [None, None], "scan count past the end of the index");
}

/// Stored x equal to MinX in a file with a flight-time calibration does not say which of the two
/// it is: refused, not returned as m/z.
#[test]
fn flight_times_equal_to_min_x_are_refused() {
    let [first, second] = read_edited("minx", |a| {
        let p = a.join("MSScan.bin");
        let mut b = std::fs::read(&p).unwrap();
        let end = 0x5C + (b.len() - 0x5C) / 2;
        b[end - 16..end - 8].copy_from_slice(&21000.0f64.to_le_bytes());
        std::fs::write(&p, b).unwrap();
    });
    assert_eq!(first, None);
    assert!(second.is_some());
}

/// An 8-byte point list whose abundances match MaxY neither as i32 nor as f32 is refused; it used
/// to be read as i32.
#[test]
fn eight_byte_points_that_do_not_match_max_y_are_refused() {
    let [_, second] = read_edited("maxy", |a| {
        rewrite(&a.join("MSScan.xsd"), r#"name="MaxX""#, r#"name="MaxY""#);
        let p = a.join("MSScan.bin");
        let mut b = std::fs::read(&p).unwrap();
        let at = b.len() - 24; // ByteCount of scan 1 (one point)
        b[at..at + 4].copy_from_slice(&8i32.to_le_bytes());
        std::fs::write(&p, b).unwrap();
    });
    assert_eq!(second, None);
}

/// The record layout differs between writers of one header version, so it is not guessed.
#[test]
fn a_missing_scan_schema_is_refused() {
    let got = read_edited("noxsd", |a| {
        std::fs::remove_file(a.join("MSScan.xsd")).unwrap();
    });
    assert_eq!(got, [None, None]);
    let root = scratch("noxsd-open");
    let d = build(&root);
    std::fs::remove_file(d.join("AcqData").join("MSScan.xsd")).unwrap();
    assert!(AgilentMsReader.open(&d).is_err());
    let _ = std::fs::remove_dir_all(root);
}

/// A layout-5 time-of-flight record: profile block plus a centroid block of one point, whose 12
/// bytes are also the length of a one-bin quadrupole profile (scan 14213 of PXD073416).
#[test]
fn one_point_centroid_block_beside_a_profile_is_a_centroid() {
    let root = scratch("one-point");
    let acq = build(&root).join("AcqData");
    let mut peak = header(0x0103);
    let off = peak.len() as i64;
    peak.extend_from_slice(&25000.0f64.to_le_bytes());
    peak.extend_from_slice(&7.0f32.to_le_bytes());
    std::fs::write(acq.join("MSPeak.bin"), &peak).unwrap();
    // never decoded for the centroid view; 30 bytes for 4 points is no quadrupole point list (8 each)
    let mut profile = header(0x0102);
    profile.extend_from_slice(&[0u8; 32]);
    std::fs::write(acq.join("MSProfile.bin"), &profile).unwrap();
    let mut scan = header(0x0101);
    scan.resize(0x5C, 0);
    for (at, v) in [(0x44usize, 1i32), (0x48, 5), (0x4C, 2), (0x58, 0x5C)] {
        scan[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    scan.extend_from_slice(&100i32.to_le_bytes()); // ScanID
    scan.extend_from_slice(&0.5f64.to_le_bytes()); // ScanTime (min)
    scan.extend_from_slice(&1i32.to_le_bytes()); // MSLevel
    scan.extend_from_slice(&35.0f64.to_le_bytes()); // TIC
    scan.extend_from_slice(&1i32.to_le_bytes()); // CalibrationID
    scan.extend_from_slice(&0i32.to_le_bytes()); // IonPolarity
    scan.extend_from_slice(&0.0f64.to_le_bytes()); // CollisionEnergy
    scan.extend_from_slice(&0.0f64.to_le_bytes()); // MzOfInterest
    for (format, bytes, points) in [(1i32, 30i32, 4i32), (2, 12, 1)] {
        scan.extend_from_slice(&format.to_le_bytes());
        scan.extend_from_slice(&off.to_le_bytes());
        scan.extend_from_slice(&bytes.to_le_bytes());
        scan.extend_from_slice(&points.to_le_bytes());
        scan.extend_from_slice(&mz(25000.0).to_le_bytes());
        scan.extend_from_slice(&mz(25000.0).to_le_bytes());
    }
    std::fs::write(acq.join("MSScan.bin"), &scan).unwrap();
    let reg = Registry::new().with(Box::new(AgilentMsReader));
    let (_, mut ds) = reg.open(acq.parent().unwrap()).unwrap();
    let sp = ds.read_spectrum_view(0, 0, SpectrumView::Centroid).unwrap();
    assert!(sp.centroided);
    assert_eq!(sp.intensity, [7.0]);
    assert!((sp.mz[0] - mz(25000.0)).abs() < 1e-9, "{:?}", sp.mz);
    let _ = std::fs::remove_dir_all(root);
}
