//! `Run::ms_level`, `Run::headers` and `Run::find` agree with `Run::spectra` on real files.
//!
//! The committed timsTOF slices and an MGF written here run everywhere; the pwiz vendor-reader test
//! data under `~/.cache/msconvert-rs` runs where it is present.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{Run, Settings, Spectrum};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// Longer runs are left out: a debug build would take minutes.
const MAX_SPECTRA: usize = 2000;

/// Everything that is equal between two reads of one spectrum, with NaN equal to itself.
fn text(s: &Spectrum) -> String {
    format!("{s:?}")
}

/// Check the helpers of the run `open` gives (opened anew for each count). Returns the number of
/// spectra and peaks compared.
fn check(name: &str, settings: &Settings, open: impl Fn(&Settings) -> Run) -> (usize, usize) {
    let open_with = open;
    let open = || open_with(settings);
    let run = open();
    let all: Vec<_> = run.spectra().collect();
    let mut peaks = 0;

    // ids: every spectrum is found, the first of equal ids
    let mut first = HashMap::new();
    let ids = open();
    let before = ids.read_report();
    for s in all.iter().flatten() {
        let index = *first.entry(s.native_id.as_str()).or_insert(s.index);
        assert_eq!(
            ids.find(&s.native_id),
            Some(index),
            "{name}: {}",
            s.native_id
        );
        assert_eq!(ids.find(&format!("{} ", s.native_id)), None, "{name}");
        peaks += s.len();
    }
    assert_eq!(ids.read_report(), before, "{name}: find counts nothing");

    // headers: get_metadata of each
    let headers = open();
    let metadata: Vec<_> = run.headers().map(|s| s.map(|s| text(&s)).ok()).collect();
    let single: Vec<_> = (0..headers.len())
        .map(|i| headers.get_metadata(i).map(|s| text(&s)).ok())
        .collect();
    assert_eq!(metadata, single, "{name}");

    // levels: spectra() at that level, each counted once
    let mut levels: BTreeMap<u8, Vec<String>> = BTreeMap::new();
    for s in all.iter().flatten() {
        levels.entry(s.ms_level).or_default().push(text(s));
    }
    for (&level, expected) in &levels {
        let run = open();
        let read: Vec<_> = run
            .ms_level(level)
            .filter_map(Result::ok)
            .map(|s| text(&s))
            .collect();
        assert!(
            read == *expected,
            "{name}: MS{level} differs from spectra()"
        );
        let report = run.read_report();
        assert_eq!(
            report.by_ms_level,
            [(level, expected.len())].into(),
            "{name}"
        );
        assert_eq!(report.read + report.metadata_only, expected.len(), "{name}");
    }
    let absent = open();
    assert_eq!(absent.ms_level(99).filter(Result::is_ok).count(), 0);

    // decode_ms1 = false: MS1 as get_metadata gives it, the others as get, each counted once
    let mut no_ms1 = settings.clone();
    no_ms1.decode_ms1 = false;
    let run = open_with(&no_ms1);
    for (index, s) in all.iter().enumerate() {
        let read = run.get(index).map(|s| text(&s)).ok();
        let expected = match s {
            Ok(s) if s.ms_level != 1 => Some(text(s)),
            _ => metadata[index].clone(),
        };
        assert!(
            read == expected,
            "{name}: spectrum {index} without MS1 peaks"
        );
    }
    let ms1 = levels.get(&1).map_or(0, Vec::len);
    let report = run.read_report();
    assert_eq!(report.metadata_only, ms1, "{name}");
    assert_eq!(report.read + ms1, all.iter().flatten().count(), "{name}");
    (all.len(), peaks)
}

#[cfg(feature = "bruker")]
#[test]
fn committed_timstof_slices() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/bruker_fixtures");
    for name in [
        "PXD036134_EV1106_frames_327-343.d",
        "PXD070049_Ultra_ddaPASEF_frames_7521-7536.d",
        "PXD036594_prm_frames_3204-3224.d",
    ] {
        let (spectra, peaks) = check(name, &Settings::default(), |s| {
            rawbridge::open_with(dir.join(name), s).unwrap()
        });
        assert!(spectra > 5 && peaks > 1000, "{name}: {spectra}, {peaks}");
    }
}

#[cfg(feature = "mgf")]
#[test]
fn mgf_with_equal_titles() {
    let path = std::env::temp_dir().join(format!("rawbridge-helpers-{}.mgf", std::process::id()));
    let ions = "BEGIN IONS\nTITLE=same\nPEPMASS=500.5\nCHARGE=2+\n100 1\n200 0\nEND IONS\n";
    std::fs::write(&path, ions.repeat(3)).unwrap();
    assert_eq!(
        check("mgf", &Settings::default(), |s| rawbridge::open_with(
            &path, s
        )
        .unwrap()),
        (3, 6)
    );
    let mut s = rawbridge::open(&path).unwrap().get(0).unwrap();
    assert_eq!(s.precursors[0].mz(), Some(500.5));
    assert_eq!(s.precursors[0].isolation_window(), None);
    s.drop_zero_intensity();
    assert_eq!((s.mz, s.intensity), (vec![100.0], vec![1.0]));
    std::fs::remove_file(path).unwrap();
}

/// The files and directories a vendor's fixtures hold, in name order.
#[allow(dead_code)]
fn fixtures(vendor: &str) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let cache = PathBuf::from(home.unwrap_or_default()).join(".cache/msconvert-rs");
    let test_data = format!("Reader_{vendor}_Test.data");
    let mut found: Vec<PathBuf> = [
        cache.join(format!(
            "pwiz/pwiz/data/vendor_readers/{vendor}/{test_data}"
        )),
        cache.join(format!("fixtures/{test_data}")),
    ]
    .iter()
    .filter_map(|dir| std::fs::read_dir(dir).ok())
    .flatten()
    .map(|entry| entry.unwrap().path())
    .filter(|path| path.extension().is_none_or(|e| e != "mzML"))
    .collect();
    found.sort();
    found.dedup_by(|a, b| a.file_name() == b.file_name());
    found
}

/// Check every fixture of `vendor` that opens and is short enough; at least one must be.
#[allow(dead_code)]
fn check_vendor(vendor: &str) {
    let paths = fixtures(vendor);
    if paths.is_empty() {
        require_fixtures::skip(format!(
            "the {vendor} fixtures are not under ~/.cache/msconvert-rs"
        ));
        return;
    }
    // By default the one SCIEX fixture has chromatograms only.
    let mut settings = Settings::default();
    settings.sciex.srm_as_spectra = true;
    let (mut runs, mut spectra, mut peaks) = (0, 0, 0);
    for path in paths {
        let Ok(run) = rawbridge::open_with(&path, &settings) else {
            continue;
        };
        if run.is_empty() || run.len() > MAX_SPECTRA {
            continue;
        }
        let name = path.display().to_string();
        let (s, p) = check(&name, &settings, |s| {
            rawbridge::open_with(&path, s).unwrap()
        });
        runs += 1;
        spectra += s;
        peaks += p;
    }
    println!("{vendor}: {runs} runs, {spectra} spectra, {peaks} peaks");
    assert!(
        runs > 0 && spectra > 0 && peaks > 0,
        "{vendor}: nothing was compared"
    );
}

macro_rules! vendor_tests {
    ($($feature:literal $test:ident $vendor:literal;)*) => {$(
        #[cfg(feature = $feature)]
        #[test]
        fn $test() {
            check_vendor($vendor);
        }
    )*};
}

vendor_tests! {
    "thermo" thermo "Thermo";
    "bruker" bruker "Bruker";
    "waters" waters "Waters";
    "sciex" sciex "ABI";
    "agilent" agilent "Agilent";
    "shimadzu" shimadzu "Shimadzu";
    "uimf" uimf "UIMF";
    "mobilion" mobilion "Mobilion";
}
