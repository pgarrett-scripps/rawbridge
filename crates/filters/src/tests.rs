//! Shared test helpers and factory-level tests ported from
//! pwiz/analysis/spectrum_processing/SpectrumListFactoryTest.cpp at ed8dc8a.

use crate::error::FilterError;
use crate::factory::*;
use crate::registry::{
    CHROMATOGRAM_FILTER_INFO, CHROMATOGRAM_FILTERS, SPECTRUM_FILTER_INFO, SPECTRUM_FILTERS,
};
use rawbridge_msdata::model::*;
use std::sync::Arc;

/// `examples::initializeTiny`.
pub fn tiny() -> MSData {
    let mut msd = MSData::new();
    examples::initialize_tiny(&mut msd);
    msd
}

/// Edits spectrum `index` of tiny's in-memory list (pwiz tests mutate the
/// shared `SpectrumPtr` in place; our lists hand out copy-on-write `Arc`s).
pub fn edit_tiny_spectrum(msd: &mut MSData, index: usize, f: impl FnOnce(&mut Spectrum)) {
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let mut simple = sl
        .downcast_ref::<SpectrumListSimple>()
        .expect("tiny uses SpectrumListSimple")
        .clone();
    f(Arc::make_mut(&mut simple.spectra[index]));
    msd.run.spectrum_list_ptr = Some(Arc::new(simple));
}

#[test]
fn wrap_basics() {
    // testWrap (the peakPicking part is in spectrum/peak_picking/tests.rs)
    let mut msd = tiny();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert!(sl.size() > 2);
    // CompassXtract and pwiz data processing
    assert_eq!(msd.all_data_processing_ptrs().len(), 2);
    assert_eq!(
        msd.all_data_processing_ptrs()[1].processing_methods.len(),
        1
    );

    wrap(&mut msd, "scanNumber [19,20]").unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.as_ref().unwrap().size(), 2);

    // config file lines copied from the command line with quotes intact
    wrap(&mut msd, "'index [1,1]'").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 1);
    assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=20");
    let profile = sl
        .spectrum(0, true)
        .unwrap()
        .get_mz_array()
        .unwrap()
        .data
        .clone();
    assert_eq!(profile.len(), 10);
    assert_eq!(profile[0], 0.0);
    assert_eq!(profile[9], 18.0);

    // selection filters add no processing method
    assert_eq!(msd.all_data_processing_ptrs().len(), 2);
    assert_eq!(
        msd.all_data_processing_ptrs()[1].processing_methods.len(),
        1
    );
    assert_eq!(msd.count_filters_applied(), 2);

    // double quotes, no argument
    wrap(&mut msd, "\"stripIT\"").unwrap();
    assert_eq!(msd.count_filters_applied(), 3);
}

#[test]
fn unknown_and_error_kinds() {
    let mut msd = tiny();
    let e = wrap(&mut msd, "bogus 1-2").unwrap_err();
    assert_eq!(
        e,
        FilterError::user("[SpectrumListFactory] Unknown wrapper: bogus 1-2")
    );
    // names are case-sensitive
    assert!(wrap(&mut msd, "MSLevel 1").unwrap_err().is_user_error());
    // names are case-sensitive for ported filters too
    assert!(
        wrap(&mut msd, "peakpicking true 1-")
            .unwrap_err()
            .is_user_error()
    );
    assert_eq!(msd.count_filters_applied(), 0);
    // IntegerSet syntax errors are runtime errors (fail the file, not the run)
    assert!(!wrap(&mut msd, "msLevel 1,2").unwrap_err().is_user_error());
    // no spectrum list: no-op
    let mut empty = MSData::new();
    wrap(&mut empty, "bogus").unwrap();
}

#[test]
fn wrap_all_collects_errors() {
    let mut msd = tiny();
    let e = wrap_all(&mut msd, &["bogus", "msLevel 2", "polarity sideways"]).unwrap_err();
    assert_eq!(
        e,
        FilterError::user(
            "[SpectrumListFactory] Unknown wrapper: bogus\n[SpectrumListFactory::filterCreator_polarityFilter()] invalid polarity (expected \"positive\" or \"negative\")\n"
        )
    );
    // the valid filter in between was still applied
    assert_eq!(msd.run.spectrum_list_ptr.as_ref().unwrap().size(), 2);

    let mut msd = tiny();
    let e = wrap_all(&mut msd, &["bogus", "msLevel x"]).unwrap_err();
    assert!(!e.is_user_error());
    assert!(
        e.what()
            .ends_with("\n[SpectrumListFactory] Unknown wrapper: bogus\n")
    );
    assert!(e.what().starts_with("invalid syntax \"x\""));

    let mut msd = tiny();
    wrap_all(&mut msd, &["msLevel 2", "sortByScanTime", "metadataFixer"]).unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.as_ref().unwrap().size(), 2);
    assert_eq!(msd.count_filters_applied(), 3);

    // like pwiz, sorting fails when the first two spectra have no comparable
    // scan start time (tiny's scan=21 has none)
    let mut msd = tiny();
    let e = wrap_all(&mut msd, &["msLevel 1", "sortByScanTime"]).unwrap_err();
    assert_eq!(
        e,
        FilterError::runtime("[SortPredicate::ctor] indeterminate result at full detail level\n")
    );
}

/// pwiz help text extracted by `tools/pwiz_usage.py --json` from ed8dc8a.
const PWIZ_USAGE: &str = include_str!("../tests/fixtures/pwiz_usage.json");

fn fixture(kind: &str) -> Vec<(String, String, String)> {
    let v: serde_json::Value = serde_json::from_str(PWIZ_USAGE).unwrap();
    v[kind]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let s = |k: &str| e[k].as_str().unwrap().to_string();
            (s("name"), s("usage"), s("details"))
        })
        .collect()
}

#[test]
fn registry_matches_pwiz_jump_tables_and_help_text() {
    for (kind, infos, entries) in [
        (
            "spectrum",
            SPECTRUM_FILTER_INFO,
            SPECTRUM_FILTERS
                .iter()
                .map(|e| e.map(|e| e.info))
                .collect::<Vec<_>>(),
        ),
        (
            "chromatogram",
            CHROMATOGRAM_FILTER_INFO,
            CHROMATOGRAM_FILTERS
                .iter()
                .map(|e| e.map(|e| e.info))
                .collect::<Vec<_>>(),
        ),
    ] {
        let expected = fixture(kind);
        assert_eq!(infos.len(), expected.len(), "{kind}: filter count");
        assert_eq!(entries.len(), expected.len(), "{kind}: registry lines");
        for ((info, entry), (name, usage, details)) in infos.iter().zip(&entries).zip(&expected) {
            assert_eq!(info.name, name, "{kind}: order");
            assert_eq!(info.usage, usage, "{kind} {name}: usage differs from pwiz");
            assert_eq!(
                info.details, details,
                "{kind} {name}: details differ from pwiz"
            );
            if let Some(entry_info) = entry {
                assert_eq!(
                    entry_info, info,
                    "{kind} {name}: ENTRY must use the module's INFO"
                );
            }
        }
    }
    assert_eq!(fixture("spectrum").len(), 39);
    assert_eq!(fixture("chromatogram").len(), 2);
}

struct Recorder(std::sync::Mutex<Vec<(usize, usize, String)>>, usize);
impl IterationListener for Recorder {
    fn update(&self, index: usize, count: usize, message: &str) -> IterationStatus {
        let mut v = self.0.lock().unwrap();
        v.push((index, count, message.to_string()));
        if v.len() >= self.1 {
            IterationStatus::Cancel
        } else {
            IterationStatus::Ok
        }
    }
}

#[test]
fn progress_listener() {
    let rec = Arc::new(Recorder(Default::default(), usize::MAX));
    let mut msd = tiny();
    wrap_with(&mut msd, "msLevel 2", Some(rec.clone())).unwrap();
    let calls = rec.0.lock().unwrap().clone();
    assert_eq!(calls.len(), 5);
    assert_eq!(
        calls[4],
        (4, 5, "filtering spectra (by set of MS levels)".to_string())
    );
    // like pwiz, index does not pass the listener on
    let rec2 = Arc::new(Recorder(Default::default(), usize::MAX));
    wrap_with(&mut msd, "index 0", Some(rec2.clone())).unwrap();
    assert!(rec2.0.lock().unwrap().is_empty());
    // cancel stops the scan after the spectra seen so far
    let cancel = Arc::new(Recorder(Default::default(), 3));
    let mut msd = tiny();
    wrap_with(&mut msd, "msLevel 1-", Some(cancel)).unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.as_ref().unwrap().size(), 2);
}

#[test]
fn usage_text() {
    // testUsage only prints; check the structure and a verbatim entry
    let brief = usage(false, Some("(more help)"), 80);
    assert!(brief.starts_with("\nSpectrum List Filters\n=====================\n(more help)\nindex <index_value_set>\nid <id_set>\n"));
    assert!(brief.ends_with("\n\n"));
    assert!(brief.lines().all(|l| l.len() <= 80));
    let detailed = usage(true, None, 80);
    assert!(detailed.contains("'[0,2] 5-7' is the set '0 1 2 5 6 7'."));
    assert_eq!(
        usage_for("msLevel"),
        "msLevel <mslevels>\nThis filter selects only spectra with the indicated <mslevels>, expressed as an int_set.\n"
    );
    assert!(
        usage_for("nope")
            .starts_with("Invalid filter name: nope\n\nSupported filters are:\nindex\nid\n")
    );
    let c = chromatogram_usage(false, None, 80);
    assert_eq!(
        c,
        "\nChromatogram List Filters\n=========================\nindex <index_value_set>\nlockmassRefiner mz=<real> mzNegIons=<real (mz)> tol=<real (1.0 Daltons)>\n\n"
    );
}
