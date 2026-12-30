// Ported from ProteoWizard pwiz/analysis/spectrum_processing/MS2NoiseFilter.hpp/.cpp and
// SpectrumListFactory.cpp (filterCreator_MS2Denoise) at ed8dc8a (Apache-2.0). See NOTICE.

//! `MS2Denoise [<peaks_in_window> [<window_width_Da> [multicharge_fragment_relaxation]]]`:
//! keeps the most intense peaks in a moving m/z window of MSn spectra.
//!
//! Note: pwiz's help text says the relaxation defaults to "true"; the code
//! (which this follows) defaults it to false.

use crate::error::Result;
use crate::factory::{FilterContext, FilterInfo, SpectrumFilterEntry};
use crate::istream::IStream;
use crate::msvc_sort::msvc_sort;
use crate::peak_filter::{
    SpectrumDataFilter, SpectrumListPeakFilter, keep_peaks, other_peak_arrays, require_mz_order,
};
use rawbridge_msdata::model::lexical::LexicalString;
use rawbridge_msdata::model::{
    LexicalCast, MS_MSn_spectrum, MS_charge_state, MS_highest_observed_m_z, MS_intensity_array,
    MS_low_intensity_data_point_removal, MS_m_z, MS_m_z_array, MS_ms_level, MS_selected_ion_m_z,
    MS_wavelength_array, ProcessingMethod, Spectrum, SpectrumListPtr, UserParam,
};
use std::sync::Arc;

const FACTOR: f64 = 0.5;

/// pwiz `MS2NoiseFilter::Config`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ms2NoiseFilterConfig {
    /// Peaks kept per window (pwiz `numMassesInWindow`, a `size_t`).
    pub num_masses_in_window: usize,
    /// Window width in Da; <= 0 means the highest observed m/z (pwiz `windowWidth`).
    pub window_width: f64,
    /// Allow more peaks below multiply charged precursors (pwiz `relaxLowMass`).
    pub relax_low_mass: bool,
}

impl Ms2NoiseFilterConfig {
    /// pwiz `Config(int numMassesInWindow, double windowWidth, bool relaxLowMass)`:
    /// the `int` is stored as `size_t` (negative values wrap).
    pub fn new(num_masses_in_window: i32, window_width: f64, relax_low_mass: bool) -> Self {
        Ms2NoiseFilterConfig {
            num_masses_in_window: num_masses_in_window as isize as usize,
            window_width,
            relax_low_mass,
        }
    }
}

impl Default for Ms2NoiseFilterConfig {
    /// pwiz defaults: 5 masses, 120 Da, no relaxation.
    fn default() -> Self {
        Ms2NoiseFilterConfig::new(5, 120.0, false)
    }
}

/// pwiz `MS2NoiseFilter`.
pub struct Ms2NoiseFilter {
    /// Parameters.
    pub params: Ms2NoiseFilterConfig,
}

/// MSVC `std::lower_bound` over `v` with `less(element)` meaning `element < value`.
fn lower_bound(v: &[f64], less: impl Fn(f64) -> bool) -> usize {
    let (mut first, mut count) = (0, v.len());
    while count > 0 {
        let half = count / 2;
        let mid = first + half;
        if less(v[mid]) {
            first = mid + 1;
            count -= half + 1;
        } else {
            count = half;
        }
    }
    first
}

/// MSVC `std::upper_bound` over `v` with `greater(element)` meaning `value < element`.
fn upper_bound(v: &[f64], greater: impl Fn(f64) -> bool) -> usize {
    let (mut first, mut count) = (0, v.len());
    while count > 0 {
        let half = count / 2;
        let mid = first + half;
        if !greater(v[mid]) {
            first = mid + 1;
            count -= half + 1;
        } else {
            count = half;
        }
    }
    first
}

/// `(int) d` as compiled for x86-64 (`cvttsd2si`): NaN and out-of-range give `INT_MIN`.
fn double_to_int(d: f64) -> i32 {
    if d.is_nan() || d >= 2147483648.0 || d <= -2147483649.0 {
        i32::MIN
    } else {
        d as i32
    }
}

/// Indices of the first m/z and intensity arrays (pwiz `getMZArray`, `getIntensityArray`).
pub(crate) fn mz_intensity_indices(
    s: &Spectrum,
) -> rawbridge_msdata::model::Result<(usize, usize)> {
    let arrays = &s.binary_data_array_ptrs;
    let mi = arrays
        .iter()
        .position(|a| a.has_cv_param(MS_m_z_array) || a.has_cv_param(MS_wavelength_array));
    let ii = arrays
        .iter()
        .position(|a| a.has_cv_param(MS_intensity_array));
    match (mi, ii) {
        (Some(mi), Some(ii)) if mi != ii => Ok((mi, ii)),
        // pwiz dereferences a null array pointer here
        _ => Err(rawbridge_msdata::model::Error::runtime(format!(
            "spectrum \"{}\" has no separate m/z and intensity arrays",
            s.id()
        ))),
    }
}

impl Ms2NoiseFilter {
    /// pwiz anonymous `FilterSpectrum`.
    fn filter_spectrum(&self, spectrum: &mut Spectrum) -> rawbridge_msdata::model::Result<()> {
        let (mi, ii) = mz_intensity_indices(spectrum)?;
        require_mz_order("MS2Denoise", spectrum)?;
        let others = other_peak_arrays(spectrum, mi, ii);
        let mut mass_list =
            std::mem::take(&mut Arc::make_mut(&mut spectrum.binary_data_array_ptrs[mi]).data);
        let mut intensities =
            std::mem::take(&mut Arc::make_mut(&mut spectrum.binary_data_array_ptrs[ii]).data);
        let mut kept: Vec<usize> = (0..mass_list.len()).collect();
        let r = self.filter_arrays(spectrum, &mut mass_list, &mut intensities, &mut kept);
        Arc::make_mut(&mut spectrum.binary_data_array_ptrs[mi]).data = mass_list;
        Arc::make_mut(&mut spectrum.binary_data_array_ptrs[ii]).data = intensities;
        keep_peaks(spectrum, &others, &kept);
        r
    }

    fn filter_arrays(
        &self,
        spectrum: &mut Spectrum,
        mass_list: &mut Vec<f64>,
        intensities: &mut Vec<f64>,
        kept: &mut Vec<usize>,
    ) -> rawbridge_msdata::model::Result<()> {
        let params = &self.params;
        if mass_list.is_empty() {
            return Ok(());
        }
        if intensities.len() != mass_list.len() {
            // pwiz would index past the shorter array
            return Err(rawbridge_msdata::model::Error::runtime(format!(
                "[MS2NoiseFilter] spectrum \"{}\": m/z and intensity arrays differ in length",
                spectrum.id()
            )));
        }

        let window_width = if params.window_width > 0.0 {
            params.window_width
        } else if spectrum.has_cv_param(MS_highest_observed_m_z) {
            spectrum
                .cv_param(MS_highest_observed_m_z)
                .value_as::<f64>()?
        } else {
            1000000.0 // use a token value in place of pre-recorded full mass range.
        };

        // RetrievePrecursorMass: the last selected ion with a value wins
        let mut precursor_mz = 0.0;
        let mut precursor_charge: i32 = 0;
        for precursor in &spectrum.precursors {
            for selected_ion in &precursor.selected_ions {
                if selected_ion.has_cv_param(MS_m_z) {
                    precursor_mz = selected_ion.cv_param(MS_m_z).value_as::<f64>()?;
                } else if selected_ion.has_cv_param(MS_selected_ion_m_z) {
                    precursor_mz = selected_ion
                        .cv_param(MS_selected_ion_m_z)
                        .value_as::<f64>()?;
                }
                if selected_ion.has_cv_param(MS_charge_state) {
                    precursor_charge = selected_ion.cv_param(MS_charge_state).value_as::<i32>()?;
                }
            }
        }

        if precursor_charge > 0 {
            // remove any signal above the precursor minus mass of glycine
            let upper_mass_bound = precursor_mz * precursor_charge as f64 - 57.0214640;
            let lb = lower_bound(mass_list, |e| e < upper_mass_bound);
            intensities.truncate(lb);
            mass_list.truncate(lb);
            kept.truncate(lb);
        }

        // remove unfragmented precursor (within 0.5 Da)
        let ub = upper_bound(mass_list, |e| precursor_mz + 0.5 < e);
        let lb = lower_bound(mass_list, |e| e < precursor_mz - 0.5);
        if lb < ub {
            intensities.drain(lb..ub);
            mass_list.drain(lb..ub);
            kept.drain(lb..ub);
        }

        let n = mass_list.len();
        let mut lb = 0usize;
        let mut ub = 0usize;
        while ub != n {
            if lb >= n {
                // pwiz dereferences end() here; upper_bound(end, end) is end and the
                // window is empty, so the loop ends without further changes
                break;
            }
            let target = mass_list[lb] + window_width;
            ub = lb + upper_bound(&mass_list[lb..], |e| target < e);
            let mut index_value_pairs: Vec<(f64, usize)> = (lb..ub)
                .filter(|&i| intensities[i] > 0.0)
                .map(|i| (intensities[i], i))
                .collect();

            let mut num_masses_in_window = params.num_masses_in_window;
            if params.relax_low_mass && precursor_charge > 0 {
                let ratio = double_to_int((precursor_mz * precursor_charge as f64) / mass_list[lb]);
                let m = precursor_charge.min(ratio);
                if m > 1 {
                    num_masses_in_window =
                        (params.num_masses_in_window as f64 * (FACTOR * m as f64)) as usize;
                }
            }

            if index_value_pairs.len() > num_masses_in_window {
                msvc_sort(&mut index_value_pairs, &mut |a, b| a.0 > b.0);
                for p in &index_value_pairs[num_masses_in_window..] {
                    intensities[p.1] = -1.0;
                }
            }
            loop {
                lb += 1;
                if !(lb != n && intensities[lb] <= 0.0) {
                    break;
                }
            }
        }

        // PropogateNulls: a negative intensity marks its m/z too
        for (m, &i) in mass_list.iter_mut().zip(intensities.iter()) {
            if i < 0.0 {
                *m = i;
            }
        }
        let mut marks = intensities.iter();
        kept.retain(|_| marks.next().is_none_or(|&v| v >= 0.0 || v.is_nan()));
        // remove_if(less<double>(x, 0)): NaN is kept
        intensities.retain(|&v| v >= 0.0 || v.is_nan());
        mass_list.retain(|&v| v >= 0.0 || v.is_nan());
        spectrum.default_array_length = mass_list.len();
        Ok(())
    }
}

impl SpectrumDataFilter for Ms2NoiseFilter {
    fn apply(&self, spectrum: &mut Spectrum) -> rawbridge_msdata::model::Result<()> {
        if spectrum.cv_param(MS_ms_level).value_as::<i32>()? > 1
            && !spectrum.cv_param(MS_MSn_spectrum).empty()
        {
            // pwiz indexes precursors[0] unchecked
            let Some(p) = spectrum.precursors.first() else {
                return Err(rawbridge_msdata::model::Error::runtime(format!(
                    "[MS2NoiseFilter] MSn spectrum \"{}\" has no precursor",
                    spectrum.id()
                )));
            };
            if !p.empty() && p.selected_ions.first().is_some_and(|si| !si.empty()) {
                self.filter_spectrum(spectrum)?;
            }
        }
        Ok(())
    }

    fn describe(&self, method: &mut ProcessingMethod) {
        // was MS_SpectrumFilter, now obsolete
        method.set_cv(MS_low_intensity_data_point_removal);
        method.user_params.push(UserParam::new(
            "num masses in window",
            self.params.num_masses_in_window.lexical_string(),
            "",
            rawbridge_msdata::model::CVID_Unknown,
        ));
        method.user_params.push(UserParam::new(
            "window width (Da)",
            self.params.window_width.lexical_string(),
            "",
            rawbridge_msdata::model::CVID_Unknown,
        ));
        method.user_params.push(UserParam::new(
            "allow more data below multiply charged precursor",
            self.params.relax_low_mass.lexical_string(),
            "",
            rawbridge_msdata::model::CVID_Unknown,
        ));
    }
}

fn create(_ctx: &FilterContext, inner: SpectrumListPtr, arg: &str) -> Result<SpectrumListPtr> {
    let mut parser = IStream::new(arg);
    let mut num_peaks_in_window: i32 = 6;
    let mut window_size = 30.0;
    let mut relax_low_mass = false;

    let (mut npeaks, mut wsize, mut relax) = (String::new(), String::new(), String::new());
    parser.read_token(&mut npeaks);
    if !npeaks.is_empty() {
        // size_t numPeaksInWindow = lexical_cast<int>(npeaks), passed back as int
        num_peaks_in_window = i32::lexical_cast(&npeaks)?;
    }
    parser.read_token(&mut wsize);
    if !wsize.is_empty() {
        window_size = f64::lexical_cast(&wsize)?;
    }
    parser.read_token(&mut relax);
    if !relax.is_empty() {
        relax_low_mass = bool::lexical_cast(&relax)?;
    }

    let filter = Ms2NoiseFilter {
        params: Ms2NoiseFilterConfig::new(num_peaks_in_window, window_size, relax_low_mass),
    };
    Ok(Arc::new(SpectrumListPeakFilter::new(
        inner,
        Box::new(filter),
    )))
}

/// Name and pwiz help text (verbatim; checked against tests/fixtures/pwiz_usage.json).
pub const INFO: FilterInfo = FilterInfo {
    name: "MS2Denoise",
    usage: "[<peaks_in_window> [<window_width_Da> [multicharge_fragment_relaxation]]]",
    details: "Noise peak removal for spectra with precursor ions.\n   <peaks_in_window> - the number peaks to select in moving window, default is 6.\n   <window_width_Da> - the width of the window in Da, default is 30.\n   <multicharge_fragment_relaxation> - if \"true\" (the default), allows more data below multiply charged precursors.\nThe filter first removes any m/z values above the precursor mass minus the mass of glycine.\nIt then removes any m/z values within .5 Da of the unfragmented precursor mass.\nFinally it retains only the <peaks_in_window> most intense ions within a sliding window of <window_width_Da>.\nIf <multicharge_fragment_relaxation> is true, allows more peaks at lower mass (i.e. below precursor).\nIf <window_width_Da> is set to 0, the window size defaults to the highest observed mass in the spectrum (this leaving only <peaks_in_window> ions in the output spectrum).\nReference: \"When less can yield more - Computational preprocessing of MS/MS spectra for peptide identification\", Bernhard Y. Renard, Marc Kirchner, Flavio Monigatti, Alexander R. Ivanov, Juri Rappsilber, Dominic Winter, Judith A. J. Steen, Fred A. Hamprecht and Hanno Steen  Proteomics, 9, 4978-4984, 2009.\n",
};

/// Registry entry.
pub const ENTRY: Option<SpectrumFilterEntry> = Some(SpectrumFilterEntry { info: INFO, create });

#[cfg(test)]
mod tests {
    // Ported from pwiz/analysis/spectrum_processing/SpectrumList_PeakFilterTest.cpp (testMS2Denoising).
    use super::*;
    use crate::factory::wrap;
    use crate::tests::tiny;
    use rawbridge_msdata::model::*;

    fn parse(a: &str) -> Vec<f64> {
        a.split_whitespace().map(|t| t.parse().unwrap()).collect()
    }

    fn ms2(mz: &str, intensity: &str, precursor_mz: f64, charge: i32) -> Spectrum {
        let mut s = Spectrum::default();
        s.set_mz_intensity_arrays(&parse(mz), &parse(intensity), MS_number_of_detector_counts)
            .unwrap();
        s.set_cv(MS_MSn_spectrum);
        s.set_value(MS_ms_level, 2);
        s.precursors.resize(1, Precursor::default());
        s.precursors[0]
            .activation
            .set_cv(MS_electron_transfer_dissociation);
        s.precursors[0]
            .selected_ions
            .resize(1, SelectedIon::default());
        s.precursors[0].selected_ions[0].set(MS_selected_ion_m_z, precursor_mz, MS_m_z);
        s.precursors[0].selected_ions[0].set_value(MS_charge_state, charge);
        s
    }

    fn run(s: Spectrum, config: Ms2NoiseFilterConfig) -> SpectrumPtr {
        let mut sl = SpectrumListSimple::default();
        sl.spectra.push(Arc::new(s));
        let f =
            SpectrumListPeakFilter::new(Arc::new(sl), Box::new(Ms2NoiseFilter { params: config }));
        f.spectrum(0, true).unwrap()
    }

    #[test]
    fn ms2_denoising() {
        // (mz, intensity, out mz, out intensity, precursor mass, charge, window, keepTopN, relax)
        let cases = [
            // basic test
            (
                "101 102 103 104 105",
                "10 20 30 20 10",
                "102 103 104",
                "20 30 20",
                500.0,
                2,
                10.0,
                3,
                false,
            ),
            // verify removal of precursor and masses above parent mass minus glycine
            (
                "101 102 103 104 105 500 945",
                "10 20 30 20 10 10 10",
                "102 103 104",
                "20 30 20",
                500.0,
                2,
                10.0,
                3,
                false,
            ),
        ];
        for (mz, int, out_mz, out_int, pmz, z, w, n, relax) in cases {
            let f = run(ms2(mz, int, pmz, z), Ms2NoiseFilterConfig::new(n, w, relax));
            let out_mz = parse(out_mz);
            assert_eq!(f.default_array_length, out_mz.len());
            assert_eq!(f.get_mz_array().unwrap().data, out_mz);
            assert_eq!(f.get_intensity_array().unwrap().data, parse(out_int));
        }
    }

    #[test]
    fn ties_relaxation_and_zero_tail() {
        // equal intensities: MSVC's insertion sort keeps input order for small windows
        let f = run(
            ms2("101 102 103 104", "5 5 5 5", 500.0, 2),
            Ms2NoiseFilterConfig::new(2, 100.0, false),
        );
        assert_eq!(f.get_mz_array().unwrap().data, parse("101 102"));

        // relaxation: min(charge, (int)(mz*z / lb)) = 3 > 1 -> 2 * 1.5 = 3 peaks
        let f = run(
            ms2("101 102 103 104", "1 2 3 4", 500.0, 3),
            Ms2NoiseFilterConfig::new(2, 100.0, true),
        );
        assert_eq!(f.get_mz_array().unwrap().data, parse("102 103 104"));
        let f = run(
            ms2("101 102 103 104", "1 2 3 4", 500.0, 3),
            Ms2NoiseFilterConfig::new(2, 100.0, false),
        );
        assert_eq!(f.get_mz_array().unwrap().data, parse("103 104"));

        // trailing zero intensities move the window start past the end
        let f = run(
            ms2("101 102 150 151", "4 3 0 0", 500.0, 2),
            Ms2NoiseFilterConfig::new(1, 10.0, false),
        );
        assert_eq!(f.get_mz_array().unwrap().data, parse("101 150 151"));
        assert_eq!(f.get_intensity_array().unwrap().data, parse("4 0 0"));

        // MS1 spectra and empty spectra pass unchanged
        let mut s = ms2("101 102", "1 2", 500.0, 2);
        s.set_value(MS_ms_level, 1);
        let f = run(s, Ms2NoiseFilterConfig::new(1, 10.0, false));
        assert_eq!(f.get_mz_array().unwrap().data.len(), 2);
        assert_eq!(double_to_int(f64::INFINITY), i32::MIN);
        assert_eq!(double_to_int(-3.7), -3);
    }

    #[test]
    fn factory_arguments() {
        let mut msd = tiny();
        wrap(&mut msd, "MS2Denoise").unwrap();
        let dp = msd
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .data_processing_ptr()
            .unwrap();
        let m = dp.processing_methods.last().unwrap();
        assert!(m.has_cv_param(MS_low_intensity_data_point_removal));
        let ups: Vec<(&str, &str)> = m
            .user_params
            .iter()
            .map(|u| (u.name.as_str(), u.value.as_str()))
            .collect();
        assert_eq!(
            ups,
            [
                ("num masses in window", "6"),
                ("window width (Da)", "30"),
                ("allow more data below multiply charged precursor", "0")
            ]
        );
        // every spectrum can be read through the filter
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        for i in 0..sl.size() {
            sl.spectrum(i, true).unwrap();
        }

        let mut msd = tiny();
        wrap(&mut msd, "MS2Denoise 4 25.5 true").unwrap();
        let dp = msd
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .data_processing_ptr()
            .unwrap();
        let values: Vec<String> = dp
            .processing_methods
            .last()
            .unwrap()
            .user_params
            .iter()
            .map(|u| u.value.clone())
            .collect();
        assert_eq!(values, ["4", "25.5", "1"]);
        let mut msd = tiny();
        wrap(&mut msd, "MS2Denoise -1").unwrap();
        let dp = msd
            .run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .data_processing_ptr()
            .unwrap();
        assert_eq!(
            dp.processing_methods.last().unwrap().user_params[0].value,
            "18446744073709551615"
        );

        // bad numbers are runtime errors (bad_lexical_cast)
        let mut msd = tiny();
        assert!(!wrap(&mut msd, "MS2Denoise x").unwrap_err().is_user_error());
        assert!(
            !wrap(&mut msd, "MS2Denoise 5 y")
                .unwrap_err()
                .is_user_error()
        );
    }
}
