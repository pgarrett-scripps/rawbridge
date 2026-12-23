// Ported from ProteoWizard pwiz/data/vendor_readers/Waters/Reader_Waters_Test.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The pwiz test converts each corpus .raw with a series of
// Reader::Config settings and diffs the result against the reference mzML files beside it
// (precision 1e-5). The cases below are those this reader reproduces; the others are fail-closed
// checks (docs/differences/reader-waters.md). Data come from the pwiz checkout under
// ~/.cache/msconvert-rs; a missing file skips its case.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::waters::{ReaderWaters, SpectrumListWaters};
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn data() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data")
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
        precision: 1e-5,
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    }
}

/// Spectra `range` (all when `None`, pwiz `indexRange`) and all chromatograms of `raw` read
/// with `cfg`, diffed against `reference`.
fn assert_matches(raw: &str, reference: &str, cfg: &ReaderConfig, range: Option<(usize, usize)>) {
    assert_matches_at(
        &data().join(raw),
        &data().join(reference),
        cfg,
        range,
        false,
    );
}

/// [`assert_matches`] for any input and reference path. `wine_ties`: the reference is the
/// docker (wine) oracle's output, whose TIC ties differ from the Windows references.
fn assert_matches_at(
    d: &Path,
    r: &Path,
    cfg: &ReaderConfig,
    range: Option<(usize, usize)>,
    wine_ties: bool,
) {
    if !present(&[d, r]) {
        return;
    }
    let (raw, reference) = (d.display().to_string(), r.display().to_string());
    let ours = ReaderWaters
        .read(d.to_str().unwrap(), &[], 0, cfg)
        .unwrap_or_else(|e| panic!("{raw}: {e}"));
    let theirs = rawbridge_formats::mzml::read::read_mzml(r).expect("read reference");
    let a = ours.run.spectrum_list_ptr.as_ref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    let take = |l: &dyn SpectrumList| SpectrumListSimple {
        spectra: match range {
            Some((first, last)) => (first..=last.min(l.size().saturating_sub(1)))
                .map(|i| l.spectrum(i, true).unwrap())
                .collect(),
            None => (0..l.size())
                .map(|i| l.spectrum(i, true).unwrap())
                .collect(),
        },
        dp: None,
    };
    let (sa, mut sb) = (take(a.as_ref()), take(b.as_ref()));
    if wine_ties {
        // The docker oracle (pwiz under wine) rounds a stored TIC ending in .5 away from zero;
        // the Windows-made pwiz references, which the reader follows, round it to even
        // (docs/differences/reader-waters.md). Only that one-count difference is accepted.
        for (x, y) in sa.spectra.iter().zip(sb.spectra.iter_mut()) {
            let tic = |s: &Spectrum| s.cv_param(MS_total_ion_current).value_as::<f64>().ok();
            if let (Some(ours), Some(theirs)) = (tic(x), tic(y))
                && ours != theirs
                && (ours - theirs).abs() <= 1.0
                && (ours / 2.0).fract() == 0.0
            {
                let mut fixed = (**y).clone();
                fixed.set(MS_total_ion_current, ours, CVID_Unknown);
                *y = Arc::new(fixed);
            }
        }
    }
    if range.is_none() {
        assert_eq!(a.size(), b.size(), "{reference}: spectrum count");
    }
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(&sa, &sb, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{reference}: {} spectra differ, first ours={:#?} reference={:#?}",
        ab.spectra.len(),
        ab.spectra.first(),
        ba.spectra.first(),
    );
    let (mut cab, mut cba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(
        ours.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        &mut cab,
        &mut cba,
        &diff_config(),
    )
    .unwrap();
    assert!(
        cab.chromatograms.is_empty() && cba.chromatograms.is_empty(),
        "{reference}: chromatograms differ: ours={:#?} reference={:#?}",
        cab.chromatograms.first(),
        cba.chromatograms.first()
    );
}

macro_rules! default_case {
    ($name:ident, $raw:literal, $reference:literal) => {
        #[test]
        fn $name() {
            assert_matches($raw, $reference, &ReaderConfig::default(), None);
        }
    };
}

default_case!(mse_short, "MSe_Short.raw", "MSe_Short.mzML");
default_case!(
    dda_isolation_window,
    "DDA_IsolationWindow.raw",
    "DDA_IsolationWindow.mzML"
);
default_case!(minimal_dda, "Minimal_DDA.raw", "Minimal_DDA.mzML");
default_case!(nfdm_centroid, "091204_NFDM_008.raw", "091204_NFDM_008.mzML");
default_case!(
    lockmass_684,
    "ATEHLSTLSEK_LM_684.3469.raw",
    "ATEHLSTLSEK_LM_684.3469.mzML"
);
default_case!(
    lockmass_785,
    "ATEHLSTLSEK_LM_785.8426.raw",
    "ATEHLSTLSEK_LM_785.8426.mzML"
);
default_case!(
    profile,
    "ATEHLSTLSEK_profile.raw",
    "ATEHLSTLSEK_profile.mzML"
);
default_case!(hdmse, "HDMSe_Short_noLM.raw", "HDMSe_Short_noLM.mzML");
default_case!(hddda, "HDDDA_Short_noLM.raw", "HDDDA_Short_noLM.mzML");
default_case!(hdmrm, "HDMRM_Short_noLM.raw", "HDMRM_Short_noLM.mzML");
default_case!(sonar, "SONAR_Short.raw", "SONAR_Short.mzML");
default_case!(
    mrm_and_daughters,
    "160109_Mix1_calcurve_070.raw",
    "160109_Mix1_calcurve_070.mzML"
);

/// pwiz: analog channels, with indexRange (0, 9).
#[test]
fn analog_channels_and_photodiode_array() {
    assert_matches(
        "QC_LCMS2-2_23_268-1-1.raw",
        "QC_LCMS2-2_23_268-1-1.mzML",
        &ReaderConfig::default(),
        Some((0, 9)),
    );
}

/// pwiz: globalChromatogramsAreMs1Only with indexRange (0, 0).
#[test]
fn global_chromatograms_are_ms1_only() {
    let cfg = ReaderConfig {
        global_chromatograms_are_ms1_only: true,
        ..Default::default()
    };
    for name in ["MSe_Short", "HDMRM_Short_noLM", "HDDDA_Short_noLM"] {
        assert_matches(
            &format!("{name}.raw"),
            &format!("{name}-globalChromatogramsAreMs1Only.mzML"),
            &cfg,
            Some((0, 0)),
        );
    }
}

/// pwiz: combineIonMobilitySpectra on the ion-mobility files.
#[test]
fn combine_ion_mobility_spectra() {
    let cfg = ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..Default::default()
    };
    for name in [
        "HDMSe_Short_noLM",
        "HDDDA_Short_noLM",
        "HDMRM_Short_noLM",
        "SONAR_Short",
    ] {
        assert_matches(
            &format!("{name}.raw"),
            &format!("{name}-combineIMS.mzML"),
            &cfg,
            None,
        );
    }
}

/// pwiz: ddaProcessing on ATEHLSTLSEK_LM_684.3469, Minimal_DDA and DDA_IsolationWindow.
#[test]
fn dda_processing() {
    let cfg = ReaderConfig {
        dda_processing: true,
        ..Default::default()
    };
    for name in [
        "ATEHLSTLSEK_LM_684.3469",
        "Minimal_DDA",
        "DDA_IsolationWindow",
    ] {
        assert_matches(
            &format!("{name}.raw"),
            &format!("{name}-ddaProcessing.mzML"),
            &cfg,
            None,
        );
    }
}

fn read_err(raw: &str, cfg: &ReaderConfig) -> Option<String> {
    let d = data().join(raw);
    if !present(&[&d]) {
        return None;
    }
    Some(
        ReaderWaters
            .read(d.to_str().unwrap(), &[], 0, cfg)
            .err()
            .unwrap_or_else(|| panic!("{raw} should fail closed"))
            .to_string(),
    )
}

#[test]
fn unsupported_modes_fail_closed() {
    let dda = ReaderConfig {
        dda_processing: true,
        ..Default::default()
    };
    // pwiz 3.0.26121 fails these too ("Incorrect acquisition type"): no DDA MS/MS function.
    for raw in ["HDMSe_Short_noLM.raw", "SONAR_Short.raw", "MSe_Short.raw"] {
        if let Some(e) = read_err(raw, &dda) {
            assert!(e.contains("ddaProcessing"), "{raw}: {e}");
        }
    }
    let bins = ReaderConfig {
        report_sonar_bins: true,
        ..Default::default()
    };
    if let Some(e) = read_err("SONAR_Short.raw", &bins) {
        assert!(e.contains("reportSonarBins"), "{e}");
    }
}

/// `--ignoreCalibrationScans` on a file with a lock mass function drops that function's spectra
/// and nothing else, chromatograms included (pwiz 3.0.26121 on public PXD026505 and PXD084819:
/// docs/differences/reader-waters.md). HDDDA_Short_noLM has a lock mass function without
/// spectra, so nothing is dropped, as in pwiz's
/// HDDDA_Short_noLM-combineIMS-centroid-cwt-ignoreCalibrationScans reference.
#[test]
fn ignore_calibration_scans_drops_the_lock_mass_function() {
    let function_of = |id: &str| -> i32 {
        id.split(' ')
            .find_map(|t| t.strip_prefix("function="))
            .unwrap()
            .parse()
            .unwrap()
    };
    for (raw, drops) in [("MSe_Short.raw", true), ("HDDDA_Short_noLM.raw", false)] {
        let d = data().join(raw);
        if !present(&[&d]) {
            continue;
        }
        let read = |ignore: bool| {
            let cfg = ReaderConfig {
                ignore_calibration_scans: ignore,
                ..Default::default()
            };
            ReaderWaters
                .read(d.to_str().unwrap(), &[], 0, &cfg)
                .unwrap_or_else(|e| panic!("{raw} ignore={ignore}: {e}"))
        };
        let ids = |msd: &MSData| -> (Vec<String>, Vec<String>) {
            let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
            let cl = msd.run.chromatogram_list_ptr.as_ref().unwrap();
            (
                (0..sl.size())
                    .map(|i| sl.spectrum_identity(i).unwrap().id.clone())
                    .collect(),
                (0..cl.size())
                    .map(|i| cl.chromatogram_identity(i).unwrap().id.clone())
                    .collect(),
            )
        };
        let all_msd = read(false);
        let w = all_msd.run.spectrum_list_ptr.as_ref().unwrap();
        let w = w.as_any().downcast_ref::<SpectrumListWaters>().unwrap();
        let (all, all_chroms) = ids(&all_msd);
        let (kept, kept_chroms) = ids(&read(true));
        let expected: Vec<String> = all
            .iter()
            .filter(|id| !w.is_lock_mass_function(function_of(id) - 1))
            .cloned()
            .collect();
        assert_eq!(kept, expected, "{raw}");
        assert_eq!(kept.len() < all.len(), drops, "{raw}");
        assert_eq!(kept_chroms, all_chroms, "{raw}");
    }
}

/// peakPicking vendor: profile spectra (including drift bins) fail closed, centroid spectra pass
/// through.
#[test]
fn vendor_centroiding_fails_closed_on_profile_data() {
    for (raw, profile) in [
        ("ATEHLSTLSEK_profile.raw", true),
        ("ATEHLSTLSEK_LM_684.3469.raw", false),
        ("HDMSe_Short_noLM.raw", true),
    ] {
        let d = data().join(raw);
        if !present(&[&d]) {
            continue;
        }
        let msd = ReaderWaters
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .unwrap();
        let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
        let w = sl.as_any().downcast_ref::<SpectrumListWaters>().unwrap();
        let r = w.spectrum_centroided(0, DetailLevel::FullData, &|_| true);
        assert_eq!(r.is_err(), profile, "{raw}");
    }
}

/// Open peak picking (`peakPicking` in any form) runs the open local-maximum picker on every
/// Waters file, drift-bin (ion-mobility) and SONAR-block profile spectra included, like every
/// other vendor (decision 2026-12-20: one open picker). Their m/z differ from MassLynx by up to
/// 2e-7 relative, so picked peaks may differ from pwiz; docs/differences/reader-waters.md says so.
#[test]
fn open_peak_picking_runs_on_drift_bins() {
    for raw in [
        "HDMSe_Short_noLM.raw",
        "HDDDA_Short_noLM.raw",
        "SONAR_Short.raw",
        "MSe_Short.raw",
    ] {
        let d = data().join(raw);
        if !present(&[&d]) {
            continue;
        }
        for filter in ["peakPicking true 1-", "peakPicking vendor msLevel=1-"] {
            let mut msd = ReaderWaters
                .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
                .unwrap_or_else(|e| panic!("{raw}: {e}"));
            rawbridge_filters::wrap(&mut msd, filter)
                .unwrap_or_else(|e| panic!("{raw} {filter}: refused: {e}"));
            let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
            assert!(sl.size() > 0, "{raw}");
            let s = sl
                .spectrum(0, true)
                .unwrap_or_else(|e| panic!("{raw} {filter}: {e}"));
            assert!(s.has_cv_param(MS_centroid_spectrum), "{raw} {filter}");
        }
    }
}

/// Public MetaboLights MTBLS209 QC10.raw (Xevo TQ; MetaboLights, CC0): SIR functions 1-4 (code 1),
/// MRM functions 5-9 (code 9), an MS2 quadrupole scan function 10 (code 11) and a PDA function 11
/// (code 12), against pwiz 3.0.26121 run on it (default and `--srmAsSpectra`), kept beside the input
/// under `~/Data/public/rawbridge/waters/MTBLS209/`.
#[test]
fn public_xevo_tq_sir_mrm_ms2_pda() {
    let root = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/waters/MTBLS209");
    let raw = root.join("raw/QC10.raw");
    assert_matches_at(
        &raw,
        &root.join("pwiz-3.0.26121/default/QC10.mzML"),
        &ReaderConfig::default(),
        None,
        true,
    );
    let srm = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    assert_matches_at(
        &raw,
        &root.join("pwiz-3.0.26121/srmAsSpectra/QC10.mzML"),
        &srm,
        None,
        true,
    );
}

/// `--srmAsSpectra` on pwiz's two MRM fixtures, against pwiz 3.0.26121 run on them (the pwiz
/// test suite has no such reference), kept under
/// `~/Data/public/rawbridge/waters/pwiz-fixtures/pwiz-3.0.26121/srmAsSpectra/`.
#[test]
fn srm_as_spectra() {
    let refs = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/waters/pwiz-fixtures/pwiz-3.0.26121/srmAsSpectra");
    let cfg = ReaderConfig {
        srm_as_spectra: true,
        ..Default::default()
    };
    for raw in ["160109_Mix1_calcurve_070", "HDMRM_Short_noLM"] {
        assert_matches_at(
            &data().join(format!("{raw}.raw")),
            &refs.join(format!("{raw}.mzML")),
            &cfg,
            None,
            true,
        );
    }
}

/// `--ddaProcessing` on ion-mobility DDA (HDDDA_Short_noLM): the DDA processor reports each scan's
/// drift-summed spectrum, without drift times (pwiz 3.0.26121 run on it, kept under
/// `~/Data/public/rawbridge/waters/pwiz-fixtures/pwiz-3.0.26121/ddaProcessing/`).
#[test]
fn dda_processing_on_ion_mobility_dda() {
    let refs = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/waters/pwiz-fixtures/pwiz-3.0.26121/ddaProcessing");
    let cfg = ReaderConfig {
        dda_processing: true,
        ..Default::default()
    };
    assert_matches_at(
        &data().join("HDDDA_Short_noLM.raw"),
        &refs.join("HDDDA_Short_noLM.mzML"),
        &cfg,
        None,
        true,
    );
}

/// A SIR function with more than one channel fails closed: only one channel per function is
/// verified (public MTBLS209 QC10), and several channels could fall in one another's +-0.5 m/z
/// window of `ReadMassChromatogram`. The input is a copy of QC10.raw's SIR and MRM functions
/// (1-9) whose function 1 index and data are rewritten to store two 2-byte values per scan.
#[test]
fn sir_function_with_several_channels_fails_closed() {
    let src = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/waters/MTBLS209/raw/QC10.raw");
    if !present(&[&src]) {
        return;
    }
    let dir = std::env::temp_dir().join(format!("rb-waters-sir2-{}.raw", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(&src).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        // functions 10 and 11 (tens of MB) are left out: a function without its files is skipped
        if name.starts_with("_FUNC010") || name.starts_with("_FUNC011") {
            continue;
        }
        std::fs::copy(&p, dir.join(&name)).unwrap();
    }
    // Function 1: 22-byte index records, one 2-byte value per scan. Store each value twice
    // and give every record a count of 2 at offset 4 x scan.
    let idx = std::fs::read(src.join("_FUNC001.IDX")).unwrap();
    let dat = std::fs::read(src.join("_FUNC001.DAT")).unwrap();
    assert_eq!(idx.len() % 22, 0);
    assert_eq!(dat.len(), idx.len() / 22 * 2);
    let mut idx2 = idx.clone();
    for (i, r) in idx2.as_chunks_mut::<22>().0.iter_mut().enumerate() {
        let w = u32::from_le_bytes(r[4..8].try_into().unwrap());
        assert_eq!(w & 0x003F_FFFF, 1);
        r[0..4].copy_from_slice(&(4 * i as u32).to_le_bytes());
        r[4..8].copy_from_slice(&((w & !0x003F_FFFF) | 2).to_le_bytes());
    }
    let dat2: Vec<u8> = dat
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|v| [v[0], v[1], v[0], v[1]])
        .collect();
    std::fs::write(dir.join("_FUNC001.IDX"), idx2).unwrap();
    std::fs::write(dir.join("_FUNC001.DAT"), dat2).unwrap();

    let read = |d: &Path| {
        ReaderWaters
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    let unchanged = dir.with_extension("orig.raw");
    let _ = std::fs::remove_dir_all(&unchanged);
    std::fs::create_dir_all(&unchanged).unwrap();
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        std::fs::copy(&p, unchanged.join(p.file_name().unwrap())).unwrap();
    }
    std::fs::copy(src.join("_FUNC001.IDX"), unchanged.join("_FUNC001.IDX")).unwrap();
    std::fs::copy(src.join("_FUNC001.DAT"), unchanged.join("_FUNC001.DAT")).unwrap();
    let ok = read(&unchanged);
    let err = read(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&unchanged).unwrap();
    // the copy without functions 10 and 11 reads; only the second channel makes it fail
    ok.unwrap();
    let e = err.expect_err("a SIR function with two channels should fail closed");
    assert!(
        e.contains("SIR function 1: 2 channels are unverified"),
        "{e}"
    );
}

/// A copy of public MTBLS209 QC10.raw's SIR and MRM functions (1-9) in a new temporary
/// directory named after `tag`, or `None` (skipped) when QC10.raw is absent.
fn qc10_sir_mrm_copy(tag: &str) -> Option<PathBuf> {
    let src = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/waters/MTBLS209/raw/QC10.raw");
    if !present(&[&src]) {
        return None;
    }
    let dir = std::env::temp_dir().join(format!("rb-waters-{tag}-{}.raw", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(&src).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        // functions 10 and 11 (tens of MB) are left out: a function without its files is skipped
        if !(name.starts_with("_FUNC010") || name.starts_with("_FUNC011")) {
            std::fs::copy(&p, dir.join(&name)).unwrap();
        }
    }
    Some(dir)
}

/// `dir` read with the default configuration: `Ok`, or the error as a string after checking it
/// is `Error::Unsupported`.
fn read_unsupported(dir: &Path) -> std::result::Result<(), String> {
    match ReaderWaters.read(dir.to_str().unwrap(), &[], 0, &ReaderConfig::default()) {
        Ok(_) => Ok(()),
        Err(rawbridge_msdata::io::Error::Unsupported(m)) => Err(m),
        Err(e) => panic!("{}: not an Unsupported error: {e}", dir.display()),
    }
}

/// SIR (code 1) and MS2 (code 11) are verified on negative-ion functions only (QC10, ES-):
/// a positive-ion one fails closed. The input is the QC10 copy whose function 1 record code
/// (`_FUNCTNS.INF` +0) is rewritten without the negative-ion bit 0x20, as SIR and as MS2.
#[test]
fn positive_ion_sir_and_ms2_functions_fail_closed() {
    let Some(dir) = qc10_sir_mrm_copy("pos") else {
        return;
    };
    let functns = std::fs::read(dir.join("_FUNCTNS.INF")).unwrap();
    assert_eq!(u16::from_le_bytes([functns[0], functns[1]]), 0x0921);
    let mut results = vec![("unchanged", read_unsupported(&dir))];
    for (code, label) in [(0x0901u16, "SIR"), (0x090B, "MS2")] {
        let mut f = functns.clone();
        f[0..2].copy_from_slice(&code.to_le_bytes());
        std::fs::write(dir.join("_FUNCTNS.INF"), f).unwrap();
        results.push((label, read_unsupported(&dir)));
    }
    std::fs::remove_dir_all(&dir).unwrap();
    for (label, r) in results {
        match label {
            "unchanged" => r.unwrap(),
            _ => {
                let e = r.expect_err(label);
                let want = format!("function 1: positive-ion {label} functions are unverified");
                assert!(e.contains(&want), "{label}: {e}");
            }
        }
    }
}

/// The `_FUNCTNS.INF` record holds the (Q1, Q3) of at most 32 MRM transitions (+0xA0 and
/// +0x120, 32 f32 slots each), so a function with more fails closed rather than reading past
/// them. The input is the QC10 copy whose MRM function 9 (3 transitions, 22-byte index records,
/// 2-byte values) is rewritten to store `n` values per scan: 32 reads, 33 fails.
#[test]
fn more_than_32_mrm_transitions_fail_closed() {
    let mut results = Vec::new();
    for n in [32usize, 33] {
        let Some(dir) = qc10_sir_mrm_copy(&format!("mrm{n}")) else {
            return;
        };
        let idx = std::fs::read(dir.join("_FUNC009.IDX")).unwrap();
        let dat = std::fs::read(dir.join("_FUNC009.DAT")).unwrap();
        assert_eq!(idx.len() % 22, 0);
        assert_eq!(dat.len(), idx.len() / 22 * 6);
        let mut idx2 = idx.clone();
        for (i, r) in idx2.as_chunks_mut::<22>().0.iter_mut().enumerate() {
            let w = u32::from_le_bytes(r[4..8].try_into().unwrap());
            assert_eq!(w & 0x003F_FFFF, 3);
            r[0..4].copy_from_slice(&((2 * n * i) as u32).to_le_bytes());
            r[4..8].copy_from_slice(&((w & !0x003F_FFFF) | n as u32).to_le_bytes());
        }
        // each scan's 3 values repeated to n
        let dat2: Vec<u8> = dat
            .as_chunks::<6>()
            .0
            .iter()
            .flat_map(|s| (0..n).flat_map(move |k| [s[2 * (k % 3)], s[2 * (k % 3) + 1]]))
            .collect();
        std::fs::write(dir.join("_FUNC009.IDX"), idx2).unwrap();
        std::fs::write(dir.join("_FUNC009.DAT"), dat2).unwrap();
        results.push((n, read_unsupported(&dir)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    for (n, r) in results {
        if n <= 32 {
            r.unwrap_or_else(|e| panic!("{n} transitions: {e}"));
        } else {
            let e = r.expect_err("33 MRM transitions should fail closed");
            assert!(
                e.contains(
                    "MRM function 9: 33 transitions exceed the 32 the function record holds"
                ),
                "{e}"
            );
        }
    }
}

/// `--ignoreCalibrationScans` on public files with a lock mass function, against pwiz 3.0.26121
/// run on them with that option (`--zlib --ignoreCalibrationScans`), kept beside the input under
/// `~/Data/public/rawbridge/waters/<dataset>/pwiz-3.0.26121/ignoreCalibrationScans/`: PXD026505
/// SP-2019-06-27-50n.raw (MSe, 1.5 GB) and PXD084819 20250711_PMA_RF436_1h_2_7 uL.raw (DDA,
/// 1.7 GB). Ignored by default for its size and memory (several GB); run with
/// `cargo test -p rawbridge --features waters --test waters_reference -- --include-ignored`.
#[test]
#[ignore = "public Waters data, several GB of memory"]
fn public_ignore_calibration_scans_matches_pwiz() {
    let root = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/waters");
    let cfg = ReaderConfig {
        ignore_calibration_scans: true,
        ..Default::default()
    };
    for (dataset, name) in [
        ("PXD026505", "SP-2019-06-27-50n"),
        ("PXD084819", "20250711_PMA_RF436_1h_2_7 uL"),
    ] {
        assert_matches_at(
            &root.join(format!("{dataset}/raw/{name}.raw")),
            &root.join(format!(
                "{dataset}/pwiz-3.0.26121/ignoreCalibrationScans/{name}.mzML"
            )),
            &cfg,
            None,
            true,
        );
    }
}

fn points(s: &Spectrum) -> Vec<(f64, f64)> {
    match (s.get_mz_array(), s.get_intensity_array()) {
        (Some(m), Some(i)) => m.data.iter().copied().zip(i.data.iter().copied()).collect(),
        _ => Vec::new(),
    }
}

/// Every spectrum of `r` against spectra `first..` of `ours` (pwiz `--filter "index [..]"` output
/// renumbers from 0): pwiz's own diff at 1e-5, then every point more closely, since one index of
/// the time-of-flight grid is only 5.5e-6 of the mass at m/z 5000. Returns (spectra, non-empty
/// spectra, non-zero points).
fn assert_window(ours: &dyn SpectrumList, r: &Path, first: usize) -> (usize, usize, usize) {
    let theirs = rawbridge_formats::mzml::read::read_mzml(r).expect("read reference");
    let theirs = theirs.run.spectrum_list_ptr.as_ref().unwrap();
    let (mut a, mut b) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    let (mut filled, mut nonzero) = (0, 0);
    for k in 0..theirs.size() {
        let mut x = (*ours
            .spectrum(first + k, true)
            .unwrap_or_else(|e| panic!("{e}")))
        .clone();
        x.identity.index = k;
        let y = theirs.spectrum(k, true).unwrap();
        let (p, q) = (points(&x), points(&y));
        assert_eq!(p.len(), q.len(), "{}: points", y.identity.id);
        for (&(m, i), &(n, j)) in p.iter().zip(&q) {
            assert_eq!(i, j, "{}: intensity at m/z {n}", y.identity.id);
            assert!(
                (m - n).abs() <= 3e-7 * n,
                "{}: m/z {m}, pwiz {n} (intensity {j})",
                y.identity.id
            );
        }
        filled += usize::from(!q.is_empty());
        nonzero += q.iter().filter(|p| p.1 != 0.0).count();
        a.spectra.push(Arc::new(x));
        b.spectra.push(y);
    }
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(&a, &b, &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{}: {} spectra differ, first ours={:#?} reference={:#?}",
        r.display(),
        ab.spectra.len(),
        ab.spectra.first(),
        ba.spectra.first(),
    );
    (theirs.size(), filled, nonzero)
}

fn read_list(raw: &Path, cfg: &ReaderConfig) -> SpectrumListPtr {
    let msd = ReaderWaters
        .read(raw.to_str().unwrap(), &[], 0, cfg)
        .unwrap_or_else(|e| panic!("{}: {e}", raw.display()));
    msd.run.spectrum_list_ptr.clone().unwrap()
}

/// The first 14 scans of function 1 of a SYNAPT XS ion-mobility DDA run (PRIDE PXD028735, CC0,
/// LFQ_Waters_SynaptXS_DDA_Condition_A_Sample_Beta_01.raw, cut to those scans) against pwiz
/// 3.0.26121 run on the excerpt. Scans 1 and 4 hold two neighbouring non-zero points, too close to
/// place the last stored point (m/z 5000); scans 2, 3, 5 and 6 hold none.
#[test]
fn ion_mobility_scans_with_few_points() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/waters_fixtures");
    let raw = dir.join("PXD028735_SynaptXS_DDA.raw");
    let combined = ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..Default::default()
    };
    let list = read_list(&raw, &combined);
    assert_eq!(list.size(), 14);
    let reference = dir.join("PXD028735_SynaptXS_DDA-combineIMS.mzML");
    let (spectra, _, nonzero) = assert_window(list.as_ref(), &reference, 0);
    assert_eq!(spectra, 14);
    assert!(nonzero > 0);
    // A lone scan gives the same points whatever was read before it.
    let bins = read_list(&raw, &ReaderConfig::default());
    assert_eq!(bins.size(), 14 * 200);
    let s = bins.spectrum(185, true).unwrap();
    assert_eq!(s.default_array_length, 6);
}

/// Windows at the start, middle and end of the whole SYNAPT XS run
/// LFQ_Waters_SynaptXS_DDA_Condition_B_Sample_Beta_01.raw (PRIDE PXD028735, 6 GB) against pwiz
/// 3.0.26121 run on it with `--filter "index [..]"`: each drift bin, `--combineIonMobilitySpectra`
/// and `peakPicking false`, kept beside the input. Ignored by default for its size.
#[test]
#[ignore = "public Waters data, 6 GB"]
fn public_synapt_xs_dda_matches_pwiz() {
    let root = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/waters/PXD028735");
    let name = "LFQ_Waters_SynaptXS_DDA_Condition_B_Sample_Beta_01";
    let raw = root.join(format!("{name}.raw"));
    let excerpt = root.join("pwiz-3.0.26121/excerpt-default/PXD028735_SynaptXS_DDA.mzML");
    if !present(&[&raw, &excerpt]) {
        return;
    }
    let combined = ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..Default::default()
    };
    let default = ReaderConfig::default();
    let small = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/waters_fixtures/PXD028735_SynaptXS_DDA.raw");
    let got = assert_window(read_list(&small, &default).as_ref(), &excerpt, 0);
    println!("excerpt: {got:?}");
    for (cfg, windows) in [
        (
            &default,
            &[
                ("plain-start", 0),
                ("plain-mid", 6_226_600),
                ("plain-end", 12_452_400),
            ][..],
        ),
        (
            &combined,
            &[
                ("comb-start", 0),
                ("comb-mid", 31_120),
                ("comb-end", 62_227),
            ][..],
        ),
    ] {
        let list = read_list(&raw, cfg);
        for &(window, first) in windows {
            let r = root.join(format!("pwiz-3.0.26121/{window}/{name}.mzML"));
            println!("{window}: {:?}", assert_window(list.as_ref(), &r, first));
        }
    }

    // peakPicking: on pwiz's own points the picker gives pwiz's spectra exactly. On ours, whose m/z
    // differ from MassLynx by up to 2.2e-7 relative, every peak is the same; only the number and
    // m/z of zero-intensity points around the peaks can differ.
    let picked = |mut msd: MSData| {
        rawbridge_filters::wrap(&mut msd, "peakPicking false 1-").unwrap();
        msd.run.spectrum_list_ptr.clone().unwrap()
    };
    let mzml = |window: &str| {
        let r = root.join(format!("pwiz-3.0.26121/{window}/{name}.mzML"));
        rawbridge_formats::mzml::read::read_mzml(&r).expect("read reference")
    };
    let ours = picked(
        ReaderWaters
            .read(raw.to_str().unwrap(), &[], 0, &default)
            .unwrap(),
    );
    for (window, first) in [("start", 0), ("mid", 6_226_600)] {
        let theirs = mzml(&format!("pick-{window}"));
        let theirs = theirs.run.spectrum_list_ptr.as_ref().unwrap();
        let on_theirs = picked(mzml(&format!("plain-{window}")));
        assert_eq!(on_theirs.size(), theirs.size());
        let mut peaks = 0;
        for k in 0..theirs.size() {
            let want = points(&theirs.spectrum(k, true).unwrap());
            assert_eq!(points(&on_theirs.spectrum(k, true).unwrap()), want);
            let got = points(&ours.spectrum(first + k, true).unwrap());
            let signal = |p: &[(f64, f64)]| -> Vec<(f64, f64)> {
                p.iter().copied().filter(|p| p.1 != 0.0).collect()
            };
            let (got, want) = (signal(&got), signal(&want));
            assert_eq!(got.len(), want.len(), "pick-{window} spectrum {k}");
            for (g, w) in got.iter().zip(&want) {
                assert_eq!(g.1, w.1, "pick-{window} spectrum {k}: m/z {}", w.0);
                assert!((g.0 - w.0).abs() <= 3e-7 * w.0, "{} {}", g.0, w.0);
            }
            peaks += want.len();
        }
        println!("pick-{window}: {peaks} peaks");
    }
}

/// A lock mass correction stored in the run (`lmgt.inf`, here as pwiz's own `lockmassRefiner
/// mz=684.3469 tol=0.5` writes it; it moves m/z by up to 2.2 ppm) is not applied: pwiz removes it
/// before it reads a spectrum unless `lockmassRefiner` is given, so its output is that of the run
/// without the file.
#[test]
fn stored_lock_mass_correction_is_not_applied() {
    let name = "ATEHLSTLSEK_profile";
    let src = data().join(format!("{name}.raw"));
    if !present(&[&src]) {
        return;
    }
    let root = std::env::temp_dir().join(format!("rb-waters-lmgt-{}", std::process::id()));
    let dir = root.join(format!("{name}.raw"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&dir).unwrap();
    for e in std::fs::read_dir(&src).unwrap() {
        let p = e.unwrap().path();
        std::fs::copy(&p, dir.join(p.file_name().unwrap())).unwrap();
    }
    std::fs::write(
        dir.join("lmgt.inf"),
        "1\r\n684.346923828,0.500000000\r\n22.449100494,0.999997854\r\n",
    )
    .unwrap();
    assert_matches_at(
        &dir,
        &data().join(format!("{name}.mzML")),
        &ReaderConfig::default(),
        None,
        false,
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// Port of pwiz ChromatogramList_LockmassRefinerTest.cpp (chromatogram `lockmassRefiner`).
///
/// pwiz's test never runs its body: its Jamfile passes 091204_NFDM_008.raw, the body only takes
/// ATEHLSTLSEK_profile.raw. The body asserts that the whole document equals
/// SpectrumList_LockmassRefinerTest.data's with mz=615.38 and differs with mz=0. The first cannot
/// hold: `ChromatogramList_Waters` ignores the lockmass values, so only the chromatograms can
/// equal that target, and they do; the spectra are uncorrected and differ. The raw file pwiz's
/// Jamfile names and an MRM file are checked too, against the unfiltered chromatograms, as pwiz
/// 3.0.26121 writes them (docs/differences/filters-lockmass.md).
#[test]
fn chromatogram_lockmass_refiner() {
    rawbridge::adapters::waters::register_lockmass_downcast();
    let read = |d: &Path| {
        ReaderWaters
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .unwrap()
    };
    let assert_same_chromatograms = |a: &MSData, b: &MSData, cfg: &DiffConfig, what: &str| {
        let (mut ab, mut ba) = (
            ChromatogramListSimple::default(),
            ChromatogramListSimple::default(),
        );
        diff_chromatogram_list(
            a.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
            b.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
            &mut ab,
            &mut ba,
            cfg,
        )
        .unwrap();
        assert!(
            ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
            "{what}: {:#?} {:#?}",
            ab.chromatograms.first(),
            ba.chromatograms.first()
        );
    };

    let raw = data().join("ATEHLSTLSEK_profile.raw");
    let target = data().join(
        "../../../../analysis/spectrum_processing/SpectrumList_LockmassRefinerTest.data/ATEHLSTLSEK_profile.mzML",
    );
    if present(&[&raw, &target]) {
        let target = rawbridge_formats::mzml::read::read_mzml(&target).unwrap();
        let mut msd = read(&raw);
        rawbridge_filters::wrap_chromatogram(&mut msd, "lockmassRefiner mz=615.38 tol=0.1")
            .unwrap();
        // pwiz's default precision: the target's lockmass correction is a 2.2 ppm shift, which
        // the Waters 1e-5 would hide
        let cfg = DiffConfig {
            ignore_metadata: true,
            precision: 1e-6,
            ..diff_config()
        };
        assert_same_chromatograms(&msd, &target, &cfg, "ATEHLSTLSEK_profile target");
        let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
        diff_spectrum_list(
            msd.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
            target.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
            &mut ab,
            &mut ba,
            &cfg,
        )
        .unwrap();
        assert!(
            !ab.spectra.is_empty(),
            "the target's spectra are lockmass corrected"
        );
    }

    for (name, chromatograms) in [
        ("ATEHLSTLSEK_profile", 1),
        ("091204_NFDM_008", 1),
        ("160109_Mix1_calcurve_070", 0),
    ] {
        let raw = data().join(format!("{name}.raw"));
        if !present(&[&raw]) {
            continue;
        }
        let plain = read(&raw);
        let mut msd = read(&raw);
        rawbridge_filters::wrap_chromatogram(&mut msd, "lockmassRefiner mz=615.38 tol=0.1")
            .unwrap();
        // metadata compared too; `diff_config` leaves the data processing out
        assert_same_chromatograms(&msd, &plain, &diff_config(), name);
        let cl = msd.run.chromatogram_list_ptr.as_ref().unwrap();
        if chromatograms > 0 {
            assert_eq!(cl.size(), chromatograms, "{name}");
        } else {
            assert!(cl.size() > 1, "{name}: TIC and SRM chromatograms");
        }
        let dp = cl.data_processing_ptr().unwrap();
        assert_eq!(dp.id, "pwiz_Reader_Waters_conversion", "{name}");
        let last = dp.processing_methods.last().unwrap();
        assert!(last.has_cv_param(MS_m_z_calibration), "{name}");
        assert_eq!(last.user_params[0].name, "Waters lockmass correction");
        for i in 0..cl.size() {
            let c = cl.chromatogram(i, true).unwrap();
            let c_dp = c.data_processing_ptr.as_ref().unwrap();
            assert!(Arc::ptr_eq(c_dp, &dp), "{name} {i}");
        }
    }
}

fn lockmass_list(raw: &Path, cfg: &ReaderConfig, mz: f64, tol: f64) -> SpectrumListPtr {
    rawbridge::adapters::waters::register_lockmass_downcast();
    let mut msd = ReaderWaters
        .read(raw.to_str().unwrap(), &[], 0, cfg)
        .unwrap_or_else(|e| panic!("{}: {e}", raw.display()));
    rawbridge_filters::wrap(&mut msd, &format!("lockmassRefiner mz={mz} tol={tol}")).unwrap();
    msd.run.spectrum_list_ptr.clone().unwrap()
}

/// `lockmassRefiner` on spectra: pwiz's own target of SpectrumList_LockmassRefinerTest.cpp (its
/// profile case; the others need the vendor centroider or CWT), and pwiz 3.0.26121 run on two
/// fixtures, kept under
/// `~/Data/public/rawbridge/waters/pwiz-fixtures/pwiz-3.0.26121/lockmassRefiner/`. The correction
/// is only 2.2 ppm on ATEHLSTLSEK_profile, so the points are compared at 3e-7.
#[test]
fn spectrum_lockmass_refiner() {
    let refs = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/waters/pwiz-fixtures/pwiz-3.0.26121/lockmassRefiner");
    let pwiz = data().join(
        "../../../../analysis/spectrum_processing/SpectrumList_LockmassRefinerTest.data/ATEHLSTLSEK_profile.mzML",
    );
    let default = ReaderConfig::default();
    let dda = ReaderConfig {
        dda_processing: true,
        ..Default::default()
    };
    for (name, reference, cfg, mz, tol) in [
        ("ATEHLSTLSEK_profile", pwiz, &default, 684.3469, 0.1),
        (
            "ATEHLSTLSEK_profile",
            refs.join("ATEHLSTLSEK_profile-ddaProcessing.mzML"),
            &dda,
            684.3469,
            0.5,
        ),
        (
            "MSe_Short",
            refs.join("MSe_Short.mzML"),
            &default,
            785.8426,
            0.5,
        ),
    ] {
        let raw = data().join(format!("{name}.raw"));
        if !present(&[&raw, &reference]) {
            continue;
        }
        let got = assert_window(lockmass_list(&raw, cfg, mz, tol).as_ref(), &reference, 0);
        assert!(got.2 > 0, "{name}");
        // the uncorrected run differs
        let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
        let theirs = theirs
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .spectrum(1, true);
        let plain = read_list(&raw, cfg).spectrum(1, true).unwrap();
        assert_ne!(points(&plain)[0].0, points(&theirs.unwrap())[0].0, "{name}");
    }
}

/// Runs for which no pwiz output shows what the correction does are refused.
#[test]
fn unverified_lockmass_corrections_are_refused() {
    let default = ReaderConfig::default();
    for (name, why) in [
        ("Minimal_DDA", "no lock mass function"),
        ("ATEHLSTLSEK_LM_785.8426", "centroid data"),
        ("SONAR_Short", "SONAR"),
    ] {
        let raw = data().join(format!("{name}.raw"));
        if !present(&[&raw]) {
            continue;
        }
        let e = lockmass_list(&raw, &default, 556.2771, 0.5)
            .spectrum(0, true)
            .expect_err(name)
            .to_string();
        assert!(e.contains(why), "{name}: {e}");
    }
    let raw = data().join("ATEHLSTLSEK_profile.raw");
    if present(&[&raw]) {
        let list = lockmass_list(&raw, &default, 9000.0, 0.5);
        let e = list.spectrum(0, true).expect_err("no peak").to_string();
        assert!(e.contains("no lock mass scan has a peak"), "{e}");
    }
}

/// `lockmassRefiner mz=556.2771 tol=0.5` on the SYNAPT XS runs of PRIDE PXD028735 (profile lock
/// mass function 17, 86 and 87 scans): windows of pwiz 3.0.26121 output beside the input. The
/// rule was found on run A; run B was not used for it. Ignored by default for its size.
#[test]
#[ignore = "public Waters data, 6 GB each"]
fn public_synapt_xs_lockmass_matches_pwiz() {
    let root = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Data/public/rawbridge/waters/PXD028735");
    let combined = ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..Default::default()
    };
    let default = ReaderConfig::default();
    for (run, cfg, windows) in [
        ("A", &combined, &[("lockmass-comb", 700)][..]),
        (
            "B",
            &combined,
            &[
                ("lockmass-comb-start", 0),
                ("lockmass-comb-mid", 31_120),
                ("lockmass-comb-end", 62_240),
            ][..],
        ),
        ("B", &default, &[("lockmass-plain-mid", 6_226_600)][..]),
    ] {
        let name = format!("LFQ_Waters_SynaptXS_DDA_Condition_{run}_Sample_Beta_01");
        let raw = root.join(format!("{name}.raw"));
        if !present(&[&raw]) {
            continue;
        }
        let list = lockmass_list(&raw, cfg, 556.2771, 0.5);
        for &(window, first) in windows {
            let r = root.join(format!("pwiz-3.0.26121/{window}/{name}.mzML"));
            println!(
                "{run} {window}: {:?}",
                assert_window(list.as_ref(), &r, first)
            );
            let theirs = rawbridge_formats::mzml::read::read_mzml(&r).unwrap();
            let theirs = theirs.run.spectrum_list_ptr.as_ref().unwrap();
            let mut ppm = Vec::new();
            for k in 0..theirs.size() {
                let ours = points(&list.spectrum(first + k, true).unwrap());
                let theirs = points(&theirs.spectrum(k, true).unwrap());
                let nonzero = ours.iter().zip(&theirs).filter(|(_, t)| t.1 != 0.0);
                ppm.extend(nonzero.map(|(o, t)| (o.0 - t.0).abs() / t.0 * 1e6));
            }
            ppm.sort_by(f64::total_cmp);
            println!(
                "  m/z difference of {} non-zero points: median {:.3}, max {:.3} ppm",
                ppm.len(),
                ppm[ppm.len() / 2],
                ppm[ppm.len() - 1]
            );
        }
    }
}
