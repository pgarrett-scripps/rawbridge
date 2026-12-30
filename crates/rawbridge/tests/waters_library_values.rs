//! Waters values that msconvert writes for want of better ones, and that the library does not repeat:
//! the total ion current of a whole scan on each of its drift bins, and set masses and collision
//! energies cut to six digits. msconvert's own values stay in the reader `rawbridge convert` uses.
//!
//! Data: pwiz's Waters test data under `~/.cache/msconvert-rs` (a missing file skips its case).

#![cfg(feature = "waters")]
#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::adapters::waters::ReaderWaters;
use rawbridge::{Run, Settings};
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::{
    MS_collision_energy, MS_selected_ion_m_z, MS_total_ion_current, SpectrumListPtr,
};
use std::path::PathBuf;

fn fixture(name: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let path = PathBuf::from(home.unwrap_or_default())
        .join(".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data")
        .join(name);
    if !path.exists() {
        require_fixtures::skip(path.display().to_string());
        return None;
    }
    Some(path)
}

/// `name` in the library and in msconvert's reader.
fn open(name: &str, combine: bool) -> Option<(Run, SpectrumListPtr)> {
    let path = fixture(name)?;
    let mut settings = Settings::default();
    settings.combine_ion_mobility_spectra = combine;
    let config = ReaderConfig {
        combine_ion_mobility_spectra: combine,
        ..ReaderConfig::default()
    };
    let msd = ReaderWaters
        .read(path.to_str().unwrap(), &[], 0, &config)
        .unwrap();
    let run = rawbridge::open_with(&path, &settings).unwrap();
    Some((run, msd.run.spectrum_list_ptr.unwrap()))
}

#[test]
fn drift_bins_do_not_have_the_total_of_their_scan() {
    for name in ["HDMSe_Short_noLM.raw", "SONAR_Short.raw"] {
        let Some((run, msconvert)) = open(name, false) else {
            continue;
        };
        let mut bins = 0;
        for i in (0..run.len()).step_by(7) {
            let written = msconvert.spectrum(i, false).unwrap();
            assert!(written.params.has_cv_param(MS_total_ion_current));
            for s in [run.get_metadata(i).unwrap(), run.get(i).unwrap()] {
                let totals = (s.tic, s.base_peak_mz, s.base_peak_intensity);
                // the scans of a function without drift bins keep theirs
                if totals != (None, None, None) {
                    let sum: f64 = s.intensity.iter().map(|&v| f64::from(v)).sum();
                    assert!(s.base_peak_mz.is_some(), "{name} {}", s.native_id);
                    assert!(
                        s.metadata_only || (sum - s.tic.unwrap()).abs() <= 1.0 + sum * 1e-3,
                        "{name} {}: {sum} {totals:?}",
                        s.native_id
                    );
                } else {
                    bins += 1;
                }
            }
        }
        assert!(bins > 0, "{name}");

        // a combined scan is the whole scan
        let (run, _) = open(name, true).unwrap();
        assert!(run.get_metadata(0).unwrap().tic.is_some(), "{name}");
    }
}

#[test]
fn set_mass_and_collision_energy_have_the_stored_precision() {
    // The first spectrum of a function, its stored set mass, and the one msconvert writes.
    let set_masses = [
        // `Set Mass` of the scan
        ("ATEHLSTLSEK_LM_684.3469.raw", 2, 608.320_6_f32, 608.321),
        // of the function: the scan's is 0
        ("160109_Mix1_calcurve_070.raw", 17, 602.794_6, 602.795),
    ];
    for (name, function, stored, written) in set_masses {
        let Some((run, msconvert)) = open(name, true) else {
            continue;
        };
        let id = format!("function={function} process=0 scan=1");
        let i = msconvert.find(&id);
        let s = run.get_metadata(i).unwrap();
        assert_eq!(s.native_id, id);
        let p = &s.precursors[0];
        assert_eq!(p.selected_mz, Some(f64::from(stored)), "{name}");
        assert_eq!(p.isolation_target_mz, p.selected_mz, "{name}");
        let ion = msconvert.spectrum(i, false).unwrap().precursors[0].selected_ions[0].clone();
        let ion: f64 = ion
            .params
            .cv_param(MS_selected_ion_m_z)
            .value
            .parse()
            .unwrap();
        assert_eq!(ion, written, "{name}");
    }

    // Every value is a stored single-precision number, and msconvert's is that in six digits.
    let mut finer = [0, 0];
    for name in [
        "091204_NFDM_008.raw",
        "ATEHLSTLSEK_LM_684.3469.raw",
        "ATEHLSTLSEK_profile.raw",
        "HDDDA_Short_noLM.raw",
        "MSe_Short.raw",
    ] {
        let Some((run, msconvert)) = open(name, true) else {
            continue;
        };
        for i in 0..run.len() {
            let s = run.get_metadata(i).unwrap();
            let written = msconvert.spectrum(i, false).unwrap();
            for (p, w) in s.precursors.iter().zip(&written.precursors) {
                let ion = w.selected_ions[0].params.cv_param(MS_selected_ion_m_z);
                let energy = w.activation.params.cv_param(MS_collision_energy);
                let pairs = [(p.selected_mz, ion), (p.collision_energy, energy)];
                for (k, (value, written)) in pairs.into_iter().enumerate() {
                    let Some(value) = value else { continue };
                    let written: f64 = written.value.parse().unwrap();
                    assert_eq!(f64::from(value as f32), value, "{name} {}", s.native_id);
                    assert!((value - written).abs() <= written * 5.1e-6, "{name} {i}");
                    finer[k] += usize::from(value != written);
                }
            }
        }
    }
    if fixture("MSe_Short.raw").is_some() {
        assert!(finer[0] > 0 && finer[1] > 0, "{finer:?}");
    }
}

#[test]
fn total_ion_current_of_a_scan_is_the_stored_one() {
    let Some((run, msconvert)) = open("091204_NFDM_008.raw", true) else {
        return;
    };
    // A scan, its stored total ion current, and the one msconvert writes.
    for (id, stored, written) in [
        ("function=1 process=0 scan=3", 1_478.562_7_f32, 1479.0),
        ("function=2 process=0 scan=1", 2.025_316_5, 2.0),
        ("function=9 process=0 scan=2", 0.0, 0.0),
    ] {
        let i = msconvert.find(id);
        for s in [run.get_metadata(i).unwrap(), run.get(i).unwrap()] {
            assert_eq!(s.native_id, id);
            assert_eq!(s.tic, Some(f64::from(stored)), "{id}");
        }
        let s = msconvert.spectrum(i, false).unwrap();
        let tic: f64 = s
            .params
            .cv_param(MS_total_ion_current)
            .value
            .parse()
            .unwrap();
        assert_eq!(tic, written, "{id}");
    }
}
