//! Data-dependent MS/MS (DDA) and multiple scan events: two public LCMS-9030 Q-TOF runs
//! converted by this reader and diffed against pwiz msconvert 3.0.26121 (ed8dc8a, Shimadzu
//! vendor reader) output for the same files.
//!
//! Data: MetaboLights MTBLS13204 (CC0), `QC_2_1_DDA_pos_P2_pos_047.lcd` (13,073 scans, 330
//! MS2) and `QC_2_1_DDA_P2_neg_095.lcd` (13,104 scans, 484 MS2). One MS1 event and one MS2
//! event, up to three dependent scans per survey. The files (52 MB each) and the oracle mzML
//! are not committed; the tests look for them in `$RAWBRIDGE_SHIMADZU_DATA`, else
//! `~/Data/public/rawbridge/shimadzu/MTBLS13204`, and skip when they are missing.
//! `crates/rawbridge-shimadzu/scripts/fetch_public_fixtures.py` fetches the .lcd files;
//! the oracle files are `<name>.pwiz-3.0.26121.mzML` (default conversion) and
//! `<name>.pwiz-3.0.26121-vendor-centroid.mzML` (`--filter "peakPicking vendor msLevel=1-"`).
//!
//! Known difference, asserted here (docs/differences/reader-shimadzu.md):
//! - TIC chromatogram: not produced for files with MS2 scans (the vendor rule is unknown).

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;
use msc_diff::{DiffConfig, diff_spectrum_list};
use rawbridge::adapters::shimadzu::{ReaderShimadzu, SpectrumListShimadzu};
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const POS: &str = "QC_2_1_DDA_pos_P2_pos_047";
const NEG: &str = "QC_2_1_DDA_P2_neg_095";
/// MetaboLights MTBLS14820 (CC0, LCMS-9030, negative DDA, 7463 scans, 3645 MS2): 57 scans
/// carry header byte 0x25 = 1 next to the value width. The oracle needed
/// `--ignoreUnknownInstrumentError` (system name `DESKTOP-5FQBARN-Instrument1`).
/// Looked for in `$RAWBRIDGE_SHIMADZU_MTBLS14820`, else
/// `~/Data/public/rawbridge/shimadzu/MTBLS14820`.
const S3: &str = "Sibisi_Tugela_0hpi_S3";

/// Random public LCMS-9030 DDA runs, in directories beside those two.
/// The first four were never mass corrected and have no `Mass Correction Cache`. The last three
/// stored centroids only; in MSV000084197 raw intensities round at exactly .5 (divisor 376), and
/// MSV000100201 is corrected without an offset and has longer scan headers. `qtof-synthetic`
/// holds edited copies: of the MTBLS5861 file with another m/z window in the method, which cuts
/// through peaks (`w1`), and with the third calibration table (`u4`); and of the MSV000084197 file with the second table (`u2`).
/// `mw.py` and `stt.py` beside them make them.
const RANDOM: [(&str, &str); 10] = [
    ("qtof-synthetic", "w1"),
    ("qtof-synthetic", "u4"),
    ("qtof-synthetic", "u2"),
    ("MTBLS5861", "STDMixB_500n_run5_1214"),
    ("MSV000093343", "30min_15event_QC_Crude_20uL_20230913_004"),
    ("MSV000093475", "30min_15event_Samples_2uL_20230912_001"),
    ("MSV000093477", "30min_15event_Samples_2uL_20230912_009"),
    ("MSV000084197", "20190607_NM16"),
    ("MSV000100201", "20240904_ED875"),
    ("MSV000091160", "20220412_NEG_NTJ68"),
];

fn data() -> PathBuf {
    std::env::var_os("RAWBRIDGE_SHIMADZU_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join("Data/public/rawbridge/shimadzu/MTBLS13204")
        })
}

fn data_of(name: &str) -> PathBuf {
    if let Some((accession, _)) = RANDOM.iter().find(|(_, n)| *n == name) {
        return data().with_file_name(accession);
    }
    if name != S3 {
        return data();
    }
    std::env::var_os("RAWBRIDGE_SHIMADZU_MTBLS14820")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join("Data/public/rawbridge/shimadzu/MTBLS14820")
        })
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

/// The oracle's centroided spectra without the profile term, which SpectrumList_PeakPicker removes.
fn without_profile_term(sl: &dyn SpectrumList) -> SpectrumListSimple {
    SpectrumListSimple {
        spectra: (0..sl.size())
            .map(|i| {
                let mut s = (*sl.spectrum(i, true).unwrap()).clone();
                s.params.cv_params.retain(|p| p.cvid != MS_profile_spectrum);
                Arc::new(s)
            })
            .collect(),
        dp: None,
    }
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

fn read(name: &str) -> MSData {
    ReaderShimadzu
        .read(
            data_of(name).join(format!("{name}.lcd")).to_str().unwrap(),
            &[],
            0,
            &ReaderConfig::default(),
        )
        .expect("read DDA .lcd")
}

fn profile(name: &str) {
    let lcd = data_of(name).join(format!("{name}.lcd"));
    let reference = data_of(name).join(format!("{name}.pwiz-3.0.26121.mzML"));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let ours = read(name);
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    let theirs_sl = theirs.run.spectrum_list_ptr.as_deref().unwrap();
    let ours_sl = ours.run.spectrum_list_ptr.as_deref().unwrap();
    assert_eq!(ours_sl.size(), theirs_sl.size());
    assert_spectra_equal(ours_sl, theirs_sl, name);

    // the charges are compared above; this keeps the comparison from passing without any
    let charged = (0..ours_sl.size())
        .map(|i| ours_sl.spectrum(i, false).unwrap())
        .flat_map(|s| s.precursors.clone())
        .filter(|p| p.selected_ions[0].has_cv_param(MS_charge_state))
        .count();
    let want = match name {
        POS => 0,
        NEG => 13,
        S3 => 194,
        "20220412_NEG_NTJ68" => 170,
        "20190607_NM16" => 135,
        "20240904_ED875" => 86,
        "30min_15event_Samples_2uL_20230912_009" => 1699,
        _ => charged,
    };
    assert_eq!(charged, want, "{name}: MS2 scans with a charge");

    // every MS2 scan carries its precursor
    let ms2 = (0..ours_sl.size())
        .map(|i| ours_sl.spectrum(i, false).unwrap())
        .filter(|s| s.cv_param(MS_ms_level).value_as::<i32>().unwrap() == 2)
        .inspect(|s| assert_eq!(s.precursors.len(), 1, "{}", s.identity.id))
        .count();
    let want = match name {
        POS => 330,
        NEG => 484,
        S3 => 3645,
        _ => ms2,
    };
    assert_eq!(ms2, want);
    assert!(ms2 > 0);

    assert_eq!(
        ours.file_description.file_content.cv_params,
        theirs.file_description.file_content.cv_params
    );
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    assert_eq!(
        ours.instrument_configuration_ptrs[0].cv_params,
        theirs.instrument_configuration_ptrs[0].cv_params
    );
    // the TIC is left out (documented difference), not wrong
    assert_eq!(ours.run.chromatogram_list_ptr.as_ref().unwrap().size(), 0);
}

fn vendor_centroid(name: &str) {
    let lcd = data().join(format!("{name}.lcd"));
    let reference = data().join(format!("{name}.pwiz-3.0.26121-vendor-centroid.mzML"));
    if !present(&[&lcd, &reference]) {
        return;
    }
    let ours = read(name);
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
    let theirs_sl = theirs.run.spectrum_list_ptr.as_deref().unwrap();
    assert_spectra_equal(&centroided, &without_profile_term(theirs_sl), name);
}

#[test]
fn dda_positive_profile() {
    profile(POS);
}

#[test]
fn dda_negative_profile() {
    profile(NEG);
}

#[test]
fn dda_mtbls14820_profile() {
    profile(S3);
}

#[test]
fn dda_positive_vendor_centroid() {
    vendor_centroid(POS);
}

#[test]
fn dda_negative_vendor_centroid() {
    vendor_centroid(NEG);
}

#[test]
fn dda_random_files() {
    for (_, name) in RANDOM {
        profile(name);
    }
}
