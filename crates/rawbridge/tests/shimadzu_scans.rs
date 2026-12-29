//! Triple-quadrupole scans: five public files drawn at random, diffed against pwiz msconvert
//! 3.0.26121 (ed8dc8a, Shimadzu vendor reader) output for the same files, every spectrum.
//!
//! - MSV000087242 (LCMS-8040) and MSV000094482: full scans with triggered product ion scans.
//! - MSV000088974: full scans in both polarities.
//! - MSV000088672: full, precursor ion and neutral loss scans, both polarities.
//! - MSV000095616: SIM and product ion scans.
//!
//! The files and the oracle mzML (`<name>.pwiz-3.0.26121.mzML`) are not committed; the tests look
//! for them in `$RAWBRIDGE_SHIMADZU_PUBLIC`, else `~/Data/public/rawbridge/shimadzu`, and skip
//! when they are missing. MSV000088672 and MSV000095616 needed `--ignoreUnknownInstrumentError`.
//!
//! Known differences, asserted here (docs/differences/reader-shimadzu.md): base peak and TIC of a
//! profile are the profile's, not those of the SDK's peak picking, and no TIC chromatogram is
//! written. One warning says so.

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_spectrum_list};
use rawbridge::adapters::shimadzu::ReaderShimadzu;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

const NOT_COMPARED: [CVID; 3] = [
    MS_base_peak_intensity,
    MS_base_peak_m_z,
    MS_total_ion_current,
];

fn path(accession: &str, file: &str) -> Option<PathBuf> {
    let root = std::env::var_os("RAWBRIDGE_SHIMADZU_PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join("Data/public/rawbridge/shimadzu")
        });
    let path = root.join(accession).join(file);
    if !path.exists() {
        require_fixtures::skip(format!("{} is missing", path.display()));
        return None;
    }
    Some(path)
}

fn read(lcd: &std::path::Path) -> (MSData, Vec<String>) {
    let config = ReaderConfig {
        unknown_instrument_is_error: false,
        ..Default::default()
    };
    rawbridge_msdata::warning::collect(|| {
        ReaderShimadzu
            .read(lcd.to_str().unwrap(), &[], 0, &config)
            .expect("read .lcd")
    })
}

/// Some spectra, the profiles without base peak and TIC.
fn part(list: &dyn SpectrumList, range: Range<usize>) -> SpectrumListSimple {
    SpectrumListSimple {
        spectra: range
            .map(|i| {
                let mut s = (*list.spectrum(i, true).unwrap()).clone();
                if s.has_cv_param(MS_profile_spectrum) {
                    s.params
                        .cv_params
                        .retain(|p| !NOT_COMPARED.contains(&p.cvid));
                }
                Arc::new(s)
            })
            .collect(),
        dp: None,
    }
}

/// Compares every spectrum; gives (spectra, profile points, SIM spectra).
fn compare(accession: &str, name: &str) -> Option<(usize, usize, usize)> {
    let lcd = path(accession, &format!("{name}.lcd"))?;
    let reference = path(accession, &format!("{name}.pwiz-3.0.26121.mzML"))?;
    let (ours, warnings) = read(&lcd);
    let about: Vec<_> = warnings
        .iter()
        .filter(|w| w.contains("base peak and total ion current"))
        .collect();
    assert_eq!(about.len(), 1, "{warnings:?}");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).unwrap();
    let a = ours.run.spectrum_list_ptr.as_deref().unwrap();
    let b = theirs.run.spectrum_list_ptr.as_deref().unwrap();
    assert_eq!(a.size(), b.size());

    let config = DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    };
    let (mut points, mut sim) = (0, 0);
    // in parts, to hold few spectra at a time
    for start in (0..a.size()).step_by(200) {
        let range = start..a.size().min(start + 200);
        let (a_part, b_part) = (part(a, range.clone()), part(b, range.clone()));
        let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
        diff_spectrum_list(&a_part, &b_part, &mut ab, &mut ba, &config).unwrap();
        assert!(
            ab.spectra.is_empty() && ba.spectra.is_empty(),
            "{accession}: {} of {range:?} differ, first {:?}",
            ab.spectra.len(),
            ab.spectra
                .first()
                .map(|s| (&s.identity, &s.params, &s.precursors, &s.scan_list)),
        );
        for (i, s) in range.zip(&a_part.spectra) {
            let full = a.spectrum(i, false).unwrap();
            if !s.has_cv_param(MS_profile_spectrum) {
                // as in pwiz: `--filter "defaultArrayLength 1-100000"` keeps 7,304 of the 8,765
                // spectra of the SIM file in msconvert, all but the 1,461 SIM scans
                assert_eq!(full.default_array_length, 0);
                sim += 1;
                continue;
            }
            assert_eq!(full.default_array_length, s.default_array_length);
            let y = &s.get_intensity_array().unwrap().data;
            points += y.len();
            // base peak and TIC are those of the profile
            let value = |cvid| full.cv_param(cvid).value_as::<f64>().unwrap();
            assert_eq!(value(MS_total_ion_current), y.iter().sum::<f64>());
            assert_eq!(
                value(MS_base_peak_intensity),
                y.iter().copied().fold(0.0, f64::max)
            );
        }
    }

    assert_eq!(
        ours.file_description.file_content.cv_params,
        theirs.file_description.file_content.cv_params
    );
    assert_eq!(ours.run.start_time_stamp, theirs.run.start_time_stamp);
    let instrument = |msd: &MSData| {
        let ic = &msd.instrument_configuration_ptrs[0];
        let parts = ic.component_list.iter().map(|c| c.cv_params.clone());
        (ic.cv_params.clone(), parts.collect::<Vec<_>>())
    };
    assert_eq!(instrument(&ours), instrument(&theirs));
    assert_eq!(ours.run.chromatogram_list_ptr.as_ref().unwrap().size(), 0);
    Some((a.size(), points, sim))
}

#[test]
fn full_and_triggered_product_ion_scans_lcms8040() {
    if let Some(n) = compare("MSV000087242", "FE86") {
        assert_eq!(n, (2394, 46_202_394, 0));
    }
}

#[test]
fn full_and_triggered_product_ion_scans_both_polarities() {
    if let Some(n) = compare("MSV000094482", "191 hc") {
        assert_eq!(n, (3557, 32_016_557, 0));
    }
}

#[test]
fn full_scans_both_polarities() {
    if let Some(n) = compare("MSV000088974", "FE8-9") {
        assert_eq!(n, (4186, 29_306_186, 0));
    }
}

#[test]
fn precursor_ion_and_neutral_loss_scans() {
    if let Some(n) = compare("MSV000088672", "Bacterial lipids_Sample7_Intact Lipids_01") {
        assert_eq!(n, (9461, 87_185_108, 0));
    }
}

#[test]
fn sim_and_product_ion_scans() {
    if let Some(n) = compare(
        "MSV000095616",
        "SM_Endo_Batch_TrialEtOAcExtracts_15_injection10_MeOHBlank_1_001",
    ) {
        assert_eq!(n, (8765, 86_922_204, 1461));
    }
}

/// msconvert writes a precursor for the MS1 and SIM scans too, the start of the range or the first
/// ion. The library gives them none.
#[test]
fn library_ms1_scans_have_no_precursor() {
    let Some(lcd) = path(
        "MSV000095616",
        "SM_Endo_Batch_TrialEtOAcExtracts_15_injection10_MeOHBlank_1_001.lcd",
    ) else {
        return;
    };
    let (msconvert, _) = read(&lcd);
    let list = msconvert.run.spectrum_list_ptr.unwrap();
    let (mut ms1, mut ms2) = (0, 0);
    for (i, s) in rawbridge::open(&lcd).unwrap().headers().enumerate() {
        let s = s.unwrap();
        assert_eq!(list.spectrum(i, false).unwrap().precursors.len(), 1);
        if s.ms_level == 1 {
            ms1 += 1;
            assert_eq!(s.precursors, [], "{}", s.native_id);
        } else {
            ms2 += 1;
            assert!(s.precursors[0].selected_mz.is_some(), "{}", s.native_id);
        }
    }
    assert!(ms1 > 0 && ms2 > 0, "{ms1} {ms2}");
}

/// No centroids are stored for the profiles, so vendor peak picking uses the open picker.
#[test]
fn vendor_peak_picking_uses_the_open_picker() {
    use rawbridge_filters::IntegerSet;
    use rawbridge_filters::spectrum::peak_picking as pp;
    let Some(lcd) = path("MSV000087242", "FE86.lcd") else {
        return;
    };
    let (msd, _) = read(&lcd);
    pp::register_stored_centroids::<rawbridge::adapters::shimadzu::SpectrumListShimadzu>();
    let (list, coverage) = pp::SpectrumListPeakPicker::with_stored_centroids(
        msd.run.spectrum_list_ptr.clone().unwrap(),
        Arc::new(pp::LocalMaximumPeakDetector::new(3)),
        IntegerSet::parsed("1-").unwrap(),
    );
    assert_eq!(coverage, pp::StoredCentroidCoverage::None);
    // msconvert's counts with `peakPicking false 1-`; this picker keeps samples of intensity 0
    for (i, want) in [19491, 19478, 19499].into_iter().enumerate() {
        let s = list.spectrum(i, true).unwrap();
        assert!(s.has_cv_param(MS_centroid_spectrum) && !s.has_cv_param(MS_profile_spectrum));
        assert_eq!(s.get_mz_array().unwrap().data.len(), want);
    }
}
