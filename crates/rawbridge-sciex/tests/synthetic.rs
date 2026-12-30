//! Synthetic `.wiff` compound files (written by the minimal version-3 compound-file writer in
//! `common`) with `.wiff.scan` companions: a scheduled-MRM acquisition and a TOF data-dependent
//! one; spectra, scheduling, calibration, precursors, traces, truncation and `.wiff2`.

use std::path::Path;
use std::sync::Arc;

use rawbridge_core::source::{Fs, Input, MemFs, MemSource};
use rawbridge_core::{AcquisitionType, Software};
use rawbridge_sciex::SciexDataset;

mod common;
use common::{
    compound_file, experiment_header, f32s, index, mass_ranges, preamble, sample_streams, scan_file,
};

/// Three transitions (two share Q1 500.5), windows [1000, 3000], [1000, 2000], [2000, 3000] ms;
/// cycles at 1000, 2000, 3000 ms; the cycle at 2000 ms is all zero (a switch cycle).
/// The first `window_count` windows are stored.
fn write_mrm(dir: &Path, window_count: usize) -> std::path::PathBuf {
    let base = "MethodSubtree/Method1/DeviceMethod0/Period0/Experiment0";
    let ranges = [
        (500.5f32, 184.0f32, 0.03f32, "A", 30.0f32),
        (500.5, 250.25, 0.03, "A2", 35.0),
        (600.25, 300.5, 0.04, "B", 30.0),
    ];
    // rows: 3 zeros (first half) then the three transitions
    let c1 = f32s(&[-3.01, 10.0, 20.0, -1.01]);
    let c2 = f32s(&[-6.01]);
    let c3 = f32s(&[-3.01, 5.0, -1.01, 7.0]);
    let (scan, spans) = scan_file(&[c1, c2, c3]);
    let idx = index(&[
        (spans[0].0, spans[0].1, 1000.0, 30.0, 0.0, 0.0),
        (spans[1].0, spans[1].1, 2000.0, 0.0, 0.0, 0.0),
        (spans[2].0, spans[2].1, 3000.0, 12.0, 0.0, 0.0),
    ]);
    let mut windows = preamble();
    let stored = [(1000u32, 3000u32), (1000, 2000), (2000, 3000)];
    for (a, e) in &stored[..window_count] {
        windows.extend_from_slice(&a.to_le_bytes());
        windows.extend_from_slice(&e.to_le_bytes());
    }
    let mut streams = sample_streams();
    let hdr = format!("{base}/ExperimentHeader");
    let mr = format!("{base}/MassRangeEx/MassRangeEx");
    let owned = [
        (hdr, experiment_header(4, 0, 3)),
        (mr, mass_ranges(&ranges)),
    ];
    for (p, b) in &owned {
        streams.push((p.as_str(), b.clone()));
    }
    streams.push(("SampleSubtree/Sample1/Idx", idx));
    streams.push((
        "SampleSubtree/Sample1/SampleDAM/sMRMPro_adw1/sMRMPro_adw_Times",
        windows,
    ));
    let wiff = dir.join("mrm.wiff");
    std::fs::write(&wiff, compound_file(&streams)).unwrap();
    std::fs::write(dir.join("mrm.wiff.scan"), scan).unwrap();
    wiff
}

#[test]
fn scheduled_mrm() {
    let tmp = tempfile::tempdir().unwrap();
    let wiff = write_mrm(tmp.path(), 3);
    // opened through the companion: the .wiff beside it is read
    let mut ds = SciexDataset::open(tmp.path().join("mrm.wiff.scan")).unwrap();
    assert_eq!(ds.len(), 4);
    let runs = ds.runs();
    let run = &runs[0];
    // cycle 1 (1000 ms): Q1 500.5 (A, A2); B starts later. Cycle 2 (2000 ms, all zero: a
    // switch cycle): A only — A2's window ends and B's starts exactly there, so both are left
    // out. Cycle 3 (3000 ms): A (its window ends there, but the cycle has data) and B.
    assert_eq!(run.scan_count, 4);
    let info = ds.info();
    assert_eq!(info.instrument_model.as_deref(), Some("QTRAP 6500+"));
    assert_eq!(info.start_time.as_deref(), Some("2021-09-23T16:03:25.000"));
    assert_eq!(
        info.software,
        [Software::new("Analyst", Some("1.7.2".into()))]
    );
    assert_eq!(info.acquisition, AcquisitionType::Srm);
    assert_eq!(run.extra["sample_name"], "Blank");
    assert!(!run.extra.contains_key("sample_id"));
    // the stored u32 is the computer's local clock; the synthetic compound file has no storage
    // creation times to give its UTC offset, so the clock is returned without a zone
    assert_eq!(run.extra["acquired_at"], "2021-09-23T16:03:25.000");
    let s0 = ds.read_spectrum(0, 0).unwrap();
    assert_eq!(s0.precursor_mz, Some(500.5));
    assert_eq!(s0.mz, vec![184.0, 250.25]);
    assert_eq!(s0.intensity, vec![10.0, 20.0]);
    assert_eq!(s0.collision_energy, None); // two energies
    assert_eq!(s0.ms_level, 2);
    let s1 = ds.read_spectrum(0, 1).unwrap();
    assert_eq!(s1.rt_s, Some(2.0));
    assert_eq!(
        (s1.mz.clone(), s1.intensity.clone()),
        (vec![184.0], vec![0.0])
    );
    assert_eq!(s1.collision_energy, Some(30.0));
    let s2 = ds.read_spectrum(0, 2).unwrap();
    assert_eq!(
        (s2.mz.clone(), s2.intensity.clone()),
        (vec![184.0], vec![5.0])
    );
    let s3 = ds.read_spectrum(0, 3).unwrap();
    assert_eq!(s3.precursor_mz, Some(600.25));
    assert_eq!(
        (s3.mz.clone(), s3.intensity.clone()),
        (vec![300.5], vec![7.0])
    );
    assert!(
        s3.native_id
            .unwrap()
            .starts_with("sample=1 period=1 cycle=3 experiment=1")
    );
    assert_eq!(ds.find_spectrum(0, 4).unwrap(), Some(3));
    // TIC and BPC traces: one point per cycle
    let t = ds.read_trace(0, 0, 0, 10).unwrap();
    assert_eq!(t.channels[1], vec![30.0, 0.0, 12.0]);
    let b = ds.read_trace(1, 0, 0, 10).unwrap();
    assert_eq!(b.channels[1], vec![20.0, 0.0, 7.0]);
    // a cut-off .wiff.scan: the last spectrum does not decode
    let scan = std::fs::read(tmp.path().join("mrm.wiff.scan")).unwrap();
    std::fs::write(tmp.path().join("mrm.wiff.scan"), &scan[..scan.len() - 4]).unwrap();
    let mut ds = SciexDataset::open(&wiff).unwrap();
    assert!(ds.read_spectrum(0, 3).is_err());
}

#[test]
fn tof_data_dependent() {
    let tmp = tempfile::tempdir().unwrap();
    let base = "MethodSubtree/Method1/DeviceMethod0/Period0";
    // MS1: bins 1000 (count 5) and 1001 (count 300); MS2: bin 900 (count 7)
    let mut ms1 = vec![0xFF, 0xFF, 0xFF, 0xFF];
    ms1.extend_from_slice(&1000u32.to_le_bytes());
    ms1.extend_from_slice(&[0x05, 0x7D, 0x2C, 0x01]);
    let mut ms2 = vec![0xFF, 0xFF, 0xFF, 0xFF];
    ms2.extend_from_slice(&900u32.to_le_bytes());
    ms2.push(0x07);
    let (scan, spans) = scan_file(&[ms1, ms2]);
    let idx = index(&[
        (spans[0].0, spans[0].1, 250.0, 305.0, 300.0, 1001.0),
        (spans[1].0, spans[1].1, 300.0, 7.0, 7.0, 900.0),
        (0, 0, 250.0, 0.0, 1.0, 0.0),
    ]);
    let mut cal = preamble();
    for v in [0.5f64, 1.0] {
        cal.extend_from_slice(&v.to_le_bytes());
    }
    cal.extend_from_slice(&0u32.to_le_bytes());
    cal.extend_from_slice(&3u32.to_le_bytes());
    for _ in 0..3 {
        cal.extend_from_slice(&0.5f64.to_le_bytes());
        cal.extend_from_slice(&2.0f64.to_le_bytes());
        cal.extend_from_slice(&0u32.to_le_bytes());
    }
    let mut tdc = preamble();
    tdc.extend_from_slice(&0.025f64.to_le_bytes());
    let mut dde = preamble();
    // one cycle, two product-ion experiments: slot 0 filled, slot 1 empty
    dde.extend_from_slice(&456.75f64.to_le_bytes());
    dde.extend_from_slice(&0f64.to_le_bytes());
    dde.extend_from_slice(&135f64.to_le_bytes());
    dde.extend_from_slice(&0f64.to_le_bytes());
    dde.extend_from_slice(&[0u8; 32]);
    let mut streams = sample_streams();
    // one TDC bin per stored step
    let mut header_ex = vec![0u8; 0x40];
    header_ex[0x38] = 1;
    let header_ex_paths: Vec<String> = (0..3)
        .map(|i| format!("{base}/Experiment{i}/ExperimentHeaderEx"))
        .collect();
    let owned: Vec<(String, Vec<u8>)> = vec![
        (
            format!("{base}/Experiment0/ExperimentHeader"),
            experiment_header(8, 1, 0),
        ),
        (
            format!("{base}/Experiment1/ExperimentHeader"),
            experiment_header(9, 1, 1),
        ),
        (
            format!("{base}/Experiment1/MassRangeEx/MassRangeEx"),
            mass_ranges(&[(15.0, 15.0, 0.0, "", 30.0)]),
        ),
        (
            format!("{base}/Experiment2/ExperimentHeader"),
            experiment_header(9, 1, 1),
        ),
    ];
    for (p, b) in &owned {
        streams.push((p.as_str(), b.clone()));
    }
    streams.push(("SampleSubtree/Sample1/Idx", idx));
    streams.push(("SampleSubtree/Sample1/TOFCalibrationData", cal));
    streams.push(("SampleSubtree/Sample1/TDCInfo", tdc));
    streams.push(("SampleSubtree/Sample1/DDERealTimeData", dde));
    // Without a known step the m/z would be wrong, so the scan is refused.
    let stepless = tmp.path().join("stepless.wiff");
    std::fs::write(&stepless, compound_file(&streams)).unwrap();
    std::fs::write(tmp.path().join("stepless.wiff.scan"), &scan).unwrap();
    let e = SciexDataset::open(&stepless)
        .unwrap()
        .read_spectrum(0, 0)
        .unwrap_err();
    assert!(e.to_string().contains("bin step"), "{e}");
    for p in &header_ex_paths {
        streams.push((p.as_str(), header_ex.clone()));
    }
    // Nor is the head's default calibration used for a scan without its own: every scan with
    // data has one in every file seen, so its absence means the stream is not understood.
    let mut uncalibrated = streams.clone();
    for (path, b) in &mut uncalibrated {
        if path.ends_with("/TOFCalibrationData") {
            b.truncate(0x38);
        }
    }
    let nocal = tmp.path().join("nocal.wiff");
    std::fs::write(&nocal, compound_file(&uncalibrated)).unwrap();
    std::fs::write(tmp.path().join("nocal.wiff.scan"), &scan).unwrap();
    let e = SciexDataset::open(&nocal)
        .unwrap()
        .read_spectrum(0, 0)
        .unwrap_err();
    assert!(e.to_string().contains("calibration"), "{e}");
    let wiff = tmp.path().join("tof.wiff");
    std::fs::write(&wiff, compound_file(&streams)).unwrap();
    std::fs::write(tmp.path().join("tof.wiff.scan"), scan).unwrap();
    let mut ds = SciexDataset::open(&wiff).unwrap();
    let runs = ds.runs();
    assert_eq!(runs[0].scan_count, 2);
    assert_eq!(runs[0].ms_levels, vec![1, 2]);
    let s = ds.read_spectrum(0, 0).unwrap();
    assert_eq!(s.polarity, "negative");
    assert!(!s.centroided);
    let mz = |bin: f64| (0.5 * (0.025 * bin - 2.0)).powi(2);
    // bins 999 (empty neighbour), 1000, 1001, 1002 (empty neighbour)
    assert_eq!(s.mz, vec![mz(999.0), mz(1000.0), mz(1001.0), mz(1002.0)]);
    assert_eq!(s.intensity, vec![0.0, 5.0, 300.0, 0.0]);
    assert_eq!(s.total_ion_current, Some(305.0));
    assert_eq!(s.base_peak_mz, Some(mz(1001.0)));
    assert_eq!(
        s.native_id.as_deref(),
        Some("sample=1 period=1 cycle=1 experiment=1")
    );
    let p = ds.read_spectrum(0, 1).unwrap();
    assert_eq!(p.ms_level, 2);
    assert_eq!(p.precursor_mz, Some(456.75));
    assert_eq!(p.collision_energy, Some(30.0));
    assert_eq!(
        p.native_id.as_deref(),
        Some("sample=1 period=1 cycle=1 experiment=2")
    );

    // Without the .wiff.scan the scan headers still come from the .wiff; peaks are refused.
    std::fs::remove_file(tmp.path().join("tof.wiff.scan")).unwrap();
    let mut ds = SciexDataset::open(&wiff).unwrap();
    let runs = ds.runs();
    assert_eq!(runs[0].scan_count, 2);
    assert_eq!(runs[0].ms_levels, vec![1, 2]);
    assert_eq!(ds.read_spectrum(0, 1).unwrap_err().exit_code(), 6);
}

#[test]
fn wiff2_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("run.wiff2");
    std::fs::write(&p, b"not read").unwrap();
    let Err(e) = SciexDataset::open(&p) else {
        panic!(".wiff2 opened")
    };
    assert_eq!(e.exit_code(), 6);
}

/// The files directly under `dir`, held in memory under the same paths.
fn mirror(dir: &Path) -> Fs {
    let mut fs = MemFs::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            let b = std::fs::read(&p).unwrap();
            fs.insert(&p, Arc::new(MemSource::new(p.display().to_string(), b)));
        }
    }
    Fs::new(Arc::new(fs))
}

/// Everything a reader answers about a data set.
fn answers(ds: &mut SciexDataset) -> serde_json::Value {
    let runs = ds.runs();
    let spectra: Vec<serde_json::Value> = runs
        .iter()
        .flat_map(|r| (0..r.scan_count).map(move |i| (r.index, i)))
        .map(|(run, i)| serde_json::to_value(ds.read_spectrum(run, i).unwrap()).unwrap())
        .collect();
    serde_json::json!({
        "info": ds.info(),
        "warnings": ds.warnings(),
        "runs": runs,
        "spectra": spectra,
    })
}

#[test]
fn reads_the_same_from_memory() {
    let tmp = tempfile::tempdir().unwrap();
    let wiff = write_mrm(tmp.path(), 3);
    let scan = tmp.path().join("mrm.wiff.scan");
    let head = std::fs::read(&wiff).unwrap();
    let fs = mirror(tmp.path());
    let want = answers(&mut SciexDataset::open(&wiff).unwrap());
    // nothing left on disk: the in-memory copies are all there is
    tmp.close().unwrap();
    let input = Input::new(&wiff, fs.clone());
    let mut ds = SciexDataset::open_input(&input).unwrap();
    assert_eq!(answers(&mut ds), want);
    // through the companion, the .wiff beside it is found in the same namespace
    let mut ds = SciexDataset::open_input(&Input::new(&scan, fs)).unwrap();
    assert_eq!(answers(&mut ds), want);
    // a .wiff2 buffer is refused like a .wiff2 file
    let err = SciexDataset::open_input(&Input::from_bytes("x.wiff2", head))
        .map(|_| ())
        .unwrap_err();
    assert_eq!(err.exit_code(), 6, "{err}");
}

#[test]
fn a_scan_companion_finds_its_wiff_whatever_the_case() {
    use std::path::Path;
    use std::sync::Arc;

    use rawbridge_core::source::{Fs, MemFs, MemSource};

    let mut mem = MemFs::new();
    mem.insert(
        Path::new("run/X_AQ.wiff"),
        Arc::new(MemSource::new("X_AQ.wiff", vec![0u8; 8])),
    );
    mem.insert(
        Path::new("run/X_aq.wiff.scan"),
        Arc::new(MemSource::new("X_aq.wiff.scan", vec![0u8; 8])),
    );
    let fs = Fs::new(Arc::new(mem));
    assert_eq!(
        rawbridge_sciex::wiff_path(&fs, Path::new("run/X_aq.wiff.scan")),
        Path::new("run/X_AQ.wiff")
    );
    assert_eq!(
        rawbridge_sciex::wiff_path(&fs, Path::new("run/X_AQ.wiff")),
        Path::new("run/X_AQ.wiff")
    );
}

/// Two samples of a TOF method of two experiments. Sample 1 stopped in its third cycle: the record
/// of that cycle is left out, but the block of sample 2 still follows its data.
#[test]
fn a_cut_cycle_does_not_move_the_next_sample() {
    let tmp = tempfile::tempdir().unwrap();
    let base = "MethodSubtree/Method1/DeviceMethod0/Period0";
    let tof = |bin: u32, count: u8| {
        let mut b = vec![0xFF; 4];
        b.extend_from_slice(&bin.to_le_bytes());
        b.push(count);
        b
    };
    let block = |number: u32, scans: &[Vec<u8>]| {
        let mut b = 0x1111_1111u32.to_le_bytes().to_vec();
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&number.to_le_bytes());
        b.extend_from_slice(&[0; 12]);
        let mut records = Vec::new();
        for (i, s) in scans.iter().enumerate() {
            let count = f64::from(s[8]);
            let time = 100.0 * (i + 1) as f64;
            records.push((
                b.len() as u32 - 24,
                s.len() as u32,
                time,
                count,
                count,
                1000.0,
            ));
            b.extend_from_slice(s);
        }
        (b, index(&records))
    };
    let (one, one_idx) = block(1, &[1, 2, 3, 4, 5].map(|n| tof(1000, n)));
    let (two, two_idx) = block(2, &[6, 7].map(|n| tof(1000, n)));
    let mut scan = vec![0u8; 0x2C - 24];
    scan.extend(one);
    scan.extend(two);

    let mut cal = preamble();
    for v in [0.5f64, 1.0] {
        cal.extend_from_slice(&v.to_le_bytes());
    }
    cal.extend_from_slice(&0u32.to_le_bytes());
    cal.extend_from_slice(&5u32.to_le_bytes());
    for _ in 0..5 {
        cal.extend_from_slice(&0.5f64.to_le_bytes());
        cal.extend_from_slice(&2.0f64.to_le_bytes());
        cal.extend_from_slice(&0u32.to_le_bytes());
    }
    let mut tdc = preamble();
    tdc.extend_from_slice(&0.025f64.to_le_bytes());
    let mut header_ex = vec![0u8; 0x40];
    header_ex[0x38] = 1;
    let mut owned = Vec::new();
    for (i, scan_type) in [(0, 8), (1, 9)] {
        let dir = format!("{base}/Experiment{i}");
        owned.push((
            format!("{dir}/ExperimentHeader"),
            experiment_header(scan_type, 0, 0),
        ));
        owned.push((format!("{dir}/ExperimentHeaderEx"), header_ex.clone()));
    }
    for (n, idx) in [(1, one_idx), (2, two_idx)] {
        let dir = format!("SampleSubtree/Sample{n}");
        owned.push((format!("{dir}/Idx"), idx));
        owned.push((format!("{dir}/TOFCalibrationData"), cal.clone()));
        owned.push((format!("{dir}/TDCInfo"), tdc.clone()));
    }
    let mut streams = sample_streams();
    streams.extend(owned.iter().map(|(p, b)| (p.as_str(), b.clone())));
    let wiff = tmp.path().join("two.wiff");
    std::fs::write(&wiff, compound_file(&streams)).unwrap();
    std::fs::write(tmp.path().join("two.wiff.scan"), scan).unwrap();

    let mut ds = SciexDataset::open(&wiff).unwrap();
    let counts: Vec<u64> = ds.runs().iter().map(|r| r.scan_count).collect();
    assert_eq!(counts, [4, 2]);
    let mut most = |run, i| {
        let s = ds.read_spectrum(run, i).unwrap();
        s.intensity.iter().copied().fold(0.0, f32::max)
    };
    assert_eq!([most(0, 0), most(0, 3)], [1.0, 4.0]);
    assert_eq!([most(1, 0), most(1, 1)], [6.0, 7.0]);
}

/// A method of quadrupole or ion trap scans, given as (scan type, fixed m/z), with `cycles` cycles
/// of one point each, and the `more` streams of sample 1.
fn write_grid(
    dir: &Path,
    experiments: &[(u16, f64)],
    cycles: usize,
    more: &[(&str, Vec<u8>)],
) -> std::path::PathBuf {
    // one segment, m/z 100 to 200 in steps of 1, and one point with a count of 5
    let mut body = (-2i32).to_le_bytes().to_vec();
    body.extend_from_slice(&1u32.to_le_bytes());
    for v in [100.0f64, 200.0, 1.0, 1.0] {
        body.extend_from_slice(&v.to_le_bytes());
    }
    body.extend_from_slice(&1u32.to_le_bytes());
    body.push(0x50);
    let (scan, spans) = scan_file(&vec![body; cycles * experiments.len()]);
    let records: Vec<_> = spans
        .iter()
        .enumerate()
        .map(|(i, s)| (s.0, s.1, 100.0 * (i + 1) as f64, 5.0, 0.0, 0.0))
        .collect();
    let mut owned = vec![("SampleSubtree/Sample1/Idx".to_string(), index(&records))];
    for (i, &(scan_type, fixed_mz)) in experiments.iter().enumerate() {
        let mut header = experiment_header(scan_type, 0, 0);
        header[0x2A..0x32].copy_from_slice(&fixed_mz.to_le_bytes());
        owned.push((
            format!("MethodSubtree/Method1/DeviceMethod0/Period0/Experiment{i}/ExperimentHeader"),
            header,
        ));
    }
    let mut streams = sample_streams();
    streams.extend(owned.iter().map(|(p, b)| (p.as_str(), b.clone())));
    streams.extend(more.iter().cloned());
    let wiff = dir.join("grid.wiff");
    std::fs::write(&wiff, compound_file(&streams)).unwrap();
    std::fs::write(dir.join("grid.wiff.scan"), scan).unwrap();
    wiff
}

/// The m/z a precursor ion scan holds fixed is that of a product, and a neutral loss scan's is a
/// loss: neither is a precursor.
#[test]
fn a_fixed_product_or_loss_is_no_precursor() {
    let tmp = tempfile::tempdir().unwrap();
    let wiff = write_grid(tmp.path(), &[(5, 184.0), (7, 141.0)], 1, &[]);
    let mut ds = SciexDataset::open(&wiff).unwrap();
    let precursor_ion = ds.read_spectrum(0, 0).unwrap();
    assert_eq!(precursor_ion.extra["scan_type"], "precursor ion");
    assert_eq!(precursor_ion.precursor_mz, None);
    assert_eq!(precursor_ion.extra["product_mz"], 184.0);
    let neutral_loss = ds.read_spectrum(0, 1).unwrap();
    assert_eq!(neutral_loss.precursor_mz, None);
    assert_eq!(neutral_loss.extra["neutral_loss_mz"], 141.0);
}

/// Three enhanced product ion scans, with the tables of their precursors and charges cut short by
/// the given numbers of bytes: the precursor and charge of each scan, and the warnings.
#[allow(clippy::type_complexity)]
fn dependent_scans(
    precursors_cut: usize,
    charges_cut: usize,
) -> (Vec<(Option<f64>, Option<i32>)>, Vec<String>) {
    let (mut precursors, mut charges) = (preamble(), preamble());
    for cycle in 0..3u32 {
        let mut slot = [0u8; 32];
        slot[..8].copy_from_slice(&(500.0 + f64::from(cycle)).to_le_bytes());
        precursors.extend_from_slice(&slot);
        let mut record = [0u8; 76];
        record[16] = 2;
        record[40] = 1;
        record[44..48].copy_from_slice(&cycle.to_le_bytes());
        charges.extend_from_slice(&record);
    }
    precursors.truncate(precursors.len() - precursors_cut);
    charges.truncate(charges.len() - charges_cut);
    let tmp = tempfile::tempdir().unwrap();
    let wiff = write_grid(
        tmp.path(),
        &[(15, 0.0), (11, 0.0)],
        3,
        &[
            ("SampleSubtree/Sample1/DDERealTimeData", precursors),
            ("SampleSubtree/Sample1/DDERealTimeDataEx", charges),
        ],
    );
    let mut ds = SciexDataset::open(&wiff).unwrap();
    let scans = [1, 3, 5].map(|i| {
        let s = ds.read_spectrum(0, i).unwrap();
        (s.precursor_mz, s.precursor_charge)
    });
    (scans.to_vec(), ds.warnings().to_vec())
}

#[test]
fn a_cut_charge_table_keeps_its_whole_records() {
    let all = [500.0, 501.0, 502.0].map(|mz| (Some(mz), Some(2)));
    assert_eq!(dependent_scans(0, 0), (all.to_vec(), Vec::new()));
    // cut inside the last record, and after the first one
    let (scans, warnings) = dependent_scans(0, 1);
    assert_eq!(scans, [all[0], all[1], (Some(502.0), None)]);
    assert!(
        warnings.len() == 1 && warnings[0].contains("charge of 1 of 3"),
        "{warnings:?}"
    );
    let (scans, warnings) = dependent_scans(0, 2 * 76);
    assert_eq!(scans, [all[0], (Some(501.0), None), (Some(502.0), None)]);
    assert!(
        warnings.len() == 1 && warnings[0].contains("charge of 2 of 3"),
        "{warnings:?}"
    );
}

#[test]
fn a_cut_precursor_table_is_said() {
    let (scans, warnings) = dependent_scans(32, 0);
    assert_eq!(scans[1], (Some(501.0), Some(2)));
    assert_eq!(scans[2].0, None);
    assert!(
        warnings.len() == 1 && warnings[0].contains("precursor m/z of 1 of 3"),
        "{warnings:?}"
    );
}

/// Windows for two of the three transitions of the scheduled MRM method.
#[test]
fn a_cut_window_table_is_said() {
    let tmp = tempfile::tempdir().unwrap();
    let whole = SciexDataset::open(write_mrm(tmp.path(), 3)).unwrap();
    assert!(whole.warnings().is_empty(), "{:?}", whole.warnings());
    let cut = SciexDataset::open(write_mrm(tmp.path(), 2)).unwrap();
    assert!(
        cut.warnings().len() == 1 && cut.warnings()[0].contains("2 windows for 3 transitions"),
        "{:?}",
        cut.warnings()
    );
}

/// Two scheduled MRM experiments of one transition each, recorded at 1000 to 6000 ms in turn: each
/// has its own windows (MTBLS14720 e11.wiff).
#[test]
fn each_experiment_has_its_own_windows() {
    let tmp = tempfile::tempdir().unwrap();
    let rows = [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0].map(|v| f32s(&[-1.01, v]));
    let (scan, spans) = scan_file(&rows);
    let records: Vec<_> = spans
        .iter()
        .zip(1..)
        .map(|(s, i)| (s.0, s.1, 1000.0 * f64::from(i), f64::from(i), 0.0, 0.0))
        .collect();
    let mut owned = vec![("SampleSubtree/Sample1/Idx".to_string(), index(&records))];
    // experiment 1 is scheduled for its last cycle only, experiment 2 for all three
    for (i, q1, start) in [(0, 500.5f32, 5000u32), (1, 600.25, 0)] {
        let dir = format!("MethodSubtree/Method1/DeviceMethod0/Period0/Experiment{i}");
        let ranges = mass_ranges(&[(q1, 184.0, 0.05, "A", 30.0)]);
        let mut windows = preamble();
        windows.extend_from_slice(&start.to_le_bytes());
        windows.extend_from_slice(&9000u32.to_le_bytes());
        owned.push((
            format!("{dir}/ExperimentHeader"),
            experiment_header(4, 0, 1),
        ));
        owned.push((format!("{dir}/MassRangeEx/MassRangeEx"), ranges));
        let number = i + 1;
        owned.push((
            format!("SampleSubtree/Sample1/SampleDAM/sMRMPro_adw{number}/sMRMPro_adw_Times"),
            windows,
        ));
    }
    let mut streams = sample_streams();
    streams.extend(owned.iter().map(|(p, b)| (p.as_str(), b.clone())));
    let wiff = tmp.path().join("two.wiff");
    std::fs::write(&wiff, compound_file(&streams)).unwrap();
    std::fs::write(tmp.path().join("two.wiff.scan"), scan).unwrap();
    let mut ds = SciexDataset::open(&wiff).unwrap();
    let got: Vec<_> = (0..ds.len() as u64)
        .map(|i| {
            let s = ds.read_spectrum(0, i).unwrap();
            (s.precursor_mz.unwrap(), s.intensity)
        })
        .collect();
    let second = |v: f32| (600.25, vec![v]);
    assert_eq!(
        got,
        [second(2.0), second(4.0), (500.5, vec![5.0]), second(6.0)]
    );
    assert!(ds.warnings().is_empty(), "{:?}", ds.warnings());
}

/// One cycle of a TOF survey and two product ion experiments whose headers hold m/z 69.015 and
/// 93.412, with `more` streams beside: the two product ion spectra and the warnings.
fn tof_products(more: &[(&str, Vec<u8>)]) -> (Vec<rawbridge_core::Spectrum>, Vec<String>) {
    let base = "MethodSubtree/Method1/DeviceMethod0/Period0";
    let mut counts = vec![0xFF; 4];
    counts.extend_from_slice(&1000u32.to_le_bytes());
    counts.push(0x05);
    let (scan, spans) = scan_file(&[counts.clone(), counts.clone(), counts]);
    let records: Vec<_> = spans
        .iter()
        .map(|s| (s.0, s.1, 250.0, 5.0, 5.0, 1000.0))
        .collect();
    let mut calibration = preamble();
    for v in [0.5f64, 1.0] {
        calibration.extend_from_slice(&v.to_le_bytes());
    }
    calibration.extend_from_slice(&0u32.to_le_bytes());
    calibration.extend_from_slice(&3u32.to_le_bytes());
    for _ in 0..3 {
        calibration.extend_from_slice(&0.5f64.to_le_bytes());
        calibration.extend_from_slice(&2.0f64.to_le_bytes());
        calibration.extend_from_slice(&0u32.to_le_bytes());
    }
    let mut tdc = preamble();
    tdc.extend_from_slice(&0.025f64.to_le_bytes());
    let mut owned = vec![
        ("SampleSubtree/Sample1/Idx".to_string(), index(&records)),
        (
            "SampleSubtree/Sample1/TOFCalibrationData".into(),
            calibration,
        ),
        ("SampleSubtree/Sample1/TDCInfo".into(), tdc),
    ];
    for (i, scan_type, mz) in [(0, 8, 0.0f64), (1, 9, 69.015), (2, 9, 93.412)] {
        let mut header = experiment_header(scan_type, 1, 0);
        header[0x2A..0x32].copy_from_slice(&mz.to_le_bytes());
        // one TDC bin per stored step
        let mut header_ex = vec![0u8; 0x40];
        header_ex[0x38] = 1;
        owned.push((format!("{base}/Experiment{i}/ExperimentHeader"), header));
        owned.push((
            format!("{base}/Experiment{i}/ExperimentHeaderEx"),
            header_ex,
        ));
    }
    let mut streams = sample_streams();
    streams.extend(owned.iter().map(|(p, b)| (p.as_str(), b.clone())));
    streams.extend(more.iter().cloned());
    let tmp = tempfile::tempdir().unwrap();
    let wiff = tmp.path().join("products.wiff");
    std::fs::write(&wiff, compound_file(&streams)).unwrap();
    std::fs::write(tmp.path().join("products.wiff.scan"), scan).unwrap();
    let mut ds = SciexDataset::open(&wiff).unwrap();
    let products = [1, 2].map(|i| ds.read_spectrum(0, i).unwrap());
    (products.to_vec(), ds.warnings().to_vec())
}

const SWATH_TABLE: &str = "MethodSubtree/Method1/DeviceMethod0/SWATHMethod";

fn swath_table(windows: &[[f64; 2]]) -> Vec<u8> {
    let mut b = vec![0u8; 0x26];
    b.extend_from_slice(&(windows.len() as u16).to_le_bytes());
    for [low, high] in windows {
        b.extend_from_slice(&low.to_le_bytes());
        b.extend_from_slice(&high.to_le_bytes());
        b.extend_from_slice(&15f32.to_le_bytes());
    }
    b
}

/// The m/z in the header of a SWATH experiment is not the centre of its window (MTBLS851:
/// 69.01508 for 65 to 90): the window is in `SWATHMethod`.
#[test]
fn a_swath_precursor_is_the_centre_of_its_window() {
    let table = swath_table(&[[65.0, 90.0], [89.0, 115.0]]);
    let (s, warnings) = tof_products(&[(SWATH_TABLE, table)]);
    assert_eq!(s[0].precursor_mz, Some(77.5));
    assert_eq!(s[0].isolation_window_mz, Some([65.0, 90.0]));
    assert_eq!(s[1].precursor_mz, Some(102.0));
    assert_eq!(s[1].isolation_window_mz, Some([89.0, 115.0]));
    assert_eq!(s[0].extra["data_independent"], true);
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// Windows that cannot be given to the experiments leave the precursor unknown, with a warning.
#[test]
fn an_unusable_swath_table_is_said() {
    let mut cut = swath_table(&[[65.0, 90.0], [89.0, 115.0]]);
    cut.pop();
    for table in [swath_table(&[[65.0, 90.0]]), cut] {
        let (s, warnings) = tof_products(&[(SWATH_TABLE, table)]);
        assert_eq!((s[0].precursor_mz, s[1].precursor_mz), (None, None));
        assert!(
            warnings.len() == 1 && warnings[0].contains("SWATH"),
            "{warnings:?}"
        );
    }
}

/// Without windows the header holds the precursor the method fixes (PXD002537), except in a
/// data-dependent method, where it is a placeholder (1, 2, 3 in PXD028735).
#[test]
fn a_fixed_precursor_is_that_of_the_header() {
    let none = || (SWATH_TABLE, vec![0u8; 0x26]);
    let (s, _) = tof_products(&[none()]);
    assert_eq!(s[0].precursor_mz, Some(69.015));
    assert_eq!(s[0].isolation_window_mz, None);
    assert!(!s[0].extra.contains_key("data_independent"));
    let dde = "MethodSubtree/Method1/DeviceMethod0/DDE/DDEMethod";
    let (s, _) = tof_products(&[none(), (dde, vec![0u8; 8])]);
    assert_eq!(s[0].precursor_mz, None);
}

/// A method of two periods, of one precursor ion experiment and of a precursor ion and a neutral
/// loss one, recorded for 2 and 2 whole cycles and one more record (MTBLS143 has three such
/// periods). The scan index holds one period after the other; `PeriodStream` has their cycles.
#[test]
fn a_scan_belongs_to_the_experiment_of_its_period() {
    let period = |cycles: u32, experiments: u32| {
        let mut b = vec![0u8; 0x4E];
        b[0x34..0x38].copy_from_slice(&cycles.to_le_bytes());
        b[0x4A..].copy_from_slice(&experiments.to_le_bytes());
        b
    };
    let header = |scan_type, mz: f64| {
        let mut b = experiment_header(scan_type, 1, 0);
        b[0x2A..0x32].copy_from_slice(&mz.to_le_bytes());
        b
    };
    let base = "MethodSubtree/Method1/DeviceMethod0";
    let names = [
        format!("{base}/Period1/Experiment0/ExperimentHeader"),
        format!("{base}/Period1/Experiment1/ExperimentHeader"),
        format!("{base}/Period0/PeriodStream"),
        format!("{base}/Period1/PeriodStream"),
    ];
    let content = [
        header(5, 369.35),
        header(7, 141.0),
        period(2, 1),
        period(5, 2),
    ];
    let more: Vec<_> = names.iter().map(String::as_str).zip(content).collect();
    let tmp = tempfile::tempdir().unwrap();
    let wiff = write_grid(tmp.path(), &[(5, 184.1)], 7, &more);
    let mut ds = SciexDataset::open(&wiff).unwrap();
    let got: Vec<_> = (0..ds.len() as u64)
        .map(|i| {
            let s = ds.read_spectrum(0, i).unwrap();
            let id = s.native_id.unwrap();
            let mz = |key| s.extra.get(key).and_then(serde_json::Value::as_f64);
            (
                id.strip_prefix("sample=1 period=1 ").unwrap().to_string(),
                mz("product_mz"),
                mz("neutral_loss_mz"),
            )
        })
        .collect();
    let scan = |id: &str, product, loss| (id.to_string(), product, loss);
    assert_eq!(
        got,
        [
            scan("cycle=1 experiment=1", Some(184.1), None),
            scan("cycle=2 experiment=1", Some(184.1), None),
            scan("cycle=1 experiment=2", Some(369.35), None),
            scan("cycle=1 experiment=3", None, Some(141.0)),
            scan("cycle=2 experiment=2", Some(369.35), None),
            scan("cycle=2 experiment=3", None, Some(141.0)),
        ]
    );
    let warnings = ds.warnings();
    assert!(
        warnings.len() == 1 && warnings[0].contains("last cycle is incomplete"),
        "{warnings:?}"
    );

    // Without the plan no scan can be given to its experiment.
    let wiff = write_grid(tmp.path(), &[(5, 184.1)], 7, &more[..2]);
    let ds = SciexDataset::open(&wiff).unwrap();
    assert_eq!(ds.len(), 0);
    assert!(
        ds.warnings().iter().any(|w| w.contains("PeriodStream")),
        "{:?}",
        ds.warnings()
    );
}

/// `samples` of one point each, each given with the method number its record in `SampleTable` holds,
/// and `methods` of one quadrupole experiment each, as (scan type, fixed m/z).
fn write_methods(dir: &Path, methods: &[(u16, f64)], samples: &[u16]) -> std::path::PathBuf {
    let mut body = (-2i32).to_le_bytes().to_vec();
    body.extend_from_slice(&1u32.to_le_bytes());
    for v in [100.0f64, 200.0, 1.0, 1.0] {
        body.extend_from_slice(&v.to_le_bytes());
    }
    body.extend_from_slice(&1u32.to_le_bytes());
    body.push(0x50);
    let mut scan = vec![0u8; 0x2C - 24];
    let mut table = vec![0u8; 0x30];
    table[0x28..0x2A].copy_from_slice(&(methods.len() as u16).to_le_bytes());
    table[0x2A..0x2C].copy_from_slice(&(samples.len() as u16).to_le_bytes());
    let mut owned = Vec::new();
    for (number, &method) in (1u16..).zip(samples) {
        scan.extend_from_slice(&0x1111_1111u32.to_le_bytes());
        scan.extend_from_slice(&[0; 4]);
        scan.extend_from_slice(&u32::from(number).to_le_bytes());
        scan.extend_from_slice(&[0; 12]);
        scan.extend_from_slice(&body);
        let mut record = [0u8; 30];
        record[..2].copy_from_slice(&number.to_le_bytes());
        record[0x16..0x18].copy_from_slice(&method.to_le_bytes());
        table.extend_from_slice(&record);
        owned.push((
            format!("SampleSubtree/Sample{number}/Idx"),
            index(&[(0, body.len() as u32, 100.0, 5.0, 0.0, 0.0)]),
        ));
    }
    owned.push(("SampleSubtree/SampleTable".into(), table));
    for (number, &(scan_type, mz)) in (1..).zip(methods) {
        let mut header = experiment_header(scan_type, 1, 0);
        header[0x2A..0x32].copy_from_slice(&mz.to_le_bytes());
        let method = format!("MethodSubtree/Method{number}/DeviceMethod0");
        owned.push((
            format!("{method}/Period0/Experiment0/ExperimentHeader"),
            header,
        ));
    }
    let mut streams = sample_streams();
    streams.retain(|(path, _)| *path != "SampleSubtree/SampleTable");
    streams.extend(owned.iter().map(|(p, b)| (p.as_str(), b.clone())));
    let wiff = dir.join("methods.wiff");
    std::fs::write(&wiff, compound_file(&streams)).unwrap();
    std::fs::write(dir.join("methods.wiff.scan"), scan).unwrap();
    wiff
}

/// A Q1 scan method and a product ion scan method (MTBLS15115 has seven methods): each sample is
/// described by its own, whichever one the file is opened with.
#[test]
fn each_sample_is_described_by_its_own_method() {
    let tmp = tempfile::tempdir().unwrap();
    let wiff = write_methods(tmp.path(), &[(0, 0.0), (6, 150.0)], &[1, 2, 1]);
    for method in [1, 2] {
        let mut ds = SciexDataset::open_method(&wiff, method).unwrap();
        let got = [0, 1, 2].map(|run| {
            let s = ds.read_spectrum(run, 0).unwrap();
            let kind = s.extra["scan_type"].as_str().unwrap().to_string();
            (s.ms_level, s.precursor_mz, kind)
        });
        let q1 = || (1, None, "Q1 scan".to_string());
        assert_eq!(got, [q1(), (2, Some(150.0), "product ion".into()), q1()]);
        let levels: Vec<_> = ds.runs().into_iter().map(|r| r.ms_levels).collect();
        assert_eq!(levels, [vec![1], vec![2], vec![1]]);
        assert!(ds.warnings().is_empty(), "{:?}", ds.warnings());
    }
}

/// A sample whose method cannot be told is refused, the others are read. With one method in the
/// file there is nothing to tell.
#[test]
fn a_sample_of_an_unknown_method_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let wiff = write_methods(tmp.path(), &[(0, 0.0), (6, 150.0)], &[1, 99, 2]);
    let mut ds = SciexDataset::open(&wiff).unwrap();
    assert_eq!(ds.read_spectrum(0, 0).unwrap().ms_level, 1);
    assert_eq!(ds.read_spectrum(2, 0).unwrap().ms_level, 2);
    let e = ds.read_spectrum(1, 0).unwrap_err().to_string();
    assert!(e.contains("method") && e.contains("sample 2"), "{e}");
    assert_eq!(ds.len(), 2);
    let warnings = ds.warnings();
    assert!(
        warnings.len() == 1 && warnings[0].contains("sample 2"),
        "{warnings:?}"
    );

    let wiff = write_methods(tmp.path(), &[(6, 150.0)], &[1, 99]);
    let mut ds = SciexDataset::open(&wiff).unwrap();
    assert_eq!(ds.read_spectrum(1, 0).unwrap().precursor_mz, Some(150.0));
    assert!(ds.warnings().is_empty(), "{:?}", ds.warnings());
}
