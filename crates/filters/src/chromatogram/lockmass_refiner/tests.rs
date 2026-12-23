//! Factory, non-Waters path and Waters hook (with a stand-in list). pwiz's
//! ChromatogramList_LockmassRefinerTest.cpp needs Waters raw data: it is ported in
//! crates/rawbridge/tests/waters_reference.rs.

use super::*;
use crate::factory::wrap_chromatogram;
use crate::tests::tiny;
use rawbridge_msdata::model::*;

fn wrap_err(arg: &str) -> FilterError {
    wrap_chromatogram(&mut tiny(), arg).unwrap_err()
}

#[test]
fn argument_errors() {
    assert_eq!(
        wrap_err("lockmassRefiner mz=445.12 foo").what(),
        "[lockmassRefiner] unhandled text remaining in argument string: \"foo\""
    );
    // pwiz 3.0.26121 on ATEHLSTLSEK_profile.raw: `mz=0` and `mz=445 mzNegIons=0` fail so
    for arg in [
        "lockmassRefiner",
        "lockmassRefiner mz=0",
        "lockmassRefiner mz=-1",
        "lockmassRefiner mz=445.12 tol=0",
        "lockmassRefiner mz=445.12 mzNegIons=0",
        "lockmassRefiner mzNegIons=445.12",
    ] {
        let e = wrap_err(arg);
        assert!(!e.is_user_error(), "{arg}");
        assert_eq!(
            e.what(),
            "[ChromatogramListFactory::wrap()] Error creating filter.",
            "{arg}"
        );
    }
    assert_eq!(
        wrap_err("lockmassRefiner mz=abc").what(),
        "[parseKeyValuePair] error parsing \"abc\" as value for \"mz=\"; expected a real number"
    );
}

/// Marks a list as Waters for the registered test.
struct FakeWaters(ChromatogramListPtr);

impl ChromatogramList for FakeWaters {
    fn size(&self) -> usize {
        self.0.size()
    }
    fn chromatogram_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&ChromatogramIdentity> {
        self.0.chromatogram_identity(index)
    }
    fn chromatogram(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<ChromatogramPtr> {
        self.0.chromatogram(index, get_binary_data)
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.0.data_processing_ptr()
    }
}

/// Everything but the data processing reference is the inner list's.
fn assert_only_data_processing_changes(inner: &ChromatogramListPtr, cl: &ChromatogramListPtr) {
    let dp = cl.data_processing_ptr().unwrap();
    assert_eq!(cl.size(), inner.size());
    for i in 0..cl.size() {
        for binary in [false, true] {
            let c = cl.chromatogram(i, binary).unwrap();
            assert!(Arc::ptr_eq(c.data_processing_ptr.as_ref().unwrap(), &dp));
            let mut c = (*c).clone();
            let expected = inner.chromatogram(i, binary).unwrap();
            c.data_processing_ptr = expected.data_processing_ptr.clone();
            assert_eq!(format!("{c:?}"), format!("{expected:?}"));
        }
    }
}

#[test]
fn non_waters_changes_only_the_data_processing_reference() {
    let mut msd = tiny();
    let inner = msd.run.chromatogram_list_ptr.clone().unwrap();
    wrap_chromatogram(&mut msd, "lockmassRefiner mz=445.12 tol=0.5").unwrap();
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    assert!(
        cl.downcast_ref::<ChromatogramListLockmassRefiner>()
            .is_some()
    );
    // no processing method is added
    assert_eq!(
        format!("{:?}", cl.data_processing_ptr()),
        format!("{:?}", inner.data_processing_ptr())
    );
    assert_only_data_processing_changes(&inner, &cl);
}

#[test]
fn waters_records_the_correction_and_changes_no_data() {
    register_waters_chromatogram_list(|l| l.downcast_ref::<FakeWaters>().is_some());
    let mut msd = tiny();
    let inner: ChromatogramListPtr =
        Arc::new(FakeWaters(msd.run.chromatogram_list_ptr.clone().unwrap()));
    msd.run.chromatogram_list_ptr = Some(inner.clone());
    wrap_chromatogram(&mut msd, "lockmassRefiner mz=445.12 mzNegIons=554.26").unwrap();
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    assert_only_data_processing_changes(&inner, &cl);

    let before = inner.data_processing_ptr().unwrap();
    let after = cl.data_processing_ptr().unwrap();
    assert_eq!(after.id, before.id);
    let n = before.processing_methods.len();
    assert_eq!(
        format!("{:?}", &after.processing_methods[..n]),
        format!("{:?}", before.processing_methods)
    );
    assert_eq!(after.processing_methods.len(), n + 1);
    let m = &after.processing_methods[n];
    assert_eq!(m.order, n as i32);
    assert!(m.has_cv_param(MS_m_z_calibration));
    assert_eq!(m.user_params[0].name, "Waters lockmass correction");
    assert_eq!(
        format!("{:?}", m.software_ptr),
        format!("{:?}", before.processing_methods[0].software_ptr)
    );
}
