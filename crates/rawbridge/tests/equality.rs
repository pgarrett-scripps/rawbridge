//! The API's spectra equal msconvert's conversion of the same file.
//!
//! For each vendor fixture: `rawbridge convert` reads the file with the same reader settings and
//! writes mzML (its default encoding: 64-bit m/z, 32-bit intensity) to a temporary file;
//! rawbridge then opens both the vendor file and that mzML, and every spectrum must agree on
//! native id, MS level, RT, m/z, intensity and precursors (selected m/z, charge, intensity,
//! isolation window, precursor ion mobility) at parity tier A's array tolerance (relative 1e-6).
//!
//! The fixtures are the pwiz vendor-reader test data under `~/.cache/msconvert-rs` (see
//! `parity/fixtures.toml`). A missing fixture is reported and skipped, as the reader crates'
//! fixture tests do.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

// Unused when no msconvert comparison test is compiled (one vendor feature without `mzml`).
#[allow(unused_imports)]
use rawbridge::{Settings, Spectrum};
#[allow(unused_imports)]
use std::path::Path;
use std::path::PathBuf;

/// The home directory (`HOME`, or `USERPROFILE` on Windows); `None` when neither is set.
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// A pwiz vendor-reader fixture, from the pwiz checkout or the extracted fixture cache.
fn fixture(vendor: &str, name: &str) -> Option<PathBuf> {
    let Some(home) = home() else {
        require_fixtures::skip(format!("fixture {vendor}/{name}: no HOME or USERPROFILE"));
        return None;
    };
    let candidates = [
        home.join(format!(
            ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/{vendor}/Reader_{vendor}_Test.data/{name}"
        )),
        home.join(format!(
            ".cache/msconvert-rs/fixtures/Reader_{vendor}_Test.data/{name}"
        )),
    ];
    let found = candidates.into_iter().find(|p| p.exists());
    if found.is_none() {
        require_fixtures::skip(format!(
            "fixture {vendor}/{name} is not under ~/.cache/msconvert-rs"
        ));
    }
    found
}

/// A fresh scratch path: tests run in parallel and may convert the same fixture.
fn scratch(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rawbridge-eq-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// `rawbridge convert`'s conversion of `path` to mzML, with the reader config `settings` mean.
#[cfg(all(
    feature = "mzml",
    any(
        feature = "thermo-msconvert",
        feature = "bruker",
        feature = "waters",
        feature = "sciex",
        feature = "agilent",
        feature = "shimadzu"
    )
))]
fn msconvert_mzml(
    reader: &dyn rawbridge_msdata::io::Reader,
    path: &Path,
    settings: &Settings,
) -> PathBuf {
    let format = rawbridge::detect(path).unwrap();
    let text = path.to_str().unwrap();
    let head = rawbridge_msdata::io::read_head(text, 512).unwrap();
    let mut msd = reader
        .read(text, &head, 0, &settings.reader_config(format))
        .unwrap_or_else(|e| panic!("msconvert-rs read {}: {e}", path.display()));
    if let Some(filter) = settings.peak_picking.msconvert_filter() {
        rawbridge_filters::wrap(&mut msd, &filter)
            .unwrap_or_else(|e| panic!("--filter \"{filter}\" on {}: {e}", path.display()));
    }
    let out = scratch(&format!(
        "{}.mzML",
        path.file_name().unwrap().to_string_lossy()
    ));
    let mut file = std::io::BufWriter::new(std::fs::File::create(&out).unwrap());
    rawbridge_msdata::io::Writer::write(
        &rawbridge_formats::mzml::write::MzMLWriter,
        &msd,
        &mut file,
        &rawbridge_msdata::io::WriteConfig::default(),
        &mut rawbridge_msdata::io::NoProgress,
    )
    .unwrap();
    std::io::Write::flush(&mut file).unwrap();
    out
}

/// The spectra of `direct` that differ from the one at the same index of `converted` (the
/// fields of [`difference`] and the centroid flag).
#[cfg(all(
    feature = "mzml",
    any(
        feature = "thermo-msconvert",
        feature = "bruker",
        feature = "waters",
        feature = "sciex",
        feature = "agilent",
        feature = "shimadzu"
    )
))]
fn run_differences(direct: &rawbridge::Run, converted: &rawbridge::Run) -> Vec<String> {
    let path = direct.path().display();
    assert_eq!(direct.len(), converted.len(), "{path}: spectrum count");
    let agilent = rawbridge::detect(direct.path()).unwrap() == rawbridge::Format::Agilent;
    let mut differences = Vec::new();
    for i in 0..direct.len() {
        let a = direct.get(i).unwrap();
        let mut b = converted.get(i).unwrap();
        if agilent {
            // msconvert writes the total ion current of the MS/MS scan there (agilent_library.rs)
            for precursor in &mut b.precursors {
                precursor.intensity = None;
            }
        }
        if let Some(d) = difference(&a, &b) {
            differences.push(format!("spectrum {i} ({}): {d}", a.native_id));
        } else if a.centroided != b.centroided {
            differences.push(format!(
                "spectrum {i} ({}): centroided {} vs {}",
                a.native_id, a.centroided, b.centroided
            ));
        }
    }
    differences
}

/// Every spectrum of `direct` equals the one at the same index of `converted`.
#[cfg(all(
    feature = "mzml",
    any(
        feature = "thermo-msconvert",
        feature = "bruker",
        feature = "waters",
        feature = "sciex",
        feature = "agilent",
        feature = "shimadzu"
    )
))]
fn assert_runs_equal(direct: &rawbridge::Run, converted: &rawbridge::Run, what: &str) {
    let differences = run_differences(direct, converted);
    assert!(
        differences.is_empty(),
        "{}: {} of {} spectra differ from {what}; first: {}",
        direct.path().display(),
        differences.len(),
        direct.len(),
        differences[0]
    );
}

#[cfg(any(
    feature = "thermo-msconvert",
    all(
        feature = "mzml",
        any(
            feature = "bruker",
            feature = "waters",
            feature = "sciex",
            feature = "agilent",
            feature = "shimadzu"
        )
    )
))]
const TOL: f64 = 1e-6;

#[cfg(any(
    feature = "thermo-msconvert",
    all(
        feature = "mzml",
        any(
            feature = "bruker",
            feature = "waters",
            feature = "sciex",
            feature = "agilent",
            feature = "shimadzu"
        )
    )
))]
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 || (a - b).abs() / a.abs().max(b.abs()) <= TOL
}

#[cfg(any(
    feature = "thermo-msconvert",
    all(
        feature = "mzml",
        any(
            feature = "bruker",
            feature = "waters",
            feature = "sciex",
            feature = "agilent",
            feature = "shimadzu"
        )
    )
))]
fn close_opt(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => close(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The first difference between two spectra on the compared fields, if any.
#[cfg(any(
    feature = "thermo-msconvert",
    all(
        feature = "mzml",
        any(
            feature = "bruker",
            feature = "waters",
            feature = "sciex",
            feature = "agilent",
            feature = "shimadzu"
        )
    )
))]
fn difference(a: &Spectrum, b: &Spectrum) -> Option<String> {
    if a.native_id != b.native_id {
        return Some(format!("native id {:?} vs {:?}", a.native_id, b.native_id));
    }
    if a.ms_level != b.ms_level {
        return Some(format!("MS level {} vs {}", a.ms_level, b.ms_level));
    }
    if !close(a.rt, b.rt) {
        return Some(format!("rt {} vs {}", a.rt, b.rt));
    }
    if a.mz.len() != b.mz.len() {
        return Some(format!("{} vs {} peaks", a.mz.len(), b.mz.len()));
    }
    if let Some(i) = (0..a.mz.len()).find(|&i| !close(a.mz[i], b.mz[i])) {
        return Some(format!("m/z[{i}] {} vs {}", a.mz[i], b.mz[i]));
    }
    if let Some(i) = (0..a.intensity.len())
        .find(|&i| !close(f64::from(a.intensity[i]), f64::from(b.intensity[i])))
    {
        return Some(format!(
            "intensity[{i}] {} vs {}",
            a.intensity[i], b.intensity[i]
        ));
    }
    match (&a.ion_mobility, &b.ion_mobility) {
        (None, None) => {}
        (Some(x), Some(y)) => {
            if x.unit != y.unit || x.values.len() != y.values.len() {
                return Some(format!(
                    "ion mobility {:?}/{} vs {:?}/{}",
                    x.unit,
                    x.values.len(),
                    y.unit,
                    y.values.len()
                ));
            }
            if let Some(i) = (0..x.values.len()).find(|&i| !close(x.values[i], y.values[i])) {
                return Some(format!(
                    "ion mobility[{i}] {} vs {}",
                    x.values[i], y.values[i]
                ));
            }
        }
        (x, y) => {
            return Some(format!(
                "ion mobility array present {} vs {}",
                x.is_some(),
                y.is_some()
            ));
        }
    }
    if a.spectrum_type != b.spectrum_type {
        return Some(format!(
            "spectrum type {:?} vs {:?}",
            a.spectrum_type, b.spectrum_type
        ));
    }
    if a.mass_analyzer != b.mass_analyzer {
        return Some(format!(
            "mass analyzer {:?} vs {:?}",
            a.mass_analyzer, b.mass_analyzer
        ));
    }
    if a.precursors.len() != b.precursors.len() {
        return Some(format!(
            "{} vs {} precursors",
            a.precursors.len(),
            b.precursors.len()
        ));
    }
    for (k, (p, q)) in a.precursors.iter().zip(&b.precursors).enumerate() {
        let same = close_opt(p.selected_mz, q.selected_mz)
            && p.charge == q.charge
            && close_opt(p.intensity, q.intensity)
            && close_opt(p.isolation_target_mz, q.isolation_target_mz)
            && close_opt(p.isolation_lower_offset, q.isolation_lower_offset)
            && close_opt(p.isolation_upper_offset, q.isolation_upper_offset)
            && close_opt(
                p.ion_mobility.map(|m| m.value),
                q.ion_mobility.map(|m| m.value),
            );
        if !same {
            return Some(format!("precursor {k}: {p:?} vs {q:?}"));
        }
    }
    None
}

/// Open `path` and the `rawbridge convert` mzML of it through rawbridge and compare every spectrum.
#[cfg(all(
    feature = "mzml",
    any(
        feature = "thermo-msconvert",
        feature = "bruker",
        feature = "waters",
        feature = "sciex",
        feature = "agilent",
        feature = "shimadzu"
    )
))]
fn assert_equal(
    reader: &dyn rawbridge_msdata::io::Reader,
    path: &Path,
    settings: &Settings,
) -> usize {
    let direct = rawbridge::open_with(path, settings).unwrap();
    let mzml = msconvert_mzml(reader, path, settings);
    let converted = rawbridge::open(&mzml).unwrap();
    assert_runs_equal(&direct, &converted, "msconvert's mzML");
    let _ = std::fs::remove_file(mzml);
    eprintln!(
        "{}: {} spectra equal ({})",
        path.display(),
        direct.len(),
        direct.format()
    );
    direct.len()
}

#[cfg(all(feature = "thermo-msconvert", feature = "mzml"))]
#[test]
fn thermo_equals_msconvert() {
    // msconvert writes profile scans as stored unless asked to peak-pick, so compare with
    // centroid = false; the centroid default is checked against rawbridge-thermo separately.
    let settings = {
        let mut s = Settings::default();
        s.thermo.centroid = false;
        s.decode_ms1 = true;
        s.thermo.include_sim = false;
        s.thermo.precursors = rawbridge::ThermoPrecursors::Msconvert;
        s
    };
    // IT-HCD-SPS.raw is left out: `rawbridge convert` refuses it (turbo scan rate, a fail-closed
    // gate), while the library reads it.
    for name in [
        "BSA-FT-HCD.raw",
        "FT-HCD-MSX.raw",
        "BSA-FT-ETD.raw",
        "IsolationMzOffset-ReportedMassOffset.raw",
        "090701-LTQVelos-unittest-01.raw",
    ] {
        if let Some(path) = fixture("Thermo", name) {
            assert_equal(&rawbridge::adapters::thermo::ReaderThermo, &path, &settings);
            // The default (reader) precursors against msconvert's, counted for the record.
            let reader = rawbridge::open_with(&path, &{
                let mut s = Settings::default();
                s.thermo = settings.thermo.clone();
                s.thermo.precursors = rawbridge::ThermoPrecursors::Reader;
                s
            })
            .unwrap();
            let msconvert = rawbridge::open_with(&path, &settings).unwrap();
            let differ: Vec<String> = (0..reader.len())
                .filter_map(|i| {
                    let a = reader.get(i).unwrap();
                    let b = msconvert.get(i).unwrap();
                    difference(&a, &b).map(|d| format!("{}: {d}", a.native_id))
                })
                .collect();
            eprintln!(
                "{name}: default (reader) precursors differ from msconvert's in {} of {} spectra{}",
                differ.len(),
                reader.len(),
                differ
                    .first()
                    .map(|d| format!("; first {d}"))
                    .unwrap_or_default()
            );
        }
    }
}

/// The default `centroid = true` against msconvert's `peakPicking vendor` for Thermo
/// (`SpectrumList_Thermo::spectrum_centroided`), compared in memory. msconvert refuses vendor
/// centroiding of an ion-trap profile scan (no stored centroids); those scans are counted, not
/// compared. source_cid_test_3scans.raw and IT-HCD-SPS.raw are refused by `rawbridge convert` as a whole
/// (turbo scan rate, a fail-closed gate), so they are not here.
#[cfg(feature = "thermo-msconvert")]
#[test]
fn thermo_centroid_equals_msconvert_vendor_peak_picking() {
    // IT-HCD-SPS.raw is left out: `rawbridge convert` refuses it (turbo scan rate, a fail-closed
    // gate), while the library reads it.
    for name in [
        "BSA-FT-HCD.raw",
        "FT-HCD-MSX.raw",
        "BSA-FT-ETD.raw",
        "IsolationMzOffset-ReportedMassOffset.raw",
        "090701-LTQVelos-unittest-01.raw",
    ] {
        let Some(path) = fixture("Thermo", name) else {
            continue;
        };
        let run = rawbridge::open_with(&path, &{
            let mut s = Settings::default();
            s.thermo.include_sim = false;
            s.thermo.precursors = rawbridge::ThermoPrecursors::Msconvert;
            s
        })
        .unwrap();
        let text = path.to_str().unwrap();
        let head = rawbridge_msdata::io::read_head(text, 512).unwrap();
        let msd = rawbridge_msdata::io::Reader::read(
            &rawbridge::adapters::thermo::ReaderThermo,
            text,
            &head,
            0,
            &rawbridge_msdata::io::ReaderConfig::default(),
        )
        .unwrap();
        let list = msd.run.spectrum_list_ptr.clone().unwrap();
        let thermo = list
            .downcast_ref::<rawbridge::adapters::thermo::SpectrumListThermo>()
            .unwrap();
        assert_eq!(run.len(), list.size(), "{name}");
        let (mut compared, mut refused) = (0, 0);
        for i in 0..run.len() {
            let Ok(s) = thermo.spectrum_centroided(
                i,
                rawbridge_msdata::model::DetailLevel::FullData,
                &|_| true,
            ) else {
                refused += 1;
                continue;
            };
            let want = rawbridge::spectrum_from_msconvert(&s);
            let got = run.get(i).unwrap();
            if let Some(d) = difference(&got, &want) {
                panic!("{name} spectrum {i}: {d}");
            }
            assert_eq!(got.centroided, want.centroided, "{name} spectrum {i}");
            compared += 1;
        }
        eprintln!(
            "{name}: {compared} centroided spectra equal, {refused} refused by msconvert (ion-trap profile)"
        );
    }
}

/// With the default `precursors = "reader"`, MSX (multiplexed) scans differ from msconvert:
/// msconvert lists one precursor per isolation window; rawbridge, like rawbridge-thermo, reports the
/// reader's single precursor. Everything else must match, and the one precursor must be one of
/// msconvert's windows. (`precursors = "msconvert"` matches exactly: see the tests above, and
/// FT-HCD-MSX.raw in them.)
#[cfg(feature = "thermo-msconvert")]
#[test]
fn thermo_msx_precursor_is_one_of_msconverts() {
    let Some(path) = fixture("Thermo", "FT-HCD-MSX.raw") else {
        return;
    };
    let settings = {
        let mut s = Settings::default();
        s.thermo.centroid = false;
        s
    };
    let run = rawbridge::open_with(&path, &settings).unwrap();
    let text = path.to_str().unwrap();
    let head = rawbridge_msdata::io::read_head(text, 512).unwrap();
    let msd = rawbridge_msdata::io::Reader::read(
        &rawbridge::adapters::thermo::ReaderThermo,
        text,
        &head,
        0,
        &rawbridge_msdata::io::ReaderConfig::default(),
    )
    .unwrap();
    let list = msd.run.spectrum_list_ptr.clone().unwrap();
    for i in 0..run.len() {
        let mut got = run.get(i).unwrap();
        let want = rawbridge::spectrum_from_msconvert(&list.spectrum(i, true).unwrap());
        let mine = got.precursors.clone();
        got.precursors = want.precursors.clone();
        assert_eq!(difference(&got, &want), None, "spectrum {i}");
        eprintln!(
            "FT-HCD-MSX spectrum {i}: msconvert {} precursors at {:?}; rawbridge {:?}",
            want.precursors.len(),
            want.precursors
                .iter()
                .map(|p| p.selected_mz)
                .collect::<Vec<_>>(),
            mine.iter().map(|p| p.selected_mz).collect::<Vec<_>>()
        );
        for p in &mine {
            assert!(
                want.precursors
                    .iter()
                    .any(|q| close_opt(p.isolation_target_mz, q.isolation_target_mz)),
                "spectrum {i}: {p:?} is not one of msconvert's windows"
            );
        }
    }
}

#[cfg(all(feature = "bruker", feature = "mzml"))]
#[test]
fn bruker_tdf_equals_msconvert() {
    if let Some(path) = fixture("Bruker", "Hela_QC_PASEF_Slot1-first-6-frames.d") {
        assert!(
            assert_equal(
                &rawbridge::adapters::bruker::ReaderBruker,
                &path,
                &Settings::default()
            ) > 0
        );
        let run = rawbridge::open(&path).unwrap();
        let s = run
            .spectra()
            .map(Result::unwrap)
            .find(|s| !s.is_empty())
            .unwrap();
        let im = s.ion_mobility.expect("combined timsTOF spectra carry 1/K0");
        assert_eq!(im.unit, rawbridge::IonMobilityUnit::InverseK0VsPerCm2);
        assert_eq!(im.values.len(), s.mz.len());
        // The precursor 1/K0 is checked in tims_mobility.rs.
        assert!(
            run.spectra().map(Result::unwrap).any(|s| {
                s.ms_level == 2 && s.precursors.iter().any(|p| p.selected_mz.is_some())
            })
        );
        // Per-scan view too.
        let per_scan = {
            let mut s = Settings::default();
            s.combine_ion_mobility_spectra = false;
            s
        };
        assert_equal(&rawbridge::adapters::bruker::ReaderBruker, &path, &per_scan);
    }
}

#[cfg(all(feature = "bruker", feature = "mzml"))]
#[test]
fn bruker_baf_equals_msconvert() {
    if let Some(path) = fixture("Bruker", "CsI_Pos_0_G1_000003.d") {
        assert_equal(
            &rawbridge::adapters::bruker_baf::ReaderBrukerBaf,
            &path,
            &Settings::default(),
        );
    }
}

#[cfg(all(feature = "waters", feature = "mzml"))]
#[test]
fn waters_equals_msconvert() {
    for name in [
        "DDA_IsolationWindow.raw",
        "MSe_Short.raw",
        "Minimal_DDA.raw",
    ] {
        if let Some(path) = fixture("Waters", name) {
            assert_equal(
                &rawbridge::adapters::waters::ReaderWaters,
                &path,
                &Settings::default(),
            );
        }
    }
    // HDMSe: drift-time arrays with the mobility spectra combined.
    if let Some(path) = fixture("Waters", "HDMSe_Short_noLM.raw") {
        let combined = {
            let mut s = Settings::default();
            s.combine_ion_mobility_spectra = true;
            s
        };
        assert_equal(&rawbridge::adapters::waters::ReaderWaters, &path, &combined);
        let run = rawbridge::open_with(&path, &combined).unwrap();
        let s = (0..run.len())
            .map(|i| run.get(i).unwrap())
            .find(|s| !s.is_empty())
            .unwrap();
        let im = s
            .ion_mobility
            .expect("combined HDMSe spectra carry drift times");
        assert_eq!(im.unit, rawbridge::IonMobilityUnit::DriftTimeMs);
        assert_eq!(im.values.len(), s.mz.len());
    }
}

#[cfg(all(feature = "sciex", feature = "mzml"))]
#[test]
fn sciex_equals_msconvert() {
    if let Some(path) = fixture("ABI", "Enolase_repeats_AQv1.4.2.wiff") {
        // An MRM acquisition: by default its transitions are chromatograms (no spectra).
        let run = rawbridge::open(&path).unwrap();
        assert_eq!(run.len(), 0);
        let srm = {
            let mut s = Settings::default();
            s.sciex.srm_as_spectra = true;
            s
        };
        assert!(assert_equal(&rawbridge::adapters::sciex::ReaderABI, &path, &srm) > 0);
    }
}

#[cfg(all(feature = "agilent", feature = "mzml"))]
#[test]
fn agilent_equals_msconvert() {
    if let Some(path) = fixture("Agilent", "RS080806_APCI_PIscan_CE35.d") {
        assert_equal(
            &rawbridge::adapters::agilent::ReaderAgilent,
            &path,
            &Settings::default(),
        );
    }
}

#[cfg(all(feature = "shimadzu", feature = "mzml"))]
#[test]
fn shimadzu_equals_msconvert() {
    if let Some(path) = fixture("Shimadzu", "10nmol_Negative_MS_ID_ON_055.lcd") {
        assert_equal(
            &rawbridge::adapters::shimadzu::ReaderShimadzu,
            &path,
            &Settings::default(),
        );
    }
}

/// MGF written by `rawbridge convert` reads back with the same MS2 peaks and precursors.
#[cfg(all(feature = "thermo-msconvert", feature = "mgf"))]
#[test]
fn mgf_round_trip() {
    let Some(path) = fixture("Thermo", "BSA-FT-HCD.raw") else {
        return;
    };
    let text = path.to_str().unwrap();
    let head = rawbridge_msdata::io::read_head(text, 512).unwrap();
    let msd = rawbridge_msdata::io::Reader::read(
        &rawbridge::adapters::thermo::ReaderThermo,
        text,
        &head,
        0,
        &rawbridge_msdata::io::ReaderConfig::default(),
    )
    .unwrap();
    let out = scratch("BSA-FT-HCD.mgf");
    let mut file = std::fs::File::create(&out).unwrap();
    let config = rawbridge_msdata::io::WriteConfig {
        format: rawbridge_msdata::io::Format::Mgf,
        ..rawbridge_msdata::io::WriteConfig::default()
    };
    rawbridge_msdata::io::Writer::write(
        &rawbridge_formats::mgf::MgfWriter,
        &msd,
        &mut file,
        &config,
        &mut rawbridge_msdata::io::NoProgress,
    )
    .unwrap();
    let mgf = rawbridge::open(&out).unwrap();
    assert_eq!(mgf.format(), rawbridge::Format::Mgf);
    let raw = rawbridge::open_with(&path, &{
        let mut s = Settings::default();
        s.thermo.centroid = false;
        s
    })
    .unwrap();
    let ms2: Vec<Spectrum> = raw
        .spectra()
        .map(Result::unwrap)
        .filter(|s| s.ms_level == 2)
        .collect();
    assert_eq!(mgf.len(), ms2.len());
    for (a, b) in ms2.iter().zip(mgf.spectra().map(Result::unwrap)) {
        assert_eq!(a.mz.len(), b.mz.len());
        assert!(a.mz.iter().zip(&b.mz).all(|(x, y)| close(*x, *y)));
        assert!(close_opt(
            a.precursors[0].selected_mz,
            b.precursors[0].selected_mz
        ));
    }
    let _ = std::fs::remove_file(out);
}

/// mzMLb written by `rawbridge convert` reads back equal to the vendor file (feature `mzmlb`).
#[cfg(all(feature = "thermo-msconvert", feature = "mzmlb"))]
#[test]
fn mzmlb_round_trip() {
    let Some(path) = fixture("Thermo", "090701-LTQVelos-unittest-01.raw") else {
        return;
    };
    let text = path.to_str().unwrap();
    let head = rawbridge_msdata::io::read_head(text, 512).unwrap();
    let msd = rawbridge_msdata::io::Reader::read(
        &rawbridge::adapters::thermo::ReaderThermo,
        text,
        &head,
        0,
        &rawbridge_msdata::io::ReaderConfig::default(),
    )
    .unwrap();
    let out = scratch("LTQVelos.mzMLb");
    let mut file = std::fs::File::create(&out).unwrap();
    let config = rawbridge_msdata::io::WriteConfig {
        format: rawbridge_msdata::io::Format::MzMLb,
        ..rawbridge_msdata::io::WriteConfig::default()
    };
    rawbridge_msdata::io::Writer::write(
        &rawbridge_formats::hdf5fmt::MzMLbWriter,
        &msd,
        &mut file,
        &config,
        &mut rawbridge_msdata::io::NoProgress,
    )
    .unwrap();
    drop(file);
    let mzmlb = rawbridge::open(&out).unwrap();
    assert_eq!(mzmlb.format(), rawbridge::Format::MzMLb);
    let raw = rawbridge::open_with(&path, &{
        let mut s = Settings::default();
        s.thermo.centroid = false;
        s.thermo.include_sim = false;
        s
    })
    .unwrap();
    assert_eq!(mzmlb.len(), raw.len());
    for i in 0..raw.len() {
        let mut a = raw.get(i).unwrap();
        let b = mzmlb.get(i).unwrap();
        // Precursors are compared in thermo_equals_msconvert; here the peaks and times.
        a.precursors.clone_from(&b.precursors);
        assert_eq!(difference(&a, &b), None, "spectrum {i}");
    }
    let _ = std::fs::remove_file(out);
}

/// Detection from content: every fixture is recognised, whatever its name.
#[test]
fn detects_every_fixture_format() {
    use rawbridge::Format;
    let cases = [
        ("Thermo", "BSA-FT-HCD.raw", Format::Thermo),
        ("Waters", "DDA_IsolationWindow.raw", Format::Waters),
        (
            "Bruker",
            "Hela_QC_PASEF_Slot1-first-6-frames.d",
            Format::BrukerTdf,
        ),
        ("Bruker", "CsI_Pos_0_G1_000003.d", Format::BrukerBaf),
        ("Agilent", "RS080806_APCI_PIscan_CE35.d", Format::Agilent),
        ("ABI", "Enolase_repeats_AQv1.4.2.wiff", Format::SciexWiff),
        (
            "Shimadzu",
            "10nmol_Negative_MS_ID_ON_055.lcd",
            Format::Shimadzu,
        ),
        ("Thermo", "BSA-FT-HCD.mzML", Format::MzML),
    ];
    for (vendor, name, want) in cases {
        if let Some(path) = fixture(vendor, name) {
            assert_eq!(rawbridge::detect(&path).unwrap(), want, "{name}");
        }
    }
    // Content, not the name: a Thermo file under a misleading name is still Thermo.
    if let Some(path) = fixture("Thermo", "BSA-FT-HCD.raw") {
        let renamed = scratch("not-really.wiff");
        std::fs::copy(&path, &renamed).unwrap();
        assert_eq!(rawbridge::detect(&renamed).unwrap(), Format::Thermo);
        let _ = std::fs::remove_file(renamed);
    }
}

/// Errors fail closed and name the problem.
#[test]
fn errors_are_typed() {
    let missing = rawbridge::open("/nonexistent/x.raw").unwrap_err();
    assert!(matches!(missing, rawbridge::Error::Io { .. }), "{missing}");
    let junk = scratch("junk.bin");
    std::fs::write(&junk, b"not a mass spectrometry file").unwrap();
    let e = rawbridge::open(&junk).unwrap_err();
    assert!(matches!(e, rawbridge::Error::UnknownFormat { .. }), "{e}");
    if let Some(path) = fixture("Thermo", "BSA-FT-HCD.raw") {
        let run = rawbridge::open(&path).unwrap();
        let e = run.get(run.len()).unwrap_err();
        assert!(matches!(e, rawbridge::Error::IndexOutOfRange { .. }), "{e}");
    }
}

/// A scan the file calls centroid but stores as a profile only counts as centroided by the picker.
#[cfg(all(feature = "thermo", feature = "msc"))]
#[test]
fn a_picked_scan_labelled_centroid_is_counted() {
    let Some(path) = fixture("Thermo", "IT-HCD-SPS.raw") else {
        return;
    };
    let stored = rawbridge::open(&path).unwrap().get(0).unwrap();
    assert!(stored.centroided && stored.is_empty());
    let mut settings = Settings::default();
    settings.peak_picking.enabled = true;
    let run = rawbridge::open_with(&path, &settings).unwrap();
    assert!(!run.get(0).unwrap().is_empty());
    assert_eq!(run.read_report().centroided, 1);
}

/// The read report counts what was read; `decode_ms1 = false` keeps MS1 as metadata.
#[cfg(feature = "thermo")]
#[test]
fn read_report_and_metadata_only() {
    let Some(path) = fixture("Thermo", "090701-LTQVelos-unittest-01.raw") else {
        return;
    };
    let settings = {
        let mut s = Settings::default();
        s.decode_ms1 = false;
        s
    };
    let run = rawbridge::open_with(&path, &settings).unwrap();
    let all: Vec<Spectrum> = run.spectra().map(Result::unwrap).collect();
    let report = run.read_report();
    assert_eq!(report.spectra, all.len());
    let ms1 = all.iter().filter(|s| s.ms_level == 1).count();
    assert!(ms1 > 0);
    assert_eq!(report.metadata_only, ms1);
    assert!(
        all.iter()
            .filter(|s| s.ms_level == 1)
            .all(|s| s.metadata_only && s.mz.is_empty() && s.rt > 0.0)
    );
    assert_eq!(report.read, all.len() - ms1);
    assert_eq!(run.settings_used(), &settings);

    // msconvert leaves SIM scans out; with include_sim = false so does rawbridge, and says so.
    let no_sim = {
        let mut s = Settings::default();
        s.thermo.include_sim = false;
        s
    };
    let run = rawbridge::open_with(&path, &no_sim).unwrap();
    let report = run.read_report();
    let left_out: usize = report.excluded.values().sum();
    assert!(left_out > 0, "{report:?}");
    assert_eq!(run.len() + left_out, all.len());
    assert!(run.spectra().all(|s| {
        s.unwrap()
            .filter_string
            .is_some_and(|f| !f.contains(" SIM "))
    }));
}

/// `par_spectra` returns what `spectra` returns, in order.
#[cfg(all(feature = "thermo", feature = "rayon"))]
#[test]
fn parallel_equals_sequential() {
    use rayon::prelude::*;
    let Some(path) = fixture("Thermo", "090701-LTQVelos-unittest-01.raw") else {
        return;
    };
    let run = rawbridge::open(&path).unwrap();
    let seq: Vec<Spectrum> = run.spectra().map(Result::unwrap).collect();
    let par: Vec<Spectrum> = run.par_spectra().map(Result::unwrap).collect();
    assert_eq!(seq, par);
}

/// The timsTOF frame-level API reads frames and PASEF metadata.
#[cfg(feature = "bruker")]
#[test]
fn tdf_frames() {
    let Some(path) = fixture("Bruker", "Hela_QC_PASEF_Slot1-first-6-frames.d") else {
        return;
    };
    let run = rawbridge::open(&path).unwrap();
    let tdf = run.tdf().unwrap();
    let frames: Vec<_> = tdf.frames().map(|f| f.id).collect();
    assert!(!frames.is_empty());
    let frame = tdf.read_frame(frames[0]).unwrap();
    assert_eq!(frame.tof_indices.len(), frame.intensities.len());
    assert!(tdf.pasef_frame_msms_info().is_ok());
    assert!(tdf.precursors().is_ok());
}

/// `peak_picking` on: msconvert's local maximum (`peakPicking false 1-`) or CWT
/// (`peakPicking cwt msLevel=1-`) picker on top of the reader.
#[cfg(any(feature = "agilent", feature = "thermo-msconvert"))]
fn peak_picking(algorithm: rawbridge::PeakPickingAlgorithm) -> Settings {
    let mut s = Settings::default();
    // as msconvert without --combineIonMobilitySpectra
    s.combine_ion_mobility_spectra = false;
    s.peak_picking.enabled = true;
    s.peak_picking.algorithm = algorithm;
    s
}

/// The master scan check: a scan cut out of a longer run (its trailer names scan 1416) gives one
/// warning when it is opened, an ordinary run none.
#[cfg(feature = "thermo")]
#[test]
fn thermo_master_scan_outside_the_run_is_reported() {
    for (name, expected) in [
        ("IsolationMzOffset-ReportedMassOffset.raw", 1),
        ("090701-LTQVelos-unittest-01.raw", 0),
    ] {
        let Some(path) = fixture("Thermo", name) else {
            continue;
        };
        let notes = rawbridge::open(&path).unwrap().read_report().notes;
        let warnings = notes.iter().filter(|n| n.contains("name a master scan"));
        assert_eq!(warnings.count(), expected, "{name}: {notes:?}");
    }
}

/// Thermo scans stored as a profile only (LTQ Velos: 15 full MS1, 14 zoom and 14 MS2): without
/// `peak_picking` they come back empty, counted and with one warning; with it they equal
/// msconvert's `peakPicking false 1-` and `peakPicking cwt msLevel=1-`, and `rawbridge convert`'s
/// `peakPicking gaussian msLevel=1-`. Every scan with stored
/// centroids is the same with and without it.
#[cfg(feature = "thermo-msconvert")]
#[test]
fn thermo_scans_without_centroids_are_counted_or_picked() {
    use rawbridge::PeakPickingAlgorithm::{Cwt, Gaussian, LocalMaximum};
    let Some(path) = fixture("Thermo", "090701-LTQVelos-unittest-01.raw") else {
        return;
    };
    let warnings = |run: &rawbridge::Run| -> Vec<String> {
        let notes = run.read_report().notes.into_iter();
        notes.filter(|n| n.contains("without peaks")).collect()
    };
    let one = |found: Vec<String>, start: &str| {
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with(start), "{found:?}");
    };
    let default = rawbridge::open(&path).unwrap();
    let stored: Vec<Spectrum> = default.spectra().map(Result::unwrap).collect();
    let empty: Vec<usize> = (0..stored.len())
        .filter(|&i| stored[i].is_empty())
        .collect();
    assert_eq!((stored.len(), empty.len()), (99, 43));
    assert_eq!(default.read_report().empty_profile_only, 43);
    one(
        warnings(&default),
        "warning: 43 of 99 scans are stored as a profile only, without centroids (14 zoom, 15 full \
         MS1, 14 MSn), and are returned without peaks. Set peak_picking.enabled to centroid them, or",
    );

    // Run::ms_level counts the scans of its level only, and warns once over several passes
    let run = rawbridge::open(&path).unwrap();
    assert_eq!(run.ms_level(3).filter(Result::is_ok).count(), 13);
    assert_eq!(run.read_report().empty_profile_only, 0);
    assert!(warnings(&run).is_empty());
    for (level, counted) in [(2, 14), (1, 14 + 29)] {
        let read: Vec<Spectrum> = run.ms_level(level).map(Result::unwrap).collect();
        let expected: Vec<_> = stored.iter().filter(|s| s.ms_level == level).collect();
        assert_eq!(read.iter().collect::<Vec<_>>(), expected);
        assert_eq!(run.read_report().empty_profile_only, counted);
        one(warnings(&run), "warning: 43 of 99 scans");
    }

    let config = rawbridge_msdata::io::ReaderConfig {
        sim_as_spectra: true,
        ..Default::default()
    };
    for algorithm in [LocalMaximum, Cwt, Gaussian] {
        let settings = peak_picking(algorithm);
        let run = rawbridge::open_with(&path, &settings).unwrap();
        let text = path.to_str().unwrap();
        let head = rawbridge_msdata::io::read_head(text, 512).unwrap();
        let reader = &rawbridge::adapters::thermo::ReaderThermo;
        let mut msd = rawbridge_msdata::io::Reader::read(reader, text, &head, 0, &config).unwrap();
        let filter = settings.peak_picking.msconvert_filter().unwrap();
        rawbridge_filters::wrap(&mut msd, &filter).unwrap();
        let list = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(run.len(), list.size());
        for (i, before) in stored.iter().enumerate() {
            let got = run.get(i).unwrap();
            assert!(got.centroided, "{}", got.native_id);
            if !before.is_empty() {
                assert_eq!(&got, before);
                continue;
            }
            let want = rawbridge::spectrum_from_msconvert(&list.spectrum(i, true).unwrap());
            assert_eq!(got.native_id, want.native_id);
            assert!(!got.is_empty(), "{}", got.native_id);
            assert_eq!(got.mz, want.mz, "{algorithm:?} {}", got.native_id);
            assert_eq!(got.intensity, want.intensity, "{}", got.native_id);
        }
        assert_eq!(run.read_report().empty_profile_only, 0);
        let empty = stored.iter().filter(|s| s.is_empty()).count();
        assert_eq!(run.read_report().centroided, empty);
        assert!(warnings(&run).is_empty());
    }

    // MS1 is outside ms_levels: its 29 scans stay empty and counted
    let mut settings = peak_picking(LocalMaximum);
    settings.peak_picking.ms_levels = "2-".into();
    let run = rawbridge::open_with(&path, &settings).unwrap();
    for (i, before) in stored.iter().enumerate() {
        let empty = before.is_empty() && before.ms_level == 1;
        assert_eq!(run.get(i).unwrap().is_empty(), empty, "spectrum {i}");
    }
    assert_eq!(run.read_report().empty_profile_only, 29);
    one(
        warnings(&run),
        "warning: 29 of 99 scans are stored as a profile only, without centroids (14 zoom, 15 full \
         MS1), and are returned without peaks. peak_picking is on, but peak_picking.ms_levels = \
         \"2-\" leaves out their MS level: include it to centroid them, or set",
    );
    let picked = |run: rawbridge::Run| {
        run.ms_level(2)
            .filter(|s| !s.as_ref().unwrap().is_empty())
            .count()
    };
    assert_eq!(picked(run), 28);

    // a search that skips MS1 is told about its MS2 scans only
    let mut settings = Settings::default();
    settings.decode_ms1 = false;
    let run = rawbridge::open_with(&path, &settings).unwrap();
    assert_eq!(run.spectra().filter(Result::is_err).count(), 0);
    assert_eq!(run.read_report().empty_profile_only, 14);
    one(
        warnings(&run),
        "warning: 14 of 99 scans are stored as a profile only, without centroids (14 MSn)",
    );

    // centroid = false returns the profiles, picking on or off
    let mut settings = peak_picking(LocalMaximum);
    settings.thermo.centroid = false;
    let picking = rawbridge::open_with(&path, &settings).unwrap();
    settings.peak_picking.enabled = false;
    let profile = rawbridge::open_with(&path, &settings).unwrap();
    for i in empty {
        let s = picking.get(i).unwrap();
        assert!(!s.centroided && !s.is_empty(), "{}", s.native_id);
        assert_eq!(s, profile.get(i).unwrap());
    }
    assert_eq!(picking.read_report().empty_profile_only, 0);
}

/// Agilent profile MS2 (a triple-quadrupole precursor ion scan) comes back centroided with
/// `peak_picking` on, and as stored with it off (the default).
#[cfg(feature = "agilent")]
#[test]
fn peak_picking_centroids_agilent_profile_ms2() {
    let Some(path) = fixture("Agilent", "RS080806_APCI_PIscan_CE35.d") else {
        return;
    };
    let ms2 = |settings: &Settings| -> Vec<Spectrum> {
        let run = rawbridge::open_with(&path, settings).unwrap();
        run.spectra()
            .map(Result::unwrap)
            .filter(|s| s.ms_level == 2)
            .collect()
    };
    let stored = ms2(&Settings::default());
    assert_eq!(stored.len(), 170);
    assert!(
        stored.iter().all(|s| !s.centroided),
        "stored MS2 is profile"
    );

    let picked = ms2(&peak_picking(rawbridge::PeakPickingAlgorithm::LocalMaximum));
    assert_eq!(picked.len(), 170);
    assert!(picked.iter().all(|s| s.centroided));
    let (before, after): (usize, usize) = (
        stored.iter().map(|s| s.mz.len()).sum(),
        picked.iter().map(|s| s.mz.len()).sum(),
    );
    assert!(
        after > 0 && after < before,
        "{after} picked of {before} points"
    );
    let run = rawbridge::open_with(
        &path,
        &peak_picking(rawbridge::PeakPickingAlgorithm::LocalMaximum),
    )
    .unwrap();
    assert!(
        run.read_report()
            .notes
            .iter()
            .any(|n| n.contains("MS levels 1- are centroided by msconvert's local maximum")),
        "{:?}",
        run.read_report().notes
    );
}

/// A bad `ms_levels` fails at open, naming the setting.
#[cfg(feature = "agilent")]
#[test]
fn peak_picking_rejects_bad_ms_levels() {
    let Some(path) = fixture("Agilent", "RS080806_APCI_PIscan_CE35.d") else {
        return;
    };
    for levels in ["", "1 2", "two"] {
        let mut settings = peak_picking(rawbridge::PeakPickingAlgorithm::LocalMaximum);
        settings.peak_picking.ms_levels = levels.into();
        let e = rawbridge::open_with(&path, &settings).unwrap_err();
        assert_eq!(
            e.kind(),
            rawbridge::ErrorKind::InvalidInput,
            "{levels:?}: {e}"
        );
        assert!(e.to_string().contains("peak_picking.ms_levels"), "{e}");
    }
}

/// With `peak_picking` on, the Waters and Agilent profile fixtures equal `rawbridge convert`'s
/// conversion with the same `--filter` (Settings::peak_picking's msconvert_filter).
#[cfg(all(feature = "waters", feature = "agilent", feature = "mzml"))]
#[test]
fn peak_picking_equals_msconvert() {
    use rawbridge::PeakPickingAlgorithm::{Cwt, LocalMaximum};
    for name in [
        "MSe_Short.raw",
        "Minimal_DDA.raw",
        "HDDDA_Short_noLM.raw",
        "DDA_IsolationWindow.raw",
    ] {
        if let Some(path) = fixture("Waters", name) {
            assert_equal(
                &rawbridge::adapters::waters::ReaderWaters,
                &path,
                &peak_picking(LocalMaximum),
            );
        }
    }
    if let Some(path) = fixture("Waters", "HDDDA_Short_noLM.raw") {
        assert_equal(
            &rawbridge::adapters::waters::ReaderWaters,
            &path,
            &peak_picking(Cwt),
        );
    }
    if let Some(path) = fixture("Agilent", "RS080806_APCI_PIscan_CE35.d") {
        for algorithm in [LocalMaximum, Cwt] {
            assert_equal(
                &rawbridge::adapters::agilent::ReaderAgilent,
                &path,
                &peak_picking(algorithm),
            );
        }
    }
}

/// A pwiz (msconvert 3.0.26121) output: an oracle cell cached by the parity harness
/// (`~/.cache/msconvert-rs/oracle/<input sha256>/<cell>/out/<name>`), or a reference mzML in
/// the pwiz checkout.
#[cfg(all(feature = "waters", feature = "agilent", feature = "mzml"))]
fn pwiz_output(relative: &str) -> Option<PathBuf> {
    let path = home()?.join(".cache/msconvert-rs").join(relative);
    if path.exists() {
        Some(path)
    } else {
        require_fixtures::skip(format!("pwiz output {relative} is not cached"));
        None
    }
}

/// `peak_picking` against pwiz itself. Agilent: the oracle's `peakPicking vendor msLevel=1-`
/// (MHDAC cannot centroid triple-quadrupole data, so pwiz falls back to the local maximum
/// picker). Waters: the oracle's `peakPicking false 1-` and `peakPicking cwt msLevel=1-` on
/// pwiz's MSe_Short.mzML (its conversion of MSe_Short.raw): equal.
///
/// Waters drift-bin (ion mobility) spectra are a known difference: their m/z are within a few
/// single-precision steps of pwiz's but not bit-identical (docs/differences/reader-waters.md), and both pickers depend on
/// the exact spacing. Against pwiz's reference HDDDA_Short_noLM-centroid-cwt.mzML
/// (Reader_Waters_Test: `peakPicking cwt msLevel=1-`) 99 of 400 spectra pick differently (a
/// peak more, fewer or at another point); the count is pinned so a change shows.
#[cfg(all(feature = "waters", feature = "agilent", feature = "mzml"))]
#[test]
fn peak_picking_equals_pwiz_oracle() {
    use rawbridge::PeakPickingAlgorithm::{Cwt, LocalMaximum};
    let waters = "pwiz/pwiz/data/vendor_readers/Waters/Reader_Waters_Test.data";
    let cases = [
        (
            "Agilent",
            "RS080806_APCI_PIscan_CE35.d",
            LocalMaximum,
            "oracle/94287c03f8f131dabb7b19d553357139a448ea587a56d7418836df1d4f9dea31/5a6dabe51d588aeb/out/RS080806_APCI_PIscan_CE35.mzML".to_string(),
        ),
        (
            "Waters",
            "MSe_Short.raw",
            LocalMaximum,
            "oracle/fd9506808bf4c10a8480f754153305977175a710a40554c20ca0be9149c28bf3/8c809bf9daf00bb4/out/MSe_Short.mzML".to_string(),
        ),
        (
            "Waters",
            "MSe_Short.raw",
            Cwt,
            "oracle/fd9506808bf4c10a8480f754153305977175a710a40554c20ca0be9149c28bf3/5e1b5ed385e0f21b/out/MSe_Short.mzML".to_string(),
        ),
        (
            "Waters",
            "HDDDA_Short_noLM.raw",
            Cwt,
            format!("{waters}/HDDDA_Short_noLM-centroid-cwt.mzML"),
        ),
    ];
    // Spectra that may differ: the drift-bin case above.
    let known = |name: &str| {
        if name == "HDDDA_Short_noLM.raw" {
            99
        } else {
            0
        }
    };
    for (vendor, name, algorithm, oracle) in cases {
        let (Some(path), Some(oracle)) = (fixture(vendor, name), pwiz_output(&oracle)) else {
            continue;
        };
        let direct = rawbridge::open_with(&path, &peak_picking(algorithm)).unwrap();
        let pwiz = rawbridge::open(&oracle).unwrap();
        let differences = run_differences(&direct, &pwiz);
        assert_eq!(
            differences.len(),
            known(name),
            "{name} {algorithm:?} vs pwiz {}; first: {:?}",
            oracle.display(),
            differences.first()
        );
        let centroided = (0..direct.len())
            .filter(|&i| direct.get(i).unwrap().centroided)
            .count();
        eprintln!(
            "{name} {algorithm:?}: {} of {} spectra equal pwiz ({centroided} centroided)",
            direct.len() - differences.len(),
            direct.len()
        );
    }
}

/// The PSI-MS names of the analyzers a run reports ("none" for `None`), sorted.
#[cfg(all(
    feature = "thermo",
    feature = "bruker",
    feature = "waters",
    feature = "sciex",
    feature = "agilent",
    feature = "shimadzu",
    feature = "mzml"
))]
fn analyzer_names(run: &rawbridge::Run) -> Vec<String> {
    let mut names: Vec<String> = run
        .spectra()
        .map(|s| {
            s.unwrap()
                .mass_analyzer
                .map_or_else(|| "none".to_string(), |m| m.name().to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Every spectrum of ProteoWizard's own reference mzML of a fixture (real msconvert output, a
/// subset of the spectra) has the analyzer rawbridge reports for the spectrum with that native
/// id. Returns how many were compared.
#[cfg(all(
    feature = "thermo",
    feature = "bruker",
    feature = "waters",
    feature = "sciex",
    feature = "agilent",
    feature = "shimadzu",
    feature = "mzml"
))]
fn assert_analyzer_matches_reference(run: &rawbridge::Run, reference: &Path) -> usize {
    let by_id: std::collections::HashMap<String, Option<rawbridge::MassAnalyzer>> = run
        .spectra()
        .map(Result::unwrap)
        .map(|s| (s.native_id, s.mass_analyzer))
        .collect();
    let reference_run = rawbridge::open(reference).unwrap();
    let mut compared = 0;
    for s in reference_run.spectra().map(Result::unwrap) {
        if let Some(got) = by_id.get(&s.native_id) {
            assert_eq!(
                got.as_ref().map(rawbridge::MassAnalyzer::accession),
                s.mass_analyzer
                    .as_ref()
                    .map(rawbridge::MassAnalyzer::accession),
                "{}: {}",
                reference.display(),
                s.native_id
            );
            compared += 1;
        }
    }
    compared
}

/// `Spectrum::mass_analyzer` per vendor: the last analyzer of the instrument configuration
/// msconvert assigns each scan. Pinned per fixture, and checked against ProteoWizard's reference
/// mzML where the fixture has one (the `*_equals_msconvert` tests check it against `rawbridge convert`'s
/// mzML for every spectrum).
#[cfg(all(
    feature = "thermo",
    feature = "bruker",
    feature = "waters",
    feature = "sciex",
    feature = "agilent",
    feature = "shimadzu",
    feature = "mzml"
))]
#[test]
fn mass_analyzer_per_vendor() {
    use rawbridge::MassAnalyzer;
    let profile = {
        let mut s = Settings::default();
        s.thermo.centroid = false;
        s
    };
    // Sample 4 of 10 (En_04), the sample pwiz's srmSpectra reference mzML is of.
    let srm = {
        let mut s = Settings::default();
        s.sciex.srm_as_spectra = true;
        s.sciex.sample = 3;
        s
    };
    let per_scan = {
        let mut s = Settings::default();
        s.combine_ion_mobility_spectra = false;
        s
    };
    let ft_icr = MassAnalyzer::Fticr.name();
    let lit = MassAnalyzer::RadialEjectionLinearIonTrap.name();
    // (vendor, fixture, pwiz reference mzML, settings, analyzers reported)
    let cases: &[(&str, &str, &str, &Settings, &[&str])] = &[
        // Anonymised Orbitrap files: pwiz parses no model from InstID, so FTMS scans get an
        // FT-ICR configuration (pwiz's rule for an unknown model) and msconvert writes FT-ICR.
        (
            "Thermo",
            "BSA-FT-HCD.raw",
            "BSA-FT-HCD.mzML",
            &profile,
            &[ft_icr],
        ),
        (
            "Thermo",
            "BSA-FT-ETD.raw",
            "BSA-FT-ETD.mzML",
            &profile,
            &[ft_icr],
        ),
        (
            "Thermo",
            "FT-HCD-MSX.raw",
            "FT-HCD-MSX.mzML",
            &profile,
            &[ft_icr],
        ),
        (
            "Thermo",
            "IsolationMzOffset-ReportedMassOffset.raw",
            "IsolationMzOffset-ReportedMassOffset.mzML",
            &profile,
            &[ft_icr],
        ),
        (
            "Thermo",
            "090701-LTQVelos-unittest-01.raw",
            "090701-LTQVelos-unittest-01.mzML",
            &profile,
            &[lit],
        ),
        // Unknown model, every scan ITMS: one ion-trap configuration from the first scan.
        (
            "Thermo",
            "IT-HCD-SPS.raw",
            "IT-HCD-SPS.mzML",
            &profile,
            &[lit],
        ),
        (
            "Thermo",
            "source_cid_test_3scans.raw",
            "source_cid_test_3scans.mzML",
            &profile,
            &[lit],
        ),
        // Per TIMS scan, the view pwiz's plain reference mzML has.
        (
            "Bruker",
            "Hela_QC_PASEF_Slot1-first-6-frames.d",
            "Hela_QC_PASEF_Slot1-first-6-frames.mzML",
            &per_scan,
            &["time-of-flight"],
        ),
        (
            "Bruker",
            "CsI_Pos_0_G1_000003.d",
            "CsI_Pos_0_G1_000003.mzML",
            &Settings::default(),
            &[ft_icr],
        ),
        // pwiz's Waters configuration has no components: msconvert names no analyzer.
        (
            "Waters",
            "MSe_Short.raw",
            "MSe_Short.mzML",
            &Settings::default(),
            &["none"],
        ),
        // 4000 QTRAP: pwiz writes one configuration (quadrupole, quadrupole, axial ejection
        // linear ion trap) for every scan, MRM included, so its last analyzer is the trap.
        (
            "ABI",
            "Enolase_repeats_AQv1.4.2.wiff",
            "Enolase_repeats_AQv1.4.2-20070918_En_04-srmSpectra.mzML",
            &srm,
            &[MassAnalyzer::AxialEjectionLinearIonTrap.name()],
        ),
        (
            "Agilent",
            "RS080806_APCI_PIscan_CE35.d",
            "RS080806_APCI_PIscan_CE35.mzML",
            &Settings::default(),
            &["quadrupole"],
        ),
        (
            "Shimadzu",
            "10nmol_Negative_MS_ID_ON_055.lcd",
            "10nmol_Negative_MS_ID_ON_055.mzML",
            &Settings::default(),
            &["time-of-flight"],
        ),
    ];
    for &(vendor, name, reference, settings, want) in cases {
        let Some(path) = fixture(vendor, name) else {
            continue;
        };
        let run = rawbridge::open_with(&path, settings).unwrap();
        assert_eq!(analyzer_names(&run), want, "{name}");
        if let Some(reference) = fixture(vendor, reference) {
            let n = assert_analyzer_matches_reference(&run, &reference);
            assert!(
                n > 0,
                "{name}: no spectrum of {} matched",
                reference.display()
            );
            eprintln!("{name}: analyzers {want:?}; {n} spectra match pwiz's reference mzML");
        }
    }
    // mzML input: the analyzer comes from the scan's instrumentConfigurationRef.
    if let Some(path) = fixture("Thermo", "090701-LTQVelos-unittest-01.mzML") {
        assert_eq!(analyzer_names(&rawbridge::open(&path).unwrap()), [lit]);
    }
}

/// The analyzer terms rawbridge names are the PSI-MS terms `rawbridge convert`'s CV has.
#[cfg(feature = "msc")]
#[test]
fn mass_analyzer_terms_are_psi_ms() {
    use rawbridge::MassAnalyzer as M;
    for m in [
        M::Orbitrap,
        M::Fticr,
        M::Tof,
        M::Astral,
        M::Quadrupole,
        M::QuadrupoleIonTrap,
        M::RadialEjectionLinearIonTrap,
        M::AxialEjectionLinearIonTrap,
        M::LinearIonTrap,
        M::IonTrap,
        M::MagneticSector,
    ] {
        let info = rawbridge_msdata::model::cv_term_info_by_id(m.accession()).unwrap();
        assert_eq!((info.id, info.name), (m.accession(), m.name()), "{m:?}");
        assert!(
            rawbridge_msdata::model::cv_is_a(
                info.cvid,
                rawbridge_msdata::model::MS_mass_analyzer_type
            ),
            "{m:?}"
        );
        assert_eq!(M::from_accession(m.accession(), "x"), m);
    }
    let other = M::from_accession("MS:1000288", "cyclotron");
    assert_eq!(
        (other.accession(), other.name()),
        ("MS:1000288", "cyclotron")
    );
    assert!(M::RadialEjectionLinearIonTrap.is_ion_trap() && !M::Orbitrap.is_ion_trap());
}

/// Diode-array (DAD) spectra are not mass spectra: they report no mass analyzer, although pwiz
/// gives them the run's (TOF) instrument configuration. The MS scans of the same file are TOF.
#[cfg(feature = "agilent")]
#[test]
fn dad_spectra_have_no_mass_analyzer() {
    let Some(path) = fixture(
        "Agilent",
        "TOFsulfasMS4GHzDualMode+DADSpectra+UVSignal272-NoProfile.d",
    ) else {
        return;
    };
    let run = rawbridge::open(&path).unwrap();
    let (mut dad, mut ms) = (0, 0);
    for s in run.spectra() {
        let s = s.unwrap();
        if s.native_id.contains("row=") {
            dad += 1;
            assert_eq!(s.mass_analyzer, None, "{}", s.native_id);
        } else {
            ms += 1;
            assert_eq!(
                s.mass_analyzer,
                Some(rawbridge::MassAnalyzer::Tof),
                "{}",
                s.native_id
            );
        }
    }
    assert_eq!((ms, dad), (212, 520));
}
