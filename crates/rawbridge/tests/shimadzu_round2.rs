//! Single-quadrupole and triple-quadrupole SRM `.lcd` files against pwiz msconvert 3.0.26121
//! (ed8dc8a, Shimadzu vendor reader, docker + wine) output for the same files.
//!
//! Data (public; not committed): looked for under `$RAWBRIDGE_SHIMADZU_PUBLIC`, else
//! `~/Data/public/rawbridge/shimadzu`, as `<accession>/<name>.lcd` with the oracle beside it as
//! `<name>.pwiz-3.0.26121.mzML`; a missing file skips its test.
//! - MetaboLights MTBLS1960 `st.lcd`: LCMS-2020 single quadrupole, 2400 scans.
//! - PRIDE PXD041820 `6.lcd`, PXD080316 `Jurkat-cont.lcd`, PXD080393 `PRT_G495F-1F22.lcd`:
//!   LCMS-8060 scheduled MRM.
//! - MTBLS16604, MSV000100356, MTBLS14423 and MTBLS2376: SRM with other smoothing settings, and
//!   `smoothing-synthetic`: edited copies of the MTBLS14423 file.
//! - the files of `srm_random_files`, drawn at random.
//!
//! Known differences, asserted here (docs/differences/reader-shimadzu.md):
//! - single quadrupole: no TIC chromatogram (the vendor's smoothing is not reproduced);
//! - SRM: pwiz writes a TIC for only some files; rawbridge always writes one. Everything else is
//!   equal: ids, order, times, intensities and the TIC where pwiz has one.

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::shimadzu::ReaderShimadzu;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn root() -> PathBuf {
    std::env::var_os("RAWBRIDGE_SHIMADZU_PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join("Data/public/rawbridge/shimadzu")
        })
}

fn pwiz_fixtures() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(
        ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Shimadzu/Reader_Shimadzu_Test.data",
    )
}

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

fn read(lcd: &Path) -> MSData {
    ReaderShimadzu
        .read(lcd.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .expect("read .lcd")
}

fn assert_metadata(ours: &MSData, theirs: &MSData) {
    assert_eq!(
        ours.file_description.file_content.cv_params,
        theirs.file_description.file_content.cv_params
    );
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    let (a, b) = (
        &ours.instrument_configuration_ptrs[0],
        &theirs.instrument_configuration_ptrs[0],
    );
    assert_eq!(a.cv_params, b.cv_params);
    let comps = |ic: &InstrumentConfiguration| {
        ic.component_list
            .iter()
            .map(|c| c.cv_params.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(comps(a), comps(b));
}

#[test]
fn single_quadrupole_mtbls1960() {
    let lcd = root().join("MTBLS1960/st.lcd");
    let reference = root().join("MTBLS1960/st.pwiz-3.0.26121.mzML");
    if !present(&[&lcd, &reference]) {
        return;
    }
    let ours = read(&lcd);
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    let (a, b) = (
        ours.run.spectrum_list_ptr.as_deref().unwrap(),
        theirs.run.spectrum_list_ptr.as_deref().unwrap(),
    );
    assert_eq!(a.size(), 2400);
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(a, b, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{} spectra differ, first ours={:?} reference={:?}",
        ab.spectra.len(),
        ab.spectra.first().map(|s| format!("{s:?}")),
        ba.spectra.first().map(|s| format!("{s:?}")),
    );
    // the spectra hold centroids only; their number is stated without reading them too
    for i in 0..a.size() {
        let points = |peaks| a.spectrum(i, peaks).unwrap().default_array_length;
        assert_eq!(points(false), points(true), "{i}");
    }
    assert_metadata(&ours, &theirs);
    // the TIC is left out (documented difference)
    assert_eq!(ours.run.chromatogram_list_ptr.as_ref().unwrap().size(), 0);
}

/// (event, channel) of an `SRM SIC ... Channel=c Event=e ...` id.
fn event_channel(id: &str) -> (u32, u32) {
    let field = |name: &str| -> u32 {
        let start = id.find(name).unwrap() + name.len();
        id[start..].split(' ').next().unwrap().parse().unwrap()
    };
    (field("Event="), field("Channel="))
}

/// Checks an SRM file; returns (transitions, points, points whose intensity equals pwiz's).
/// `f32_times`: the reference stores 32-bit time arrays (pwiz's own fixture).
fn check_srm(lcd: &Path, reference: &Path, f32_times: bool) -> Option<(usize, usize, usize)> {
    if !present(&[lcd, reference]) {
        return None;
    }
    let ours = read(lcd);
    let theirs = rawbridge_formats::mzml::read::read_mzml(reference).unwrap();
    assert_metadata(&ours, &theirs);
    assert_eq!(
        ours.run.spectrum_list_ptr.as_ref().map_or(0, |s| s.size()),
        0
    );
    let ocl = ours.run.chromatogram_list_ptr.as_deref().unwrap();
    let tcl = theirs.run.chromatogram_list_ptr.as_deref().unwrap();

    let mut theirs_by_key: HashMap<(u32, u32), ChromatogramPtr> = HashMap::new();
    let mut theirs_tic = None;
    for i in 0..tcl.size() {
        let c = tcl.chromatogram(i, true).unwrap();
        if c.identity.id == "TIC" {
            theirs_tic = Some(c);
        } else {
            assert!(
                theirs_by_key
                    .insert(event_channel(&c.identity.id), c)
                    .is_none()
            );
        }
    }
    let ours_tic = ocl.chromatogram(0, true).unwrap();
    assert_eq!(ours_tic.identity.id, "TIC");
    assert_eq!(ocl.size() - 1, theirs_by_key.len(), "transition count");

    // ours, renamed and reordered to the reference, with the counted intensities copied over
    // so that the strict diff checks everything else (ids up to the segment, Q1, Q3, CE,
    // polarity, activation, times)
    let times_match = |a: &[f64], b: &[f64]| {
        a.len() == b.len()
            && a.iter().zip(b).all(|(&x, &y)| {
                if f32_times {
                    x as f32 as f64 == y
                } else {
                    x == y
                }
            })
    };
    let (mut points, mut exact) = (0, 0);
    let mut normalized = vec![None; tcl.size()];
    let theirs_index: HashMap<String, usize> = (0..tcl.size())
        .map(|i| (tcl.chromatogram_identity(i).unwrap().id.clone(), i))
        .collect();
    for i in 1..ocl.size() {
        let o = ocl.chromatogram(i, true).unwrap();
        let t = &theirs_by_key[&event_channel(&o.identity.id)];
        // msconvert leaves the TIC out of some files; the transitions keep its order
        let index = i - usize::from(theirs_tic.is_none());
        assert_eq!(o.identity.id, t.identity.id);
        assert_eq!(index, t.identity.index);
        let (ot, oy) = (
            o.get_time_array().unwrap().data.clone(),
            o.get_intensity_array().unwrap().data.clone(),
        );
        let (tt, ty) = (
            t.get_time_array().unwrap().data.clone(),
            t.get_intensity_array().unwrap().data.clone(),
        );
        assert!(times_match(&ot, &tt), "{}: times differ", t.identity.id);
        points += oy.len();
        exact += oy.iter().zip(&ty).filter(|(a, b)| a == b).count();
        let mut c = (*o).clone();
        c.identity = t.identity.clone();
        c.set_time_intensity_arrays(&tt, &ty, UO_second, MS_number_of_detector_counts)
            .unwrap();
        normalized[theirs_index[&t.identity.id]] = Some(Arc::new(c));
    }
    if let Some(t) = &theirs_tic {
        // the TIC: the same times and values
        let (ot, tt) = (
            ours_tic.get_time_array().unwrap().data.clone(),
            t.get_time_array().unwrap().data.clone(),
        );
        if lcd.to_str().unwrap().contains("smoothing-synthetic") {
            // the edited copies keep the original's stored TIC, which pwiz reads, and blocks of
            // different events can overlap in time
            let mut ot = ot.to_vec();
            ot.sort_by(f64::total_cmp);
            ot.dedup();
            assert!(times_match(&ot, &tt), "TIC times differ");
        } else {
            assert!(times_match(&ot, &tt), "TIC times differ");
            assert_eq!(
                ours_tic.get_intensity_array().unwrap().data,
                t.get_intensity_array().unwrap().data,
                "TIC values differ"
            );
        }
        let mut c = (*ours_tic).clone();
        c.set_time_intensity_arrays(
            &tt,
            &t.get_intensity_array().unwrap().data,
            UO_second,
            MS_number_of_detector_counts,
        )
        .unwrap();
        normalized[theirs_index["TIC"]] = Some(Arc::new(c));
    }
    let normalized = ChromatogramListSimple {
        chromatograms: normalized.into_iter().map(Option::unwrap).collect(),
        dp: None,
    };
    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(&normalized, tcl, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "chromatograms differ: ours={:?} reference={:?}",
        ab.chromatograms.first().map(|c| format!("{c:?}")),
        ba.chromatograms.first().map(|c| format!("{c:?}")),
    );
    Some((theirs_by_key.len(), points, exact))
}

#[test]
fn srm_pwiz_fixture() {
    let name = "20140312_六mix_column_1 (scheduled) 一个试";
    let d = pwiz_fixtures();
    if let Some(r) = check_srm(
        &d.join(format!("{name}.lcd")),
        &d.join(format!("{name}.mzML")),
        true,
    ) {
        assert_eq!(r, (143, 16377, 16377));
    }
}

/// SRM data as spectra are not supported, so no setting offers them and the read report names none.
#[test]
fn srm_report_names_no_setting() {
    assert!(serde_json::from_str::<rawbridge::Settings>(r#"{"shimadzu": {}}"#).is_err());
    let lcd = pwiz_fixtures().join("20140312_六mix_column_1 (scheduled) 一个试.lcd");
    if !present(&[&lcd]) {
        return;
    }
    let report = rawbridge::open(&lcd).unwrap().read_report();
    let excluded: Vec<_> = report.excluded.iter().collect();
    let [(why, 143)] = excluded[..] else {
        panic!("{excluded:?}");
    };
    assert!(why.contains("SRM/MRM transitions"), "{why}");
    assert!(!why.contains("srm_as_spectra"), "{why}");
}

fn public_srm(accession: &str, name: &str) -> Option<(usize, usize, usize)> {
    let d = root().join(accession);
    check_srm(
        &d.join(format!("{name}.lcd")),
        &d.join(format!("{name}.pwiz-3.0.26121.mzML")),
        false,
    )
}

#[test]
fn srm_pxd041820() {
    if let Some(r) = public_srm("PXD041820", "6") {
        assert_eq!(r, (113, 21041, 21041));
    }
}

#[test]
fn srm_pxd080316() {
    if let Some(r) = public_srm("PXD080316", "Jurkat-cont") {
        assert_eq!(r, (336, 92288, 92288));
    }
}

#[test]
fn srm_pxd080393() {
    if let Some(r) = public_srm("PXD080393", "PRT_G495F-1F22") {
        assert_eq!(r, (1887, 130089, 130089));
    }
}

/// Random public files. Negative polarity (all but MTBLS15755), both polarities, scheduled
/// windows with one start time, record version 22 (MTBLS14566), a last gap of 4 ms that limits
/// the smoothing (MTBLS15755), an instrument name pwiz does not know (MSV000085811) and an
/// LCMS-8040 file of an older LabSolutions, with uncompressed blocks and no parameters stream
/// (MSV000079642).
#[test]
fn srm_random_files() {
    for (accession, name, counts) in [
        ("MTBLS700", "nd17", (16, 7924)),
        ("MTBLS15755", "CE_OP1_02", (319, 225475)),
        (
            "MSV000085811",
            "14.07.2017_1035_NPGE_rabbit_pyr_64_013",
            (27, 77883),
        ),
        ("MSV000080304", "Fragilis_22.07.15_B+_neg", (166, 140130)),
        (
            "MSV000099582",
            "08.04.2025_2102_Oxilipine_Sample_PEX_2__401_2",
            (194, 119023),
        ),
        ("MTBLS12691", "20210325_055", (257, 116338)),
        ("MTBLS14566", "exercise6_rep2", (263, 148940)),
        (
            "MSV000079642",
            "control_laboratory_MG_S6_strain_2",
            (100, 18765),
        ),
    ] {
        if let Some((transitions, points, exact)) = public_srm(accession, name) {
            assert_eq!((transitions, points), counts, "{accession}");
            assert_eq!(exact, points, "{accession}");
        }
    }
}

/// Files smoothed over more than the default 1 s and one pass, and record version 7
/// (MTBLS14423, MTBLS2376). MTBLS16604 also has three saturated points, stored with the top bit
/// set.
#[test]
fn srm_smoothing_settings() {
    for (accession, name, counts) in [
        ("MTBLS16604", "20231020-JanSampleD_10222023_069", (21, 5825)),
        ("MSV000100356", "Std-DiD-LCMS-ESIpos", (1, 2330)),
        ("MTBLS14423", "100-w1", (6, 2912)),
        ("MTBLS2376", "75182484", (59, 13846)),
    ] {
        if let Some((transitions, points, exact)) = public_srm(accession, name) {
            assert_eq!((transitions, points), counts, "{accession}");
            assert_eq!(exact, points, "{accession}");
        }
    }
}

/// Copies of MTBLS14423 with chosen times, intensities and smoothing settings, made to show each
/// rule: spikes and random counts at uneven times, spacings at and around half the width, almost
/// even spacing, several passes, smoothing off (`s2j`), no settings at all (`s4del`), one very short
/// gap (`s5`, `s6`), a last gap that changes the next pass (`s7`) and dense points (`s8`).
/// `syn.py` and `s1.py` to `s8.py` beside the files make them.
#[test]
fn srm_smoothing_rules() {
    for name in [
        "s1b", "s1d", "s2e", "s2g", "s2h", "s2i", "s2j", "s2k", "s4del", "s5b", "s5d", "s6head4",
        "s6mid4", "s6g4u100", "s7a", "s7c", "s7e", "s8a", "s8c", "s8d", "s8e",
    ] {
        if let Some(r) = public_srm("smoothing-synthetic", name) {
            assert_eq!(r, (6, 2912, 2912), "{name}");
        }
    }
}

/// Smoothing settings that cannot be applied give the stored counts and one warning.
#[test]
fn srm_with_unusable_smoothing_settings_is_read() {
    const SETTINGS: &str = "/Mass Data Processing/Peak Picking Parameter";
    let source = root().join("MTBLS14423/100-w1.lcd");
    if !present(&[&source]) {
        return;
    }
    let stored = rawbridge_shimadzu::SrmFile::open(&source).unwrap();
    // an unknown mode, and a stream too short for the settings
    for (mode, len) in [(2, None), (1, Some(50))] {
        let (edited, warnings) = read_edited(&source, |c| {
            let mut b = Vec::new();
            std::io::Read::read_to_end(&mut c.open_stream(SETTINGS).unwrap(), &mut b).unwrap();
            b[48] = mode;
            b.truncate(len.unwrap_or(b.len()));
            let mut s = c.create_stream(SETTINGS).unwrap();
            std::io::Write::write_all(&mut s, &b).unwrap();
        });
        let about: Vec<_> = warnings
            .iter()
            .filter(|w| w.contains("hold the stored counts"))
            .collect();
        assert_eq!(about.len(), 1, "{warnings:?}");
        let list = edited.run.chromatogram_list_ptr.unwrap();
        for i in 0..stored.transitions().len() {
            let c = list.chromatogram(i + 1, true).unwrap();
            assert_eq!(
                &c.get_intensity_array().unwrap().data[..],
                stored.chromatogram(i).unwrap().1
            );
        }
    }
}

/// pwiz ignores a post-acquisition mass correction in quadrupole files (docs/differences/
/// reader-shimadzu.md), so one changes nothing here either. It is a correction of flight times.
#[test]
fn quadrupole_mass_correction_is_ignored() {
    const CACHE: &str = "/Mass Data Load Format/Mass Correction Cache";
    // {30: {10: {10: {10: 0.0, 20: 1.05}}, 20: the same}}
    let mut polarity = vec![0x52, 19, 0x51];
    polarity.extend(0f64.to_le_bytes());
    polarity.extend([0xA1, 0x01]);
    polarity.extend(1.05f64.to_le_bytes());
    let mut cache = vec![0xF2, 0x01, 47, 0x52, 21];
    cache.extend(&polarity);
    cache.extend([0xA2, 0x01, 21]);
    cache.extend(&polarity);

    for file in ["MTBLS1960/st.lcd", "PXD080393/PRT_G495F-1F22.lcd"] {
        let source = root().join(file);
        if !present(&[&source]) {
            continue;
        }
        let path =
            std::env::temp_dir().join(format!("rb-lcd-quad-corr-{}.lcd", std::process::id()));
        std::fs::copy(&source, &path).unwrap();
        {
            let mut c = cfb::open_rw(&path).unwrap();
            c.create_storage_all(Path::new(CACHE).parent().unwrap())
                .unwrap();
            std::io::Write::write_all(&mut c.create_stream(CACHE).unwrap(), &cache).unwrap();
        }
        let (plain, corrected) = (read(&source), read(&path));
        std::fs::remove_file(&path).unwrap();

        let (a, b) = (
            plain.run.spectrum_list_ptr.as_deref().unwrap(),
            corrected.run.spectrum_list_ptr.as_deref().unwrap(),
        );
        let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
        diff_spectrum_list(a, b, &mut ab, &mut ba, &diff_config()).unwrap();
        assert!(ab.spectra.is_empty() && ba.spectra.is_empty(), "{file}");
        let (a, b) = (
            plain.run.chromatogram_list_ptr.as_deref().unwrap(),
            corrected.run.chromatogram_list_ptr.as_deref().unwrap(),
        );
        assert!(a.size() + plain.run.spectrum_list_ptr.as_ref().unwrap().size() > 0);
        let (mut ab, mut ba) = (
            ChromatogramListSimple::default(),
            ChromatogramListSimple::default(),
        );
        diff_chromatogram_list(a, b, &mut ab, &mut ba, &diff_config()).unwrap();
        assert!(
            ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
            "{file}"
        );
    }
}

/// Reads a copy of `source` after `edit`, with the reader's warnings.
fn read_edited(
    source: &Path,
    edit: impl FnOnce(&mut cfb::CompoundFile<std::fs::File>),
) -> (MSData, Vec<String>) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("rb-lcd-extras-{n}-{}.lcd", std::process::id()));
    std::fs::copy(source, &path).unwrap();
    edit(&mut cfb::open_rw(&path).unwrap());
    let (msd, warnings) = rawbridge_msdata::warning::collect(|| read(&path));
    let _ = std::fs::remove_file(&path);
    (msd, warnings)
}

/// Another single quadrupole than the LCMS-2020 keeps its method elsewhere. Only the scan window
/// comes from the method; and the system name is a label.
#[test]
fn a_quadrupole_file_without_method_or_system_name_is_read() {
    let source = root().join("MTBLS1960/st.lcd");
    if !present(&[&source]) {
        return;
    }
    let plain = read(&source);
    let (edited, warnings) = read_edited(&source, |c| {
        c.remove_stream("/GUMM_Information/ShimadzuLCMS2020.1/GUC.1.METHOD")
            .unwrap();
        c.remove_stream("/GUMM_Information/GUMMSubStg/SystemInformation")
            .unwrap();
    });
    let has = |text: &str| warnings.iter().filter(|w| w.contains(text)).count();
    assert_eq!(
        has("scan windows left out: no /GUMM_Information"),
        1,
        "{warnings:?}"
    );
    assert_eq!(has("unable to parse instrument model"), 1, "{warnings:?}");
    let (a, b) = (
        plain.run.spectrum_list_ptr.unwrap(),
        edited.run.spectrum_list_ptr.unwrap(),
    );
    assert_eq!((a.size(), b.size()), (2400, 2400));
    for i in 0..a.size() {
        let (a, b) = (a.spectrum(i, true).unwrap(), b.spectrum(i, true).unwrap());
        assert_eq!(
            arrays(&a.binary_data_array_ptrs),
            arrays(&b.binary_data_array_ptrs)
        );
        assert_eq!(a.scan_list.scans[0].scan_windows.len(), 1);
        assert!(b.scan_list.scans[0].scan_windows.is_empty());
    }
}

/// A triple quadrupole without the LCMS-8050/8060 method storage: every block is checked anyway.
#[test]
fn an_srm_file_of_another_model_is_read() {
    let source = root().join("PXD080393/PRT_G495F-1F22.lcd");
    if !present(&[&source]) {
        return;
    }
    let plain = read(&source).run.chromatogram_list_ptr.unwrap();
    let (edited, warnings) = read_edited(&source, |c| {
        c.remove_storage_all("/GUMM_Information/ShimadzuLCMS3030.1")
            .unwrap();
    });
    assert!(
        warnings.iter().any(|w| w.contains("not an LCMS-8040")),
        "{warnings:?}"
    );
    let edited = edited.run.chromatogram_list_ptr.unwrap();
    assert_eq!(plain.size(), edited.size());
    for i in 0..plain.size() {
        let (a, b) = (
            plain.chromatogram(i, true).unwrap(),
            edited.chromatogram(i, true).unwrap(),
        );
        assert_eq!(a.identity.id, b.identity.id);
        assert_eq!(
            arrays(&a.binary_data_array_ptrs),
            arrays(&b.binary_data_array_ptrs)
        );
    }
}

/// The numbers of a spectrum's or chromatogram's arrays.
fn arrays(ptrs: &[BinaryDataArrayPtr]) -> Vec<&[f64]> {
    ptrs.iter().map(|a| &a.data[..]).collect()
}
