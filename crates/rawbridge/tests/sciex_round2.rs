// SCIEX acquisition modes added in round 2, against ProteoWizard msconvert 3.0.26121 (docker
// image `proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a`) on the
// same public files. The inputs are not in the repository; each case is skipped when its
// .wiff, .wiff.scan or oracle output is missing. Inputs under
// ~/Data/public/rawbridge/sciex/<accession>/, oracle output under <accession>/oracle/: a whole
// conversion in `default-<file stem>/` (one mzML per sample, named by run id) or a pwiz
// `--filter "index A-B"` slice in `index-A-B/` (see docs/differences/reader-sciex.md, Parity).

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::sciex::ReaderABI;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn root() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| PathBuf::from(h).join("Data/public/rawbridge/sciex"))
}

fn present(paths: &[&Path]) -> bool {
    let ok = paths.iter().all(|p| p.is_file());
    if !ok {
        require_fixtures::skip(format!("missing one of {paths:?}"));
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

/// The only `.mzML` in `dir`.
fn oracle_in(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|x| x == "mzML"))
}

fn input(accession: &str, wiff: &str) -> Option<PathBuf> {
    let w = root()?.join(accession).join(wiff);
    let scan = PathBuf::from(format!("{}.scan", w.display()));
    present(&[&w, &scan]).then_some(w)
}

/// Run metadata and every chromatogram of `ours` against `theirs`.
fn assert_header_and_chromatograms(ours: &MSData, theirs: &MSData, what: &str) {
    assert_eq!(ours.run.id, theirs.run.id, "{what}");
    assert_eq!(
        ours.run.start_time_stamp, theirs.run.start_time_stamp,
        "{what}"
    );
    assert_eq!(
        ours.instrument_configuration_ptrs[0].params.cv_params,
        theirs.instrument_configuration_ptrs[0].params.cv_params,
        "{what}"
    );
    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(
        ours.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        &mut ab,
        &mut ba,
        &diff_config(),
    )
    .unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "{what}: {} chromatograms differ, first ours={:?} oracle={:?}",
        ab.chromatograms.len(),
        ab.chromatograms.first().map(|c| c.id().to_string()),
        ba.chromatograms.first().map(|c| c.id().to_string()),
    );
}

/// What a diff kept of a spectrum: its id, parameters, scans, precursors and array lengths.
fn sketch(s: Option<&SpectrumPtr>) -> String {
    let Some(s) = s else {
        return "none".into();
    };
    format!(
        "{} params={:?} scans={:?} precursors={:?} arrays={:?}",
        s.id(),
        s.params,
        s.scan_list,
        s.precursors,
        s.binary_data_array_ptrs
            .iter()
            .map(|a| a.data.len())
            .collect::<Vec<_>>()
    )
}

fn assert_spectra(a: &dyn SpectrumList, b: &dyn SpectrumList, what: &str) {
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(a, b, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{what}: {} spectra differ\nours:   {}\noracle: {}",
        ab.spectra.len(),
        sketch(ab.spectra.first()),
        sketch(ba.spectra.first()),
    );
}

/// Run 0 of `wiff` against the oracle slice `index first..=last`: header, every chromatogram,
/// and the slice's spectra (pwiz's index filter renumbers them from 0). `last_slice`: the slice
/// reaches the end of the spectrum list.
fn slice_case(accession: &str, wiff: &str, first: usize, last: usize, last_slice: bool) {
    let Some(wiff) = input(accession, wiff) else {
        return;
    };
    let dir = wiff
        .parent()
        .unwrap()
        .join(format!("oracle/index-{first}-{last}"));
    let Some(reference) = oracle_in(&dir) else {
        require_fixtures::skip(format!("no oracle mzML in {}", dir.display()));
        return;
    };
    let ours = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .expect("read .wiff");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read oracle slice");
    let what = reference.display().to_string();
    assert_header_and_chromatograms(&ours, &theirs, &what);
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!(b.size(), last + 1 - first, "{what}: slice size");
    assert!(last < a.size(), "{what}: {} spectra", a.size());
    if last_slice {
        assert_eq!(a.size(), last + 1, "{what}: spectra past the oracle's last");
    }
    // The one known difference: on some SWATH records that store no base-peak position pwiz
    // writes the m/z of TDC bin 0 (below 1, e.g. 1.03101711142e-04) as the base peak m/z, by a
    // rule not found (docs/differences/reader-sciex.md); that parameter is left out of the diff
    // on those spectra only, on both sides.
    let is_bin0 = |s: &Spectrum| {
        s.params
            .cv_params
            .iter()
            .any(|p| p.cvid == MS_base_peak_m_z && p.value.parse::<f64>().is_ok_and(|v| v < 1.0))
    };
    let (mut subset, mut oracle) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    let mut bin0 = 0;
    for k in 0..b.size() {
        let mut s = (*a.spectrum(first + k, true).unwrap()).clone();
        let mut t = (*b.spectrum(k, true).unwrap()).clone();
        s.identity.index = k;
        if is_bin0(&t) {
            bin0 += 1;
            s.params.cv_params.retain(|p| p.cvid != MS_base_peak_m_z);
            t.params.cv_params.retain(|p| p.cvid != MS_base_peak_m_z);
        }
        subset.spectra.push(Arc::new(s));
        oracle.spectra.push(Arc::new(t));
    }
    eprintln!("{what}: {bin0} spectra with pwiz's bin-0 base peak m/z");
    assert!(bin0 * 5 < b.size(), "{what}: {bin0} bin-0 base peaks");
    assert_spectra(&subset, &oracle, &what);
}

/// Every run of `wiff` against the whole default conversion in `oracle/default-<stem>/`, one
/// mzML per sample named by run id; returns the number of runs compared.
fn whole_case(accession: &str, wiff: &str, cfg: &ReaderConfig) -> usize {
    whole_case_except(accession, wiff, cfg, &[])
}

/// [`whole_case`], where the runs in `failing` (0-based) must fail to read, as they do under
/// pwiz (a sample without a scan index); returns the number of runs compared.
fn whole_case_except(accession: &str, wiff: &str, cfg: &ReaderConfig, failing: &[usize]) -> usize {
    let Some(wiff) = input(accession, wiff) else {
        return 0;
    };
    let stem = wiff.file_stem().unwrap().to_string_lossy().into_owned();
    let dir = wiff
        .parent()
        .unwrap()
        .join(format!("oracle/default-{stem}"));
    if !dir.is_dir() {
        require_fixtures::skip(format!("no oracle output in {}", dir.display()));
        return 0;
    }
    let path = wiff.to_str().unwrap();
    let runs = ReaderABI.run_count(path, &[]).expect("run count");
    let mut seen: std::collections::HashMap<String, usize> = Default::default();
    let mut compared = 0;
    for run in 0..runs {
        if failing.contains(&run) {
            assert!(
                ReaderABI.read(path, &[], run, cfg).is_err(),
                "{path} run {run} should fail to read"
            );
            continue;
        }
        compared += 1;
        let ours = ReaderABI
            .read(path, &[], run, cfg)
            .unwrap_or_else(|e| panic!("{path} run {run}: {e}"));
        // msconvert names the k-th run with an id already written "<id> (k).mzML".
        let k = seen.entry(ours.run.id.clone()).or_default();
        *k += 1;
        let file = if *k == 1 {
            format!("{}.mzML", ours.run.id)
        } else {
            format!("{} ({k}).mzML", ours.run.id)
        };
        let reference = dir.join(file);
        let theirs = rawbridge_formats::mzml::read::read_mzml(&reference)
            .unwrap_or_else(|e| panic!("{}: {e}", reference.display()));
        // msconvert also gives the run of a repeated id that name; the reader does not.
        let mut ours = ours;
        if *k > 1 {
            ours.run.id = format!("{} ({k})", ours.run.id);
        }
        let what = reference.display().to_string();
        assert_header_and_chromatograms(&ours, &theirs, &what);
        assert_spectra(
            ours.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
            theirs.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
            &what,
        );
    }
    compared
}

// Analyst TF SWATH with rolling collision energy: PXD066161 `SWATH_mFPE_no_15.wiff` (TripleTOF
// 6600, Analyst TF, positive, 1 TOF MS + 100 variable windows, per-window CE 22.08..., spread 5).
#[test]
fn analyst_tf_swath_rolling_ce_start() {
    slice_case("PXD066161", "SWATH_mFPE_no_15.wiff", 0, 299, false);
}

#[test]
fn analyst_tf_swath_rolling_ce_middle() {
    slice_case("PXD066161", "SWATH_mFPE_no_15.wiff", 40000, 40299, false);
}

#[test]
fn analyst_tf_swath_rolling_ce_end() {
    slice_case("PXD066161", "SWATH_mFPE_no_15.wiff", 87570, 87869, true);
}

// Negative SWATH: MTBLS851 `fresh_Mar1_neg.wiff` (TripleTOF 5600, Analyst TF 1.6, negative, 1
// TOF MS + 48 windows, CE -45 with spread 35, two or three mass ranges per experiment).
#[test]
fn negative_swath_start() {
    slice_case("MTBLS851", "fresh_Mar1_neg.wiff", 0, 299, false);
}

#[test]
fn negative_swath_middle() {
    slice_case("MTBLS851", "fresh_Mar1_neg.wiff", 30000, 30299, false);
}

#[test]
fn negative_swath_end() {
    slice_case("MTBLS851", "fresh_Mar1_neg.wiff", 59164, 59463, true);
}

/// `wiff` is refused with an `Unsupported` error whose text contains `why`.
fn refused(accession: &str, wiff: &str, why: &str) {
    let Some(wiff) = input(accession, wiff) else {
        return;
    };
    match ReaderABI.read(wiff.to_str().unwrap(), &[], 0, &ReaderConfig::default()) {
        Err(rawbridge_msdata::io::Error::Unsupported(m)) => {
            assert!(
                m.contains(why),
                "{}: refused for another reason: {m}",
                wiff.display()
            )
        }
        Err(e) => panic!("{}: not an Unsupported error: {e}", wiff.display()),
        Ok(_) => panic!("{}: read, but it should be refused", wiff.display()),
    }
}

// Negative MRM, unscheduled: ZEN22807392 `Data_1_4-HNE_SWY_CRFD_20.wiff` (QTRAP 5500, 20
// samples, 51 transitions, CE -50..; Zenodo, CC BY 4.0).
#[test]
fn negative_mrm_qtrap_5500() {
    whole_case(
        "ZEN22807392",
        "Data_1_4-HNE_SWY_CRFD_20.wiff",
        &ReaderConfig::default(),
    );
}

// Negative MRM, unscheduled: MTBLS143 `51803_R016_GL_LU_20121121.wiff` (QTRAP 6500, 60 samples,
// 104 transitions; MetaboLights).
#[test]
fn negative_mrm_qtrap_6500() {
    whole_case(
        "MTBLS143",
        "51803_R016_GL_LU_20121121.wiff",
        &ReaderConfig::default(),
    );
}

// Polarity switching with scheduled MRM (sMRM Pro, stored windows per experiment): MTBLS14720
// `e11.wiff` (QTRAP 6500+, experiment 1 negative with 78 transitions, experiment 2 positive
// with 2; CC0).
#[test]
fn polarity_switching_scheduled_mrm() {
    whole_case("MTBLS14720", "e11.wiff", &ReaderConfig::default());
}

#[test]
fn polarity_switching_srm_as_spectra_fails_closed() {
    let Some(wiff) = input("MTBLS14720", "e11.wiff") else {
        return;
    };
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    assert!(
        ReaderABI
            .read(wiff.to_str().unwrap(), &[], 0, &cfg)
            .is_err()
    );
}

// Scheduled MRM without stored windows (the chromatograms' extent follows the method's windows
// and the data): ZEN7845394 `QC-1.wiff` (QTRAP 6500+, 226 positive and 208 negative
// transitions), PXD005017 (QTRAP 4500, 740 transitions, no `MassRangeExEx`) and MTBLS14273
// `001_Blank_1.wiff` (SCIEX Triple Quad 7500; two scheduled experiments with per-transition
// windows, then an unscheduled one). Every chromatogram, strict.
#[test]
fn scheduled_mrm_method_windows_qtrap_6500() {
    whole_case("ZEN7845394", "QC-1.wiff", &ReaderConfig::default());
}

const PXD005017: &str = "Mix-moss_20160630_sMRM_6minWindow_30minGrad_60minTotal_3ulinj_01.wiff";

#[test]
fn scheduled_mrm_method_windows_qtrap_4500() {
    whole_case("PXD005017", PXD005017, &ReaderConfig::default());
}

/// `--srmAsSpectra` on the same file: a spectrum of every transition for each cycle with counts.
#[test]
fn scheduled_mrm_method_windows_srm_as_spectra() {
    let Some(wiff) = input("PXD005017", PXD005017) else {
        return;
    };
    let dir = wiff.parent().unwrap().join("oracle/srmasspectra");
    let Some(reference) = oracle_in(&dir) else {
        require_fixtures::skip(format!("no oracle mzML in {}", dir.display()));
        return;
    };
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    let ours = ReaderABI
        .read(wiff.to_str().unwrap(), &[], 0, &cfg)
        .expect("read .wiff");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read oracle");
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    assert_eq!((a.size(), b.size()), (718, 718));
    assert_spectra(a.as_ref(), b.as_ref(), "PXD005017 srmAsSpectra");
}

#[test]
fn scheduled_mrm_method_windows_triple_quad_7500() {
    whole_case("MTBLS14273", "001_Blank_1.wiff", &ReaderConfig::default());
}

// Several acquisition methods in one file, each sample naming its own in SampleTable, and
// single-experiment Q1 and product ion scans: MTBLS15115 `C13-AKG-NEG.wiff` (+ scan; QTRAP 5500,
// Analyst; 7 samples on 7 methods: 3 Q1 scans, 2 product ion scans, 2 MRM; MetaboLights, CC0).
// Every chromatogram and spectrum of every run, strict.
#[test]
fn per_sample_methods_q1_and_product_ion_scans() {
    assert_eq!(
        whole_case("MTBLS15115", "C13-AKG-NEG.wiff", &ReaderConfig::default()),
        if input("MTBLS15115", "C13-AKG-NEG.wiff").is_some() {
            7
        } else {
            0
        }
    );
}

// Precursor ion and neutral loss scans: MTBLS143 `51803_R014_SGN_PL_20121126.wiff` (+ scan;
// QTRAP 5500, Analyst, negative; 66 samples on 3 methods, each 50 precursor ion experiments then
// one neutral loss; MetaboLights, CC0). Every chromatogram and spectrum of every run, strict;
// samples 2 and 34 have no scan index and fail, as under pwiz (no oracle output for them).
#[test]
fn precursor_ion_and_neutral_loss_scans() {
    let wiff = "51803_R014_SGN_PL_20121126.wiff";
    assert_eq!(
        whole_case_except("MTBLS143", wiff, &ReaderConfig::default(), &[1, 33]),
        if input("MTBLS143", wiff).is_some() {
            64
        } else {
            0
        }
    );
}

// MTBLS143 `51803_R014_SGP_PL_20121126.wiff` (QTRAP 5500, positive precursor ion and neutral
// loss scans over several periods) stays refused.
#[test]
fn positive_precursor_ion_methods_are_refused() {
    refused("MTBLS143", "51803_R014_SGP_PL_20121126.wiff", "");
}

/// m/z bound for QTRAP ion-trap scans (lead's call, 2026-12-21): pwiz's m/z arithmetic is not
/// reproduced exactly (on one QTRAP 6500+ file every m/z is 0.001 below the grid), and these
/// are unit-resolution scans. Everything else is compared strictly.
const QTRAP_MZ_BOUND: f64 = 0.002;

/// Every run of `wiff` against the default conversion, spectra compared with m/z (array and
/// base peak m/z) within `bound` and everything else strictly. Returns (runs, max |m/z diff|).
fn whole_case_mz(accession: &str, wiff: &str, bound: f64) -> (usize, f64) {
    let Some(wiff) = input(accession, wiff) else {
        return (0, 0.0);
    };
    let stem = wiff.file_stem().unwrap().to_string_lossy().into_owned();
    let dir = wiff
        .parent()
        .unwrap()
        .join(format!("oracle/default-{stem}"));
    let path = wiff.to_str().unwrap();
    let runs = ReaderABI.run_count(path, &[]).expect("run count");
    let mut max_diff = 0.0f64;
    for run in 0..runs {
        let ours = ReaderABI
            .read(path, &[], run, &ReaderConfig::default())
            .unwrap_or_else(|e| panic!("{path} run {run}: {e}"));
        let reference = dir.join(format!("{}.mzML", ours.run.id));
        let theirs = rawbridge_formats::mzml::read::read_mzml(&reference)
            .unwrap_or_else(|e| panic!("{}: {e}", reference.display()));
        let what = reference.display().to_string();
        let mut ours = ours;
        max_diff = max_diff.max(align_srm_mz(&mut ours, &theirs, bound));
        assert_header_and_chromatograms(&ours, &theirs, &what);
        let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
        let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
        assert_eq!(a.size(), b.size(), "{what}: spectrum count");
        let mut fixed = SpectrumListSimple::default();
        for k in 0..a.size() {
            let mut s = (*a.spectrum(k, true).unwrap()).clone();
            let t = b.spectrum(k, true).unwrap();
            let (sm, tm) = (
                &s.binary_data_array_ptrs[0].data,
                &t.binary_data_array_ptrs[0].data,
            );
            if sm.len() == tm.len() {
                let d = sm
                    .iter()
                    .zip(tm)
                    .map(|(x, y)| (x - y).abs())
                    .fold(0.0, f64::max);
                max_diff = max_diff.max(d);
                if d <= bound {
                    let mut arr = (*s.binary_data_array_ptrs[0]).clone();
                    arr.data = tm.clone();
                    s.binary_data_array_ptrs[0] = Arc::new(arr);
                }
            }
            let bp = |x: &Spectrum| {
                x.params
                    .cv_params
                    .iter()
                    .find(|p| p.cvid == MS_base_peak_m_z)
                    .and_then(|p| p.value.parse::<f64>().ok())
            };
            if let (Some(x), Some(y)) = (bp(&s), bp(&t)) {
                max_diff = max_diff.max((x - y).abs());
                if (x - y).abs() <= bound {
                    for p in s.params.cv_params.iter_mut() {
                        if p.cvid == MS_base_peak_m_z {
                            p.value = t
                                .params
                                .cv_params
                                .iter()
                                .find(|q| q.cvid == MS_base_peak_m_z)
                                .unwrap()
                                .value
                                .clone();
                        }
                    }
                }
            }
            fixed.spectra.push(Arc::new(s));
        }
        assert_spectra(&fixed, b.as_ref(), &what);
    }
    assert!(max_diff <= bound, "{wiff:?}: max |m/z diff| {max_diff}");
    eprintln!("{}: {runs} runs, max |m/z diff| {max_diff}", wiff.display());
    (runs, max_diff)
}

/// SRM chromatograms whose id differs from pwiz's only in Q1/Q3 within `bound` take pwiz's id
/// and isolation targets; returns the largest Q1/Q3 difference seen.
fn align_srm_mz(ours: &mut MSData, theirs: &MSData, bound: f64) -> f64 {
    let a = ours.run.chromatogram_list_ptr.as_ref().unwrap().clone();
    let b = theirs.run.chromatogram_list_ptr.as_ref().unwrap();
    let mut out = ChromatogramListSimple::default();
    let mut max_diff = 0.0f64;
    let q = |id: &str, key: &str| -> Option<f64> {
        id.split(' ')
            .find_map(|w| w.strip_prefix(key))
            .and_then(|v| v.parse().ok())
    };
    let strip = |id: &str| -> String {
        id.split(' ')
            .filter(|w| !w.starts_with("Q1=") && !w.starts_with("Q3="))
            .collect::<Vec<_>>()
            .join(" ")
    };
    for k in 0..a.size() {
        let mut c = (*a.chromatogram(k, true).unwrap()).clone();
        if k < b.size() {
            let t = b.chromatogram(k, true).unwrap();
            let (ci, ti) = (c.id().to_string(), t.id().to_string());
            if ci != ti && strip(&ci) == strip(&ti) {
                let d = ["Q1=", "Q3="]
                    .iter()
                    .filter_map(|key| Some((q(&ci, key)? - q(&ti, key)?).abs()))
                    .fold(0.0, f64::max);
                max_diff = max_diff.max(d);
                if d <= bound {
                    c.identity.id = ti;
                    c.precursor.isolation_window = t.precursor.isolation_window.clone();
                    c.product.isolation_window = t.product.isolation_window.clone();
                }
            }
        }
        out.chromatograms.push(Arc::new(c));
    }
    ours.run.chromatogram_list_ptr = Some(Arc::new(out));
    max_diff
}

// MRM-triggered EPI (QTRAP IDA): PXD009850 `B5801_rep2.wiff` (QTRAP 5500, Analyst 1.6.2, 3
// samples, experiment 1 MRM, experiment 2 EPI; PRIDE, CC0) and PXD022088 `Rcor2KOESC1.wiff`
// (QTRAP 6500+, Analyst 1.6.3; m/z 0.001 below pwiz's grid). Every chromatogram and spectrum.
#[test]
fn mrm_triggered_epi_qtrap_5500() {
    whole_case_mz("PXD009850", "B5801_rep2.wiff", QTRAP_MZ_BOUND);
}

#[test]
fn mrm_triggered_epi_qtrap_6500_plus() {
    whole_case_mz("PXD022088", "Rcor2KOESC1.wiff", QTRAP_MZ_BOUND);
}

// ER (enhanced resolution) scans stay refused (segment layout unknown): PXD001824 (4000 QTRAP,
// EMS, ER and EPI).
#[test]
fn enhanced_resolution_is_refused() {
    refused(
        "PXD001824",
        "02222013_Ecoli_MP_standardCond_chymo_wash2.wiff",
        "",
    );
}
