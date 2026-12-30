//! Terms an mzML file may state in a `referenceableParamGroup`, and times in any unit.

#![cfg(feature = "mzml")]
#![allow(missing_docs)]

use rawbridge::{Dissociation, IonMobilityUnit, Spectrum};

const DRIFT_ARRAY: &str = "MS:1003153";
const GENERIC_ARRAY: &str = "MS:1002893";
const SECOND: &str = r#"unitCvRef="UO" unitAccession="UO:0000010" unitName="second""#;
const MILLISECOND: &str = r#"unitCvRef="UO" unitAccession="UO:0000028" unitName="millisecond""#;
const MICROSECOND: &str = r#"unitCvRef="UO" unitAccession="UO:0000029" unitName="microsecond""#;
const METER: &str = r#"unitCvRef="UO" unitAccession="UO:0000008" unitName="meter""#;
const PERCENT: &str = r#"unitCvRef="UO" unitAccession="UO:0000187" unitName="percent""#;

fn cv(accession: &str, value: &str, unit: &str) -> String {
    format!(r#"<cvParam cvRef="MS" accession="{accession}" name="" value="{value}" {unit}/>"#)
}

/// One MS2 spectrum of two peaks, read by the library. `mobility` is the parameter of the third
/// array (0.025 and 0.5), `activation` and `scan` are parameters of their elements, `groups` the
/// referenceable groups.
fn read(tag: &str, groups: &str, scan: &str, activation: &str, mobility: &str) -> Spectrum {
    let array = |term: &str, base64: &str| {
        format!(
            r#"<binaryDataArray encodedLength="{}">{}{}{term}<binary>{base64}</binary></binaryDataArray>"#,
            base64.len(),
            cv("MS:1000523", "", ""),
            cv("MS:1000576", "", ""),
        )
    };
    let text = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<mzML xmlns="http://psi.hupo.org/ms/mzml" id="terms" version="1.1.0">
<cvList count="2"><cv id="MS" fullName="PSI-MS" version="4" URI="x"/><cv id="UO" fullName="UO" version="1" URI="x"/></cvList>
<fileDescription><fileContent>{msn}</fileContent></fileDescription>
<referenceableParamGroupList count="1">{groups}</referenceableParamGroupList>
<softwareList count="1"><software id="s" version="1"/></softwareList>
<instrumentConfigurationList count="1"><instrumentConfiguration id="IC1"/></instrumentConfigurationList>
<dataProcessingList count="1"><dataProcessing id="d"><processingMethod order="0" softwareRef="s"/></dataProcessing></dataProcessingList>
<run id="r" defaultInstrumentConfigurationRef="IC1"><spectrumList count="1" defaultDataProcessingRef="d">
<spectrum index="0" id="scan=1" defaultArrayLength="2">{msn}{level}
<scanList count="1"><scan>{scan}</scan></scanList>
<precursorList count="1"><precursor><selectedIonList count="1"><selectedIon>{ion}</selectedIon></selectedIonList><activation>{activation}</activation></precursor></precursorList>
<binaryDataArrayList count="3">{mz}{intensity}{mobility}</binaryDataArrayList>
</spectrum></spectrumList></run></mzML>
"#,
        msn = cv("MS:1000580", "", ""),
        level = cv("MS:1000511", "2", ""),
        ion = cv("MS:1000744", "500", ""),
        mz = array(&cv("MS:1000514", "", ""), "AAAAAAAAWUAAAAAAAABpQA=="),
        intensity = array(&cv("MS:1000515", "", ""), "AAAAAAAA8D8AAAAAAAAAQA=="),
        mobility = array(mobility, "mpmZmZmZmT8AAAAAAADgPw=="),
    );
    let path = std::env::temp_dir().join(format!("mzml-terms-{tag}-{}.mzML", std::process::id()));
    std::fs::write(&path, text).unwrap();
    let run = rawbridge::open(&path).unwrap();
    let spectrum = run.get(0).unwrap();
    drop(run);
    let _ = std::fs::remove_file(&path);
    assert_eq!(spectrum.mz, [100.0, 200.0]);
    spectrum
}

fn group(id: &str, term: &str) -> String {
    format!(r#"<referenceableParamGroup id="{id}">{term}</referenceableParamGroup>"#)
}

fn reference(id: &str) -> String {
    format!(r#"<referenceableParamGroupRef ref="{id}"/>"#)
}

fn other_array() -> String {
    cv("MS:1000786", "other", "")
}

#[test]
fn a_mobility_array_may_be_named_in_a_group() {
    let groups = group("mobility", &cv(DRIFT_ARRAY, "", MILLISECOND));
    let s = read("array-group", &groups, "", "", &reference("mobility"));
    let array = s.ion_mobility.expect("the mobility array");
    assert_eq!(array.unit, IonMobilityUnit::DriftTimeMs);
    assert_eq!(array.values, [0.025, 0.5]);
}

#[test]
fn a_dissociation_method_may_be_named_in_a_group() {
    let groups = group("etd", &cv("MS:1000598", "", ""));
    // the other method beside the reference
    let activation = reference("etd") + &cv("MS:1002678", "", "");
    let s = read("activation-group", &groups, "", &activation, &other_array());
    let found = &s.precursors[0].activation;
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.contains(&Dissociation::Etd));
    assert!(found.contains(&Dissociation::SupplementalHcd));
}

/// A unit and what a value in it is multiplied by to be in milliseconds.
const UNITS: [(&str, &str, Option<f64>); 5] = [
    ("second", SECOND, Some(1000.0)),
    ("millisecond", MILLISECOND, Some(1.0)),
    ("microsecond", MICROSECOND, Some(0.001)),
    // no unit: the milliseconds every writer uses
    ("none", "", Some(1.0)),
    ("meter", METER, None),
];

fn is_scaled(got: Option<f64>, stated: f64, factor: Option<f64>) -> bool {
    match (got, factor) {
        (Some(got), Some(f)) => (got - stated * f).abs() < 1e-12,
        (got, f) => got.is_none() && f.is_none(),
    }
}

#[test]
fn a_drift_time_is_in_milliseconds() {
    for (tag, unit, factor) in UNITS {
        let scan = cv("MS:1002476", "0.025", unit);
        let s = read(
            &format!("drift-{tag}"),
            &group("g", ""),
            &scan,
            "",
            &other_array(),
        );
        let got = s.scan_ion_mobility;
        assert!(
            is_scaled(got.map(|m| m.value), 0.025, factor),
            "{tag}: {got:?}"
        );
        assert!(got.is_none_or(|m| m.unit == IonMobilityUnit::DriftTimeMs));
    }
}

#[test]
fn an_injection_time_is_in_milliseconds() {
    for (tag, unit, factor) in UNITS {
        let scan = cv("MS:1000927", "0.01", unit);
        let s = read(
            &format!("injection-{tag}"),
            &group("g", ""),
            &scan,
            "",
            &other_array(),
        );
        let got = s.injection_time_ms;
        assert!(is_scaled(got, 0.01, factor), "{tag}: {got:?}");
    }
}

#[test]
fn a_drift_time_array_is_in_milliseconds() {
    let read = |tag: &str, term: &str, unit: &str| {
        let array = cv(term, "", unit);
        read(&format!("array-{tag}"), &group("g", ""), "", "", &array).ion_mobility
    };
    for (tag, unit, factor) in UNITS {
        let got = read(tag, DRIFT_ARRAY, unit);
        for (i, stated) in [0.025, 0.5].into_iter().enumerate() {
            let value = got.as_ref().map(|a| a.values[i]);
            assert!(is_scaled(value, stated, factor), "{tag}: {got:?}");
        }
        assert!(got.is_none_or(|a| a.unit == IonMobilityUnit::DriftTimeMs));
    }
    // the generic array says what it holds by its unit alone
    let generic = read("generic", GENERIC_ARRAY, SECOND).expect("the mobility array");
    assert_eq!(generic.values, [25.0, 500.0]);
    assert!(read("generic-none", GENERIC_ARRAY, "").is_none());
}

#[test]
fn a_normalized_collision_energy_is_marked_as_such() {
    let energy = |tag: &str, activation: &str| {
        let s = read(tag, &group("g", ""), "", activation, &other_array());
        let p = &s.precursors[0];
        (p.collision_energy, p.collision_energy_is_normalized)
    };
    let normalized = cv("MS:1000138", "30", PERCENT);
    let volts = cv("MS:1000045", "22.5", "");
    assert_eq!(energy("nce", &normalized), (Some(30.0), true));
    assert_eq!(energy("ev", &volts), (Some(22.5), false));
    assert_eq!(energy("both", &(normalized + &volts)), (Some(22.5), false));
    assert_eq!(energy("no-energy", ""), (None, false));
}

#[test]
fn the_scan_window_is_the_range_of_all_windows() {
    let window = |tag: &str, windows: &[(f64, f64)]| {
        let list: String = windows
            .iter()
            .map(|(low, high)| {
                let limits = [("MS:1000501", low), ("MS:1000500", high)];
                let limits = limits.map(|(term, v)| cv(term, &v.to_string(), ""));
                format!("<scanWindow>{}</scanWindow>", limits.concat())
            })
            .collect();
        let count = windows.len();
        let scan = format!(r#"<scanWindowList count="{count}">{list}</scanWindowList>"#);
        read(tag, &group("g", ""), &scan, "", &other_array()).scan_window
    };
    let several = [(475.0, 485.0), (428.0, 438.0), (674.5, 684.5)];
    assert_eq!(window("windows", &several), Some((428.0, 684.5)));
    assert_eq!(window("window", &several[..1]), Some((475.0, 485.0)));
}
