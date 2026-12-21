//! Reads public PRIDE RAW files and checks values taken from the oracle's conversion of the same
//! files (pwiz msconvert 3.0.26121, the parity harness's docker image).
//!
//! The files are too large to commit and a RAW file cannot be sliced, so these tests are ignored
//! by default and look for each file under `~/Data/public/rawbridge/thermo/<accession>/`
//! (override the directory with `RAWBRIDGE_PUBLIC_THERMO`). Fetch them from PRIDE (licence CC0,
//! the PRIDE default) with the URLs below, check the SHA-256, then run
//! `cargo test -p rawbridge --features thermo-msconvert --test thermo_public_data -- --ignored`. A missing file fails.
//!
//! | Accession | File | Size | SHA-256 |
//! | --- | --- | --- | --- |
//! | PXD016766 | dq_00096_11cell_90min_sps_A3.raw | 203822033 | 7b24441bf351bd92ccdcd1f051071bd13d61370f85702327c26bf25f6c8cda59 |
//! | PXD070496 | 02309a_GB9-TUM_mod_pY_21_01_01-ETD-1h-R1.raw | 319831298 | c036a80bd93ff34780dae0c31a1d25675f10b88112baf7696835ab4c14fe2802 |
//! | PXD066444 | NB_Q_06_tSIM1.raw | 70977980 | e8282429df7fe6ade5b4e7c8bc6736cd3b31a353b5f7b29160f69f235fe96d4d |
//! | PXD066683 | 240612_HA_64.raw | 275086761 | 1d6274ccd018fe4404792a7f2eac1aee0a969af3d482c84f3d59c92f7353bb42 |
//! | PXD021708 | PXP0641_pax8xlink_preomics_plusDNA_BLU3_2018_0093.raw | 627493928 | 851730f22b8bf412efe419f1bafde3b8f7456eed57f1b32b07e880101a549680 |
//! | PXD022452 | 16-1103_Govorun_PGC_M_6_b_ORBI1968.raw | 271162861 | e0e59f289f57984fa85c6a8e45a9eccb82745ab0e9c9dd8168274a28619eca4d |
//! | MSV000096510 | 20220301_OK_75_OK2_50_29_1_neg.raw | 36898341 | c4079f99ff6030e33ddb3fbc543e4d2efd3f63b97d663fc418e2c3d4220285e2 |
//!
//! URLs: `https://ftp.pride.ebi.ac.uk/pride/data/archive/2022/01/PXD016766/<file>`,
//! `.../2026/12/PXD070496/<file>`, `.../2026/05/PXD066444/<file>`, `.../2025/07/PXD066683/<file>`,
//! `.../2021/03/PXD021708/<file>`, `.../2021/11/PXD022452/<file>`; MSV000096510 is on MassIVE
//! (CC0): `https://massive.ucsd.edu/ProteoSAFe/DownloadResultFile?file=f.MSV000096510/raw/raw/<file>&forceDownload=true`.

use rawbridge::adapters::thermo::ReaderThermo;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

fn public(accession: &str, name: &str) -> String {
    let base = std::env::var_os("RAWBRIDGE_PUBLIC_THERMO")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").expect("HOME"))
                .join("Data/public/rawbridge/thermo")
        });
    let p = base.join(accession).join(name);
    assert!(p.exists(), "public RAW file missing: {}", p.display());
    p.to_string_lossy().into_owned()
}

fn filter(s: &Spectrum) -> String {
    s.scan_list.scans[0]
        .cv_param(MS_filter_string)
        .value
        .clone()
}

fn spectrum_by_scan(msd: &MSData, scan: u32) -> SpectrumPtr {
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let i = sl.find(&format!("controllerType=0 controllerNumber=1 scan={scan}"));
    assert!(i < sl.size(), "scan {scan} not found");
    sl.spectrum(i, true).unwrap()
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd016766_rapid_ion_trap_ms2_and_sps_ms3_match_oracle() {
    // Orbitrap Eclipse TMT SPS-MS3 (RAW format 66): ITMS MS2 at rapid scan rate ("r")
    let path = public("PXD016766", "dq_00096_11cell_90min_sps_A3.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    let s = spectrum_by_scan(&msd, 3);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI r d Full ms2 648.2341@cid35.00 [174.0000-1307.0000]"
    );
    let s = spectrum_by_scan(&msd, 4);
    assert_eq!(s.default_array_length, 120);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI r d Full ms2 784.2747@cid35.00 [211.0000-1579.0000]"
    );
    let p = &s.precursors[0];
    assert!(p.activation.has_cv_param(MS_collision_induced_dissociation));
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd070496_chained_ethcd_and_etcid_match_oracle() {
    // ProteomeTools ETD method on an Orbitrap Fusion Lumos: ETD, EThcD and ETciD of one
    // precursor, the supplemental step a reaction word with flag 0x1000 (4107, 4097)
    let path = public("PXD070496", "02309a_GB9-TUM_mod_pY_21_01_01-ETD-1h-R1.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 16724);
    let s = spectrum_by_scan(&msd, 415);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI d Full ms2 766.3613@etd123.04 [100.0000-1543.0000]"
    );
    let s = spectrum_by_scan(&msd, 416);
    assert_eq!(s.default_array_length, 11);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI d sa Full ms2 766.3613@etd123.04@hcd28.00 [100.0000-1543.0000]"
    );
    assert_eq!(s.precursors.len(), 1);
    let a = &s.precursors[0].activation;
    assert!(a.has_cv_param(MS_ETD));
    assert!(a.has_cv_param(MS_beam_type_collision_induced_dissociation));
    assert!(a.has_cv_param(MS_supplemental_beam_type_collision_induced_dissociation));
    assert_eq!(
        a.cv_param(MS_supplemental_collision_energy)
            .value_as::<f64>()
            .unwrap(),
        28.0
    );
    let s = spectrum_by_scan(&msd, 417);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI d sa Full ms2 766.3613@etd123.04@cid35.00 [100.0000-1543.0000]"
    );
    let a = &s.precursors[0].activation;
    assert!(a.has_cv_param(MS_ETD));
    assert!(a.has_cv_param(MS_collision_induced_dissociation));
    assert!(a.has_cv_param(MS_supplemental_collision_induced_dissociation));
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd066444_msx_tsim_spectra_match_oracle() {
    // Q Exactive HF multiplexed tSIM (two 4-range filters sharing 487.2791-489.2791)
    let path = public("PXD066444", "NB_Q_06_tSIM1.raw");
    let config = ReaderConfig {
        sim_as_spectra: true,
        ..ReaderConfig::default()
    };
    let msd = ReaderThermo.read(&path, &[], 0, &config).unwrap();
    let s = spectrum_by_scan(&msd, 1);
    assert!(s.has_cv_param(MS_SIM_spectrum));
    assert_eq!(s.default_array_length, 1505);
    assert_eq!(
        filter(&s),
        "FTMS + p NSI SIM msx ms [352.2183-354.2183, 372.2158-374.2158, 380.7291-382.7291, 487.2791-489.2791]"
    );
    assert_eq!(s.scan_list.scans[0].scan_windows.len(), 4);
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd066444_shared_range_sim_chromatograms_match_oracle() {
    // without simAsSpectra: one SIM chromatogram per range of each filter; the shared range
    // 488.2791 appears once per filter and holds the scans of both (RawFileReader's partial
    // filter "SIM ms [487.2791-489.2791]" matches both filters)
    let path = public("PXD066444", "NB_Q_06_tSIM1.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 2247);
    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    let ids: Vec<String> = (0..cl.size())
        .map(|i| cl.chromatogram(i, false).unwrap().identity.id.clone())
        .collect();
    assert_eq!(
        ids,
        [
            "TIC",
            "SIM SIC 353.2183",
            "SIM SIC 373.2158",
            "SIM SIC 381.7291",
            "SIM SIC 488.2791",
            "SIM SIC 353.7103",
            "SIM SIC 373.7078",
            "SIM SIC 382.2211",
            "SIM SIC 488.2791",
        ]
    );
    let lens: Vec<usize> = (1..cl.size())
        .map(|i| cl.chromatogram(i, true).unwrap().default_array_length)
        .collect();
    assert_eq!(lens, [2816, 2816, 2816, 5631, 2815, 2815, 2815, 5631]);
    let c = cl.chromatogram(4, true).unwrap();
    let v = c.get_intensity_array().unwrap();
    // oracle (32-bit): first, second and last points
    assert_eq!(f64::from(v.data[0] as f32), 34_184.070_312_5);
    assert_eq!(f64::from(v.data[1] as f32), 31_586.0);
    assert_eq!(f64::from(v.data[5630] as f32), 336_839.437_5);
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd066683_faims_dda_matches_oracle() {
    // Orbitrap Exploris 480 FAIMS DDA: the CV token comes before the dependent-scan "d"
    let path = public("PXD066683", "240612_HA_64.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 44782);
    let s = spectrum_by_scan(&msd, 1);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI cv=-45.00 Full ms [350.0000-1200.0000]"
    );
    let s = spectrum_by_scan(&msd, 7);
    assert_eq!(s.default_array_length, 9);
    assert_eq!(
        filter(&s),
        "FTMS + c NSI cv=-55.00 d Full ms2 398.2414@hcd28.00 [140.0000-1450.0000]"
    );
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd021708_ms3_without_sps_matches_oracle() {
    // Orbitrap Fusion Lumos crosslink MS2-MS3 (RAW format 66): rapid ITMS MS3 of an HCD
    // fragment, no SPS; the oracle lists the MS2 fragment first, both with charge 2
    let path = public(
        "PXD021708",
        "PXP0641_pax8xlink_preomics_plusDNA_BLU3_2018_0093.raw",
    );
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 69671);
    let s = spectrum_by_scan(&msd, 7);
    assert_eq!(s.default_array_length, 77);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI r d Full ms3 337.1752@cid30.00 404.2268@hcd30.00 [100.0000-819.0000]"
    );
    let targets: Vec<f64> = s
        .precursors
        .iter()
        .map(|p| {
            p.isolation_window
                .cv_param(MS_isolation_window_target_m_z)
                .value_as::<f64>()
                .unwrap()
        })
        .collect();
    assert_eq!(targets, [404.226806640625, 337.175170898438]);
    let charges: Vec<String> = s
        .precursors
        .iter()
        .map(|p| p.selected_ions[0].cv_param(MS_charge_state).value.clone())
        .collect();
    assert_eq!(charges, ["2", "2"]);
}

#[test]
#[ignore = "needs public PRIDE RAW files under ~/Data/public/rawbridge/thermo"]
fn pxd022452_wideband_matches_oracle() {
    // LTQ Orbitrap Velos (RAW format 64), CID with wideband activation: the oracle writes the
    // wideband token "w" right after the dependent-scan "d"
    let path = public("PXD022452", "16-1103_Govorun_PGC_M_6_b_ORBI1968.raw");
    let msd = ReaderThermo
        .read(&path, &[], 0, &ReaderConfig::default())
        .unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.clone().unwrap().size(), 28017);
    let s = spectrum_by_scan(&msd, 1);
    assert_eq!(s.default_array_length, 9325);
    assert_eq!(filter(&s), "FTMS + p NSI Full ms [400.00-1800.00]");
    let s = spectrum_by_scan(&msd, 20);
    assert_eq!(s.default_array_length, 17);
    assert_eq!(
        filter(&s),
        "ITMS + c NSI d w Full ms2 736.75@cid35.00 [190.00-1485.00]"
    );
}

#[test]
#[ignore = "needs public RAW files under ~/Data/public/rawbridge/thermo"]
fn msv000096510_pda_controller_fails_closed() {
    // Q Exactive Focus UHPLC-PDA (controller table [5, 4, 5, 0, 3]): the oracle writes 10801 PDA
    // absorption spectra and "PDA 1" / "CAD 1" chromatograms, which nothing here decodes
    let path = public("MSV000096510", "20220301_OK_75_OK2_50_29_1_neg.raw");
    let Err(err) = ReaderThermo.read(&path, &[], 0, &ReaderConfig::default()) else {
        panic!("a PDA controller fails closed");
    };
    let err = err.to_string();
    assert!(err.contains("controller 4 has device type 3"), "{err}");
}
