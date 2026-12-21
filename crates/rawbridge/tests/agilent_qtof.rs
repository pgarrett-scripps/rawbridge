// Agilent Q-TOF (Devices.xml device type 6): 3T3-L1_LD.d, a G6549A data-dependent proteomics run
// with MSProfile.bin profiles. The expected values are those the pwiz oracle (msconvert 3.0.26121
// at ed8dc8a) wrote for the slices `index 0-299` and `index 900-1199`, with and without
// `peakPicking vendor` (docs/differences/reader-agilent.md). The 904 MB input is not in the repo:
// the test skips when ~/.cache/msconvert-rs/large/inputs/agilent/3T3-L1_LD.d is missing.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::adapters::agilent::{ReaderAgilent, SpectrumListAgilent};
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

/// The home directory (`HOME`, or `USERPROFILE` on Windows); `None` when neither is set.
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn qtof() -> Option<PathBuf> {
    let Some(home) = home() else {
        require_fixtures::skip("no HOME or USERPROFILE");
        return None;
    };
    let d = home.join(".cache/msconvert-rs/large/inputs/agilent/3T3-L1_LD.d");
    if !d.is_dir() {
        require_fixtures::skip(format!("{} is missing", d.display()));
        return None;
    }
    Some(d)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

fn value(p: &ParamContainer, cvid: CVID) -> f64 {
    p.cv_param(cvid)
        .value_as::<f64>()
        .unwrap_or_else(|_| panic!("{cvid:?} missing"))
}

#[test]
fn qtof_3t3_l1_matches_the_oracle() {
    let Some(d) = qtof() else {
        return;
    };
    let msd = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .expect("device type 6 (Q-TOF) reads");

    // metadata
    assert_eq!(msd.run.start_time_stamp, "2024-06-26T11:31:03Z");
    assert_eq!(msd.sample_ptrs.len(), 1);
    assert_eq!(msd.sample_ptrs[0].id, "01");
    assert_eq!(msd.sample_ptrs[0].name, "");
    let common = &msd.param_group_ptrs[0];
    assert_eq!(
        common.cv_param(MS_instrument_serial_number).value,
        "SG1951M001"
    );
    let ic = &msd.instrument_configuration_ptrs[0];
    let kinds: Vec<CVID> = ic
        .component_list
        .iter()
        .map(|c| c.params.cv_params.first().map(|p| p.cvid).unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            MS_microelectrospray,
            MS_quadrupole,
            MS_quadrupole,
            MS_time_of_flight,
            MS_multichannel_plate,
            MS_photomultiplier
        ]
    );

    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 1934);

    // MS1 profile: whole flight-time grid plus one zero bin as the scan window, zeros trimmed
    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.identity.id, "scanId=93450");
    assert!(s.has_cv_param(MS_profile_spectrum));
    assert_eq!(s.default_array_length, 200_926);
    let w = &s.scan_list.scans[0].scan_windows[0].params;
    assert!(close(value(w, MS_scan_window_lower_limit), 199.99016225638));
    assert!(close(
        value(w, MS_scan_window_upper_limit),
        2998.950747132342
    ));
    assert!(close(
        value(&s.params, MS_lowest_observed_m_z),
        400.001226379128
    ));
    let mz = s.get_mz_array().unwrap();
    let it = s.get_intensity_array().unwrap();
    assert!(close(mz.data[0], 399.9943058441277));
    assert_eq!((it.data[0], it.data[1]), (0.0, 8120.0));
    assert!(close(*mz.data.last().unwrap(), 2998.950747132342));
    assert_eq!(*it.data.last().unwrap(), 0.0);

    // data-dependent MS/MS: survey scan, charge, TIC as precursor intensity, beam-type CID
    let s = sl.spectrum(18, false).unwrap();
    let p = &s.precursors[0];
    assert_eq!(p.spectrum_id, "scanId=114746");
    let ion = &p.selected_ions[0].params;
    assert_eq!(value(ion, MS_selected_ion_m_z), 2846.1787109375);
    assert_eq!(value(ion, MS_charge_state), 3.0);
    assert_eq!(value(ion, MS_peak_intensity), 983_081_193.0);
    assert!(
        p.activation
            .has_cv_param(MS_beam_type_collision_induced_dissociation)
    );
    assert_eq!(value(&p.activation.params, MS_collision_energy), 97.7);

    // ChromScaleFactor scales TIC and base peak intensity, not the precursor intensity
    let s = sl.spectrum(56, false).unwrap();
    // written as floats: 7.61467e08 and 9291.2373 in the oracle
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-6 * b;
    assert!(near(value(&s.params, MS_total_ion_current), 761_467_000.0));
    assert!(near(value(&s.params, MS_base_peak_intensity), 9291.2373));
    let ion = &s.precursors[0].selected_ions[0].params;
    assert_eq!(value(ion, MS_peak_intensity), 461_982_378.0);

    // precursors within 10 ppm share their mean m/z (scans 107 and 111; 1292 and 1341 differ in charge)
    for (i, mz) in [
        (107, 457.780364990234),
        (111, 457.780364990234),
        (1292, 542.304077148438),
        (1341, 542.304077148438),
    ] {
        let s = sl.spectrum(i, false).unwrap();
        let ion = &s.precursors[0].selected_ions[0].params;
        assert!(close(value(ion, MS_selected_ion_m_z), mz), "spectrum {i}");
    }

    // vendor centroids: MSPeak.bin, empty with a 0-0 window when the scan stored none
    let agilent = sl
        .as_any()
        .downcast_ref::<SpectrumListAgilent>()
        .expect("SpectrumListAgilent");
    let c = agilent
        .spectrum_centroided(0, DetailLevel::FullData, &|_| true)
        .unwrap();
    assert!(c.has_cv_param(MS_centroid_spectrum));
    assert_eq!(c.default_array_length, 0);
    let w = &c.scan_list.scans[0].scan_windows[0].params;
    assert_eq!(value(w, MS_scan_window_upper_limit), 0.0);
    let c = agilent
        .spectrum_centroided(2, DetailLevel::FullData, &|_| true)
        .unwrap();
    assert_eq!(c.default_array_length, 6000);
    assert!(close(
        value(&c.params, MS_lowest_observed_m_z),
        401.79074406368
    ));
    assert!(close(
        value(&c.params, MS_highest_observed_m_z),
        2946.379721263511
    ));

    // TIC (scaled) and the pump's pressure and flow; solvent ratios, piston directions and the
    // autosampler temperature are not written
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    let ids: Vec<String> = (0..cl.size())
        .map(|i| cl.chromatogram_identity(i).unwrap().id.clone())
        .collect();
    assert_eq!(
        ids,
        ["TIC", "LowflowPump1 A:  Pressure", "LowflowPump1 B:  Flow"]
    );
    let tic = cl.chromatogram(0, true).unwrap();
    assert_eq!(tic.default_array_length, 1934);
    assert_eq!(tic.get_intensity_array().unwrap().data[56], 761_466_752.0);
    let pressure = cl.chromatogram(1, true).unwrap();
    assert!(pressure.has_cv_param(MS_pressure_chromatogram));
    assert_eq!(
        pressure.get_intensity_array().unwrap().data[0],
        18_904_000.0
    );
    let flow = cl.chromatogram(2, true).unwrap();
    assert!(flow.has_cv_param(MS_flow_rate_chromatogram));
    assert_eq!(
        flow.get_intensity_array().unwrap().data[0],
        f64::from(0.0002_f32)
    );
}
