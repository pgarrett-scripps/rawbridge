//! Spectra of a diode array detector have MS level 0: their m/z array holds wavelengths.

#![allow(missing_docs)]

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::{Run, Settings};
use std::path::{Path, PathBuf};

/// The note of the read report, without the count.
const NOTE: &str = " of the spectra read are of a diode array detector (ms_level 0): mz holds \
                    wavelengths in nm";

fn note(run: &Run) -> Option<usize> {
    let notes = run.read_report().notes;
    let mut found = notes.iter().filter_map(|n| n.strip_suffix(NOTE));
    let count = found.next().map(|n| n.parse().unwrap());
    assert_eq!(found.next(), None);
    count
}

/// Check a run whose spectra at `expected` (indices) are of a diode array detector.
fn check(open: &dyn Fn() -> Run, expected: &[usize]) {
    let run = open();
    let n = run.len();
    let levels: Vec<u8> = run.spectra().map(|s| s.unwrap().ms_level).collect();
    let zero: Vec<usize> = (0..n).filter(|&i| levels[i] == 0).collect();
    assert_eq!(zero, expected);
    assert_eq!(run.read_report().by_ms_level[&0], expected.len());
    assert_eq!(note(&run), Some(expected.len()));

    let run = open();
    let read: Vec<usize> = run.ms_level(0).map(|s| s.unwrap().index).collect();
    assert_eq!(read, expected);
    assert_eq!(note(&run), Some(expected.len()));

    // the other levels leave them out, and then there is nothing to say
    let run = open();
    let others: usize = (1..=5).map(|level| run.ms_level(level).count()).sum();
    assert_eq!(others, n - expected.len());
    assert_eq!(note(&run), None);
}

#[cfg(feature = "mzml")]
#[test]
fn mzml_spectra_by_their_type() {
    let spectrum = |i: usize, terms: &str, x: &str, x_term: &str| {
        format!(
            r#"<spectrum index="{i}" id="scan={i}" defaultArrayLength="2">{terms}<binaryDataArrayList count="2"><binaryDataArray encodedLength="24"><cvParam cvRef="MS" accession="MS:1000523" name="64-bit float" value=""/><cvParam cvRef="MS" accession="MS:1000576" name="no compression" value=""/>{x_term}<binary>{x}</binary></binaryDataArray><binaryDataArray encodedLength="12"><cvParam cvRef="MS" accession="MS:1000521" name="32-bit float" value=""/><cvParam cvRef="MS" accession="MS:1000576" name="no compression" value=""/><cvParam cvRef="MS" accession="MS:1000515" name="intensity array" value=""/><binary>AABAQAAAgEA=</binary></binaryDataArray></binaryDataArrayList></spectrum>"#
        )
    };
    let term = |accession: &str, name: &str, value: &str| {
        format!(r#"<cvParam cvRef="MS" accession="{accession}" name="{name}" value="{value}"/>"#)
    };
    let mz = term("MS:1000514", "m/z array", "");
    let level = term("MS:1000511", "ms level", "1");
    let zero = term("MS:1000511", "ms level", "0");
    let ms1 = term("MS:1000579", "MS1 spectrum", "");
    let light = [
        term("MS:1000804", "electromagnetic radiation spectrum", ""),
        term("MS:1000806", "absorption spectrum", ""),
        term("MS:1000805", "emission spectrum", ""),
    ];
    let (nm, th) = ("AAAAAAAAaUAAAAAAACBpQA==", "AAAAAABAf0AAAAAAAFB/QA==");
    let spectra = [
        spectrum(0, &format!("{level}{ms1}"), th, &mz),
        spectrum(1, &light[0], nm, &mz),
        // a mass spectrum that does not state its level stays MS1
        spectrum(2, &ms1, th, &mz),
        spectrum(3, &light[1], nm, &mz),
        spectrum(4, &light[2], nm, &mz),
        // so does one that states 0; light that states a level is still light
        spectrum(5, &format!("{zero}{ms1}"), th, &mz),
        spectrum(6, &format!("{level}{}", light[0]), nm, &mz),
    ]
    .concat();
    let text = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><mzML xmlns="http://psi.hupo.org/ms/mzml" version="1.1.0"><cvList count="1"><cv id="MS" fullName="PSI-MS" URI="x"/></cvList><fileDescription><fileContent/></fileDescription><softwareList count="1"><software id="s" version="1"/></softwareList><instrumentConfigurationList count="1"><instrumentConfiguration id="IC1"/></instrumentConfigurationList><dataProcessingList count="1"><dataProcessing id="d"><processingMethod order="0" softwareRef="s"/></dataProcessing></dataProcessingList><run id="r" defaultInstrumentConfigurationRef="IC1"><spectrumList count="7" defaultDataProcessingRef="d">{spectra}</spectrumList></run></mzML>"#
    );
    let path = std::env::temp_dir().join(format!("rawbridge-uv-{}.mzML", std::process::id()));
    std::fs::write(&path, text).unwrap();
    check(&|| rawbridge::open(&path).unwrap(), &[1, 3, 4, 6]);
    let run = rawbridge::open(&path).unwrap();
    assert_eq!(run.get(1).unwrap().mz, [200.0, 201.0]);
    for i in [0, 2, 5] {
        assert_eq!(run.get(i).unwrap().ms_level, 1);
    }
    drop(run);
    std::fs::remove_file(path).unwrap();
}

/// The native id of every spectrum of an mzML file, and whether it has a term for light, from the
/// file's text.
#[allow(dead_code)]
fn ids(mzml: &Path) -> Vec<(String, bool)> {
    let text = std::fs::read_to_string(mzml).unwrap();
    let spectra = text.split("<spectrum ").skip(1);
    spectra
        .map(|s| {
            let s = s.split("</spectrum>").next().unwrap();
            let id = s.split(" id=\"").nth(1).unwrap().split('"').next().unwrap();
            let terms = ["MS:1000804", "MS:1000805", "MS:1000806"];
            (id.to_string(), terms.iter().any(|t| s.contains(t)))
        })
        .collect()
}

/// A pwiz fixture against pwiz's own mzML of it (for Waters, of ten of its spectra): which
/// spectra are of light comes from the mzML. `light` of the run's spectra are.
#[allow(dead_code)]
fn check_fixture(vendor: &str, name: &str, light: usize) {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let dir = PathBuf::from(home.unwrap_or_default()).join(format!(
        ".cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/{vendor}/Reader_{vendor}_Test.data"
    ));
    let extension = if vendor == "Waters" { "raw" } else { "d" };
    let path = dir.join(format!("{name}.{extension}"));
    let mzml = dir.join(format!("{name}.mzML"));
    if !path.exists() || !mzml.exists() {
        require_fixtures::skip(path.display());
        return;
    }
    let pwiz = ids(&mzml);
    let run = rawbridge::open(&path).unwrap();
    for (id, is_light) in &pwiz {
        let s = run.get(run.find(id).unwrap()).unwrap();
        assert_eq!(s.ms_level == 0, *is_light, "{id}");
    }
    let zero: Vec<usize> = run.ms_level(0).map(|s| s.unwrap().index).collect();
    assert_eq!(zero.len(), light);
    check(&|| rawbridge::open(&path).unwrap(), &zero);
    // peak picking does not change what they are
    let mut settings = Settings::default();
    settings.peak_picking.enabled = true;
    check(&|| rawbridge::open_with(&path, &settings).unwrap(), &zero);
    #[cfg(feature = "mzml")]
    {
        let of_light = (0..pwiz.len()).filter(|&i| pwiz[i].1).collect::<Vec<_>>();
        assert!(!of_light.is_empty());
        check(&|| rawbridge::open(&mzml).unwrap(), &of_light);
    }
}

#[cfg(feature = "waters")]
#[test]
fn waters_diode_array() {
    check_fixture("Waters", "QC_LCMS2-2_23_268-1-1", 1801);
}

#[cfg(feature = "agilent")]
#[test]
fn agilent_diode_array() {
    let name = "TOFsulfasMS4GHzDualMode+DADSpectra+UVSignal272-NoProfile";
    check_fixture("Agilent", name, 520);
}

#[cfg(feature = "waters")]
#[test]
fn waters_public_run() {
    let home = std::env::var_os("HOME").unwrap_or_default();
    let path = PathBuf::from(home).join("Data/public/rawbridge/waters/MTBLS209/raw/QC10.raw");
    if !path.exists() {
        require_fixtures::skip(path.display());
        return;
    }
    let run = rawbridge::open(&path).unwrap();
    assert_eq!((run.len(), run.ms_level(0).count()), (23370, 20401));
    assert_eq!(
        (run.ms_level(1).count(), run.ms_level(2).count()),
        (0, 2969)
    );
    let s = run.ms_level(0).next().unwrap().unwrap();
    assert!(s.mz.iter().all(|nm| (180.0..=610.0).contains(nm)));
    assert_eq!(s.mass_analyzer, None);
}

/// LCMS-2020: msconvert writes `ms level` 0 for full scans; they are mass spectra.
#[cfg(all(feature = "shimadzu", feature = "mzml"))]
#[test]
fn shimadzu_single_quadrupole_scans_are_ms1() {
    let home = std::env::var_os("HOME").unwrap_or_default();
    let path = PathBuf::from(home).join("Data/public/rawbridge/shimadzu/MTBLS1960/st.lcd");
    if !path.exists() {
        require_fixtures::skip(path.display());
        return;
    }
    let run = rawbridge::open(&path).unwrap();
    assert_eq!((run.len(), run.ms_level(0).count()), (2400, 0));
    let mut read = 0;
    for s in run.ms_level(1).map(Result::unwrap) {
        assert!(s.precursors.is_empty());
        assert_eq!(s.scan_window, Some((200.0, 1000.0)));
        // msconvert writes "MSn spectrum" and a time-of-flight analyzer
        assert_eq!(s.spectrum_type, Some(rawbridge::SpectrumType::Ms1));
        assert_eq!(s.mass_analyzer, Some(rawbridge::MassAnalyzer::Quadrupole));
        read += 1;
    }
    assert_eq!(read, 2400);
    assert_eq!(run.read_report().by_ms_level, [(1, 2400)].into());
    assert_eq!(note(&run), None);
}
