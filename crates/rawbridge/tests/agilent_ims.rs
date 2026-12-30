// Agilent 6560 ion-mobility data diffed in full against the pwiz oracle (msconvert 3.0.26121 at
// ed8dc8a): the three ImsSynth*.d acquisitions of pwiz's Reader_Agilent_Test.data, converted
// with default arguments and with --combineIonMobilitySpectra. Neither the inputs nor the oracle
// output are in the repo; a case skips when its files are missing (and fails under
// RAWBRIDGE_REQUIRE_FIXTURES=1).
//
//   $AGILENT_PUBLIC_CORPUS (default ~/.cache/msconvert-rs/fixtures/Reader_Agilent_Test.data)/<name>.d
//   $RAWBRIDGE_PUBLIC_DATA (default ~/Data/public/rawbridge/agilent)/oracle/ims/{default,combine}/<name>.mzML

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use msc_diff::{DiffConfig, diff_chromatogram_list, diff_spectrum_list};
use rawbridge::adapters::agilent::ReaderAgilent;
use rawbridge_msdata::io::{Reader, ReaderConfig};
use rawbridge_msdata::model::*;
use std::path::PathBuf;

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn corpus() -> Option<PathBuf> {
    std::env::var_os("AGILENT_PUBLIC_CORPUS")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".cache/msconvert-rs/fixtures/Reader_Agilent_Test.data")))
}

fn oracle_root() -> Option<PathBuf> {
    std::env::var_os("RAWBRIDGE_PUBLIC_DATA")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join("Data/public/rawbridge/agilent")))
        .map(|r| r.join("oracle/ims"))
}

fn diff_config() -> DiffConfig {
    DiffConfig {
        ignore_versions: true,
        ignore_data_processing: true,
        ..DiffConfig::strict()
    }
}

fn read(name: &str, mode: &str, config: &ReaderConfig) -> Option<(MSData, MSData)> {
    let (Some(corpus), Some(oracle_root)) = (corpus(), oracle_root()) else {
        require_fixtures::skip("no HOME");
        return None;
    };
    let d = corpus.join(format!("{name}.d"));
    let oracle = oracle_root.join(mode).join(format!("{name}.mzML"));
    if !d.is_dir() || !oracle.is_file() {
        require_fixtures::skip(format!(
            "{} or {} is missing",
            d.display(),
            oracle.display()
        ));
        return None;
    }
    let ours = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, config)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let theirs = rawbridge_formats::mzml::read::read_mzml(&oracle).expect("read oracle");
    Some((ours, theirs))
}

fn assert_matches(name: &str, mode: &str, config: &ReaderConfig) {
    let Some((ours, theirs)) = read(name, mode, config) else {
        return;
    };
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
        "{name} {mode}: {} spectra differ, first ours={:?} oracle={:?}",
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
        "{name} {mode}: chromatograms differ, first ours={:?} oracle={:?}",
        ab.chromatograms.first().map(|c| format!("{c:?}")),
        ba.chromatograms.first().map(|c| format!("{c:?}")),
    );
    // MIDAC's metadata: Contents.xml instrument name and software version, no serial number
    let model = |m: &MSData| {
        m.param_group_ptrs
            .first()
            .map(|g| format!("{:?}", g.user_params))
            .unwrap_or_default()
    };
    assert_eq!(model(&ours), model(&theirs), "{name}: instrument model");
    let version = |m: &MSData| {
        m.software_ptrs
            .iter()
            .find(|s| s.id == "MassHunter")
            .map(|s| s.version.clone())
    };
    assert_eq!(
        version(&ours),
        version(&theirs),
        "{name}: MassHunter version"
    );
}

fn combined() -> ReaderConfig {
    ReaderConfig {
        combine_ion_mobility_spectra: true,
        ..ReaderConfig::default()
    }
}

#[test]
fn ims_ccs_drift_scans() {
    assert_matches("ImsSynthCCS", "default", &ReaderConfig::default());
}

#[test]
fn ims_ccs_combined() {
    assert_matches("ImsSynthCCS", "combine", &combined());
}

/// All-ions frames: high-energy frames are MS2 with the collision energy ramp's last energy.
#[test]
fn ims_all_ions_drift_scans() {
    assert_matches("ImsSynthAllIons", "default", &ReaderConfig::default());
}

#[test]
fn ims_all_ions_combined() {
    assert_matches("ImsSynthAllIons", "combine", &combined());
}

#[test]
fn ims_chrom_drift_scans() {
    assert_matches("ImsSynth_Chrom", "default", &ReaderConfig::default());
}

#[test]
fn ims_chrom_combined() {
    assert_matches("ImsSynth_Chrom", "combine", &combined());
}

/// Writers read spectrum 0 without its arrays before the first full one
/// (`SpectrumWorkerThreads`), so metadata must be readable: it has the full spectrum's array
/// length, MS level, scan times and precursors, and no arrays.
#[test]
fn ims_metadata_without_arrays() {
    for name in ["ImsSynthCCS", "ImsSynthAllIons", "ImsSynth_Chrom"] {
        for (mode, config) in [
            ("default", ReaderConfig::default()),
            ("combine", combined()),
        ] {
            let Some((ours, _)) = read(name, mode, &config) else {
                return;
            };
            let list = ours.run.spectrum_list_ptr.as_ref().unwrap();
            for i in 0..list.size() {
                let full = list.spectrum(i, true).unwrap();
                let meta = list
                    .spectrum(i, false)
                    .unwrap_or_else(|e| panic!("{name} {mode} spectrum {i}: {e}"));
                assert!(meta.binary_data_array_ptrs.is_empty());
                assert_eq!(meta.default_array_length, full.default_array_length);
                assert_eq!(meta.cv_param(MS_ms_level), full.cv_param(MS_ms_level));
                assert_eq!(
                    format!("{:?}", meta.scan_list),
                    format!("{:?}", full.scan_list)
                );
                assert_eq!(
                    format!("{:?}", meta.precursors),
                    format!("{:?}", full.precursors)
                );
            }
        }
    }
}

/// MIDAC options whose output was not checked against pwiz fail closed.
#[test]
fn ims_unverified_options_fail_closed() {
    let Some(d) = corpus().map(|c| c.join("ImsSynthCCS.d")) else {
        require_fixtures::skip("no HOME");
        return;
    };
    if !d.is_dir() {
        require_fixtures::skip(format!("{} is missing", d.display()));
        return;
    }
    for config in [
        ReaderConfig {
            accept_zero_length_spectra: true,
            ..ReaderConfig::default()
        },
        ReaderConfig {
            ignore_zero_intensity_points: true,
            ..combined()
        },
    ] {
        let err = ReaderAgilent
            .read(d.to_str().unwrap(), &[], 0, &config)
            .map(|_| ())
            .expect_err("unverified option");
        assert!(err.to_string().contains("[Reader_Agilent]"), "{err}");
    }
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

/// Ion mobility with a MaxMsPerFrame past i32, or with an energy ramp that does not end at its
/// largest energy, fails closed.
#[test]
fn ims_frame_size_and_energy_ramp_fail_closed() {
    let Some(root) = corpus() else {
        return;
    };
    if !root.join("ImsSynthCCS.d").is_dir() {
        return;
    }
    let edits = [
        (
            "ImsSynthCCS.d",
            "MaxMsPerFrame>355<",
            "MaxMsPerFrame>4000000000<",
        ),
        ("ImsSynthAllIons.d", "e=\"30\"", "e=\"10\""),
    ];
    let file = "IMSFrameMeth.xml";
    for (k, (run, from, to)) in edits.into_iter().enumerate() {
        let tmp = std::env::temp_dir().join(format!("agilent-ims-gate-{}-{k}", std::process::id()));
        let copy = tmp.join(run);
        copy_dir(&root.join(run), &copy);
        let path = copy.join("AcqData").join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{file} holds no {from}");
        std::fs::write(&path, text.replace(from, to)).unwrap();
        let err = ReaderAgilent
            .read(copy.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .map(|_| ())
            .expect_err(file);
        let msg = err.to_string();
        assert!(
            msg.contains("not verified") || msg.contains("MaxMsPerFrame"),
            "{file}: {err}"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

/// A drift scan stored as the 20-byte grid alone with a total ion current of 0 is empty, as
/// demultiplexed files store it (MSV000103159): `AgilentDataset` reads it without points and the
/// spectrum list leaves it out. The same block with a total ion current is cut short, for both.
#[test]
fn ims_drift_scan_of_the_grid_alone() {
    use rawbridge_agilent::AgilentDataset;
    let Some(run) = corpus().map(|c| c.join("ImsSynthCCS.d")) else {
        require_fixtures::skip("no HOME");
        return;
    };
    if !run.is_dir() {
        require_fixtures::skip(format!("{} is missing", run.display()));
        return;
    }
    let listed = |d: &std::path::Path| {
        ReaderAgilent
            .read(d.to_str().unwrap(), &[], 0, &ReaderConfig::default())
            .map(|msd| {
                let list = msd.run.spectrum_list_ptr.clone().unwrap();
                let read = (0..list.size()).try_for_each(|i| list.spectrum(i, true).map(|_| ()));
                (list.size(), read.map_err(|e| e.to_string()))
            })
            .unwrap()
    };
    let ds = AgilentDataset::open(&run).unwrap();
    let k = ds.records().iter().position(|r| r.tic > 0.0).unwrap();
    let record = ds.records()[k].record_offset;
    let at = |name: &str| {
        let field = ds.layout().0.fields.iter().find(|f| f.name == name);
        usize::try_from(record).unwrap() + field.unwrap().offset
    };
    let (all, read) = listed(&run);
    read.unwrap();
    for (tic, empty) in [(0.0f64, true), (ds.records()[k].tic, false)] {
        let tmp =
            std::env::temp_dir().join(format!("agilent-ims-grid-{}-{empty}", std::process::id()));
        let copy = tmp.join("ImsSynthCCS.d");
        copy_dir(&run, &copy);
        let path = copy.join("AcqData/MSScan.bin");
        let mut scans = std::fs::read(&path).unwrap();
        for name in ["MsProfByteCount", "MsProfFullByteCount"] {
            scans[at(name)..][..4].copy_from_slice(&20i32.to_le_bytes());
        }
        scans[at("TIC")..][..8].copy_from_slice(&tic.to_le_bytes());
        std::fs::write(&path, scans).unwrap();

        let native = AgilentDataset::open(&copy)
            .unwrap()
            .read_spectrum(0, k as u64);
        let (size, read) = listed(&copy);
        if empty {
            let s = native.unwrap();
            assert!(s.mz.is_empty() && s.intensity.is_empty());
            assert_eq!(s.total_ion_current, Some(0.0));
            assert_eq!(size, all - 1);
            read.unwrap();
        } else {
            let e = native.unwrap_err().to_string();
            assert!(e.contains("cut short"), "{e}");
            assert_eq!(size, all);
            let e = read.unwrap_err();
            assert!(e.contains("cut short"), "{e}");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

/// pwiz's own reference for globalChromatogramsAreMs1Only on all-ions frames
/// (ImsSynthAllIons-combineIMS-globalChromatogramsAreMs1Only.mzML in the pwiz checkout): the TIC
/// keeps the 49 low-energy frames. Chromatograms only, as in Reader_Agilent_Test.cpp.
#[test]
fn ims_all_ions_ms1_only_chromatograms() {
    let (Some(d), Some(h)) = (corpus().map(|c| c.join("ImsSynthAllIons.d")), home()) else {
        require_fixtures::skip("no HOME");
        return;
    };
    let reference = h.join(
        ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/Agilent/Reader_Agilent_Test.data/ImsSynthAllIons-combineIMS-globalChromatogramsAreMs1Only.mzML",
    );
    if !d.is_dir() || !reference.is_file() {
        require_fixtures::skip(format!(
            "{} or {} is missing",
            d.display(),
            reference.display()
        ));
        return;
    }
    let config = ReaderConfig {
        global_chromatograms_are_ms1_only: true,
        ..combined()
    };
    let ours = ReaderAgilent
        .read(d.to_str().unwrap(), &[], 0, &config)
        .expect("read");
    let theirs = rawbridge_formats::mzml::read::read_mzml(&reference).expect("read reference");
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
        "chromatograms differ: ours={:?} reference={:?}",
        ab.chromatograms.first().map(|c| format!("{c:?}")),
        ba.chromatograms.first().map(|c| format!("{c:?}")),
    );
}
