// Ported from ProteoWizard pwiz/data/vendor_readers/Shimadzu/Reader_Shimadzu_Test.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The pwiz test converts each .lcd in Reader_Shimadzu_Test.data with
// a series of Reader::Config settings and diffs the result against the reference mzML files
// beside it. The Q-TOF cases are reproduced here; the triple-quadrupole SRM file's
// chromatograms are checked in shimadzu_round2.rs, and srmAsSpectra must fail closed
// (docs/differences/reader-shimadzu.md). A missing file skips its case.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::shimadzu::{ReaderShimadzu, SpectrumListShimadzu};
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn data() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(
        ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Shimadzu/Reader_Shimadzu_Test.data",
    )
}

const QTOF: &str = "10nmol_Negative_MS_ID_ON_055";
const SRM: &str = "20140312_六mix_column_1 (scheduled) 一个试";

fn present(paths: &[&Path]) -> bool {
    let ok = paths.iter().all(|p| p.exists());
    if !ok {
        require_fixtures::skip(format!("missing {paths:?}"));
    }
    ok
}

fn diff_config() -> DiffConfig {
    DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    }
}

fn read(name: &str, cfg: &ReaderConfig) -> MSData {
    ReaderShimadzu
        .read(
            data().join(format!("{name}.lcd")).to_str().unwrap(),
            &[],
            0,
            cfg,
        )
        .expect("read .lcd")
}

fn assert_spectra_equal(a: &dyn SpectrumList, b: &dyn SpectrumList, what: &str) {
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(a, b, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{what}: {} spectra differ, first ours={:?} reference={:?}",
        ab.spectra.len(),
        ab.spectra.first().map(|s| format!("{s:?}")),
        ba.spectra.first().map(|s| format!("{s:?}")),
    );
}

fn assert_chromatograms_equal(a: &dyn ChromatogramList, b: &dyn ChromatogramList, what: &str) {
    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(a, b, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "{what}: chromatograms differ: ours={:?} reference={:?}",
        ab.chromatograms.first().map(|c| format!("{c:?}")),
        ba.chromatograms.first().map(|c| format!("{c:?}")),
    );
}

/// Default config: profile spectra and the TIC.
#[test]
fn qtof_profile() {
    let lcd = data().join(format!("{QTOF}.lcd"));
    let reference = data().join(format!("{QTOF}.mzML"));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let ours = read(QTOF, &ReaderConfig::default());
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    assert_spectra_equal(
        ours.run.spectrum_list_ptr.as_deref().unwrap(),
        theirs.run.spectrum_list_ptr.as_deref().unwrap(),
        "profile",
    );
    assert_chromatograms_equal(
        ours.run.chromatogram_list_ptr.as_deref().unwrap(),
        theirs.run.chromatogram_list_ptr.as_deref().unwrap(),
        "profile",
    );

    // file-level metadata the spectrum diff does not cover
    assert_eq!(ours.id, QTOF);
    assert_eq!(ours.run.id, QTOF);
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    assert_eq!(
        ours.file_description.file_content.cv_params,
        theirs.file_description.file_content.cv_params
    );
    let (sa, sb) = (
        &ours.file_description.source_file_ptrs[0],
        &theirs.file_description.source_file_ptrs[0],
    );
    assert_eq!((&sa.id, &sa.name), (&sb.id, &sb.name));
    assert_eq!(sa.cv_params[..2], sb.cv_params[..2]); // nativeID format, file format (then SHA-1)
    assert_eq!(ours.software_ptrs.len(), theirs.software_ptrs.len());
    assert_eq!(ours.software_ptrs[0].id, theirs.software_ptrs[0].id);
    assert_eq!(
        ours.software_ptrs[0].version,
        theirs.software_ptrs[0].version
    );
    assert_eq!(
        ours.software_ptrs[0].cv_params,
        theirs.software_ptrs[0].cv_params
    );
    let (ia, ib) = (
        &ours.instrument_configuration_ptrs[0],
        &theirs.instrument_configuration_ptrs[0],
    );
    assert_eq!(ia.id, ib.id);
    assert_eq!(ia.cv_params, ib.cv_params);
    assert_eq!(ia.component_list.len(), ib.component_list.len());
    for (ca, cb) in ia.component_list.iter().zip(ib.component_list.iter()) {
        assert_eq!((ca.type_, ca.order), (cb.type_, cb.order));
        assert_eq!(ca.cv_params, cb.cv_params);
    }
}

/// pwiz `config.peakPicking = true`: vendor centroiding through `SpectrumList_PeakPicker`.
#[test]
fn qtof_vendor_centroid() {
    let lcd = data().join(format!("{QTOF}.lcd"));
    let reference = data().join(format!("{QTOF}-centroid.mzML"));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let ours = read(QTOF, &ReaderConfig::default());
    let sl = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let sl = sl.as_any().downcast_ref::<SpectrumListShimadzu>().unwrap();
    let centroided = SpectrumListSimple {
        spectra: (0..sl.size())
            .map(|i| {
                // SpectrumList_PeakPicker removes the profile term the reader leaves for it
                let mut s = (*sl
                    .spectrum_centroided(i, DetailLevel::FullData, &|_| true)
                    .unwrap())
                .clone();
                s.params.cv_params.retain(|p| p.cvid != MS_profile_spectrum);
                Arc::new(s)
            })
            .collect(),
        dp: None,
    };
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    assert_spectra_equal(
        &centroided,
        theirs.run.spectrum_list_ptr.as_deref().unwrap(),
        "centroid",
    );
}

/// The pwiz test's commented-out globalChromatogramsAreMs1Only case has a reference file
/// written by pwiz 3.0.25282 whose TIC time axis is in minutes with 0.02 per 200 ms scan, unlike
/// the default TIC. The option is not reachable from msconvert, so the oracle cannot show the
/// ed8dc8a behaviour: it must fail closed. The intensities do match the default TIC.
#[test]
fn qtof_global_chromatograms_are_ms1_only_fails_closed() {
    let lcd = data().join(format!("{QTOF}.lcd"));
    let reference = data().join(format!(
        "{QTOF}-centroid-globalChromatogramsAreMs1Only.mzML"
    ));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let cfg = ReaderConfig {
        global_chromatograms_are_ms1_only: true,
        ..Default::default()
    };
    let e = ReaderShimadzu
        .read(lcd.to_str().unwrap(), &[], 0, &cfg)
        .unwrap_err();
    assert!(
        e.to_string().contains("globalChromatogramsAreMs1Only"),
        "{e}"
    );

    let ours = read(QTOF, &ReaderConfig::default());
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    let a = ours
        .run
        .chromatogram_list_ptr
        .as_ref()
        .unwrap()
        .chromatogram(0, true)
        .unwrap();
    let b = theirs
        .run
        .chromatogram_list_ptr
        .as_ref()
        .unwrap()
        .chromatogram(0, true)
        .unwrap();
    assert_eq!(
        a.get_intensity_array().unwrap().data,
        b.get_intensity_array().unwrap().data
    );
}

/// The triple-quadrupole SRM file: its chromatograms are read (compared with the reference in
/// `shimadzu_round2.rs`); SRM spectra (srmAsSpectra) are not verified and must be refused.
#[test]
fn srm_as_spectra_fails_closed() {
    let lcd = data().join(format!("{SRM}.lcd"));
    if !present(&[&lcd]) {
        return;
    }
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    let e = ReaderShimadzu
        .read(lcd.to_str().unwrap(), &[], 0, &cfg)
        .unwrap_err();
    let msg = e.to_string();
    assert!(
        matches!(e, rawbridge_msdata::io::Error::Unsupported(_)),
        "{msg}"
    );
    assert!(msg.contains("srmAsSpectra"), "{msg}");
    let ours = read(SRM, &ReaderConfig::default());
    assert_eq!(ours.run.chromatogram_list_ptr.unwrap().size(), 144);
}

/// Spectrum identity, `find` and detail levels.
#[test]
fn qtof_index_and_detail_levels() {
    let lcd = data().join(format!("{QTOF}.lcd"));
    if !present(&[&lcd]) {
        return;
    }
    let ours = read(QTOF, &ReaderConfig::default());
    let sl = ours.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!(sl.size(), 150);
    assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=1");
    assert_eq!(sl.find("scan=150"), 149);
    assert_eq!(sl.find("scan=151"), 150);
    let s = sl.spectrum(0, false).unwrap();
    assert!(s.binary_data_array_ptrs.is_empty());
    assert_eq!(s.default_array_length, 339);
    let s = sl
        .spectrum_with_detail(0, DetailLevel::FastMetadata)
        .unwrap();
    assert!(!s.has_cv_param(MS_base_peak_intensity));
    assert!(sl.spectrum(150, true).is_err());
    let cl = ours.run.chromatogram_list_ptr.as_ref().unwrap();
    assert_eq!(cl.size(), 1);
    assert_eq!(cl.find("TIC"), 0);
    assert_eq!(cl.chromatogram(0, false).unwrap().default_array_length, 150);
}

/// The oracle's `--filter "peakPicking vendor msLevel=1-"` conversion (64-bit arrays), if the
/// parity harness has cached one: vendor-centroided spectra diffed in full against it. The
/// cell is not in the committed manifest;
/// see docs/differences/reader-shimadzu.md for how it was produced.
#[test]
fn qtof_vendor_centroid_oracle() {
    const INPUT_SHA256: &str = "b56d14a031b531da3166685cdf4ebbc5738b45c2014e9da87f60c58717097ee2";
    let dir = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".cache/msconvert-rs/oracle")
        .join(INPUT_SHA256);
    let Some(out) = std::fs::read_dir(&dir).ok().and_then(|entries| {
        entries.flatten().map(|e| e.path()).find(|p| {
            std::fs::read_to_string(p.join("meta.json"))
                .is_ok_and(|m| m.contains("\"pwiz-shimadzu-qtof-neg::peakpick-vendor\""))
        })
    }) else {
        require_fixtures::skip(format!(
            "no cached peakpick-vendor oracle output under {dir:?}"
        ));
        return;
    };
    let reference = out.join(format!("out/{QTOF}.mzML"));
    let lcd = data().join(format!("{QTOF}.lcd"));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let ours = read(QTOF, &ReaderConfig::default());
    let sl = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let sl = sl.as_any().downcast_ref::<SpectrumListShimadzu>().unwrap();
    let centroided = SpectrumListSimple {
        spectra: (0..sl.size())
            .map(|i| {
                let mut s = (*sl
                    .spectrum_centroided(i, DetailLevel::FullData, &|_| true)
                    .unwrap())
                .clone();
                s.params.cv_params.retain(|p| p.cvid != MS_profile_spectrum);
                Arc::new(s)
            })
            .collect(),
        dp: None,
    };
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    let theirs_sl = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    assert_spectra_equal(&centroided, theirs_sl.as_ref(), "centroid vs oracle");
    // bit-identical m/z and intensities (the oracle writes 64-bit m/z)
    for i in 0..sl.size() {
        let a = centroided.spectrum(i, true).unwrap();
        let b = theirs_sl.spectrum(i, true).unwrap();
        assert_eq!(
            a.get_mz_array().unwrap().data,
            b.get_mz_array().unwrap().data
        );
        assert_eq!(
            a.get_intensity_array().unwrap().data,
            b.get_intensity_array().unwrap().data
        );
    }
}

/// Opens a copy of the Q-TOF fixture whose streams were edited by `edit`.
fn open_edited(
    name: &str,
    edit: impl FnOnce(&mut cfb::CompoundFile<std::fs::File>),
) -> rawbridge_msdata::io::Result<MSData> {
    let path = std::env::temp_dir().join(format!("rb-lcd-{name}-{}.lcd", std::process::id()));
    std::fs::copy(data().join(format!("{QTOF}.lcd")), &path).unwrap();
    edit(&mut cfb::open_rw(&path).unwrap());
    let r = ReaderShimadzu.read(path.to_str().unwrap(), &[], 0, &ReaderConfig::default());
    std::fs::remove_file(&path).unwrap();
    r
}

fn write_stream(c: &mut cfb::CompoundFile<std::fs::File>, stream: &str, bytes: &[u8]) {
    std::io::Write::write_all(&mut c.create_stream(stream).unwrap(), bytes).unwrap();
}

/// The TIC is smoothed by the file's settings: msconvert's output for copies of the fixture with
/// other widths and passes, and with smoothing off.
#[test]
fn tic_follows_the_smoothing_settings() {
    const SETTINGS: &str = "/Mass Data Processing/Peak Picking Parameter";
    let lcd = data().join(format!("{QTOF}.lcd"));
    let expected = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/shimadzu/smoothing-synthetic");
    for (name, on, width, passes) in [
        ("s3q1", 1, 300, 2),
        ("s3q2", 0, 100, 1),
        ("s3q3", 1, 155, 3),
    ] {
        let expected = expected.join(format!("{name}.pwiz-3.0.26121.mzML"));
        if !present(&[&lcd, &expected]) {
            continue;
        }
        let ours = open_edited(name, |c| {
            let mut b = Vec::new();
            std::io::Read::read_to_end(&mut c.open_stream(SETTINGS).unwrap(), &mut b).unwrap();
            for (at, v) in [(48, on), (50, width), (52, passes)] {
                b[at..at + 2].copy_from_slice(&u16::to_le_bytes(v));
            }
            write_stream(c, SETTINGS, &b);
        })
        .unwrap();
        let theirs = rawbridge_formats::mzml::read::read_mzml(&expected).unwrap();
        let tic = |m: &MSData| {
            let list = m.run.chromatogram_list_ptr.clone().unwrap();
            let tic = list.chromatogram(0, true).unwrap();
            let [t, y] = arrays(&tic.binary_data_array_ptrs)[..] else {
                panic!("TIC without two arrays");
            };
            (t.to_vec(), y.to_vec())
        };
        assert_eq!(tic(&ours), tic(&theirs), "{name}");
    }
}

/// The TIC chromatogram needs streams that no spectrum needs: it is left out with one warning.
#[test]
fn a_run_without_a_readable_tic_is_read() {
    if !present(&[&data().join(format!("{QTOF}.lcd"))]) {
        return;
    }
    const SUM_TIC: &str = "/QTFL RawData/Centroid SumTIC";
    const SMOOTHING: &str = "/Mass Data Processing/Peak Picking Parameter";
    let plain = open_edited("tic-plain", |_| ()).unwrap();
    assert_eq!(plain.run.chromatogram_list_ptr.unwrap().size(), 1);
    let plain = plain.run.spectrum_list_ptr.unwrap();
    for (name, stream, bytes) in [
        ("sumtic-missing", SUM_TIC, None),
        ("sumtic-short", SUM_TIC, Some(&[0u8; 24][..])),
        ("smoothing-other", SMOOTHING, Some(&[2u8; 56][..])),
    ] {
        let (msd, warnings) = rawbridge_msdata::warning::collect(|| {
            open_edited(name, |c| match bytes {
                Some(b) => write_stream(c, stream, b),
                None => c.remove_stream(stream).unwrap(),
            })
        });
        let msd = msd.unwrap();
        let tic = warnings
            .iter()
            .filter(|w| w.contains("TIC chromatogram left out: "));
        assert_eq!(tic.count(), 1, "{name}: {warnings:?}");
        assert_eq!(msd.run.chromatogram_list_ptr.unwrap().size(), 0, "{name}");
        let list = msd.run.spectrum_list_ptr.unwrap();
        assert_eq!(list.size(), plain.size());
        for i in [0, plain.size() / 2, plain.size() - 1] {
            assert_eq!(
                arrays(&list.spectrum(i, true).unwrap().binary_data_array_ptrs),
                arrays(&plain.spectrum(i, true).unwrap().binary_data_array_ptrs)
            );
        }
    }
}

/// Values that choose the m/z calibration must not fall back to a default when they are
/// missing or unexpected: every file checked against the oracle has them, and a wrong choice
/// shifts every m/z with no error.
#[test]
fn calibration_inputs_have_no_silent_default() {
    if !present(&[&data().join(format!("{QTOF}.lcd"))]) {
        return;
    }
    const STATUS: &str = "/QTFL RawData/Status";
    const CACHE: &str = "/Mass Data Load Format/Mass Correction Cache";
    const SETTINGS: &str = "/Mass Data Processing/Mass Correction Parameter";
    const TABLE: &str = "/LCMSQTOF Tuning/TOF Calibration Table";
    // the edit itself does not break the file
    open_edited("same", |_| ()).unwrap();
    // {30: {10: {}, 20: {}}}: no correction for either polarity, as in the fixture
    open_edited("cache-none", |c| {
        write_stream(c, CACHE, &[0xF2, 0x01, 5, 0x52, 0, 0xA2, 0x01, 0])
    })
    .unwrap();

    let mut accepted = Vec::new();
    let mut case = |name: &str, stream: &str, bytes: Option<&[u8]>| {
        let r = open_edited(name, |c| match bytes {
            Some(b) => write_stream(c, stream, b),
            None => c.remove_stream(stream).unwrap(),
        });
        if r.is_ok() {
            accepted.push(name.to_string());
        }
    };
    // the status names the calibration table
    case("status-missing", STATUS, None);
    case("status-short", STATUS, Some(&[0; 23]));
    let mut fourth = [0; 24];
    fourth[22] = 3;
    case("status-fourth-table", STATUS, Some(&fourth));
    // the mass correction
    case("cache-empty", CACHE, Some(&[]));
    case("cache-no-negative", CACHE, Some(&[0xF2, 0x01, 2, 0x52, 0]));
    // {30: {10: {}, 20: {20: {}}}}: a polarity entry without coefficients
    case(
        "cache-no-coefficients",
        CACHE,
        Some(&[0xF2, 0x01, 8, 0x52, 0, 0xA2, 0x01, 3, 0xA2, 0x01, 0]),
    );
    // a calibrant point stored under another field number must not just drop out of the fit
    let mut table = Vec::new();
    let mut c = cfb::open(data().join(format!("{QTOF}.lcd"))).unwrap();
    std::io::Read::read_to_end(&mut c.open_stream(TABLE).unwrap(), &mut table).unwrap();
    // the third negative table: tag A2 01 (field 20), length 142 (8E 01), then its points
    let at = table
        .windows(4)
        .rposition(|w| w == [0xA2, 0x01, 0x8E, 0x01])
        .unwrap()
        + 4;
    assert_eq!(&table[at..at + 2], [0xA2, 0x01]);
    table[at] = 0xAA; // field 21
    case("table-other-field", TABLE, Some(&table));
    assert!(accepted.is_empty(), "accepted: {accepted:?}");

    // without the cache, the settings must say that nothing is corrected (as in MTBLS5861)
    let without_cache = |name: &str, settings: Option<&[u8]>| {
        open_edited(name, |c| {
            c.remove_stream(CACHE).unwrap();
            match settings {
                Some(b) => write_stream(c, SETTINGS, b),
                None => c.remove_stream(SETTINGS).unwrap(),
            }
        })
        .is_ok()
    };
    // {10: {20: {}}, 20: {20: {}}}: no reference ions
    let none = [0x52, 3, 0xA2, 0x01, 0, 0xA2, 0x01, 3, 0xA2, 0x01, 0];
    assert!(without_cache("cache-missing-none", Some(&none)));
    // {10: {20: {10: {}}}}: one
    let one = [0x52, 5, 0xA2, 0x01, 2, 0x52, 0];
    assert!(!without_cache("cache-missing-one", Some(&one)));
    assert!(!without_cache("cache-missing-unknown", None));
    assert!(!without_cache("cache-missing-unreadable", Some(&[0xFF; 8])));
}

fn varint(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
    out
}

fn read_varint(b: &[u8], i: &mut usize) -> u64 {
    let (mut v, mut shift) = (0, 0);
    loop {
        let c = b[*i];
        *i += 1;
        v |= u64::from(c & 0x7F) << shift;
        shift += 7;
        if c & 0x80 == 0 {
            return v;
        }
    }
}

/// The protocol-buffers message `b` with every varint field at `path` set to `value`.
fn with_varint(b: &[u8], path: &[u64], value: u64) -> Vec<u8> {
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let start = i;
        let key = read_varint(b, &mut i);
        let content = i;
        match key & 7 {
            0 => {
                read_varint(b, &mut i);
            }
            1 => i += 8,
            2 => i += read_varint(b, &mut i) as usize,
            w => panic!("wire type {w}"),
        }
        if key >> 3 != path[0] {
            out.extend(&b[start..i]);
            continue;
        }
        out.extend(varint(key));
        if path.len() == 1 {
            out.extend(varint(value));
        } else {
            let mut from = content;
            read_varint(b, &mut from);
            let inner = with_varint(&b[from..i], &path[1..], value);
            out.extend(varint(inner.len() as u64));
            out.extend(inner);
        }
    }
    out
}

/// An intensity divisor (field 140 of a scan event) that makes every intensity 0, or overflows
/// the scaling, is an error, not a panic or a spectrum of zeros.
#[test]
fn intensity_divisor_too_large_is_an_error() {
    if !present(&[&data().join(format!("{QTOF}.lcd"))]) {
        return;
    }
    const PARAMETERS: &str = "/QTFL RawData/Mass Parameters";
    let mut original = Vec::new();
    let mut c = cfb::open(data().join(format!("{QTOF}.lcd"))).unwrap();
    std::io::Read::read_to_end(&mut c.open_stream(PARAMETERS).unwrap(), &mut original).unwrap();
    let (header, message) = original.split_at(64);
    // the edit itself does not break the file
    assert_eq!(with_varint(message, &[120, 10, 141], 0), message);
    for divisor in [1 << 63, u64::MAX, 200 * u64::from(u32::MAX) + 1] {
        let edited = [header, &with_varint(message, &[120, 10, 140], divisor)].concat();
        let r = std::panic::catch_unwind(|| {
            let msd = open_edited("divisor", |c| write_stream(c, PARAMETERS, &edited))
                .map_err(|e| e.to_string())?;
            let list = msd.run.spectrum_list_ptr.unwrap();
            list.spectrum(0, true)
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
        let e = r
            .unwrap_or_else(|_| panic!("divisor {divisor} panics"))
            .expect_err("a spectrum of zeros");
        assert!(e.contains("intensity divisor"), "{divisor}: {e}");
    }
}

/// The numbers of a spectrum's or chromatogram's arrays.
fn arrays(ptrs: &[BinaryDataArrayPtr]) -> Vec<&[f64]> {
    ptrs.iter().map(|a| &a.data[..]).collect()
}
