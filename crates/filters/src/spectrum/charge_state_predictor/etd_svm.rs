// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_ChargeStateCalculator.cpp
// (ETD_SVM, featureScale, featureTolerance, etdPredictCharge; the models in models/*.b64 are the
// verbatim base64 strings of ETD_SVM::load2..load57), pwiz/utility/chemistry/Ion.hpp,
// Chemistry.hpp and Chemistry.cpp (Formula monoisotopic mass) at ed8dc8a (Apache-2.0). See NOTICE.

//! SVM charge prediction for ETD spectra: "Precursor Charge State Prediction
//! for Electron Transfer Dissociation Tandem Mass Spectra", V. Sharma, J. Eng,
//! M. MacCoss, W. Noble et al., J. Proteome Res. 2010 (doi:10.1021/pr1006685).

use super::inflate::{base64_decode, zlib_decompress};
use super::libsvm::{SvmModel, SvmNode};
use rawbridge_msdata::model::MZIntensityPair;
use std::sync::OnceLock;

/// pwiz `chemistry::Proton`.
const PROTON: f64 = 1.00727646688;
/// pwiz `chemistry::Neutron`.
const NEUTRON: f64 = 1.00866491560;
/// pwiz `chemistry::Electron`.
const ELECTRON: f64 = 0.00054857991;

/// Monoisotopic masses of H, O and N (pwiz ChemistryData.cpp: the most
/// abundant isotope of each).
const MONO_H: f64 = 1.0078250321;
const MONO_O: f64 = 15.9949146221;
const MONO_N: f64 = 14.0030740052;

/// pwiz `Ion::neutralMass(mz, protonDelta)` (electronDelta = neutronDelta = 0).
fn neutral_mass(mz: f64, proton_delta: i32) -> f64 {
    let charge = proton_delta;
    mz * f64::from(charge)
        - ((PROTON * f64::from(proton_delta)) + (ELECTRON * 0.0) + (NEUTRON * 0.0))
}

/// pwiz `Ion::mz(neutralMass, protonDelta, electronDelta)` (neutronDelta = 0).
fn ion_mz(neutral_mass: f64, proton_delta: i32, electron_delta: i32) -> f64 {
    let z = proton_delta - electron_delta;
    let m = neutral_mass
        + (PROTON * f64::from(proton_delta))
        + (ELECTRON * f64::from(electron_delta))
        + (NEUTRON * 0.0);
    m / f64::from(z)
}

/// `Formula("H2O1 N1H3").monoisotopicMass() / 2`: pwiz's Formula parser adds
/// each element term as it reads it (H2, O1, N1, H3).
fn average_neutral_loss() -> f64 {
    let mut mono = 0.0;
    mono += MONO_H * 2.0;
    mono += MONO_O * 1.0;
    mono += MONO_N * 1.0;
    mono += MONO_H * 3.0;
    mono / 2.0
}

/// pwiz `featureScale`: feature intensities are scaled by this array.
const FEATURE_SCALE: [f64; 45] = [
    1.0, 1.0, 1.0, 1.0, 1.0, 0.319228, 1.0, 1.0, 1.0, 0.239435, 0.791047, 0.065805, 1.0, 1.0, 1.0,
    1.0, 0.598952, 1.0, 1.0, 0.8092, 0.844833, 1.0, 1.0, 0.551145, 1.0, 1.0, 0.457528, 0.596043,
    0.951887, 1.0, 1.0, 0.271639, 0.596043, 1.0, 1.0, 1.0, 1.0, 0.08595, 0.623073, 0.622132,
    0.864682, 1.0, 0.868717, 0.542905, 1.0,
];

/// pwiz `featureTolerance`.
fn feature_tolerance(index: i32, charge: i32, electron_delta: i32) -> f64 {
    (if index > 17 { 0.5 } else { 1.0 }) * f64::from(charge) / f64::from(charge - electron_delta)
}

/// The nine models of pwiz `ETD_SVM`.
pub struct EtdSvm {
    m2: SvmModel,
    m3: SvmModel,
    m4: SvmModel,
    m5: SvmModel,
    m6: SvmModel,
    m7: SvmModel,
    m24: SvmModel,
    m36: SvmModel,
    m57: SvmModel,
}

/// pwiz `ETD_SVM::decodeModel`: base64, then zlib, then the boost text archive.
fn decode_model(name: &str, encoded: &str) -> Result<SvmModel, String> {
    let compressed = base64_decode(encoded).map_err(|e| format!("model {name}: {e}"))?;
    let text = zlib_decompress(&compressed).map_err(|e| format!("model {name}: {e}"))?;
    let text = std::str::from_utf8(&text).map_err(|e| format!("model {name}: {e}"))?;
    SvmModel::from_text_archive(text).map_err(|e| format!("model {name}: {e}"))
}

impl EtdSvm {
    fn load() -> Result<EtdSvm, String> {
        let m = |name: &str, text: &str| decode_model(name, text);
        Ok(EtdSvm {
            m2: m("2", include_str!("models/m2.b64"))?,
            m3: m("3", include_str!("models/m3.b64"))?,
            m4: m("4", include_str!("models/m4.b64"))?,
            m5: m("5", include_str!("models/m5.b64"))?,
            m6: m("6", include_str!("models/m6.b64"))?,
            m7: m("7", include_str!("models/m7.b64"))?,
            m24: m("24", include_str!("models/m24.b64"))?,
            m36: m("36", include_str!("models/m36.b64"))?,
            m57: m("57", include_str!("models/m57.b64"))?,
        })
    }

    /// The decoded models, loaded once (pwiz: the `ETD_SVM` singleton).
    pub fn get() -> Result<&'static EtdSvm, String> {
        static SVM: OnceLock<Result<EtdSvm, String>> = OnceLock::new();
        SVM.get_or_init(EtdSvm::load)
            .as_ref()
            .map_err(|e| format!("[SpectrumList_ChargeStateCalculator] ETD SVM models: {e}"))
    }
}

/// `std::max(a, b)`: `(a < b) ? b : a`.
fn std_max(a: f64, b: f64) -> f64 {
    if a < b { b } else { a }
}

/// pwiz `etdPredictCharge`. `mz_intensity_pairs` must be sorted by m/z.
/// Returns the predicted charge states (never empty).
pub fn etd_predict_charge(
    precursor_mz: f64,
    mz_intensity_pairs: &[MZIntensityPair],
    min_probability: f64,
) -> Result<Vec<i32>, String> {
    let average_neutral_loss = average_neutral_loss();

    // FeatureToleranceAndIndexByMZ: std::map<double, (tolerance, index)>
    let mut features: Vec<(f64, f64, i32)> = Vec::new();
    let mut insert_if_absent = |mz: f64, tolerance: f64, index: &mut i32| {
        let pos = features.partition_point(|f| f.0 < mz);
        if pos < features.len() && features[pos].0 == mz {
            return;
        }
        *index += 1;
        features.insert(pos, (mz, tolerance, *index));
    };
    let mut feature_index = -1;

    // first feature is the intensity at the precursor m/z
    insert_if_absent(precursor_mz, 1.0, &mut feature_index);

    // charge-reduced precursor features
    for charge in 2..=7 {
        let neutral = neutral_mass(precursor_mz, charge);
        for electron_delta in 1..charge {
            // rounded such that 2+* == 4++**
            let mz = (ion_mz(neutral, charge, electron_delta) * 1e6).round() / 1e6;
            let tolerance = feature_tolerance(feature_index, charge, electron_delta);
            insert_if_absent(mz, tolerance, &mut feature_index);
        }
    }

    // neutral loss features
    for charge in 2..=7 {
        let neutral = neutral_mass(precursor_mz, charge);
        for electron_delta in 0..charge {
            let mz = (ion_mz(neutral - average_neutral_loss, charge, electron_delta) * 1e6).round()
                / 1e6;
            let tolerance = feature_tolerance(feature_index, charge, electron_delta);
            insert_if_absent(mz, tolerance, &mut feature_index);
        }
    }

    if features.len() != FEATURE_SCALE.len() {
        // pwiz only BOOST_ASSERTs this (compiled out) and then reads past featureScale
        return Err(format!(
            "[SpectrumList_ChargeStateCalculator] ETD feature count {} differs from the model's {} (precursor m/z {precursor_mz})",
            features.len(),
            FEATURE_SCALE.len()
        ));
    }

    // extract features
    let mut feature_intensities = vec![0.0; features.len()];
    let mut base_peak_intensity = 0.0;
    let mut f = 0;
    for pair in mz_intensity_pairs {
        base_peak_intensity = std_max(pair.intensity, base_peak_intensity);
        // skip to the next point if there are no more features or the current
        // feature is not within tolerance
        if f == features.len() || pair.mz + features[f].1 < features[f].0 {
            continue;
        }
        while f < features.len() && pair.mz - features[f].1 > features[f].0 {
            f += 1;
        }
        if f == features.len() || pair.mz + features[f].1 < features[f].0 {
            continue;
        }
        let idx = features[f].2 as usize;
        feature_intensities[idx] = std_max(pair.intensity, feature_intensities[idx]);
    }

    let svm = EtdSvm::get()?;

    // scale features by the base peak, then by the SVM scale, as svm_nodes
    let mut nodes = vec![SvmNode::default(); feature_intensities.len() + 1];
    for (i, v) in feature_intensities.iter_mut().enumerate() {
        *v = (*v / base_peak_intensity) / FEATURE_SCALE[i];
        nodes[i].index = i as i32 + 1; // svm_node index is 1-based
        nodes[i].value = *v;
    }
    nodes.last_mut().expect("terminator").index = -1;

    for m in [
        &svm.m2, &svm.m3, &svm.m4, &svm.m5, &svm.m6, &svm.m7, &svm.m24, &svm.m36, &svm.m57,
    ] {
        if m.nr_class != 2 {
            return Err("[SpectrumList_ChargeStateCalculator] ETD SVM model is not binary".into());
        }
    }

    // probability[0] is usually the null hypothesis, but it switches for +4 and +2/+4
    let p = |m: &SvmModel| m.predict_probability(&nodes);
    let mut predicted = Vec::new();
    if p(&svm.m2)?[1] > min_probability {
        predicted.push(2);
    }
    if p(&svm.m3)?[1] > min_probability {
        predicted.push(3);
    }
    if p(&svm.m4)?[0] > min_probability {
        predicted.push(4);
    }
    if p(&svm.m5)?[1] > min_probability {
        predicted.push(5);
    }
    if p(&svm.m6)?[1] > min_probability {
        predicted.push(6);
    }
    if p(&svm.m7)?[1] > min_probability {
        predicted.push(7);
    }
    // return early if at least one single charge model passed
    if !predicted.is_empty() {
        return Ok(predicted);
    }

    if p(&svm.m24)?[0] > min_probability {
        predicted.extend([2, 4]);
    }
    if p(&svm.m36)?[1] > min_probability {
        predicted.extend([3, 6]);
    }
    let last = p(&svm.m57)?;
    if last[1] > min_probability {
        predicted.extend([5, 7]);
    }
    // return early if at least one ambiguous charge model passed
    if !predicted.is_empty() {
        return Ok(predicted);
    }

    predicted.extend([2, 3, 4, 6]);
    // pwiz tests the last model's (m57) probabilities here
    if last[0] < min_probability {
        predicted.extend([5, 7]);
    }
    Ok(predicted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_decode() {
        let svm = EtdSvm::get().unwrap();
        let ls: Vec<usize> = [
            &svm.m2, &svm.m3, &svm.m4, &svm.m5, &svm.m6, &svm.m7, &svm.m24, &svm.m36, &svm.m57,
        ]
        .iter()
        .map(|m| m.l)
        .collect();
        assert_eq!(ls, [115, 364, 404, 451, 321, 2610, 796, 630, 499]);
        assert_eq!(svm.m4.label, [4, -1]);
        assert_eq!(svm.m24.label, [24, -1]);
        assert_eq!(svm.m2.label, [-1, 2]);
    }

    #[test]
    fn feature_count_is_45() {
        for mz in [400.0, 529.7, 695.04, 1066.72, 1390.47] {
            // empty spectrum: only the feature table is exercised before scaling
            let r = etd_predict_charge(mz, &[], 0.98);
            assert!(r.is_ok(), "{mz}: {r:?}");
        }
    }
}
