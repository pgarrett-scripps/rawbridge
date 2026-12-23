// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_IonMobility_Test.cpp at
// ed8dc8a (Apache-2.0). See NOTICE.
//
// pwiz's SpectrumList_IonMobility wrapper is used by Skyline and SeeMS, not by msconvert, and has
// no counterpart here. The reader interface behind it does (`SpectrumListIonMobility`), so the
// test's conversions, "can convert" answers and filtered lists are checked on that. The wrapper's
// unit guessing for mzML files is not applicable. Data come from the pwiz test files under
// ~/.cache/msconvert-rs; a missing file skips its case.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

const EPSILON: f64 = 1e-4;

/// The spectrum list of a pwiz test file, and the innermost list under an `msLevel 1-10` filter,
/// which is how pwiz's wrapper reaches the reader (`innermost()`).
fn lists(reader: &dyn Reader, file: &str) -> Option<[SpectrumListPtr; 2]> {
    let path = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".cache/msconvert-rs")
        .join(file);
    if !path.exists() {
        require_fixtures::skip(path.display());
        return None;
    }
    let mut msd = reader
        .read(path.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap_or_else(|e| panic!("{file}: {e}"));
    let direct = msd.run.spectrum_list_ptr.clone().unwrap();
    rawbridge_filters::factory::wrap(&mut msd, "msLevel 1-10").unwrap();
    let filtered = msd.run.spectrum_list_ptr.clone().unwrap();
    let inner = filtered.wrapper().expect("a filter wraps").innermost();
    Some([direct, inner])
}

fn assert_conversions(list: &SpectrumListPtr, points: &[(f64, f64, f64)]) {
    let im = list.as_ion_mobility().expect("ion-mobility interface");
    assert!(im.has_ion_mobility() && !im.has_combined_ion_mobility());
    assert!(im.can_convert_ion_mobility_and_ccs());
    for &(ccs, drift_time, mz) in points {
        let c = im.ion_mobility_to_ccs(drift_time, mz, 1);
        assert!((c - ccs).abs() < EPSILON, "CCS {c}, expected {ccs}");
        let t = im.ccs_to_ion_mobility(ccs, mz, 1);
        assert!(
            (t - drift_time).abs() < EPSILON,
            "drift time {t}, expected {drift_time}"
        );
        // no fixture verifies other charges
        assert!(im.ion_mobility_to_ccs(drift_time, mz, 2).is_nan());
        assert!(im.ccs_to_ion_mobility(ccs, mz, -1).is_nan());
    }
}

#[test]
fn agilent_ims_synth_chrom() {
    let reader = rawbridge::adapters::agilent::ReaderAgilent;
    let dir = "fixtures/Reader_Agilent_Test.data";
    for list in lists(&reader, &format!("{dir}/ImsSynth_Chrom.d"))
        .into_iter()
        .flatten()
    {
        assert_conversions(
            &list,
            &[
                (242.55569, 32.62, 922.01),
                (195.69509, 25.78, 400.1755),
                (243.57694, 31.55, 254.0593),
                (202.32441, 26.98, 622.0291),
                (254.05743, 33.92, 609.2808),
                (172.09947, 22.38, 294.1601),
            ],
        );
    }
    // not in pwiz's test: the same instrument without OverrideImsCal.xml has no calibration
    for list in lists(&reader, &format!("{dir}/ImsSynthCCS.d"))
        .into_iter()
        .flatten()
    {
        let im = list.as_ion_mobility().unwrap();
        assert!(im.has_ion_mobility() && !im.can_convert_ion_mobility_and_ccs());
        assert!(im.ion_mobility_to_ccs(32.62, 922.01, 1).is_nan());
    }
}

#[test]
fn waters_hdmse_and_mse() {
    let reader = rawbridge::adapters::waters::ReaderWaters;
    let dir = "pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data";
    for list in lists(&reader, &format!("{dir}/HDMSe_Short_noLM.raw"))
        .into_iter()
        .flatten()
    {
        assert_conversions(&list, &[(177.4365, 3.1645, 336.18)]);
    }
    for list in lists(&reader, &format!("{dir}/MSe_Short.raw"))
        .into_iter()
        .flatten()
    {
        let im = list.as_ion_mobility().unwrap();
        assert!(!im.has_ion_mobility() && !im.can_convert_ion_mobility_and_ccs());
    }
}

#[test]
fn mzml_cannot_convert() {
    let file = "pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data/HDMSe_Short_noLM.mzML";
    for list in lists(&rawbridge_formats::mzml::read::ReaderMzML, file)
        .into_iter()
        .flatten()
    {
        assert!(list.as_ion_mobility().is_none());
    }
}
