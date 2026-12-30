//! What the library gives for Agilent files where msconvert writes something that is not in the file
//! or means something else. `rawbridge convert` keeps msconvert's values.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{ChromatogramKind, ChromatogramUnit, Run, Settings, Spectrum};
use rawbridge_agilent::AgilentDataset;
use std::path::PathBuf;

fn found(path: PathBuf) -> Option<PathBuf> {
    if !path.exists() {
        require_fixtures::skip(format!("{} is missing", path.display()));
        return None;
    }
    Some(path)
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn public(relative: &str) -> Option<PathBuf> {
    let root = std::env::var_os("RAWBRIDGE_PUBLIC_DATA").map_or_else(
        || home().join("Data/public/rawbridge/agilent"),
        PathBuf::from,
    );
    found(root.join(relative))
}

fn pwiz(name: &str) -> Option<PathBuf> {
    found(
        home()
            .join(".cache/msconvert-rs/fixtures/Reader_Agilent_Test.data")
            .join(name),
    )
}

fn read(run: &Run, limit: usize) -> impl Iterator<Item = Spectrum> + '_ {
    (0..run.len().min(limit)).map(|i| run.get(i).unwrap())
}

/// msconvert writes the total ion current of the MS/MS scan as the intensity of its precursor.
#[test]
fn precursor_intensity_is_not_the_total_ion_current_of_the_fragments() {
    let runs = [
        public("PXD007772/160915KatESPsample11.d"),
        public("MTBLS1334"),
        pwiz("RS080806_APCI_PIscan_CE35.d"),
        pwiz("RS080806_NL_448.2_001.d"),
    ];
    for path in runs.into_iter().flatten() {
        let path = if path.extension().is_none() {
            let inside = std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path());
            let mut runs: Vec<_> = inside.filter(|p| p.extension().is_some()).collect();
            runs.sort();
            runs.swap_remove(0)
        } else {
            path
        };
        let run = rawbridge::open(&path).unwrap();
        let precursors: Vec<_> = read(&run, 500).flat_map(|s| s.precursors).collect();
        assert!(!precursors.is_empty(), "{}", path.display());
        for p in precursors {
            assert_eq!(p.intensity, None, "{}: {p:?}", path.display());
        }
    }
}

/// msconvert writes the total ion current and the base peak intensity of a Q-TOF scan times a factor
/// of its record (`ChromScaleFactor`, not 1 for MS/MS scans here). The library gives them on the
/// scale of the peaks, with and without reading these; the list `rawbridge convert` writes from
/// keeps msconvert's.
#[test]
fn total_ion_current_and_base_peak_are_on_the_scale_of_the_peaks() {
    use rawbridge::adapters::agilent::ReaderAgilent;
    use rawbridge_msdata::io::{Reader, ReaderConfig};
    use rawbridge_msdata::model::{MS_base_peak_intensity, MS_total_ion_current};
    let Some(path) = public("MSV000090781/210923_BlankMeOH_1_10uL_75-100.d") else {
        return;
    };
    let written = ReaderAgilent
        .read(path.to_str().unwrap(), &[], 0, &ReaderConfig::default())
        .unwrap();
    let written = written.run.spectrum_list_ptr.as_ref().unwrap();
    let run = rawbridge::open(&path).unwrap();
    let mut scaled = 0;
    for s in read(&run, 300) {
        let id = &s.native_id;
        let sum: f64 = s.intensity.iter().map(|&i| f64::from(i)).sum();
        let largest = s.intensity.iter().copied().fold(0.0, f32::max);
        let near = |stated: Option<f64>, peaks: f64| (stated.unwrap() / peaks - 1.0).abs() < 1e-4;
        assert!(near(s.tic, sum), "{id}: {:?} {sum}", s.tic);
        let base_peak = s.base_peak_intensity;
        assert!(
            near(base_peak, largest.into()),
            "{id}: {base_peak:?} {largest}"
        );
        let header = run.get_metadata(s.index).unwrap();
        assert_eq!(header.tic, s.tic, "{id}");
        assert_eq!(header.base_peak_intensity, s.base_peak_intensity, "{id}");

        let written = written.spectrum(s.index, false).unwrap();
        let value = |term| written.params.cv_param(term).value_as::<f64>().unwrap();
        let factor = value(MS_total_ion_current) / sum;
        let same = value(MS_base_peak_intensity) / f64::from(largest);
        assert!((factor - same).abs() < 1e-4 * factor, "{id}");
        scaled += usize::from(factor > 1.01);
        if id == "scanId=4908" {
            assert_eq!((s.tic, s.base_peak_intensity), (Some(27186.0), Some(978.0)));
            // msconvert's mzML: 1.82395e05 and 6561.54443
            assert!((value(MS_total_ion_current) - 182_395.0).abs() < 1.0);
            assert!((value(MS_base_peak_intensity) - 6561.544).abs() < 0.001);
        }
    }
    assert!(scaled > 10, "{scaled}");
}

/// The numbers and units of pump and detector traces are those of the `.cd` and `.cg` files.
#[test]
fn traces_have_the_stored_values_and_units() {
    use ChromatogramKind::{Absorption, FlowRate, Pressure};
    let other = |unit: &str| ChromatogramUnit::Other(unit.into());
    let runs = [
        (
            public("PXD020215/MC2.d"),
            vec![
                (FlowRate, other("milliliters per minute")),
                (Pressure, ChromatogramUnit::Bar),
            ],
        ),
        (
            public("PXD001507/HemocyteCellIngelS4_6.d"),
            vec![
                (FlowRate, ChromatogramUnit::MicrolitersPerMinute),
                (Pressure, ChromatogramUnit::Bar),
            ],
        ),
        (
            public("PXD059148/6383DG_0717_019_F1.d"),
            vec![
                (FlowRate, other("milliliters per minute")),
                (Pressure, ChromatogramUnit::Bar),
                (Absorption, other("milliabsorbance units")),
            ],
        ),
    ];
    for (path, units) in runs {
        let Some(path) = path else { continue };
        let name = path.display();
        let run = rawbridge::open(&path).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for c in run.chromatograms().unwrap().iter().map(Result::unwrap) {
            let Some((_, unit)) = units.iter().find(|(kind, _)| *kind == c.kind) else {
                continue;
            };
            assert_eq!(c.unit.as_ref(), Some(unit), "{name} {}", c.native_id);
            seen.insert(format!("{:?}", c.kind));
            // a pump runs at some bars and some flow, in the unit of the file
            let largest = c.values.iter().copied().fold(0.0, f64::max);
            let expected = match (&c.kind, unit) {
                (Pressure, _) => 5.0..1500.0,
                (FlowRate, ChromatogramUnit::MicrolitersPerMinute) => 0.01..2000.0,
                (FlowRate, _) => 0.01..10.0,
                _ => 0.0..1e4,
            };
            assert!(
                largest == 0.0 || expected.contains(&largest),
                "{name} {}: {largest} {unit:?}",
                c.native_id
            );
        }
        assert_eq!(seen.len(), units.len(), "{name}: {seen:?}");
    }
}

/// A read without peaks gives the metadata of a read with peaks: msconvert's reader has no base peak
/// of an ion mobility spectrum there.
#[test]
fn metadata_are_those_of_the_full_read() {
    let without_combining = {
        let mut settings = Settings::default();
        settings.combine_ion_mobility_spectra = false;
        settings
    };
    let runs = [
        (pwiz("ImsSynthCCS.d"), Settings::default()),
        (pwiz("ImsSynth_Chrom.d"), Settings::default()),
        (pwiz("ImsSynthAllIons.d"), Settings::default()),
        (pwiz("ImsSynthAllIons.d"), without_combining),
        (pwiz("RS080806_NL_448.2_001.d"), Settings::default()),
        (pwiz("Thyrxox 5 TS Diff Scan B.d"), Settings::default()),
        (
            public("PXD007772/160915KatESPsample11.d"),
            Settings::default(),
        ),
        (public("MTBLS8088/P_UV2_2_allions.d"), Settings::default()),
        (public("PXD073416/240725 BP42568-1.d"), Settings::default()),
    ];
    for (path, settings) in runs {
        let Some(path) = path else { continue };
        let run = rawbridge::open_with(&path, &settings).unwrap();
        for full in read(&run, 300) {
            let header = run.get_metadata(full.index).unwrap();
            assert!(header.is_empty() && header.ion_mobility.is_none());
            let mut expected = full.clone();
            expected.mz.clear();
            expected.intensity.clear();
            expected.ion_mobility = None;
            expected.metadata_only = true;
            assert_eq!(header, expected, "{} {}", path.display(), full.native_id);
            if full.intensity.iter().any(|&i| i > 0.0) && full.ms_level > 0 {
                assert!(header.base_peak_mz.is_some(), "{}", full.native_id);
            }
        }
    }
}

/// MRM scans with a collision energy per product have it in the acquisition method only. Without one
/// there msconvert writes 0 eV, which the library does not give.
#[test]
fn an_unknown_collision_energy_is_none() {
    let Some(path) = public("MTBLS13463/20240205_AV005-AV148 NUCS_176.d") else {
        return;
    };
    let copy = tempfile::tempdir().unwrap();
    let d = copy.path().join("no-method.d");
    std::fs::create_dir_all(d.join("AcqData")).unwrap();
    for entry in std::fs::read_dir(path.join("AcqData")).unwrap() {
        let from = entry.unwrap().path();
        if from.is_file() {
            let bytes = std::fs::read(&from).unwrap();
            std::fs::write(d.join("AcqData").join(from.file_name().unwrap()), bytes).unwrap();
        }
    }
    let transitions = |path: &PathBuf| -> Vec<(String, Option<f64>)> {
        let run = rawbridge::open(path).unwrap();
        let all = run.chromatograms().unwrap().iter().map(Result::unwrap);
        all.filter(|c| c.kind == ChromatogramKind::Srm)
            .map(|c| (c.native_id, c.collision_energy))
            .collect()
    };
    // two transitions are measured at 0 eV, which the method states
    let stated = transitions(&path);
    assert!(stated.iter().all(|(_, energy)| energy.is_some()));
    assert_eq!(stated.iter().filter(|(_, e)| *e == Some(0.0)).count(), 2);
    let without_method = transitions(&d);
    assert_eq!(stated.len(), without_method.len());
    for ((id, known), (same_id, energy)) in stated.iter().zip(&without_method) {
        assert_eq!(id, same_id);
        assert!(energy.is_none() || energy == known, "{id}: {energy:?}");
    }
    assert!(without_method.iter().any(|(_, e)| e.is_none()));
    assert!(without_method.iter().any(|(_, e)| *e == Some(50.0)));

    // the spectra, by the library and the native reader: the energy is that of the record or unknown
    let mut settings = Settings::default();
    settings.agilent.srm_as_spectra = true;
    let run = rawbridge::open_with(&path, &settings).unwrap();
    let mut native = AgilentDataset::open(&path).unwrap();
    let mut energies = Vec::new();
    for s in read(&run, 50) {
        let energy = s.precursors[0].collision_energy;
        let same = native.read_spectrum(0, s.index as u64).unwrap();
        assert_eq!(same.collision_energy, energy, "{}", s.native_id);
        energies.push(energy);
    }
    assert!(energies.contains(&None) && energies.contains(&Some(50.0)));
}

/// Q-TOF All Ions scans at a collision energy are stored as MS1; the native reader gives them as MS2,
/// as the library and msconvert do.
#[test]
fn native_all_ions_scans_are_ms2() {
    let Some(path) = public("MTBLS8088/P_UV2_2_allions.d") else {
        return;
    };
    let mut native = AgilentDataset::open(&path).unwrap();
    assert_eq!(native.runs()[0].ms_levels, [1, 2]);
    let run = rawbridge::open(&path).unwrap();
    let mut fragments = 0;
    for i in 0..native.len().min(200) {
        let ours = native.read_spectrum(0, i as u64).unwrap();
        let library = run.get_metadata(i).unwrap();
        assert_eq!(ours.native_id.as_deref(), Some(library.native_id.as_str()));
        assert_eq!(ours.ms_level, u32::from(library.ms_level), "{i}");
        let precursor = library.precursors.first();
        let energy = precursor.and_then(|p| p.collision_energy);
        assert_eq!(ours.collision_energy, energy, "{i}");
        assert_eq!(ours.activation.is_some(), ours.ms_level == 2, "{i}");
        assert_eq!(ours.precursor_mz, None, "{i}");
        fragments += usize::from(ours.ms_level == 2);
    }
    assert!(fragments > 0);
}
