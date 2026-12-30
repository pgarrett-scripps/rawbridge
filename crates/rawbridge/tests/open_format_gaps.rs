//! What mzML and MGF files may hold and msconvert does not read, and an index that is damaged.

#![cfg(all(feature = "mzml", feature = "mgf"))]
#![allow(missing_docs)]

use rawbridge::Run;

/// Opens `bytes` as a file of its own.
fn open(tag: &str, bytes: &[u8]) -> Run {
    let name = format!("open-format-gaps-{}-{tag}", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, bytes).unwrap();
    let run = rawbridge::open(&path).unwrap();
    // the readers keep the file open
    #[cfg(unix)]
    std::fs::remove_file(&path).unwrap();
    run
}

fn cv(accession: &str, value: &str) -> String {
    format!(r#"<cvParam cvRef="MS" accession="{accession}" name="" value="{value}"/>"#)
}

const TWO_NUMBERS: &str = "AAAAAAAA8D8AAAAAAAAAQA=="; // 1 and 2

fn array(encoding: &str, kind: &str) -> String {
    format!(
        r#"<binaryDataArray encodedLength="{}">{encoding}{}<binary>{TWO_NUMBERS}</binary></binaryDataArray>"#,
        TWO_NUMBERS.len(),
        cv(kind, ""),
    )
}

/// An indexed mzML file of the spectra A, B and C and one chromatogram. The index leaves out the
/// spectra for which `listed` is false, and `<spectrumList>` states `count`.
fn mzml(listed: [bool; 3], count: usize) -> Vec<u8> {
    let encoding = r#"<referenceableParamGroupRef ref="encoding"/>"#;
    let mut text = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<indexedmzML xmlns="http://psi.hupo.org/ms/mzml">
<mzML xmlns="http://psi.hupo.org/ms/mzml" id="gaps" version="1.1.0">
<cvList count="2"><cv id="MS" fullName="PSI-MS" version="4" URI="x"/><cv id="UO" fullName="UO" version="1" URI="x"/></cvList>
<fileDescription><fileContent>{}</fileContent></fileDescription>
<referenceableParamGroupList count="1"><referenceableParamGroup id="encoding">{}{}</referenceableParamGroup></referenceableParamGroupList>
<softwareList count="1"><software id="s" version="1"/></softwareList>
<instrumentConfigurationList count="1"><instrumentConfiguration id="IC1"/></instrumentConfigurationList>
<dataProcessingList count="1"><dataProcessing id="d"><processingMethod order="0" softwareRef="s"/></dataProcessing></dataProcessingList>
<run id="r" defaultInstrumentConfigurationRef="IC1"><spectrumList count="{count}" defaultDataProcessingRef="d">
"#,
        cv("MS:1000579", ""),
        cv("MS:1000523", ""),
        cv("MS:1000576", ""),
    );
    let mut index = String::new();
    for (i, id) in ["A", "B", "C"].into_iter().enumerate() {
        if listed[i] {
            index += &format!(r#"<offset idRef="{id}">{}</offset>"#, text.len());
        }
        text += &format!(
            r#"<spectrum index="{i}" id="{id}" defaultArrayLength="2">{}{}<binaryDataArrayList count="2">{}{}</binaryDataArrayList></spectrum>
"#,
            cv("MS:1000579", ""),
            cv("MS:1000511", "1"),
            array(encoding, "MS:1000514"),
            array(encoding, "MS:1000515"),
        );
    }
    text += r#"</spectrumList><chromatogramList count="1" defaultDataProcessingRef="d">
"#;
    let chromatogram = text.len();
    text += &format!(
        r#"<chromatogram index="0" id="TIC" defaultArrayLength="2">{}<binaryDataArrayList count="2">{}{}</binaryDataArrayList></chromatogram>
</chromatogramList></run></mzML>
"#,
        cv("MS:1000235", ""),
        array(encoding, "MS:1000595").replace(
            r#""/><binary>"#,
            r#"" unitCvRef="UO" unitAccession="UO:0000010" unitName="second"/><binary>"#
        ),
        array(encoding, "MS:1000515"),
    );
    let at = text.len();
    text += &format!(
        r#"<indexList count="2"><index name="spectrum">{index}</index><index name="chromatogram"><offset idRef="TIC">{chromatogram}</offset></index></indexList>
<indexListOffset>{at}</indexListOffset></indexedmzML>
"#
    );
    text.into_bytes()
}

#[test]
fn chromatogram_arrays_may_be_described_in_a_group() {
    let run = open("groups", &mzml([true; 3], 3));
    let read: Vec<_> = run
        .chromatograms()
        .unwrap()
        .iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].values, [1.0, 2.0]);
}

/// The file states how many spectra it has: an index with fewer is not used.
#[test]
fn spectra_missing_from_the_index_are_read() {
    for listed in [
        [true, false, true],
        [true, true, false],
        [true, false, false],
    ] {
        let run = open("index", &mzml(listed, 3));
        let ids: Vec<String> = run.spectra().map(|s| s.unwrap().native_id).collect();
        assert_eq!(ids, ["A", "B", "C"], "{listed:?}");
    }
}

/// Where the stated number is that of the index, the gap shows only while reading.
#[test]
fn a_damaged_index_is_never_a_shorter_run() {
    let run = open("damaged", &mzml([true, false, true], 2));
    let read: Vec<_> = run.spectra().collect();
    assert_eq!(read[0].as_ref().unwrap().native_id, "A");
    assert!(
        read[1..].iter().all(Result::is_err),
        "a spectrum is missing without an error"
    );
    let message = read[1].as_ref().unwrap_err().to_string();
    assert!(
        message.contains("index of the file is damaged"),
        "{message}"
    );
    // in any order, and again
    assert!(run.get(1).is_err() && run.get(0).is_err());
}

#[test]
fn the_precursor_intensity_may_follow_a_tab() {
    for (gap, tag) in [
        (" ", "space"),
        ("\t", "tab"),
        ("  ", "spaces"),
        (" \t", "both"),
        ("\t ", "swapped"),
    ] {
        for charge in ["", " 2+", "\t2+"] {
            let text = format!(
                "BEGIN IONS\nTITLE=a\nPEPMASS=500.25{gap}12345{charge}\nCHARGE=2+\n100 1\n200 2\nEND IONS\n"
            );
            let run = open(&format!("{tag}.mgf"), text.as_bytes());
            let precursor = run.get(0).unwrap().precursors.remove(0);
            let what = format!("{gap:?} {charge:?}");
            assert_eq!(precursor.selected_mz, Some(500.25), "{what}");
            assert_eq!(precursor.intensity, Some(12345.0), "{what}");
        }
    }
}
