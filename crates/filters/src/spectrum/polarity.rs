// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp
// (filterCreator_polarityFilter) and SpectrumList_Filter.cpp (SpectrumList_FilterPredicate_Polarity)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! `polarity <positive|negative|+|->`: keep spectra of one scan polarity.

use crate::error::{FilterError, Result};
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::spectrum_list_filter::{Predicate, SpectrumListFilter, Tribool};
use rawbridge_msdata::model::{
    CVID, CVID_Unknown, MS_negative_scan, MS_positive_scan, MS_scan_polarity, Spectrum,
    SpectrumIdentity, SpectrumListPtr,
};

/// pwiz `SpectrumList_FilterPredicate_Polarity`.
pub struct PolarityPredicate {
    polarity: CVID,
}

impl PolarityPredicate {
    /// pwiz constructor.
    pub fn new(polarity: CVID) -> Self {
        PolarityPredicate { polarity }
    }
}

impl Predicate for PolarityPredicate {
    fn accept_identity(&mut self, _: &SpectrumIdentity) -> Result<Tribool> {
        Ok(None)
    }
    fn accept(&mut self, spectrum: &Spectrum) -> Result<Tribool> {
        let param = spectrum.cv_param_child(MS_scan_polarity);
        if param.cvid == CVID_Unknown {
            return Ok(None);
        }
        Ok(Some(param.cvid == self.polarity))
    }
    fn describe(&self) -> String {
        "polarity".into()
    }
}

fn create(ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut parser = IStream::new(arg);
    let mut polarity_arg = String::new();
    parser.read_token(&mut polarity_arg);
    let mut polarity = CVID_Unknown;
    if parser.ok() {
        if polarity_arg == "positive" || polarity_arg == "+" {
            polarity = MS_positive_scan;
        } else if polarity_arg == "negative" || polarity_arg == "-" {
            polarity = MS_negative_scan;
        }
    }
    if polarity == CVID_Unknown {
        return Err(FilterError::user(
            "[SpectrumListFactory::filterCreator_polarityFilter()] invalid polarity (expected \"positive\" or \"negative\")",
        ));
    }
    SpectrumListFilter::create_with_progress(
        ctx.progress(),
        inner,
        PolarityPredicate::new(polarity),
    )
}

/// Name and pwiz help text.
pub const INFO: FilterInfo = FilterInfo {
    name: "polarity",
    usage: "<polarity>",
    details: "Keeps only spectra with scan of the selected <polarity>.\n   <polarity> is any one of \"positive\" \"negative\" \"+\" or \"-\".",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from SpectrumListFactoryTest.cpp testWrapPolarity.
    use crate::factory::wrap;
    use crate::tests::tiny;

    fn size_after(f: &str) -> usize {
        let mut msd = tiny();
        wrap(&mut msd, f).unwrap();
        msd.run.spectrum_list_ptr.as_ref().unwrap().size()
    }

    #[test]
    fn wrap_polarity() {
        assert_eq!(size_after("polarity positive"), 3);
        assert_eq!(size_after("polarity +"), 3);
        assert_eq!(size_after("polarity -"), 2);
        assert_eq!(size_after("polarity negative"), 2);
        let mut msd = tiny();
        assert!(
            wrap(&mut msd, "polarity UNEXPECTED_INPUT")
                .unwrap_err()
                .is_user_error()
        );
        assert!(wrap(&mut msd, "polarity").unwrap_err().is_user_error());
    }
}
