//! mzML arrays stored as integers (MS:1000519 and MS:1000522), which the reader keeps apart from
//! those of floating-point numbers.

#![cfg(feature = "mzml")]
#![allow(missing_docs)]

use rawbridge::{ChromatogramKind, Run, Settings};

const MZ: &str = "MS:1000514";
const INTENSITY: &str = "MS:1000515";
const TIME: &str = "MS:1000595";
const DRIFT: &str = "MS:1003153";
const SECOND: &str = r#"unitCvRef="UO" unitAccession="UO:0000010" unitName="second""#;

fn cv(accession: &str, value: &str, unit: &str) -> String {
    format!(r#"<cvParam cvRef="MS" accession="{accession}" name="" value="{value}" {unit}/>"#)
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let at = |i| u32::from(three.get(i).copied().unwrap_or(0));
        let bits = at(0) << 16 | at(1) << 8 | at(2);
        for i in 0..4 {
            let digit = DIGITS[(bits >> (18 - 6 * i) & 63) as usize] as char;
            out.push(if i <= three.len() { digit } else { '=' });
        }
    }
    out
}

enum Stored {
    Float64,
    Int32,
    Int64,
}

fn array(term: &str, unit: &str, stored: Stored, values: &[i32]) -> String {
    let (kind, bytes): (_, Vec<u8>) = match stored {
        Stored::Float64 => (
            "MS:1000523",
            values
                .iter()
                .flat_map(|&v| f64::from(v).to_le_bytes())
                .collect(),
        ),
        Stored::Int32 => (
            "MS:1000519",
            values.iter().flat_map(|v| v.to_le_bytes()).collect(),
        ),
        Stored::Int64 => (
            "MS:1000522",
            values
                .iter()
                .flat_map(|&v| i64::from(v).to_le_bytes())
                .collect(),
        ),
    };
    let text = base64(&bytes);
    let kind = cv(kind, "", "") + &cv("MS:1000576", "", "");
    let term = cv(term, "", unit);
    format!(
        r#"<binaryDataArray encodedLength="{}">{kind}{term}<binary>{text}</binary></binaryDataArray>"#,
        text.len()
    )
}

/// A run of one MS1 spectrum and one TIC with these arrays. `form` is the term for profile or
/// centroid.
fn open(tag: &str, form: &str, points: usize, spectrum: &[String], tic: &[String]) -> Run {
    let list = |arrays: &[String]| {
        let (count, arrays) = (arrays.len(), arrays.concat());
        format!(r#"<binaryDataArrayList count="{count}">{arrays}</binaryDataArrayList>"#)
    };
    let text = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<mzML xmlns="http://psi.hupo.org/ms/mzml" id="integers" version="1.1.0">
<cvList count="2"><cv id="MS" fullName="PSI-MS" version="4" URI="x"/><cv id="UO" fullName="UO" version="1" URI="x"/></cvList>
<fileDescription><fileContent>{ms1}</fileContent></fileDescription>
<softwareList count="1"><software id="s" version="1"/></softwareList>
<instrumentConfigurationList count="1"><instrumentConfiguration id="IC1"/></instrumentConfigurationList>
<dataProcessingList count="1"><dataProcessing id="d"><processingMethod order="0" softwareRef="s"/></dataProcessing></dataProcessingList>
<run id="r" defaultInstrumentConfigurationRef="IC1"><spectrumList count="1" defaultDataProcessingRef="d">
<spectrum index="0" id="scan=1" defaultArrayLength="{points}">{ms1}{level}{form}{spectrum}</spectrum></spectrumList>
<chromatogramList count="1" defaultDataProcessingRef="d"><chromatogram index="0" id="TIC" defaultArrayLength="3">{tic_type}{tic}</chromatogram></chromatogramList>
</run></mzML>
"#,
        ms1 = cv("MS:1000579", "", ""),
        level = cv("MS:1000511", "1", ""),
        form = cv(form, "", ""),
        spectrum = list(spectrum),
        tic_type = cv("MS:1000235", "", ""),
        tic = list(tic),
    );
    let path = std::env::temp_dir().join(format!("mzml-int-{tag}-{}.mzML", std::process::id()));
    std::fs::write(&path, text).unwrap();
    let mut settings = Settings::default();
    settings.peak_picking.enabled = true;
    let run = rawbridge::open_with(&path, &settings).unwrap();
    let _ = std::fs::remove_file(&path);
    run
}

const CENTROID: &str = "MS:1000127";
const PROFILE: &str = "MS:1000128";

#[test]
fn integer_arrays_of_a_spectrum_are_read() {
    for (tag, stored) in [("32", Stored::Int32), ("64", Stored::Int64)] {
        let spectrum = [
            array(MZ, "", Stored::Float64, &[100, 200, 300]),
            array(INTENSITY, "", stored, &[10, 20, 30]),
            array(DRIFT, SECOND, Stored::Int32, &[1, 2, 3]),
        ];
        let run = open(tag, CENTROID, 3, &spectrum, &[]);
        let s = run.get(0).unwrap();
        assert_eq!(s.mz, [100.0, 200.0, 300.0], "{tag}");
        assert_eq!(s.intensity, [10.0, 20.0, 30.0], "{tag}");
        let drift = s.ion_mobility.expect("the drift times");
        assert_eq!(drift.values, [1000.0, 2000.0, 3000.0], "{tag}");
    }
    let spectrum = [
        array(MZ, "", Stored::Int32, &[100, 200]),
        array(INTENSITY, "", Stored::Float64, &[10, 20]),
    ];
    let s = open("mz", CENTROID, 2, &spectrum, &[]).get(0).unwrap();
    assert_eq!((s.mz, s.intensity), (vec![100.0, 200.0], vec![10.0, 20.0]));
}

#[test]
fn a_profile_with_integer_intensities_is_picked() {
    let mz: Vec<i32> = (100..107).collect();
    let run = |tag: &str, stored: Stored| {
        let spectrum = [
            array(MZ, "", Stored::Float64, &mz),
            array(INTENSITY, "", stored, &[0, 10, 50, 100, 50, 10, 0]),
        ];
        open(tag, PROFILE, mz.len(), &spectrum, &[]).get(0).unwrap()
    };
    let (float, integer) = (run("float", Stored::Float64), run("integer", Stored::Int32));
    assert!(float.centroided && float.mz.contains(&103.0));
    assert_eq!(integer, float);
}

#[test]
fn integer_arrays_of_a_chromatogram_are_read() {
    let tic = [
        array(TIME, SECOND, Stored::Int32, &[1, 2, 3]),
        array(INTENSITY, "", Stored::Int64, &[10, 20, 30]),
    ];
    let spectrum = [
        array(MZ, "", Stored::Float64, &[100]),
        array(INTENSITY, "", Stored::Float64, &[1]),
    ];
    let run = open("tic", CENTROID, 1, &spectrum, &tic);
    let c = run.chromatograms().unwrap().get(0).unwrap();
    assert_eq!(c.kind, ChromatogramKind::Tic);
    assert_eq!(c.time, [1.0, 2.0, 3.0]);
    assert_eq!(c.values, [10.0, 20.0, 30.0]);
}
