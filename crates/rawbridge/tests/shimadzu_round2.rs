//! Single-quadrupole and triple-quadrupole SRM `.lcd` files against pwiz msconvert 3.0.26121
//! (ed8dc8a, Shimadzu vendor reader, docker + wine) output for the same files.
//!
//! Data (public; not committed): looked for under `$RAWBRIDGE_SHIMADZU_PUBLIC`, else
//! `~/Data/public/rawbridge/shimadzu`, as `<accession>/<name>.lcd` with the oracle beside it as
//! `<name>.pwiz-3.0.26121.mzML`; a missing file skips its test.
//! - MetaboLights MTBLS1960 `st.lcd`: LCMS-2020 single quadrupole, 2400 scans.
//! - PRIDE PXD041820 `6.lcd`, PXD080316 `Jurkat-cont.lcd`, PXD080393 `PRT_G495F-1F22.lcd`:
//!   LCMS-8060 scheduled MRM.
//!
//! Known differences, asserted here (docs/differences/reader-shimadzu.md):
//! - single quadrupole: no TIC chromatogram (the vendor's smoothing is not reproduced);
//! - SRM: segment numbers are rawbridge's own, so chromatogram ids and order differ; the
//!   transitions are matched by event and channel. Intensities are the stored counts; pwiz's
//!   SDK reports some points differently after a cycle-time change, and the exact share is
//!   pinned per file. pwiz writes a TIC for only some files; rawbridge always writes one (the
//!   per-block sum of stored intensities).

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

fn without_segment(id: &str) -> String {
    id.split(' ')
        .filter(|w| !w.starts_with("Segment="))
        .collect::<Vec<_>>()
        .join(" ")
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
        assert_eq!(
            without_segment(&o.identity.id),
            without_segment(&t.identity.id)
        );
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
        // the TIC: the same times; values are the stored sums
        let (ot, tt) = (
            ours_tic.get_time_array().unwrap().data.clone(),
            t.get_time_array().unwrap().data.clone(),
        );
        assert!(times_match(&ot, &tt), "TIC times differ");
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
        assert_eq!(r, (143, 16377, 14839));
    }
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
        assert_eq!(r, (113, 21041, 20432));
    }
}

#[test]
fn srm_pxd080316() {
    if let Some(r) = public_srm("PXD080316", "Jurkat-cont") {
        assert_eq!(r, (336, 92288, 75127));
    }
}

#[test]
fn srm_pxd080393() {
    if let Some(r) = public_srm("PXD080393", "PRT_G495F-1F22") {
        assert_eq!(r, (1887, 130089, 129902));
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
        warnings.iter().any(|w| w.contains("not an LCMS-8050")),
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
