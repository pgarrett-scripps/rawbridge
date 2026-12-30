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

/// A list that fills in its spectra step by step, as the vendor lists do: no precursors at
/// `InstantMetadata`, and no selected ion before `FullMetadata` (Thermo).
pub(crate) struct StepwiseList(pub SpectrumListPtr);

impl SpectrumList for StepwiseList {
    fn size(&self) -> usize {
        self.0.size()
    }
    fn spectrum_identity(&self, index: usize) -> Result<&SpectrumIdentity> {
        self.0.spectrum_identity(index)
    }
    fn spectrum(&self, index: usize, get_binary_data: bool) -> Result<SpectrumPtr> {
        self.0.spectrum(index, get_binary_data)
    }
    fn spectrum_with_detail(&self, index: usize, level: DetailLevel) -> Result<SpectrumPtr> {
        let mut s = self.0.spectrum(index, level == DetailLevel::FullData)?;
        if level == DetailLevel::InstantMetadata {
            Arc::make_mut(&mut s).precursors.clear();
        } else if level == DetailLevel::FastMetadata {
            for p in &mut Arc::make_mut(&mut s).precursors {
                p.selected_ions = vec![SelectedIon::default()];
            }
        }
        Ok(s)
    }
}

fn size_with(filter: &str, stepwise: bool) -> usize {
    let mut msd = tiny();
    if stepwise {
        let sl = msd.run.spectrum_list_ptr.take().unwrap();
        msd.run.spectrum_list_ptr = Some(Arc::new(StepwiseList(sl)));
    }
    wrap(&mut msd, filter).unwrap_or_else(|e| panic!("{filter}: {}", e.what()));
    msd.run.spectrum_list_ptr.as_ref().unwrap().size()
}

/// What a list leaves for a higher detail level is not missing from the spectrum.
#[test]
fn filters_wait_for_the_metadata_they_need() {
    for filter in [
        "chargeState 2",
        "chargeState 0",
        "chargeState 1-",
        "msLevel 2",
        "mzPrecursors [445.34]",
        "mzPrecursors [445.34] mode=exclude",
        "mzPrecursors [445.3] target=isolated",
        "isolationWindows [444.8,445.8]",
        "isolationWidth [1.0]",
        "activation CID",
        "activation ETD",
        "collisionEnergy low=30 high=40 mode=include acceptNonCID=false acceptMissingCE=false",
        "analyzer IT",
        "polarity positive",
        "scanEvent 1-",
        "scanTime [0,100000]",
        "defaultArrayLength 1-",
        "thermoScanFilter contains include ms",
        "mzPresent [5] mzTol=0.5 Da type=count threshold=100 orientation=most-intense",
    ] {
        assert_eq!(
            size_with(filter, true),
            size_with(filter, false),
            "{filter}"
        );
    }
    assert_eq!(size_with("chargeState 2", true), 2);
}

/// tiny with its MS2 spectrum `scan=20` as a combined ion mobility frame: peaks in the order of the
/// mobility scans. The mobility of a peak is a thousandth of its m/z, so that a test can tell whose
/// it is.
fn combined_frame() -> MSData {
    let mut msd = tiny();
    edit_tiny_spectrum(&mut msd, 1, |s| {
        let mz = [300.0, 500.0, 600.0, 200.0, 201.0, 202.0, 260.0];
        let intensity = [5.0, 0.0, 0.0, 0.0, 7.0, 3.0, 4.0];
        s.set_mz_intensity_arrays(&mz, &intensity, MS_number_of_detector_counts)
            .unwrap();
        s.precursors[0].activation.set_cv(MS_ETD);
        let mut mobility = BinaryDataArray {
            data: mz.map(|v| v / 1000.0).to_vec(),
            ..Default::default()
        };
        mobility.set_cv(MS_mean_inverse_reduced_ion_mobility_array);
        s.binary_data_array_ptrs.push(Arc::new(mobility));
    });
    msd
}

/// Spectrum 1 of `msd`, after the check that each peak has its own mobility.
fn checked_frame(msd: &MSData, filters: &str) -> Result<SpectrumPtr> {
    let sl = msd.run.spectrum_list_ptr.as_ref().unwrap();
    let s = sl.spectrum(1, true)?;
    let mz = s.get_mz_array().unwrap();
    let mobility = s
        .get_array_by_cvid(MS_mean_inverse_reduced_ion_mobility_array, false)
        .unwrap();
    let expected: Vec<f64> = mz.data.iter().map(|v| v / 1000.0).collect();
    assert_eq!(mobility.data, expected, "{filters}");
    assert_eq!(s.default_array_length, mz.data.len(), "{filters}");
    Ok(s)
}

#[test]
fn every_peak_of_a_combined_frame_keeps_its_mobility() {
    let sort = "mzWindow [0,1000]";
    for (filter, needs_order, peaks) in [
        ("threshold count 2 most-intense", false, 2),
        ("threshold absolute 100 most-intense", false, 0),
        ("zeroSamples removeExtra", false, 6),
        ("MS2Deisotope", false, 6),
        ("MS2Deisotope hi_res", true, 6),
        ("MS2Deisotope Poisson", true, 7),
        ("MS2Denoise 1 1000", true, 4),
        ("ETDFilter", true, 7),
        ("zeroSamples addMissing=2", true, 0),
    ] {
        let mut msd = combined_frame();
        wrap(&mut msd, filter).unwrap();
        match checked_frame(&msd, filter) {
            Ok(s) => {
                assert!(!needs_order, "{filter} picked peaks from an unsorted frame");
                assert_eq!(s.default_array_length, peaks, "{filter}");
            }
            Err(e) => assert!(needs_order && e.to_string().contains("m/z order"), "{e}"),
        }
        if needs_order {
            let mut msd = combined_frame();
            wrap(&mut msd, sort).unwrap();
            wrap(&mut msd, filter).unwrap();
            match checked_frame(&msd, filter) {
                Ok(s) => assert_eq!(s.default_array_length, peaks, "sorted, {filter}"),
                Err(e) => assert!(filter.contains("addMissing"), "{filter}: {e}"),
            }
        }
    }
}

fn orbitrap() -> Arc<InstrumentConfiguration> {
    let mut ic = InstrumentConfiguration::new("IC1");
    ic.component_list
        .push(Component::from_cvid(MS_orbitrap, 1).unwrap());
    Arc::new(ic)
}

/// Reads every spectrum of `sl` through `filter`; `None` when all are read, else the first error.
fn first_error(filter: &str, sl: SpectrumListPtr) -> Option<String> {
    let mut msd = tiny();
    msd.instrument_configuration_ptrs = vec![orbitrap()];
    msd.run.spectrum_list_ptr = Some(sl);
    if let Err(e) = wrap(&mut msd, filter) {
        return Some(e.what().to_string());
    }
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    (0..sl.size()).find_map(|i| sl.spectrum(i, true).err().map(|e| e.to_string()))
}

/// An MS1, an MS2 and four MS1 spectra of an Orbitrap with the peaks `mz`, and an ion mobility for
/// each when `combined`.
fn list_with_peaks(mz: &[f64], combined: bool) -> SpectrumListPtr {
    let original = tiny().run.spectrum_list_ptr.unwrap();
    let mut list = SpectrumListSimple::default();
    for (index, source) in [0, 1, 0, 0, 0, 0].into_iter().enumerate() {
        let mut s = (*original.spectrum(source, true).unwrap()).clone();
        s.identity.index = index;
        let intensity: Vec<f64> = (0..mz.len()).map(|i| 10.0 + i as f64).collect();
        s.set_mz_intensity_arrays(mz, &intensity, MS_number_of_detector_counts)
            .unwrap();
        for scan in &mut s.scan_list.scans {
            scan.instrument_configuration_ptr = Some(orbitrap());
            scan.set(MS_scan_start_time, 1.0 + index as f64, UO_second);
            // turbocharger takes configuration 1 for the survey scans
            scan.set_value(MS_preset_scan_configuration, source as i32 + 1);
        }
        for p in &mut s.precursors {
            p.activation.set_cv(MS_ETD);
        }
        if combined {
            let mut mobility = BinaryDataArray {
                data: vec![1.0; mz.len()],
                ..Default::default()
            };
            mobility.set_cv(MS_mean_inverse_reduced_ion_mobility_array);
            s.binary_data_array_ptrs.push(Arc::new(mobility));
        }
        list.spectra.push(Arc::new(s));
    }
    Arc::new(list)
}

/// Good Astral scans have neighbours out of order by up to 0.057 m/z; msconvert filters them.
#[test]
fn small_steps_back_in_mz_are_filtered() {
    let sorted = [200.0, 300.0, 300.05, 400.0, 500.0];
    let small_step = [200.0, 300.05, 300.0, 400.0, 500.0];
    let other_order = [200.0, 400.0, 300.0, 300.05, 500.0];
    for filter in [
        "MS2Denoise",
        "MS2Deisotope hi_res",
        "MS2Deisotope Poisson",
        "ETDFilter",
        "zeroSamples addMissing=2",
        "precursorRefine",
        "precursorRecalculation",
        "turbocharger",
    ] {
        let error = |mz: &[f64], combined| first_error(filter, list_with_peaks(mz, combined));
        let refused = |e: &Option<String>| e.as_ref().is_some_and(|e| e.contains("m/z order"));
        assert_eq!(error(&sorted, false), None, "{filter}");
        assert_eq!(error(&small_step, false), None, "{filter}");
        assert!(!refused(&error(&sorted, true)), "{filter}");
        assert!(refused(&error(&small_step, true)), "{filter}");
        assert!(refused(&error(&other_order, false)), "{filter}");
    }
}

#[test]
fn which_mz_orders_are_refused() {
    use crate::peak_filter::require_mz_order;
    for (mz, combined, refused) in [
        (&[200.0, 300.05, 300.0][..], false, false),
        (&[200.0, 301.0, 300.0], false, false),
        (&[200.0, 301.1, 300.0], false, true),
        (&[200.0, 300.05, 300.0], true, true),
        (&[200.0, 300.0, 300.0], true, false),
        (&[], true, false),
    ] {
        let s = list_with_peaks(mz, combined).spectrum(1, true).unwrap();
        assert_eq!(require_mz_order("f", &s).is_err(), refused, "{mz:?}");
    }
}
