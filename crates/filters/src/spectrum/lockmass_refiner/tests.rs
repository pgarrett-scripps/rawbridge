//! pwiz's SpectrumList_LockmassRefinerTest.cpp needs Waters raw data and the
//! vendor library (it compares against SpectrumList_LockmassRefinerTest.data);
//! that comparison is in the Waters reader's tests. These tests cover the
//! factory, the non-Waters path pwiz takes for every other input, and the
//! Waters hook with a stand-in list.

use super::*;
use crate::factory::wrap;
use crate::tests::tiny;
use rawbridge_msdata::model::*;

fn wrap_err(arg: &str) -> FilterError {
    let mut msd = tiny();
    wrap(&mut msd, arg).unwrap_err()
}

#[test]
fn argument_errors() {
    let e = wrap_err("lockmassRefiner mz=445.12 foo");
    assert!(!e.is_user_error());
    assert_eq!(
        e.what(),
        "[lockmassRefiner] unhandled text remaining in argument string: \"foo\""
    );

    for arg in [
        "lockmassRefiner",
        "lockmassRefiner mz=0",
        "lockmassRefiner mz=-1",
        "lockmassRefiner mz=445.12 tol=0",
        "lockmassRefiner mzNegIons=445.12 tol=-1",
    ] {
        let e = wrap_err(arg);
        assert!(e.is_user_error(), "{arg}");
        assert_eq!(
            e.what(),
            "lockmassMz and lockmassTolerance must be positive real numbers"
        );
    }

    let e = wrap_err("lockmassRefiner mz=abc");
    assert!(!e.is_user_error());
}

#[test]
fn non_waters_passes_spectra_through() {
    let mut msd = tiny();
    let inner = msd.run.spectrum_list_ptr.clone().unwrap();
    let inner_dp = inner.data_processing_ptr().unwrap();
    // mzNegIons alone is accepted (mz then stays 0)
    wrap(&mut msd, "lockmassRefiner mzNegIons=556.2771 tol=0.5").unwrap();
    wrap(&mut msd, "lockmassRefiner mz=445.120025").unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert!(sl.downcast_ref::<SpectrumListLockmassRefiner>().is_some());
    assert_eq!(sl.size(), inner.size());

    // no processing method for non-Waters input; the wrapper's copy keeps the id
    let dp = sl.data_processing_ptr().unwrap();
    assert_eq!(dp.id, inner_dp.id);
    assert_eq!(
        dp.processing_methods.len(),
        inner_dp.processing_methods.len()
    );

    for i in 0..sl.size() {
        assert_eq!(
            sl.spectrum_identity(i).unwrap().id,
            inner.spectrum_identity(i).unwrap().id
        );
        let expected = inner.spectrum(i, true).unwrap();
        // pwiz fetches the inner spectrum with binary data at every detail level
        for s in [
            sl.spectrum(i, false).unwrap(),
            sl.spectrum_with_detail(i, DetailLevel::InstantMetadata)
                .unwrap(),
        ] {
            assert_eq!(
                s.binary_data_array_ptrs.len(),
                expected.binary_data_array_ptrs.len()
            );
            for (a, b) in s
                .binary_data_array_ptrs
                .iter()
                .zip(&expected.binary_data_array_ptrs)
            {
                assert_eq!(a.data, b.data);
            }
            assert_eq!(s.cv_params, expected.cv_params);
            assert_eq!(s.data_processing_ptr.as_ref().unwrap().id, dp.id);
        }
    }
    // the inner list's spectra are not modified
    assert!(
        inner
            .spectrum(0, true)
            .unwrap()
            .data_processing_ptr
            .is_none()
    );
}

/// Stand-in for the Waters reader list: shifts m/z by the lockmass m/z and
/// reports the centroiding request.
struct FakeWaters {
    inner: SpectrumListPtr,
    implements_lockmass: bool,
}

impl SpectrumList for FakeWaters {
    fn size(&self) -> usize {
        self.inner.size()
    }
    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.inner.spectrum_identity(index)
    }
    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        self.inner.spectrum(index, get_binary_data)
    }
}

struct FakeWatersUnimplemented;
impl WatersLockmassSpectrumList for FakeWatersUnimplemented {}

impl WatersLockmassSpectrumList for FakeWaters {
    fn lockmass_spectrum(
        &self,
        index: usize,
        _detail_level: DetailLevel,
        mz_positive_scans: f64,
        mz_negative_scans: f64,
        tolerance: f64,
        ms_levels_to_centroid: &IntegerSet,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        if !self.implements_lockmass {
            return FakeWatersUnimplemented.lockmass_spectrum(
                index,
                _detail_level,
                mz_positive_scans,
                mz_negative_scans,
                tolerance,
                ms_levels_to_centroid,
            );
        }
        let mut s = self.inner.spectrum(index, true)?;
        let sp = Arc::make_mut(&mut s);
        sp.user_params.push(UserParam::named(format!(
            "lockmass {mz_positive_scans} {mz_negative_scans} {tolerance} [{ms_levels_to_centroid}]"
        )));
        if !ms_levels_to_centroid.empty() {
            sp.set_cv(MS_centroid_spectrum);
        }
        Ok(s)
    }
}

fn fake_downcast<'a>(
    list: &'a (dyn SpectrumList + 'static),
) -> Option<&'a dyn WatersLockmassSpectrumList> {
    list.downcast_ref::<FakeWaters>()
        .map(|w| w as &dyn WatersLockmassSpectrumList)
}

fn fake_waters(implements_lockmass: bool) -> SpectrumListPtr {
    // one registration per test binary; later calls are no-ops
    register_waters_lockmass_downcast(fake_downcast);
    Arc::new(FakeWaters {
        inner: tiny().run.spectrum_list_ptr.unwrap(),
        implements_lockmass,
    })
}

fn last_user_param(s: &Spectrum) -> String {
    s.user_params.last().unwrap().name.clone()
}

#[test]
fn waters_hook_records_method_and_corrects() {
    let inner = fake_waters(true);
    let methods_before = inner
        .data_processing_ptr()
        .map_or(0, |d| d.processing_methods.len());
    let lmr = SpectrumListLockmassRefiner::new(inner, 445.12, 556.28, 0.5);
    let dp = lmr.data_processing_ptr().unwrap();
    assert_eq!(dp.processing_methods.len(), methods_before + 1);
    let m = dp.processing_methods.last().unwrap();
    assert_eq!(m.order as usize, methods_before);
    assert!(m.has_cv_param(MS_m_z_calibration));
    assert_eq!(m.user_params[0].name, "Waters lockmass correction");

    let s = lmr.spectrum(0, false).unwrap();
    assert_eq!(last_user_param(&s), "lockmass 445.12 556.28 0.5 []");
    assert_eq!(s.data_processing_ptr.as_ref().unwrap().id, dp.id);

    let s = lmr
        .spectrum_centroided(0, DetailLevel::FullData, &IntegerSet::parsed("2").unwrap())
        .unwrap();
    assert_eq!(last_user_param(&s), "lockmass 445.12 556.28 0.5 [[2,2]]");
}

#[test]
fn waters_hook_under_peak_picker_passes_ms_levels() {
    let inner = fake_waters(true);
    let picker: SpectrumListPtr = Arc::new(SpectrumListPeakPicker::new(
        inner,
        None,
        IntegerSet::parsed("1-").unwrap(),
    ));
    let lmr = SpectrumListLockmassRefiner::new(picker, 445.12, 445.12, 1.0);
    let s = lmr.spectrum(0, true).unwrap();
    assert_eq!(last_user_param(&s), "lockmass 445.12 445.12 1 [1-]");
    assert!(s.has_cv_param(MS_centroid_spectrum));
    assert!(!s.has_cv_param(MS_profile_spectrum));
}

#[test]
fn waters_hook_without_lockmass_fails_closed() {
    let lmr = SpectrumListLockmassRefiner::new(fake_waters(false), 445.12, 445.12, 1.0);
    let e = lmr.spectrum(0, true).unwrap_err();
    assert_eq!(
        e.what(),
        "[SpectrumList_LockmassRefiner] Waters lockmass correction is not implemented by this Waters reader"
    );
}
