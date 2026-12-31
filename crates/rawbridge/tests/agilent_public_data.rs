// Public Agilent acquisitions (PRIDE, CC0) diffed in full against the pwiz oracle (msconvert
// 3.0.26121 at ed8dc8a, default arguments). The inputs and the oracle output are not in the repo:
// each case skips when its files are missing. Layout, under $RAWBRIDGE_PUBLIC_DATA (default
// ~/Data/public/rawbridge/agilent):
//
//   <accession>/<path>.d                  the acquisition, unzipped from PRIDE
//   oracle/<accession>/<name>.mzML        `msconvert <name>.d` in the oracle image
//
// See docs/differences/reader-agilent.md ("Public data") for sources and SHA-256 sums.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::agilent::ReaderAgilent;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

fn root() -> Option<PathBuf> {
    if let Some(r) = std::env::var_os("RAWBRIDGE_PUBLIC_DATA") {
        return Some(PathBuf::from(r));
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| PathBuf::from(h).join("Data/public/rawbridge/agilent"))
}

fn diff_config() -> DiffConfig {
    DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    }
}

/// Read `<accession>/<path>` and diff spectra and chromatograms against the oracle's `<name>.mzML`.
fn assert_matches_oracle(accession: &str, path: &str) {
    assert_matches_oracle_with(accession, path, "", &ReaderConfig::default());
}

/// As [`assert_matches_oracle`], with a reader configuration whose oracle output is under
/// `oracle/<accession>/<subdir>`.
fn assert_matches_oracle_with(accession: &str, path: &str, subdir: &str, config: &ReaderConfig) {
    let Some(root) = root() else {
        require_fixtures::skip("no HOME");
        return;
    };
    let d = root.join(accession).join(path);
    let name = d.file_stem().unwrap().to_string_lossy().into_owned();
    let oracle = root
        .join("oracle")
        .join(accession)
        .join(subdir)
        .join(format!("{name}.mzML"));
    if !d.is_dir() || !oracle.is_file() {
        require_fixtures::skip(format!(
            "{} or {} is missing",
            d.display(),
            oracle.display()
        ));
        return;
    }
    let ours = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, config)
        .unwrap_or_else(|e| panic!("{accession} {name}: {e}"));
    let theirs = rawbridge_formats::mzml::read::read_mzml(&oracle).expect("read oracle");

    let content = |msd: &MSData| {
        let params = &msd.file_description.file_content.cv_params;
        let mut terms: Vec<_> = params.iter().map(|p| format!("{:?}", p.cvid)).collect();
        terms.sort_unstable();
        terms
    };
    assert_eq!(
        content(&ours),
        content(&theirs),
        "{accession} {name}: fileContent"
    );
    let components = |msd: &MSData| -> Vec<_> {
        let configurations = &msd.instrument_configuration_ptrs;
        configurations
            .iter()
            .map(|ic| format!("{:?}", ic.component_list))
            .collect()
    };
    assert_eq!(
        components(&ours),
        components(&theirs),
        "{accession} {name}: ion source, analyzers and detector"
    );

    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(
        ours.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        &mut ab,
        &mut ba,
        &diff_config(),
    )
    .unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{accession} {name}: {} spectra differ, first ours={:?} oracle={:?}",
        ab.spectra.len(),
        ab.spectra.first().map(|s| format!("{s:?}")),
        ba.spectra.first().map(|s| format!("{s:?}")),
    );

    let (mut ab, mut ba) = (
        ChromatogramListSimple::default(),
        ChromatogramListSimple::default(),
    );
    diff_chromatogram_list(
        ours.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.chromatogram_list_ptr.as_ref().unwrap().as_ref(),
        &mut ab,
        &mut ba,
        &diff_config(),
    )
    .unwrap();
    assert!(
        ab.chromatograms.is_empty() && ba.chromatograms.is_empty(),
        "{accession} {name}: chromatograms differ, first ours={:?} oracle={:?}",
        ab.chromatograms.first().map(|c| format!("{c:?}")),
        ba.chromatograms.first().map(|c| format!("{c:?}")),
    );
}

/// G6550A Q-TOF peptide DDA, centroid-only (no MSProfile.bin), MSMassCal.bin, BinPump.
#[test]
fn pxd007772_qtof_dda_centroid_only() {
    assert_matches_oracle("PXD007772", "160915KatESPsample11.d");
}

/// G6550A Q-TOF peptide DDA, centroid records next to an unreferenced MSProfile.bin, IsoPump and
/// BinPump.
#[test]
fn pxd020215_qtof_dda_centroids_with_profile_file() {
    assert_matches_oracle("PXD020215", "MC2.d");
}

#[test]
fn pxd020434_qtof_dda_centroids_with_profile_file() {
    assert_matches_oracle("PXD020434", "FliMn-100-MS2.d");
}

/// Q-TOF peptide DDA (AspN digest), BinPump and LowflowPump.
#[test]
fn pxd032664_qtof_dda_binpump_lowflowpump() {
    assert_matches_oracle("PXD032664", "210217_SEC4_AspN/210217_SEC4_AspN.d");
}

/// G6230B TOF, profile spectra (MSProfile.bin) with MSMassCal.bin, VWD and two BinPumps.
#[test]
fn pxd073416_tof_profile() {
    assert_matches_oracle("PXD073416", "240725 BP42568-1.d");
}

/// PXD073416 through `peakPicking vendor`: 57 scans store no centroids (empty, as in pwiz) and
/// scan 14213 stores one, whose 12-byte block was once read as a quadrupole profile.
#[test]
fn pxd073416_stored_centroids() {
    use rawbridge_filters::IntegerSet;
    use rawbridge_filters::spectrum::peak_picking as pp;
    let Some(root) = root() else {
        require_fixtures::skip("no HOME");
        return;
    };
    let d = root.join("PXD073416/240725 BP42568-1.d");
    if !d.is_dir() {
        require_fixtures::skip(format!("{} is missing", d.display()));
        return;
    }
    let msd = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap();
    rawbridge::adapters::register_stored_centroids();
    let (list, coverage) = pp::SpectrumListPeakPicker::with_stored_centroids(
        msd.run.spectrum_list_ptr.clone().unwrap(),
        std::sync::Arc::new(pp::LocalMaximumPeakDetector::new(3)),
        IntegerSet::parsed("1-").unwrap(),
    );
    assert_eq!(coverage, pp::StoredCentroidCoverage::All);
    let mut empty = 0;
    for i in 0..list.size() {
        let s = list.spectrum(i, true).unwrap();
        assert!(s.has_cv_param(MS_centroid_spectrum), "{}", s.identity.id);
        let mz = &s.get_mz_array().unwrap().data;
        empty += usize::from(mz.is_empty());
        if s.identity.id == "scanId=14213" {
            assert_eq!(mz.len(), 1);
            assert!((mz[0] - 755.385636462379).abs() < 1e-9, "{mz:?}");
        }
    }
    assert_eq!((list.size(), empty), (297, 57));
}

/// G6545B Q-TOF, Targeted MS/MS by infusion (MetaboLights MTBLS1334).
#[test]
fn mtbls1334_qtof_targeted_msms() {
    assert_matches_oracle("MTBLS1334", "STD_neg_MSMS_1min0069.d");
}

/// G6546A Q-TOF, Auto MS/MS (DDA) with DAD, HiP-ALS, IsoPump, BinPump and TCC (MTBLS8088).
#[test]
fn mtbls8088_6546_dda_with_lc_signals() {
    assert_matches_oracle("MTBLS8088", "Me_27_UV_auto_POs_2.d");
}

/// G6546A Q-TOF, All Ions MS/MS (MS1 scans at several collision energies), LC signals (MTBLS8088).
#[test]
fn mtbls8088_6546_all_ions() {
    assert_matches_oracle("MTBLS8088", "P_UV2_2_allions.d");
}

/// G6520B Q-TOF DDA, profiles only (no MSPeak.bin), recalibrated in MassHunter: MSUserCal.bin moves
/// the m/z by 30 ppm. The oracle ran on a writable copy (pwiz opens MSUserCalIndex.bin for writing).
#[test]
fn msv000090781_profile_only_recalibrated() {
    let name = "210923_BlankMeOH_1_10uL_75-100";
    let Some(root) = root() else {
        require_fixtures::skip("no HOME");
        return;
    };
    let d = root.join("MSV000090781").join(format!("{name}.d"));
    let oracle = root
        .join("oracle/MSV000090781")
        .join(format!("{name}.mzML"));
    if !d.is_dir() || !oracle.is_file() {
        require_fixtures::skip(format!("{} or its oracle is missing", d.display()));
        return;
    }
    let ours = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap();
    let ours = ours.run.spectrum_list_ptr.unwrap();
    assert_eq!(ours.size(), 2714);
    let theirs = rawbridge_formats::mzml::read::read_mzml(&oracle).expect("read oracle");
    let theirs = theirs.run.spectrum_list_ptr.unwrap();
    assert_eq!(theirs.size(), 150);
    // the oracle's slice (index 0-49, 1332-1381, 2664-2713) has indexes of its own
    let mut slice = SpectrumListSimple::default();
    for i in 0..theirs.size() {
        let id = &theirs.spectrum_identity(i).unwrap().id;
        let mut s = (*ours.spectrum(ours.find(id), true).unwrap()).clone();
        s.identity.index = i;
        slice.spectra.push(std::sync::Arc::new(s));
    }
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(&slice, theirs.as_ref(), &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{} spectra differ, first ours={:?} oracle={:?}",
        ab.spectra.len(),
        ab.spectra.first(),
        ba.spectra.first(),
    );
}

/// G6520A Q-TOF chip DDA, centroids only, 1531 MS1 scans without points, CapPump and NanoPump signals.
#[test]
fn pxd001507_6520_empty_scans_and_nano_pumps() {
    assert_matches_oracle("PXD001507", "HemocyteCellIngelS4_6.d");
}

/// A writable copy of a public run in the temporary directory, removed when dropped.
struct TempRun(PathBuf);

impl TempRun {
    fn copy(rel: &str, tag: &str) -> Option<Self> {
        let source = root()?.join(rel);
        if !source.is_dir() {
            require_fixtures::skip(format!("{} is missing", source.display()));
            return None;
        }
        let dir = std::env::temp_dir().join(format!("agilent-{tag}-{}.d", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("AcqData")).unwrap();
        for e in std::fs::read_dir(source.join("AcqData")).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_file() {
                // not fs::copy: it keeps the read-only mode of the source
                let bytes = std::fs::read(e.path()).unwrap();
                std::fs::write(dir.join("AcqData").join(e.file_name()), bytes).unwrap();
            }
        }
        Some(TempRun(dir))
    }

    /// Replace `old`, which must occur, in a text file of AcqData.
    fn edit(&self, file: &str, old: &str, new: &str) {
        let path = self.0.join("AcqData").join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(old), "{file}: {old}");
        std::fs::write(&path, text.replacen(old, new, 1)).unwrap();
    }

    fn read(&self) -> (MSData, Vec<String>) {
        rawbridge_msdata::warning::collect(|| {
            ReaderAgilent
                .read(self.0.to_str().unwrap(), &[], 0, &ReaderConfig::default())
                .unwrap()
        })
    }
}

impl Drop for TempRun {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Assert that the spectra equal those of the oracle's `oracle/<name>.mzML`.
fn assert_spectra_match(ours: &MSData, oracle: &str) {
    let theirs =
        rawbridge_formats::mzml::read::read_mzml(&root().unwrap().join("oracle").join(oracle))
            .expect("read oracle");
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(
        ours.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        theirs.run.spectrum_list_ptr.as_ref().unwrap().as_ref(),
        &mut ab,
        &mut ba,
        &diff_config(),
    )
    .unwrap();
    assert!(ab.spectra.is_empty() && ba.spectra.is_empty(), "{oracle}");
}

/// What the spectra do not need never refuses a run: one warning each, all spectra equal to pwiz's.
#[test]
fn unreadable_extras_are_left_out() {
    let Some(run) = TempRun::copy("PXD001507/HemocyteCellIngelS4_6.d", "extras") else {
        return;
    };
    std::fs::remove_file(run.0.join("AcqData/CapPump1.cg")).unwrap();
    std::fs::write(run.0.join("AcqData/NanoPump1.cg"), [0u8; 90]).unwrap();
    std::fs::write(run.0.join("AcqData/DAD1.sd"), [1u8; 40]).unwrap();
    std::fs::write(run.0.join("AcqData/DAD2.sd"), [1u8; 40]).unwrap();
    run.edit("Contents.xml", "2014-02-16T14:25:03Z", "yesterday");
    let (msd, warnings) = run.read();
    assert_spectra_match(&msd, "PXD001507/HemocyteCellIngelS4_6.mzML");
    assert_eq!(
        msd.run.chromatogram_list_ptr.as_ref().unwrap().size(),
        1,
        "the TIC only"
    );
    assert_eq!(msd.run.start_time_stamp, "");
    let left_out: Vec<&str> = warnings
        .iter()
        .filter_map(|w| {
            w.strip_prefix("[Reader_Agilent] ")?
                .split(" left out: ")
                .next()
        })
        .collect();
    assert_eq!(
        left_out,
        [
            "start time",
            "signals of CapPump1",
            "signal NanoPump1 A",
            "signal NanoPump1 B",
            "DAD spectra"
        ],
        "{warnings:?}"
    );
}

/// Model and writer do not change what msconvert writes (made with these names, equal output):
/// another one is read with a warning. Targeted MS/MS and ion mobility.
#[test]
fn another_model_and_writer_is_read_with_a_warning() {
    for (rel, model, writer, oracle, mode) in [
        (
            "MTBLS1334/STD_neg_MSMS_1min0069.d",
            "G6545B",
            "6200 series TOF/6500 series Q-TOF B.08.00 (B8058.0)",
            "MTBLS1334/STD_neg_MSMS_1min0069.mzML",
            "Targeted MS/MS",
        ),
        (
            "MTBLS427/20150813_1_pos_GC.d",
            "G6560A",
            "6560 IM-QTOF B.06.00 (B6032)",
            "MTBLS427/20150813_1_pos_GC.mzML",
            "ion-mobility",
        ),
    ] {
        let Some(run) = TempRun::copy(rel, &mode.replace([' ', '/'], "")) else {
            continue;
        };
        assert!(run.read().1.is_empty(), "{rel}: compared as it is");
        run.edit("Devices.xml", model, "G6550A");
        run.edit("Contents.xml", writer, "B.99");
        let (msd, warnings) = run.read();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains(mode) && warnings[0].contains("not compared with msconvert"),
            "{warnings:?}"
        );
        assert_spectra_match(&msd, oracle);
    }
}

/// G6530B Q-TOF DDA, centroids only, whose scan records have no ChromScaleFactor (factor 1).
#[test]
fn pxd031771_6530_without_chrom_scale_factor() {
    assert_matches_oracle("PXD031771", "Parental_2.d");
}

/// MS/MS precursors at chosen distances around MHDAC's 10 ppm grouping limit, written into a copy of
/// PXD007772 by scripts/agilent_precursor_groups.py.
#[test]
fn precursor_groups() {
    assert_matches_oracle("precursor-groups", "160915KatESPsample11.d");
}

/// Calibrations saved after the acquisition (MSUserCal.bin), written into copies of two of the
/// runs above by scripts/agilent_user_calibration.py: a different one for each scan, and offset 0
/// (the default calibration) for every third. Profiles, no MSMassCal.bin.
#[test]
fn user_calibration_profiles() {
    assert_matches_oracle("user-calibration", "STD_neg_MSMS_1min0069.d");
}

/// Centroids, with an MSMassCal.bin that the user calibration replaces.
#[test]
fn user_calibration_centroids_over_scan_calibrations() {
    assert_matches_oracle("user-calibration", "160915KatESPsample11.d");
}

/// G6560A ion-mobility Q-TOF, drift scans and combined frames (MTBLS427).
#[test]
fn mtbls427_6560_drift_scans() {
    assert_matches_oracle("MTBLS427", "20150813_1_pos_GC.d");
}

#[test]
fn mtbls427_6560_combined() {
    assert_matches_oracle_with(
        "MTBLS427",
        "20150813_1_pos_GC.d",
        "combine",
        &ReaderConfig {
            combine_ion_mobility_spectra: true,
            ..ReaderConfig::default()
        },
    );
}

/// G6560A recalibrated by IM-MS Reprocessor (frames point into a new MSMassCal.bin, originals kept as
/// `IMSFrame[1].bin` and `MSScan[1].bin`), multiplexed and not demultiplexed (MSV000090864).
#[test]
fn msv000090864_6560_recalibrated_drift_scans() {
    assert_matches_oracle("MSV000090864", "60- Compound 14_1.d");
}

#[test]
fn msv000090864_6560_recalibrated_combined() {
    assert_matches_oracle_with(
        "MSV000090864",
        "60- Compound 14_1.d",
        "combine",
        &ReaderConfig {
            combine_ion_mobility_spectra: true,
            ..ReaderConfig::default()
        },
    );
}

/// G6560C, multiplexed and demultiplexed by the PNNL PreProcessor (`ImsMuxProcessing` 3): the empty
/// drift scans it stores are not listed. The oracle's drift scans (557 MB of mzML) were compared
/// once, all 145654 equal; the combined frames hold the same points.
#[test]
fn msv000103159_6560_demultiplexed() {
    let config = ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..ReaderConfig::default()
    };
    let run = "S815172745.d.DeMP.d";
    assert_matches_oracle_with("MSV000103159", run, "combine", &config);
    let Some(d) = root().map(|r| r.join("MSV000103159").join(run)) else {
        return;
    };
    if d.is_dir() {
        let msd = ReaderAgilent
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .unwrap();
        assert_eq!(msd.run.spectrum_list_ptr.as_ref().unwrap().size(), 145_654);
    }
}

/// All-ions frames at a fixed energy (MSV000099489, 214 MB): the pwiz fixture edited so by
/// scripts/agilent_edited_copies.py, with the same energy in method and frames, and another.
#[test]
fn ims_all_ions_at_a_fixed_energy() {
    let config = ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..ReaderConfig::default()
    };
    assert_matches_oracle_with("edited", "fixed-energy.d", "", &config);
    assert_matches_oracle_with("edited", "fixed-energy-25.d", "", &config);
}

/// A flight-time grid that starts below m/z 5: MIDAC's starts at the bin nearest to it
/// (MSV000099489, and the pwiz fixture with another calibration).
#[test]
fn ims_grid_below_mz_5() {
    assert_matches_oracle("edited", "low-mz.d");
}

/// MS/MS scans with a total ion current but no stored points (MTBLS6933): PXD007772 edited so.
#[test]
fn qtof_scans_without_their_points() {
    let ((), warnings) = rawbridge_msdata::warning::collect(|| {
        assert_matches_oracle("edited", "no-points.d");
    });
    if root().is_some_and(|r| r.join("edited/no-points.d").is_dir()) {
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("58 scans have a total ion current")),
            "{warnings:?}"
        );
    }
}

/// Scans whose profile and centroid blocks are both empty (PXD001157, every second scan):
/// MTBLS1334 edited so, with the blocks in both orders and the two profile offsets that decide
/// between an empty centroid and an empty profile spectrum.
#[test]
fn qtof_scans_with_empty_blocks() {
    assert_matches_oracle("edited", "empty-blocks.d");
}

fn as_spectra() -> ReaderConfig {
    ReaderConfig {
        srm_as_spectra: true,
        sim_as_spectra: true,
        ..ReaderConfig::default()
    }
}

/// Triple quadrupole MRM, 12 bytes per point (f64 m/z, then f32 intensities).
#[test]
fn pxd028510_qqq_mrm() {
    assert_matches_oracle("PXD028510", "24.d");
}

/// As above; the same Q1 and Q3 in several retention time windows are separate transitions.
#[test]
fn pxd059148_qqq_mrm_retention_time_windows() {
    assert_matches_oracle("PXD059148", "6383DG_0717_019_F1.d");
}

#[test]
fn mtbls14924_qqq_dynamic_mrm() {
    assert_matches_oracle("MTBLS14924", "IM-CDENs5.d");
}

/// Collision energies held by the acquisition method only (`IsCollisionEnergyDynamic`).
#[test]
fn mtbls13463_qqq_method_collision_energies() {
    let run = "20240205_AV005-AV148 NUCS_176.d";
    assert_matches_oracle("MTBLS13463", run);
    assert_matches_oracle_with("MTBLS13463", run, "srm", &as_spectra());
}

/// 16 bytes per point (f64 m/z, then f64 intensities), transitions of both polarities.
#[test]
fn msv000102622_qqq_mrm_both_polarities() {
    assert_matches_oracle("MSV000102622", "MP0015_20260616_Sample3_6.d");
}

/// GC single quadrupole, electron ionization, full scans.
#[test]
fn msv000090294_gc_single_quadrupole() {
    assert_matches_oracle("MSV000090294", "ABF_Pp_KM436_FAMEs_r3_12.D");
}

/// SIM on a 6410 triple quadrupole: the pwiz fixture, and a copy whose scans alternate between two
/// ions.
#[test]
fn sim_triple_quadrupole() {
    assert_matches_oracle_with("sim", "reserpine-MS2sim-010.d", "", &as_spectra());
    assert_matches_oracle_with("sim", "reserpine-two-ions.d", "", &as_spectra());
}

/// SIM and full scans in turn on a GC single quadrupole: MTBLS12618 N3.D without its empty second
/// time segment, on which msconvert fails.
#[test]
fn sim_gc_single_quadrupole() {
    assert_matches_oracle_with("sim", "N3-one-segment.D", "", &as_spectra());
}

/// A 6495C with an Agilent Jet Stream source (`IonMode` 2048), which msconvert writes as
/// nanoelectrospray.
#[test]
fn panorama_1965_6495c_jet_stream() {
    let ((), warnings) = rawbridge_msdata::warning::collect(|| {
        assert_matches_oracle("panorama-1965", "plate3-a3.d");
    });
    assert!(
        !warnings.iter().any(|w| w.contains("ion source left out")),
        "{warnings:?}"
    );
}

/// Chip-cube acquisition (IonMode 512) without an MSPeak.bin: pwiz fails on it
/// ("Could not find file ...MSPeak.bin"), so the reader must fail too, with a message.
#[test]
fn pxd031927_without_mspeak_fails_closed() {
    let Some(root) = root() else {
        require_fixtures::skip("no HOME");
        return;
    };
    let d = root.join("PXD031927/SNT_Rat_1_2.d");
    if !d.is_dir() {
        require_fixtures::skip(format!("{} is missing", d.display()));
        return;
    }
    let err = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .map(|_| ())
        .expect_err("pwiz cannot convert this file");
    assert!(err.to_string().contains("[Reader_Agilent]"), "{err}");
}

/// `precursorRefine` writes the stored centroids of MS1 and MS2 spectra in place of their profiles, as
/// msconvert does.
#[test]
fn mtbls1334_precursor_refine() {
    use rawbridge_filters::spectrum::precursor_refine::SpectrumListPrecursorRefine;
    let Some(root) = root() else {
        require_fixtures::skip("no HOME");
        return;
    };
    let d = root.join("MTBLS1334/STD_neg_MSMS_1min0069.d");
    let oracle = root.join("oracle/MTBLS1334/precursorRefine/STD_neg_MSMS_1min0069.mzML");
    if !d.is_dir() || !oracle.is_file() {
        require_fixtures::skip(format!(
            "{} or {} is missing",
            d.display(),
            oracle.display()
        ));
        return;
    }
    rawbridge::adapters::register_stored_centroids();
    let ours = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap();
    let inner = ours.run.spectrum_list_ptr.clone().unwrap();
    let refined = SpectrumListPrecursorRefine::new(&ours, inner).unwrap();
    let theirs = rawbridge_formats::mzml::read::read_mzml(&oracle).expect("read oracle");
    let theirs = theirs.run.spectrum_list_ptr.unwrap();
    assert_eq!((refined.size(), theirs.size()), (575, 575));
    let (mut ab, mut ba) = (SpectrumListSimple::default(), SpectrumListSimple::default());
    diff_spectrum_list(&refined, theirs.as_ref(), &mut ab, &mut ba, &diff_config()).unwrap();
    assert!(
        ab.spectra.is_empty() && ba.spectra.is_empty(),
        "{} spectra differ, first ours={:?} oracle={:?}",
        ab.spectra.len(),
        ab.spectra.first().map(|s| format!("{s:?}")),
        ba.spectra.first().map(|s| format!("{s:?}")),
    );
}
