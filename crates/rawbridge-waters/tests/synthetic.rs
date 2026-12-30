//! A synthetic MassLynx `.raw` directory with a TOF MS function, a TOF MS/MS function and a
//! lock-spray reference function (12-byte values, 22-byte index records, `.STS` statistics):
//! spectra order, calibration, precursors, TIC/BPC traces and truncation.

use std::path::Path;
use std::sync::Arc;

use rawbridge_core::source::{Fs, Input, MemFs, MemSource};
use rawbridge_core::{AcquisitionType, Software};
use rawbridge_waters::{FLAG_LOCK_MASS_PEAK, RawPoints, WatersRawDataset, decode_mass27};

/// The 12-byte mass word of `m` (5-bit exponent, 27-bit mantissa with its top bit set).
fn mass_word(m: f64) -> u32 {
    let e = m.log2().floor() as i32 + 1;
    let mant = (m * 2f64.powi(27 - e)).round() as u32;
    ((e as u32) << 27) | mant
}

/// The packed 22/10 intensity word of a small integer.
fn intensity_word(v: u32) -> u32 {
    (21 << 22) | v
}

fn idx_record(offset: u32, count: u32, tic: f32, rt: f32) -> Vec<u8> {
    let mut r = Vec::with_capacity(22);
    r.extend_from_slice(&offset.to_le_bytes());
    r.extend_from_slice(&((32 << 22) | count).to_le_bytes());
    r.extend_from_slice(&tic.to_le_bytes());
    r.extend_from_slice(&rt.to_le_bytes());
    r.extend_from_slice(&[0u8; 6]);
    r
}

fn values(peaks: &[(f64, u32)]) -> Vec<u8> {
    let mut b = Vec::new();
    for &(m, i) in peaks {
        b.extend_from_slice(&intensity_word(i).to_le_bytes());
        b.extend_from_slice(&mass_word(m).to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
    }
    b
}

/// A `.STS` file with the fields `Set Mass` (f32) and `Collision Energy` (f32), one record per
/// value pair.
fn stats(records: &[(f32, f32)]) -> Vec<u8> {
    let n_fields = 2u16;
    let header_len = 32 + 48 * n_fields;
    let mut b = vec![0u8; header_len as usize];
    b[0..2].copy_from_slice(&header_len.to_le_bytes());
    b[2..4].copy_from_slice(&1u16.to_le_bytes());
    b[4..6].copy_from_slice(&8u16.to_le_bytes());
    b[6..8].copy_from_slice(&n_fields.to_le_bytes());
    for (k, (name, off)) in [("Set Mass", 0u16), ("Collision Energy", 4)]
        .iter()
        .enumerate()
    {
        let d = 32 + 48 * k;
        b[d..d + 2].copy_from_slice(&(k as u16 + 1).to_le_bytes());
        b[d + 2..d + 4].copy_from_slice(&3u16.to_le_bytes());
        b[d + 4..d + 6].copy_from_slice(&off.to_le_bytes());
        b[d + 6..d + 6 + name.len()].copy_from_slice(name.as_bytes());
        b[d + 32..d + 34].copy_from_slice(&4u16.to_le_bytes());
    }
    for &(a, c) in records {
        b.extend_from_slice(&a.to_le_bytes());
        b.extend_from_slice(&c.to_le_bytes());
    }
    b
}

fn function_block(code: u16, start: f32, end: f32, lo: f32, hi: f32) -> Vec<u8> {
    let mut b = vec![0u8; 416];
    b[0..2].copy_from_slice(&code.to_le_bytes());
    b[10..14].copy_from_slice(&start.to_le_bytes());
    b[14..18].copy_from_slice(&end.to_le_bytes());
    b[0xA0..0xA4].copy_from_slice(&lo.to_le_bytes());
    b[0x120..0x124].copy_from_slice(&hi.to_le_bytes());
    b
}

fn write_raw(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("_HEADER.TXT"),
        "$$ Version: 01.00\r\n$$ Acquired Name: synthetic\r\n$$ Acquired Date: 23-Sep-2026\r\n$$ Acquired Time: 10:11:12\r\n$$ Instrument: SYNAPT-XS#AB123\r\n$$ Cal Function 1: 0.5,1.0,T0\r\n$$ Cal Function 2: 0.5,1.0,T0\r\n$$ Cal Function 3: 0.0,1.0,T0\r\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("_extern.inf"),
        "Created by Masslynx v4.2\nPolarity\t\t\tES+\nFunction Parameters - Function 1 - TOF MS FUNCTION\nData Format\t\t\tCentroid\nFunction Parameters - Function 2 - TOF MSMS FUNCTION\nFunction Parameters - Function 3 - REFERENCE\n[LOCK SPRAY]\nLock Mass\t\t556.2766\n",
    )
    .unwrap();
    let mut functs = function_block(0x12, 0.0, 5.0, 50.0, 400.0);
    functs.extend(function_block(0x10, 0.0, 5.0, 100.0, 600.0));
    functs.extend(function_block(0x12, 0.0, 5.0, 50.0, 1000.0));
    std::fs::write(dir.join("_FUNCTNS.INF"), functs).unwrap();
    // function 1: two MS scans at 1.0 and 2.0 min
    let s1 = values(&[(100.0, 10), (200.0, 30)]);
    let s2 = values(&[(150.0, 7)]);
    let mut dat = s1.clone();
    dat.extend(&s2);
    std::fs::write(dir.join("_FUNC001.DAT"), &dat).unwrap();
    let mut idx = idx_record(0, 2, 40.0, 1.0);
    idx.extend(idx_record(s1.len() as u32, 1, 7.0, 2.0));
    std::fs::write(dir.join("_FUNC001.IDX"), idx).unwrap();
    // function 2: one MS/MS scan at 1.5 min, precursor 500.25 at 20 eV
    std::fs::write(dir.join("_FUNC002.DAT"), values(&[(120.0, 5), (300.0, 9)])).unwrap();
    std::fs::write(dir.join("_FUNC002.IDX"), idx_record(0, 2, 14.0, 1.5)).unwrap();
    std::fs::write(dir.join("_FUNC002.STS"), stats(&[(500.25, 20.0)])).unwrap();
    // function 3: lock-spray reference at 1.0 min (ties with function 1: comes after it)
    std::fs::write(dir.join("_FUNC003.DAT"), values(&[(556.25, 100)])).unwrap();
    std::fs::write(dir.join("_FUNC003.IDX"), idx_record(0, 1, 100.0, 1.0)).unwrap();
}

#[test]
#[allow(clippy::float_cmp)]
fn spectra_calibration_and_order() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run.raw");
    write_raw(&dir);
    let mut ds = WatersRawDataset::open(&dir).unwrap();
    assert_eq!((ds.len(), ds.is_empty()), (4, false));
    assert!(ds.warnings().is_empty());
    let runs = ds.runs();
    let run = &runs[0];
    assert_eq!(run.scan_count, 4);
    assert_eq!(run.ms_levels, vec![1, 2]);
    assert_eq!(run.rt_range_s, Some([60.0, 120.0]));
    let info = ds.info();
    assert_eq!(info.instrument_model.as_deref(), Some("SYNAPT-XS"));
    assert_eq!(info.serial_number.as_deref(), Some("AB123"));
    assert_eq!(info.start_time.as_deref(), Some("2026-09-23T10:11:12"));
    assert_eq!(
        info.software,
        [Software::new("MassLynx", Some("4.2".into()))]
    );
    assert_eq!(info.acquisition, AcquisitionType::Unknown);
    assert_eq!(run.extra["instrument_serial"], "AB123");
    assert_eq!(run.extra["acquired_at"], "2026-09-23T10:11:12");
    // merged by time, ties by function number
    let ids: Vec<String> = (0..4)
        .map(|i| ds.read_spectrum(0, i).unwrap().native_id.unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "function=1 process=0 scan=1",
            "function=3 process=0 scan=1",
            "function=2 process=0 scan=1",
            "function=1 process=0 scan=2",
        ]
    );
    let sp = ds.read_spectrum(0, 0).unwrap();
    // T0 calibration m + 0.5, rounded to single precision
    assert_eq!(sp.mz, vec![100.5, 200.5]);
    assert_eq!(sp.intensity, vec![10.0, 30.0]);
    assert_eq!(sp.total_ion_current, Some(40.0));
    assert_eq!(sp.base_peak_mz, Some(200.5));
    assert_eq!(sp.polarity, "positive");
    assert!(sp.centroided);
    assert_eq!(sp.scan_window_mz, Some([50.0, 400.0]));
    let lock = ds.read_spectrum(0, 1).unwrap();
    assert_eq!(lock.ms_level, 1);
    assert_eq!(lock.extra["lock_mass_reference"], true);
    assert_eq!(lock.mz, vec![556.25]);
    let ms2 = ds.read_spectrum(0, 2).unwrap();
    assert_eq!(ms2.ms_level, 2);
    assert_eq!(ms2.precursor_mz, Some(500.25));
    assert_eq!(ms2.collision_energy, Some(20.0));
    assert_eq!(ms2.activation.as_deref(), Some("HCD"));
    assert_eq!(ds.find_spectrum(0, 2).unwrap(), Some(3));
    // TIC and BPC traces over all four spectra
    let traces = ds.traces();
    let tic = traces
        .iter()
        .find(|t| t.name.as_deref() == Some("TIC"))
        .unwrap();
    let t = ds.read_trace(tic.index, 0, 0, 10).unwrap();
    assert_eq!(t.channels[0], vec![60.0, 60.0, 90.0, 120.0]);
    assert_eq!(t.channels[1], vec![40.0, 100.0, 14.0, 7.0]);
    let bpc = ds.read_trace(tic.index + 1, 0, 0, 10).unwrap();
    assert_eq!(bpc.channels[1], vec![30.0, 100.0, 9.0, 7.0]);
    assert_eq!(decode_mass27(mass_word(100.0)), 100.0);
}

#[test]
fn truncated_data_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("cut.raw");
    write_raw(&dir);
    let dat = std::fs::read(dir.join("_FUNC001.DAT")).unwrap();
    std::fs::write(dir.join("_FUNC001.DAT"), &dat[..dat.len() - 5]).unwrap();
    let mut ds = WatersRawDataset::open(&dir).unwrap();
    // the last scan of function 1 is the last spectrum
    assert!(ds.read_spectrum(0, 3).is_err());
}

/// Scans missing from the index are in no list and no count, so the run must not open.
#[test]
fn a_cut_index_is_an_error() {
    let peaks = |n: usize| values(&vec![(100.0, 10); n]);
    let open = |counts: &[u32], keep: usize| {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("cut-index.raw");
        write_raw(&dir);
        let (mut idx, mut dat) = (Vec::new(), Vec::new());
        for (i, &n) in counts.iter().enumerate() {
            idx.extend(idx_record(dat.len() as u32, n, 0.0, 1.0 + i as f32));
            dat.extend(peaks(n as usize));
        }
        std::fs::write(dir.join("_FUNC001.DAT"), dat).unwrap();
        std::fs::write(dir.join("_FUNC001.IDX"), &idx[..keep]).unwrap();
        WatersRawDataset::open(&dir).map(|ds| ds.len())
    };
    // with the scan of function 2 and that of function 3
    assert_eq!(open(&[10, 10, 1], 66).unwrap(), 5);
    assert_eq!(open(&[10, 10], 44).unwrap(), 4);
    // inside a record, between two records, and nothing left; one of two equal scans left
    for (counts, keep) in [
        (&[10, 10, 1][..], 54),
        (&[10, 10, 1], 44),
        (&[10, 10, 1], 22),
        (&[10, 10, 1], 10),
        (&[10, 10, 1], 0),
        (&[10, 10], 22),
    ] {
        match open(counts, keep) {
            Ok(n) => panic!("{counts:?} cut to {keep} bytes: opened with {n} spectra"),
            Err(e) => assert!(e.to_string().contains("_FUNC001.IDX"), "{e}"),
        }
    }
}

/// The synthetic run after `change`.
fn changed(change: impl FnOnce(&Path)) -> rawbridge_waters::Result<WatersRawDataset> {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("changed.raw");
    write_raw(&dir);
    change(&dir);
    WatersRawDataset::open(&dir)
}

fn cut(path: std::path::PathBuf, keep: usize) {
    let b = std::fs::read(&path).unwrap();
    assert!(keep < b.len());
    std::fs::write(path, &b[..keep]).unwrap();
}

/// Function 1 (two scans) with `scans` scans of 200 empty drift bins.
fn write_drift(dir: &Path, scans: usize) {
    let mut ind = vec![0u8; 36];
    ind[4..8].copy_from_slice(&200u32.to_le_bytes());
    ind.resize(36 + scans * (12 + 20 * 200), 0);
    std::fs::write(dir.join("_func001.ind"), ind).unwrap();
    std::fs::write(dir.join("_func001.cdt"), []).unwrap();
}

/// The drift spectra of the scans that a cut `.ind` lacks were in no count.
#[test]
fn a_cut_drift_index_is_an_error() {
    let ds = changed(|d| write_drift(d, 2)).unwrap();
    assert_eq!(ds.runs()[1].scan_count, 400);
    assert_eq!(ds.warnings(), [String::new(); 0]);
    let block = 12 + 20 * 200;
    // after one scan, inside the second, and inside, before and right after the header
    for keep in [36 + block, 36 + block + 7, 20, 0, 36] {
        let open = changed(|d| {
            write_drift(d, 2);
            cut(d.join("_func001.ind"), keep);
        });
        let e = open
            .map(|ds| ds.len())
            .expect_err(&format!("cut to {keep} bytes"));
        assert!(e.to_string().contains("_func001.ind"), "{e}");
    }
    // more scans than the function has
    assert!(changed(|d| write_drift(d, 3)).is_err());
}

#[test]
fn a_missing_drift_file_gives_a_warning() {
    for file in ["_func001.ind", "_func001.cdt"] {
        let ds = changed(|d| {
            write_drift(d, 2);
            std::fs::remove_file(d.join(file)).unwrap();
        })
        .unwrap();
        assert_eq!((ds.runs().len(), ds.len()), (1, 4));
        assert_eq!(ds.warnings().len(), 1, "{:?}", ds.warnings());
        assert!(ds.warnings()[0].contains(file), "{:?}", ds.warnings());
    }
}

/// The record of a function gives its MS level, scan window and values.
#[test]
fn a_cut_function_table_is_an_error() {
    for keep in [416 * 3 - 1, 416 * 2, 416, 0] {
        let open = changed(|d| cut(d.join("_FUNCTNS.INF"), keep));
        let e = open
            .map(|ds| ds.len())
            .expect_err(&format!("cut to {keep} bytes"));
        assert!(e.to_string().contains("_FUNCTNS.INF"), "{e}");
    }
}

/// The spectra of an MS1 function do not need the statistics, so the run is read.
#[test]
fn cut_statistics_of_an_ms1_function_give_a_warning() {
    let whole = stats(&[(0.0, 6.0), (0.0, 6.0)]);
    let read = |keep: usize| {
        changed(|d| std::fs::write(d.join("_FUNC001.STS"), &whole[..keep]).unwrap()).unwrap()
    };
    assert_eq!(read(whole.len()).warnings(), [String::new(); 0]);
    for keep in [whole.len() - 3, whole.len() - 8, 40, 0] {
        let ds = read(keep);
        assert_eq!((ds.len(), ds.warnings().len()), (4, 1), "{keep}");
        assert!(ds.warnings()[0].contains("_FUNC001.STS"), "{keep}");
    }
}

/// Two analog channels of three samples and their `_CHROMS.INF`.
fn write_channels(dir: &Path) {
    let mut inf = vec![0u8; 128];
    inf[0..2].copy_from_slice(&128u16.to_le_bytes());
    inf[4..6].copy_from_slice(&85u16.to_le_bytes());
    for (n, name) in [(1, "Pressure"), (2, "Flow")] {
        let mut record = vec![0u8; 85];
        record[4..4 + name.len()].copy_from_slice(name.as_bytes());
        inf.extend(record);
        let mut dat = vec![0u8; 128];
        for v in [0.0f32, 5.0, 1.0, 6.0, 2.0, 7.0] {
            dat.extend(v.to_le_bytes());
        }
        std::fs::write(dir.join(format!("_CHRO{n:03}.DAT")), dat).unwrap();
    }
    std::fs::write(dir.join("_CHROMS.INF"), inf).unwrap();
}

#[test]
fn cut_analog_channel_files_give_a_warning() {
    let ds = changed(write_channels).unwrap();
    assert_eq!(ds.warnings(), [String::new(); 0]);
    for (file, keep) in [
        ("_CHRO002.DAT", 128 + 19),
        ("_CHRO002.DAT", 100),
        ("_CHROMS.INF", 128 + 85 + 9),
        ("_CHROMS.INF", 128 + 85),
        ("_CHROMS.INF", 0),
    ] {
        let ds = changed(|d| {
            write_channels(d);
            cut(d.join(file), keep);
        })
        .unwrap();
        assert_eq!(ds.warnings().len(), 1, "{file} {keep}: {:?}", ds.warnings());
        assert!(ds.warnings()[0].contains(file), "{:?}", ds.warnings());
    }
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
fn answers(ds: &mut WatersRawDataset) -> serde_json::Value {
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
    let dir = tmp.path().join("run.raw");
    write_raw(&dir);
    let fs = mirror(&dir);
    let want = answers(&mut WatersRawDataset::open(&dir).unwrap());
    // nothing left on disk: the in-memory copy is all there is
    tmp.close().unwrap();
    let input = Input::new(&dir, fs);
    let mut ds = WatersRawDataset::open_input(&input).unwrap();
    assert_eq!(answers(&mut ds), want);
}

/// `WatersRawDataset::raw_points`: one scan's points as stored, before sorting, lock-mass
/// correction or single-precision rounding, with the reader's calibration applied alongside
/// and the 12-byte point flags (the lock-mass correction of `rawbridge convert` needs these).
#[test]
#[allow(clippy::float_cmp)]
fn raw_points_of_a_scan() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run.raw");
    write_raw(&dir);
    // The lock-spray scan's single point carries the lock-mass flag (0x40 in the intensity
    // word's exponent field).
    let mut lock = values(&[(556.25, 100)]);
    let w = u32::from_le_bytes(lock[0..4].try_into().unwrap()) | (0x40 << 22);
    lock[0..4].copy_from_slice(&w.to_le_bytes());
    std::fs::write(dir.join("_FUNC003.DAT"), lock).unwrap();
    let ds = WatersRawDataset::open(&dir).unwrap();
    // Function 1 (position 0), scan 1: T0 calibration m + 0.5.
    let p: RawPoints = ds.raw_points(0, 0).unwrap();
    assert_eq!(p.mass, [100.0, 200.0]);
    assert_eq!(p.mz, [100.5, 200.5]);
    assert_eq!(p.intensity, [10.0, 30.0]);
    assert_eq!(p.flags, [0, 0]);
    assert_eq!(ds.raw_points(0, 1).unwrap().mass, [150.0]);
    // Function 3 (position 2), the lock-spray reference: identity calibration, flagged peak.
    let p = ds.raw_points(2, 0).unwrap();
    assert_eq!(p.mass, [556.25]);
    assert_eq!(p.mz, [556.25]);
    assert_eq!(p.intensity, [100.0]);
    assert_eq!(p.flags, [FLAG_LOCK_MASS_PEAK]);
    // Positions that do not exist are usage errors.
    assert!(ds.raw_points(3, 0).is_err());
    assert!(ds.raw_points(0, 2).is_err());
}

/// A quadrupole "MS2" function (type 11, public MTBLS209 QC10.raw function 10: pwiz writes MS2
/// spectra with the function record's set mass) is MS2, not MS1, and a function type without a
/// known MS level is left out rather than read as MS1.
#[test]
fn function_types_without_mass_spectra_are_left_out() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run.raw");
    write_raw(&dir);
    let path = dir.join("_FUNCTNS.INF");
    let functs = std::fs::read(&path).unwrap();
    let with_type = |code: u16| {
        let mut f = functs.clone();
        f[416..418].copy_from_slice(&code.to_le_bytes());
        f[416 + 0x18..416 + 0x1C].copy_from_slice(&321.5f32.to_le_bytes());
        std::fs::write(&path, f).unwrap();
    };
    with_type(0x0B);
    let sp = WatersRawDataset::open(&dir)
        .unwrap()
        .read_spectrum(0, 2)
        .unwrap();
    assert_eq!(sp.ms_level, 2);
    assert_eq!(sp.precursor_mz, Some(321.5));
    // the MS level of every spectrum
    let levels = |code: u16| -> Vec<u32> {
        with_type(code);
        let mut run = WatersRawDataset::open(&dir).unwrap();
        (0..100)
            .map_while(|i| run.read_spectrum(0, i).ok())
            .map(|s| s.ms_level)
            .collect()
    };
    let ms2 = levels(0x0B);
    let of_function_2 = ms2.iter().filter(|&&l| l == 2).count();
    assert!(of_function_2 > 0);
    // TOF parent scan: MS1
    let ms1 = levels(0x13);
    assert_eq!(ms1.len(), ms2.len());
    assert!(!ms1.contains(&2));
    // neutral loss, delay: no spectra of the function
    for code in [0x07, 0x02] {
        assert_eq!(levels(code).len(), ms2.len() - of_function_2, "{code}");
    }
}
