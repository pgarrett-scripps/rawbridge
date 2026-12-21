// Ported from ProteoWizard pwiz/data/msdata/SpectrumList_mzML_Test.cpp, ChromatogramList_mzML_Test.cpp
// and Serializer_mzML_Test.cpp (read cases) at ed8dc8a (Apache-2.0). See NOTICE.

//! mzML reader tests on a hand-built "tiny" document modelled on pwiz
//! `examples::initializeTiny`, plus mzML 1.0, gzip, index fallback and
//! fail-closed cases. pwiz's own tests write tiny with `Serializer_mzML::write`
//! first; the round-trip versions live in `read_roundtrip.rs` once the writer lands.

use rawbridge_formats::mzml::read::{ReaderMzML, fill_in_common_metadata, read_mzml};
use rawbridge_msdata::io::Reader;
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::{Compression, Config, Numpress, Precision, accession, encode};
use std::io::Write;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// document builder
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Array {
    data: Vec<f64>,
    array_type: &'static str,
    type_xml: &'static str,
    config: Config,
    /// Put the encoding cvParams in this referenceableParamGroup instead of inline.
    via_group: Option<&'static str>,
}

fn arr(data: Vec<f64>, array_type: &'static str, type_xml: &'static str, config: Config) -> Array {
    Array {
        data,
        array_type,
        type_xml,
        config,
        via_group: None,
    }
}

const MZ: &str = r#"<cvParam cvRef="MS" accession="MS:1000514" name="m/z array" value="" unitCvRef="MS" unitAccession="MS:1000040" unitName="m/z"/>"#;
const INTEN: &str = r#"<cvParam cvRef="MS" accession="MS:1000515" name="intensity array" value="" unitCvRef="MS" unitAccession="MS:1000131" unitName="number of detector counts"/>"#;
const TIME: &str = r#"<cvParam cvRef="MS" accession="MS:1000595" name="time array" value="" unitCvRef="UO" unitAccession="UO:0000010" unitName="second"/>"#;

fn f64cfg() -> Config {
    Config::default()
}
fn f32zlib() -> Config {
    Config {
        precision: Precision::Bits32,
        compression: Compression::Zlib,
        ..Config::default()
    }
}

fn encoding_terms_xml(terms: &[rawbridge_msdata::numcodec::CvTerm]) -> String {
    terms
        .iter()
        .map(|t| {
            format!(
                r#"<cvParam cvRef="MS" accession="{}" name="{}" value=""/>"#,
                t.accession, t.name
            )
        })
        .collect()
}

fn array_xml(a: &Array, dal: usize) -> String {
    let enc = encode(&a.data, &a.config, a.array_type).unwrap();
    let text = enc.text().unwrap().to_string();
    let terms = match a.via_group {
        Some(g) => format!(r#"<referenceableParamGroupRef ref="{g}"/>"#),
        None => encoding_terms_xml(&enc.cv_terms),
    };
    let array_length = if a.data.len() != dal {
        format!(r#" arrayLength="{}""#, a.data.len())
    } else {
        String::new()
    };
    format!(
        "<binaryDataArray encodedLength=\"{}\"{array_length}>\n{terms}\n{}\n<binary>{text}</binary>\n</binaryDataArray>\n",
        text.len(),
        a.type_xml
    )
}

fn arrays_xml(arrays: &[Array], dal: usize) -> String {
    if arrays.is_empty() {
        return String::new();
    }
    let mut s = format!("<binaryDataArrayList count=\"{}\">\n", arrays.len());
    for a in arrays {
        s += &array_xml(a, dal);
    }
    s + "</binaryDataArrayList>\n"
}

fn spectrum_xml(
    index: usize,
    id: &str,
    spot: &str,
    dal: usize,
    body: &str,
    arrays: &[Array],
) -> String {
    let spot = if spot.is_empty() {
        String::new()
    } else {
        format!(r#" spotID="{spot}""#)
    };
    format!(
        "<spectrum index=\"{index}\" id=\"{id}\"{spot} defaultArrayLength=\"{dal}\">\n{body}{}</spectrum>\n",
        arrays_xml(arrays, dal)
    )
}

const PG_ENC: &str = "Float64NoCompression";

fn tiny_body() -> String {
    let mz1: Vec<f64> = (0..15).map(|i| i as f64).collect();
    let in1: Vec<f64> = (0..15).map(|i| (15 - i) as f64).collect();
    let mz2: Vec<f64> = (0..10).map(|i| (2 * i) as f64).collect();
    let in2: Vec<f64> = (0..10).map(|i| ((10 - i) * 2) as f64).collect();
    let mut grouped = arr(mz1.clone(), accession::M_Z_ARRAY, MZ, f64cfg());
    grouped.via_group = Some(PG_ENC);
    let numpress = Config {
        numpress: Numpress::Linear,
        compression: Compression::Zlib,
        ..Config::default()
    };
    let int_array = format!(
        "<binaryDataArray encodedLength=\"{len}\">\n{terms}\n<cvParam cvRef=\"MS\" accession=\"MS:1000786\" name=\"non-standard data array\" value=\"charge\"/>\n<binary>{text}</binary>\n</binaryDataArray>\n",
        len = {
            let e = rawbridge_msdata::numcodec::encode_integers(
                &[1, 2, -3, 4],
                &Config::default(),
                "MS:1000786",
            )
            .unwrap();
            e.text().unwrap().len()
        },
        terms = {
            let e = rawbridge_msdata::numcodec::encode_integers(
                &[1, 2, -3, 4],
                &Config::default(),
                "MS:1000786",
            )
            .unwrap();
            encoding_terms_xml(&e.cv_terms)
        },
        text = {
            let e = rawbridge_msdata::numcodec::encode_integers(
                &[1, 2, -3, 4],
                &Config::default(),
                "MS:1000786",
            )
            .unwrap();
            e.text().unwrap().to_string()
        }
    );

    let s0 = spectrum_xml(
        0,
        "scan=19",
        "",
        15,
        r#"<referenceableParamGroupRef ref="CommonMS1SpectrumParams"/>
<cvParam cvRef="MS" accession="MS:1000511" name="ms level" value="1"/>
<cvParam cvRef="MS" accession="MS:1000580" name="MSn spectrum" value=""/>
<scanList count="1">
<cvParam cvRef="MS" accession="MS:1000795" name="no combination" value=""/>
<scan>
<cvParam cvRef="MS" accession="MS:1000016" name="scan start time" value="5.890500" unitCvRef="UO" unitAccession="UO:0000031" unitName="minute"/>
<userParam name="filter string" value="+ c NSI Full ms [ 400.00-1800.00]" type="xsd:string"/>
<scanWindowList count="1">
<scanWindow>
<cvParam cvRef="MS" accession="MS:1000501" name="scan window lower limit" value="400" unitCvRef="MS" unitAccession="MS:1000040" unitName="m/z"/>
<cvParam cvRef="MS" accession="MS:1000500" name="scan window upper limit" value="1800" unitCvRef="MS" unitAccession="MS:1000040" unitName="m/z"/>
</scanWindow>
</scanWindowList>
</scan>
</scanList>
"#,
        &[
            arr(mz1.clone(), accession::M_Z_ARRAY, MZ, f64cfg()),
            arr(in1.clone(), accession::INTENSITY_ARRAY, INTEN, f64cfg()),
        ],
    );
    let s1 = spectrum_xml(
        1,
        "scan=20",
        "",
        10,
        r#"<referenceableParamGroupRef ref="CommonMS2SpectrumParams"/>
<cvParam cvRef="MS" accession="MS:1000511" name="ms level" value="2"/>
<scanList count="1">
<scan instrumentConfigurationRef="LCQ_x0020_Deca">
<cvParam cvRef="MS" accession="MS:1000016" name="scan start time" value="5.990500" unitCvRef="UO" unitAccession="UO:0000031" unitName="minute"/>
</scan>
</scanList>
<precursorList count="1">
<precursor spectrumRef="scan=19">
<isolationWindow>
<cvParam cvRef="MS" accession="MS:1000827" name="isolation window target m/z" value="445.3" unitCvRef="MS" unitAccession="MS:1000040" unitName="m/z"/>
</isolationWindow>
<selectedIonList count="1">
<selectedIon>
<cvParam cvRef="MS" accession="MS:1000744" name="selected ion m/z" value="445.34" unitCvRef="MS" unitAccession="MS:1000040" unitName="m/z"/>
<cvParam cvRef="MS" accession="MS:1000041" name="charge state" value="2"/>
</selectedIon>
</selectedIonList>
<activation>
<cvParam cvRef="MS" accession="MS:1000133" name="collision-induced dissociation" value=""/>
<cvParam cvRef="MS" accession="MS:1000045" name="collision energy" value="35" unitCvRef="UO" unitAccession="UO:0000266" unitName="electronvolt"/>
</activation>
</precursor>
</precursorList>
<productList count="1">
<product>
<isolationWindow>
<cvParam cvRef="MS" accession="MS:1000827" name="isolation window target m/z" value="123.4" unitCvRef="MS" unitAccession="MS:1000040" unitName="m/z"/>
</isolationWindow>
</product>
</productList>
"#,
        &[
            arr(mz2.clone(), accession::M_Z_ARRAY, MZ, f32zlib()),
            arr(in2.clone(), accession::INTENSITY_ARRAY, INTEN, f32zlib()),
        ],
    );
    let s2 = format!(
        "<spectrum index=\"2\" id=\"scan=21\" defaultArrayLength=\"0\">\n{}\n{}</spectrum>\n",
        r#"<cvParam cvRef="MS" accession="MS:1000511" name="ms level" value="1"/>
<userParam name="example" value="spectrum with no data &amp; &lt;escapes&gt; &#65;" type="xsd:string"/>"#,
        "<binaryDataArrayList count=\"2\">\n<binaryDataArray encodedLength=\"0\">\n<cvParam cvRef=\"MS\" accession=\"MS:1000523\" name=\"64-bit float\" value=\"\"/>\n<cvParam cvRef=\"MS\" accession=\"MS:1000576\" name=\"no compression\" value=\"\"/>\n".to_string()
            + MZ
            + "\n<binary/>\n</binaryDataArray>\n<binaryDataArray encodedLength=\"0\">\n<cvParam cvRef=\"MS\" accession=\"MS:1000523\" name=\"64-bit float\" value=\"\"/>\n<cvParam cvRef=\"MS\" accession=\"MS:1000576\" name=\"no compression\" value=\"\"/>\n"
            + INTEN
            + "\n<binary></binary>\n</binaryDataArray>\n</binaryDataArrayList>\n"
    );
    let s3_arrays = spectrum_xml(
        3,
        "scan=22",
        "",
        15,
        r#"<cvParam cvRef="MS" accession="MS:1000511" name="ms level" value="1"/>
"#,
        &[
            grouped,
            arr(in1.clone(), accession::INTENSITY_ARRAY, INTEN, numpress),
        ],
    );
    // splice an integer array into spectrum 3 (its length differs: arrayLength attribute)
    let s3 = s3_arrays.replace(
        "<binaryDataArrayList count=\"2\">\n",
        &format!(
            "<binaryDataArrayList count=\"3\">\n{}",
            int_array.replacen(
                "<binaryDataArray ",
                "<binaryDataArray arrayLength=\"4\" ",
                1
            )
        ),
    );
    let s4 = spectrum_xml(
        4,
        "sample=1 period=1 cycle=23 experiment=1",
        "A1,42x42,4242x4242",
        15,
        r#"<cvParam cvRef="MS" accession="MS:1000511" name="ms level" value="1"/>
"#,
        &[
            arr(mz1.clone(), accession::M_Z_ARRAY, MZ, f64cfg()),
            arr(in1.clone(), accession::INTENSITY_ARRAY, INTEN, f64cfg()),
        ],
    );

    let times: Vec<f64> = (0..15).map(|i| i as f64).collect();
    let tic = format!(
        "<chromatogram index=\"0\" id=\"tic\" defaultArrayLength=\"15\" dataProcessingRef=\"CompassXtract_x0020_processing\">\n<cvParam cvRef=\"MS\" accession=\"MS:1000235\" name=\"total ion current chromatogram\" value=\"\"/>\n{}</chromatogram>\n",
        arrays_xml(
            &[
                arr(times.clone(), accession::TIME_ARRAY, TIME, f64cfg()),
                arr(in1.clone(), accession::INTENSITY_ARRAY, INTEN, f64cfg()),
            ],
            15
        )
    );
    let sic = format!(
        "<chromatogram index=\"1\" id=\"sic\" defaultArrayLength=\"10\">\n<cvParam cvRef=\"MS\" accession=\"MS:1000627\" name=\"selected ion current chromatogram\" value=\"\"/>\n<precursor>\n<isolationWindow>\n<cvParam cvRef=\"MS\" accession=\"MS:1000827\" name=\"isolation window target m/z\" value=\"456.7\" unitCvRef=\"MS\" unitAccession=\"MS:1000040\" unitName=\"m/z\"/>\n</isolationWindow>\n<activation>\n<cvParam cvRef=\"MS\" accession=\"MS:1000133\" name=\"collision-induced dissociation\" value=\"\"/>\n</activation>\n</precursor>\n<product>\n<isolationWindow>\n<cvParam cvRef=\"MS\" accession=\"MS:1000827\" name=\"isolation window target m/z\" value=\"678.9\" unitCvRef=\"MS\" unitAccession=\"MS:1000040\" unitName=\"m/z\"/>\n</isolationWindow>\n</product>\n{}</chromatogram>\n",
        arrays_xml(
            &[
                arr(mz2.clone(), accession::TIME_ARRAY, TIME, f64cfg()),
                arr(in2.clone(), accession::INTENSITY_ARRAY, INTEN, f32zlib()),
            ],
            10
        )
    );

    format!(
        r#"<mzML xmlns="http://psi.hupo.org/ms/mzml" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:schemaLocation="http://psi.hupo.org/ms/mzml http://psidev.info/files/ms/mzML/xsd/mzML1.1.0.xsd" id="urn:lsid:psidev.info:mzML.instanceDocuments.tiny.pwiz" version="1.1.0">
  <cvList count="2">
    <cv id="MS" fullName="Proteomics Standards Initiative Mass Spectrometry Ontology" version="2.0.2" URI="http://psidev.cvs.sourceforge.net/*checkout*/psidev/psi/psi-ms/mzML/controlledVocabulary/psi-ms.obo"/>
    <cv id="UO" fullName="Unit Ontology" version="16:02:2008" URI="http://obo.cvs.sourceforge.net/*checkout*/obo/obo/ontology/phenotype/unit.obo"/>
  </cvList>
  <fileDescription>
    <fileContent>
      <cvParam cvRef="MS" accession="MS:1000579" name="MS1 spectrum" value=""/>
      <cvParam cvRef="MS" accession="MS:1000580" name="MSn spectrum" value=""/>
    </fileContent>
    <sourceFileList count="2">
      <sourceFile id="tiny1.yep" name="tiny1.yep" location="file://F:/data/Exp01">
        <cvParam cvRef="MS" accession="MS:1000567" name="Bruker/Agilent YEP format" value=""/>
      </sourceFile>
      <sourceFile id="tiny.wiff" name="file.wiff" location="file://F:/data/Exp01"/>
    </sourceFileList>
    <contact>
      <cvParam cvRef="MS" accession="MS:1000586" name="contact name" value="William Pennington"/>
    </contact>
  </fileDescription>
  <referenceableParamGroupList count="4">
    <referenceableParamGroup id="CommonMS1SpectrumParams">
      <cvParam cvRef="MS" accession="MS:1000130" name="positive scan" value=""/>
    </referenceableParamGroup>
    <referenceableParamGroup id="CommonMS2SpectrumParams">
      <cvParam cvRef="MS" accession="MS:1000130" name="positive scan" value=""/>
    </referenceableParamGroup>
    <referenceableParamGroup id="CommonInstrumentParams">
      <cvParam cvRef="MS" accession="MS:1000554" name="LCQ Deca" value=""/>
    </referenceableParamGroup>
    <referenceableParamGroup id="{PG_ENC}">
      <cvParam cvRef="MS" accession="MS:1000523" name="64-bit float" value=""/>
      <cvParam cvRef="MS" accession="MS:1000576" name="no compression" value=""/>
    </referenceableParamGroup>
  </referenceableParamGroupList>
  <sampleList count="1">
    <sample id="_x0032_0090101_x0020_-_x0020_Sample_x0020_1" name="Sample 1"/>
  </sampleList>
  <softwareList count="3">
    <software id="Bioworks" version="3.3.1 sp1">
      <cvParam cvRef="MS" accession="MS:1000533" name="Bioworks" value=""/>
    </software>
    <software id="pwiz" version="1.0">
      <cvParam cvRef="MS" accession="MS:1000615" name="ProteoWizard software" value=""/>
    </software>
    <software id="CompassXtract" version="2.0.5">
      <cvParam cvRef="MS" accession="MS:1000718" name="CompassXtract" value=""/>
    </software>
  </softwareList>
  <scanSettingsList count="1">
    <scanSettings id="as1">
      <sourceFileRefList count="1">
        <sourceFileRef ref="tiny1.yep"/>
      </sourceFileRefList>
      <targetList count="2">
        <target>
          <cvParam cvRef="MS" accession="MS:1000827" name="isolation window target m/z" value="123.456" unitCvRef="MS" unitAccession="MS:1000040" unitName="m/z"/>
        </target>
        <target>
          <cvParam cvRef="MS" accession="MS:1000827" name="isolation window target m/z" value="231.673" unitCvRef="MS" unitAccession="MS:1000040" unitName="m/z"/>
        </target>
      </targetList>
    </scanSettings>
  </scanSettingsList>
  <instrumentConfigurationList count="1">
    <instrumentConfiguration id="LCQ_x0020_Deca">
      <referenceableParamGroupRef ref="CommonInstrumentParams"/>
      <cvParam cvRef="MS" accession="MS:1000529" name="instrument serial number" value="23433"/>
      <componentList count="3">
        <source order="1">
          <cvParam cvRef="MS" accession="MS:1000073" name="electrospray ionization" value=""/>
        </source>
        <analyzer order="2">
          <cvParam cvRef="MS" accession="MS:1000082" name="quadrupole ion trap" value=""/>
        </analyzer>
        <detector>
          <cvParam cvRef="MS" accession="MS:1000253" name="electron multiplier" value=""/>
        </detector>
      </componentList>
      <softwareRef ref="Bioworks"/>
    </instrumentConfiguration>
  </instrumentConfigurationList>
  <dataProcessingList count="2">
    <dataProcessing id="CompassXtract_x0020_processing">
      <processingMethod order="1" softwareRef="CompassXtract">
        <cvParam cvRef="MS" accession="MS:1000035" name="peak picking" value=""/>
      </processingMethod>
    </dataProcessing>
    <dataProcessing id="pwiz_processing">
      <processingMethod order="2" softwareRef="pwiz">
        <cvParam cvRef="MS" accession="MS:1000544" name="Conversion to mzML" value=""/>
      </processingMethod>
    </dataProcessing>
  </dataProcessingList>
  <run id="Experiment_x0020_1" defaultInstrumentConfigurationRef="LCQ_x0020_Deca" sampleRef="_x0032_0090101_x0020_-_x0020_Sample_x0020_1" startTimeStamp="2007-06-27T15:23:45.00035" defaultSourceFileRef="tiny1.yep">
    <cvParam cvRef="MS" accession="MS:1000822" name="sample batch" value="Sample Batch 1"/>
    <spectrumList count="5" defaultDataProcessingRef="pwiz_processing">
{s0}{s1}{s2}{s3}{s4}    </spectrumList>
    <chromatogramList count="2" defaultDataProcessingRef="pwiz_processing">
{tic}{sic}    </chromatogramList>
  </run>
</mzML>"#
    )
}

/// Byte offsets of `<tag ` start tags.
fn offsets(doc: &str, tag: &str) -> Vec<(usize, String)> {
    let needle = format!("<{tag} ");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = doc[from..].find(&needle) {
        let at = from + i;
        let id_at = doc[at..].find(" id=\"").unwrap() + at + 5;
        let id_end = doc[id_at..].find('"').unwrap() + id_at;
        out.push((at, doc[id_at..id_end].to_string()));
        from = at + 1;
    }
    out
}

fn tiny(indexed: bool) -> String {
    tiny_with(indexed, |b| b)
}

/// tiny with `edit` applied to the `<mzML>` body before the index is computed.
fn tiny_with(indexed: bool, edit: impl Fn(String) -> String) -> String {
    let header = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n";
    let body = edit(tiny_body());
    if !indexed {
        return format!("{header}{body}\n");
    }
    let mut doc = format!(
        "{header}<indexedmzML xmlns=\"http://psi.hupo.org/ms/mzml\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"http://psi.hupo.org/ms/mzml http://psidev.info/files/ms/mzML/xsd/mzML1.1.2_idx.xsd\">\n{body}\n"
    );
    let spectra = offsets(&doc, "spectrum");
    let chroms = offsets(&doc, "chromatogram");
    let index_list_offset = doc.len();
    doc += "<indexList count=\"2\">\n<index name=\"spectrum\">\n";
    for (o, id) in &spectra {
        let spot = if id.starts_with("sample=") {
            " spotID=\"A1,42x42,4242x4242\""
        } else {
            ""
        };
        doc += &format!("<offset idRef=\"{id}\"{spot}>{o}</offset>\n");
    }
    doc += "</index>\n<index name=\"chromatogram\">\n";
    for (o, id) in &chroms {
        doc += &format!("<offset idRef=\"{id}\">{o}</offset>\n");
    }
    doc += &format!(
        "</index>\n</indexList>\n<indexListOffset>{index_list_offset}</indexListOffset>\n<fileChecksum>0</fileChecksum>\n</indexedmzML>\n"
    );
    doc
}

fn scratch_dir() -> PathBuf {
    let base = std::env::var_os("MSC_SCRATCH")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join(format!("msc-mzml-read-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file(name: &str, content: &[u8]) -> PathBuf {
    let p = scratch_dir().join(name);
    std::fs::write(&p, content).unwrap();
    p
}

fn gzip(content: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(content).unwrap();
    e.finish().unwrap()
}

fn read_with_reader(path: &std::path::Path) -> rawbridge_msdata::io::Result<MSData> {
    let p = path.to_str().unwrap();
    let head = rawbridge_msdata::io::read_head(p, 512).unwrap();
    let r = ReaderMzML;
    assert_eq!(r.identify(p, &head), Some("mzML"));
    r.read(p, &head, 0, &rawbridge_msdata::io::ReaderConfig::default())
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

/// pwiz SpectrumList_mzML_Test `test(indexed)`.
fn spectrum_list_test(indexed: bool) {
    let path = write_file(&format!("tiny-{indexed}.mzML"), tiny(indexed).as_bytes());
    let msd = read_mzml(&path).unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let l = sl
        .downcast_ref::<rawbridge_formats::mzml::read::SpectrumListMzML>()
        .unwrap();
    assert_eq!(l.uses_index_list(), indexed);

    assert_eq!(sl.size(), 5);
    assert_eq!(sl.find("scan=19"), 0);
    assert_eq!(sl.find("index=18"), 0);
    assert_eq!(sl.find_name_value("scan", "19").unwrap(), vec![0]);
    assert_eq!(sl.find("scan=20"), 1);
    assert_eq!(sl.find_name_value("scan", "20").unwrap(), vec![1]);
    assert_eq!(sl.find("scan=21"), 2);
    assert_eq!(sl.find_name_value("scan", "21").unwrap(), vec![2]);
    assert_eq!(sl.find("sample=1 period=1 cycle=23 experiment=1"), 4);
    assert_eq!(sl.find_name_value("sample", "1").unwrap(), vec![4]);
    assert_eq!(sl.find_name_value("period", "1").unwrap(), vec![4]);
    assert_eq!(sl.find_name_value("cycle", "23").unwrap(), vec![4]);
    assert_eq!(sl.find_name_value("experiment", "1").unwrap(), vec![4]);
    assert!(sl.find_spot_id("A1").is_empty());
    assert_eq!(sl.find_spot_id("A1,42x42,4242x4242"), vec![4]);
    assert_eq!(sl.find("scan=99"), 5);

    // scan 19 without binary data
    let s = sl.spectrum(0, false).unwrap();
    assert_eq!(s.identity.id, "scan=19");
    assert!(s.identity.spot_id.is_empty());
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 1);
    assert!(s.binary_data_array_ptrs[0].data.is_empty());
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert_eq!(sl.spectrum_identity(0).unwrap().index, 0);
    assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=19");

    // with binary data
    let s = sl.spectrum(0, true).unwrap();
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(pairs.len(), 15);
    for (i, p) in pairs.iter().enumerate() {
        assert_eq!((p.mz, p.intensity), (i as f64, (15 - i) as f64));
    }
    assert_eq!(s.scan_list.scans.len(), 1);
    assert_eq!(s.params.param_group_ptrs.len(), 1);
    assert_eq!(s.params.param_group_ptrs[0].id, "CommonMS1SpectrumParams");
    assert_eq!(s.params.param_group_ptrs[0].params.cv_params.len(), 1);
    assert!(s.has_cv_param(MS_positive_scan));
    // encoding terms are removed from the arrays
    let mz = s.get_mz_array().unwrap();
    assert_eq!(mz.params.cv_params.len(), 1);
    assert_eq!(mz.params.cv_params[0].units, MS_m_z);
    // the scan defaults to the run's instrument configuration, resolved
    let ic = s.scan_list.scans[0]
        .instrument_configuration_ptr
        .as_ref()
        .unwrap();
    assert_eq!(ic.id, "LCQ Deca");
    assert_eq!(ic.component_list.len(), 3);
    assert_eq!(
        s.scan_list.scans[0].user_param("filter string").value,
        "+ c NSI Full ms [ 400.00-1800.00]"
    );
    assert_eq!(s.scan_list.scans[0].scan_windows.len(), 1);

    // scan 20
    let s = sl.spectrum(1, true).unwrap();
    assert_eq!(s.identity.id, "scan=20");
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 2);
    pairs.clear();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(pairs.len(), 10);
    for (i, p) in pairs.iter().enumerate() {
        assert_eq!((p.mz, p.intensity), ((2 * i) as f64, ((10 - i) * 2) as f64));
    }
    assert_eq!(s.params.param_group_ptrs[0].id, "CommonMS2SpectrumParams");
    assert_eq!(s.precursors.len(), 1);
    let p = &s.precursors[0];
    assert_eq!(p.spectrum_id, "scan=19");
    assert_eq!(p.selected_ions.len(), 1);
    assert_eq!(p.selected_ions[0].cv_param(MS_charge_state).value, "2");
    assert!(p.activation.has_cv_param(MS_collision_induced_dissociation));
    assert_eq!(
        p.activation.cv_param(MS_collision_energy).units,
        UO_electronvolt
    );
    assert_eq!(s.products.len(), 1);
    assert!(!s.products[0].isolation_window.params.empty());
    assert_eq!(
        s.scan_list.scans[0]
            .instrument_configuration_ptr
            .as_ref()
            .unwrap()
            .component_list
            .len(),
        3
    );

    // scan 21: no data, escaped userParam
    let s = sl.spectrum(2, true).unwrap();
    assert_eq!(s.default_array_length, 0);
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert!(s.binary_data_array_ptrs.iter().all(|a| a.data.is_empty()));
    let up = s.user_param("example");
    assert_eq!(up.value, "spectrum with no data & <escapes> A");
    assert_eq!(up.type_, "xsd:string");

    // scan 22: encoding via param group, numpress, integer array
    let s = sl.spectrum(3, true).unwrap();
    assert_eq!(s.binary_data_array_ptrs.len(), 2);
    assert_eq!(s.integer_data_array_ptrs.len(), 1);
    assert_eq!(s.integer_data_array_ptrs[0].data, vec![1, 2, -3, 4]);
    assert_eq!(
        s.integer_data_array_ptrs[0]
            .cv_param(MS_non_standard_data_array)
            .value,
        "charge"
    );
    let mz = s.get_mz_array().unwrap();
    assert_eq!(mz.data, (0..15).map(|i| i as f64).collect::<Vec<_>>());
    // the param group stays on the array
    assert_eq!(mz.params.param_group_ptrs[0].id, PG_ENC);
    let inten = s.get_intensity_array().unwrap();
    assert_eq!(inten.data.len(), 15);
    for (i, v) in inten.data.iter().enumerate() {
        assert!((v - (15 - i) as f64).abs() < 1e-3);
    }

    // MALDI
    let s = sl.spectrum(4, true).unwrap();
    assert_eq!(s.identity.id, "sample=1 period=1 cycle=23 experiment=1");
    assert_eq!(s.identity.spot_id, "A1,42x42,4242x4242");
    assert_eq!(s.cv_param(MS_ms_level).value_as::<i32>().unwrap(), 1);
    assert_eq!(sl.spectrum_identity(4).unwrap().index, 4);
    assert_eq!(
        sl.spectrum_identity(4).unwrap().spot_id,
        "A1,42x42,4242x4242"
    );

    // detail levels: pwiz's mzML list reads metadata at every level
    let s = sl
        .spectrum_with_detail(1, DetailLevel::InstantMetadata)
        .unwrap();
    assert_eq!(s.identity.id, "scan=20");
    assert!(s.binary_data_array_ptrs[0].data.is_empty());
    let s = sl.spectrum_with_detail(1, DetailLevel::FullData).unwrap();
    assert_eq!(s.binary_data_array_ptrs[0].data.len(), 10);

    // seed: fill binary data into a metadata-only spectrum
    let seed = sl.spectrum(0, false).unwrap();
    let filled = sl.spectrum_from_seed(&seed, true).unwrap();
    assert_eq!(filled.binary_data_array_ptrs.len(), 2);
    assert_eq!(filled.binary_data_array_ptrs[1].data[0], 15.0);

    assert!(sl.spectrum(5, false).is_err());
    assert!(sl.spectrum_identity(5).is_err());
}

#[test]
fn spectrum_list_indexed() {
    spectrum_list_test(true);
}

#[test]
fn spectrum_list_unindexed() {
    spectrum_list_test(false);
}

/// pwiz ChromatogramList_mzML_Test.
#[test]
fn chromatogram_list() {
    for indexed in [true, false] {
        let path = write_file(&format!("tinyc-{indexed}.mzML"), tiny(indexed).as_bytes());
        let msd = read_mzml(&path).unwrap();
        let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
        assert_eq!(cl.size(), 2);
        assert_eq!(cl.find("tic"), 0);
        assert_eq!(cl.find("sic"), 1);
        assert_eq!(cl.find("nope"), 2);
        let c = cl.chromatogram(0, true).unwrap();
        assert_eq!(c.identity.id, "tic");
        assert_eq!(c.default_array_length, 15);
        assert_eq!(
            c.data_processing_ptr.as_ref().unwrap().id,
            "CompassXtract processing"
        );
        assert_eq!(
            c.data_processing_ptr
                .as_ref()
                .unwrap()
                .processing_methods
                .len(),
            1
        );
        let mut pairs = Vec::new();
        c.get_time_intensity_pairs(&mut pairs).unwrap();
        assert_eq!(pairs.len(), 15);
        assert_eq!((pairs[3].time, pairs[3].intensity), (3.0, 12.0));
        let c = cl.chromatogram(1, false).unwrap();
        assert_eq!(c.identity.id, "sic");
        assert!(c.binary_data_array_ptrs[0].data.is_empty());
        assert!(!c.precursor.isolation_window.params.empty());
        assert!(
            c.precursor
                .activation
                .has_cv_param(MS_collision_induced_dissociation)
        );
        assert!(!c.product.isolation_window.params.empty());
        let c = cl.chromatogram(1, true).unwrap();
        assert_eq!(c.binary_data_array_ptrs[1].data[9], 2.0);
    }
}

#[test]
fn header_and_references() {
    let path = write_file("tinyh.mzML", tiny(true).as_bytes());
    let msd = read_mzml(&path).unwrap();
    assert_eq!(msd.version(), "1.1.0");
    assert_eq!(
        msd.id,
        "urn:lsid:psidev.info:mzML.instanceDocuments.tiny.pwiz"
    );
    assert_eq!(msd.cvs.len(), 2);
    assert_eq!(msd.cvs[1].id, "UO");
    assert_eq!(msd.file_description.file_content.params.cv_params.len(), 2);
    assert_eq!(msd.file_description.source_file_ptrs.len(), 2);
    assert_eq!(
        msd.file_description.source_file_ptrs[0].params.cv_params[0].cvid,
        MS_Bruker_Agilent_YEP_format
    );
    assert_eq!(msd.file_description.contacts.len(), 1);
    assert_eq!(msd.param_group_ptrs.len(), 4);
    assert_eq!(msd.sample_ptrs[0].id, "20090101 - Sample 1");
    assert_eq!(msd.software_ptrs.len(), 3);
    assert_eq!(msd.software_ptrs[0].version, "3.3.1 sp1");
    let ss = &msd.scan_settings_ptrs[0];
    assert_eq!(ss.source_file_ptrs[0].name, "tiny1.yep");
    assert_eq!(ss.targets.len(), 2);
    let ic = &msd.instrument_configuration_ptrs[0];
    assert_eq!(ic.id, "LCQ Deca");
    assert_eq!(ic.params.param_group_ptrs[0].params.cv_params.len(), 1);
    assert!(ic.has_cv_param(MS_LCQ_Deca));
    assert_eq!(ic.component_list.source(0).unwrap().order, 1);
    assert_eq!(ic.component_list.analyzer(0).unwrap().order, 2);
    // pwiz: a missing order attribute is read as 0
    assert_eq!(ic.component_list.detector(0).unwrap().order, 0);
    assert_eq!(ic.software_ptr.as_ref().unwrap().version, "3.3.1 sp1");
    let dp = &msd.data_processing_ptrs[0];
    assert_eq!(dp.id, "CompassXtract processing");
    assert_eq!(dp.processing_methods[0].order, 1);
    assert_eq!(
        dp.processing_methods[0]
            .software_ptr
            .as_ref()
            .unwrap()
            .version,
        "2.0.5"
    );
    assert_eq!(msd.run.id, "Experiment 1");
    assert_eq!(msd.run.start_time_stamp, "2007-06-27T15:23:45.00035");
    assert_eq!(
        msd.run
            .default_instrument_configuration_ptr
            .as_ref()
            .unwrap()
            .component_list
            .len(),
        3
    );
    assert_eq!(msd.run.sample_ptr.as_ref().unwrap().name, "Sample 1");
    assert_eq!(
        msd.run.default_source_file_ptr.as_ref().unwrap().location,
        "file://F:/data/Exp01"
    );
    assert_eq!(msd.run.params.cv_params.len(), 1);
    // read_mzml (Serializer_mzML::read) adds no common metadata
    assert!(
        msd.run
            .spectrum_list_ptr
            .as_ref()
            .unwrap()
            .data_processing_ptr()
            .is_none()
    );
}

/// Reader_mzML::read adds pwiz's common metadata (fillInCommonMetadata).
#[test]
fn reader_fills_common_metadata() {
    let path = write_file("tiny-common.mzML", tiny(true).as_bytes());
    let msd = read_with_reader(&path).unwrap();
    assert_eq!(msd.file_description.source_file_ptrs.len(), 3);
    let sf = &msd.file_description.source_file_ptrs[2];
    assert_eq!(sf.id, "tiny-common.mzML");
    assert_eq!(sf.name, "tiny-common.mzML");
    assert_eq!(
        sf.location,
        format!("file:///{}", path.parent().unwrap().display())
    );
    assert_eq!(msd.cvs, default_cv_list());
    assert_eq!(msd.software_ptrs.len(), 4);
    let pwiz = &msd.software_ptrs[3];
    assert_eq!(pwiz.id, "pwiz_3.0.26121");
    assert_eq!(pwiz.version, "3.0.26121");
    assert!(pwiz.has_cv_param(MS_pwiz));
    let dp = msd
        .run
        .spectrum_list_ptr
        .as_ref()
        .unwrap()
        .data_processing_ptr()
        .unwrap();
    assert_eq!(dp.id, "pwiz_Reader_conversion");
    assert_eq!(
        dp.processing_methods[0].software_ptr.as_ref().unwrap().id,
        "pwiz_3.0.26121"
    );
    assert!(dp.processing_methods[0].has_cv_param(MS_Conversion_to_mzML));
    assert_eq!(
        msd.run
            .chromatogram_list_ptr
            .as_ref()
            .unwrap()
            .data_processing_ptr()
            .unwrap()
            .id,
        "pwiz_Reader_conversion"
    );
    assert_eq!(msd.run.id, "Experiment 1");
    assert!(
        ReaderMzML
            .read(path.to_str().unwrap(), &[], 1, &Default::default())
            .is_err()
    );

    // empty ids are filled from the file name
    let doc = tiny(false)
        .replace(
            r#"id="urn:lsid:psidev.info:mzML.instanceDocuments.tiny.pwiz" "#,
            "",
        )
        .replace(r#"<run id="Experiment_x0020_1" "#, "<run ");
    let path = write_file("noids.mzML", doc.as_bytes());
    let msd = read_with_reader(&path).unwrap();
    assert_eq!(msd.id, "noids");
    assert_eq!(msd.run.id, "noids");
}

#[test]
fn identify() {
    let r = ReaderMzML;
    let indexed = write_file("id-indexed.mzML", tiny(true).as_bytes());
    let plain = write_file("id-plain.xml", tiny(false).as_bytes());
    let gz = write_file("id.mzML.gz", &gzip(tiny(true).as_bytes()));
    for p in [&indexed, &plain, &gz] {
        let p = p.to_str().unwrap();
        let head = rawbridge_msdata::io::read_head(p, 512).unwrap();
        assert_eq!(r.identify(p, &head), Some("mzML"), "{p}");
    }
    assert_eq!(
        r.identify("x", b"<?xml version=\"1.0\"?>\n<mzXML xmlns=\"x\">"),
        None
    );
    assert_eq!(
        r.identify("x", b"<?xml version=\"1.0\"?>\n<!-- c --><mzML >"),
        Some("mzML")
    );
    assert_eq!(r.identify("x", b""), None);
    assert_eq!(r.identify("x", b"BEGIN IONS"), None);
    assert_eq!(r.type_name(), "mzML");
}

#[test]
fn gzip_input_matches_plain() {
    for indexed in [true, false] {
        let plain = write_file(&format!("gz-{indexed}.mzML"), tiny(indexed).as_bytes());
        let gz = write_file(
            &format!("gz-{indexed}.mzML.gz"),
            &gzip(tiny(indexed).as_bytes()),
        );
        let a = read_mzml(&plain).unwrap();
        let b = read_with_reader(&gz).unwrap();
        assert_eq!(b.id, a.id);
        assert_eq!(
            b.file_description.source_file_ptrs[2].id,
            format!("gz-{indexed}.mzML.gz")
        );
        let (sa, sb) = (
            a.run.spectrum_list_ptr.as_ref().unwrap(),
            b.run.spectrum_list_ptr.as_ref().unwrap(),
        );
        assert_eq!(sa.size(), sb.size());
        for i in 0..sa.size() {
            let (x, y) = (sa.spectrum(i, true).unwrap(), sb.spectrum(i, true).unwrap());
            assert_eq!(x.identity, y.identity);
            assert_eq!(x.params, y.params);
            for (p, q) in x
                .binary_data_array_ptrs
                .iter()
                .zip(&y.binary_data_array_ptrs)
            {
                assert_eq!(p.data, q.data);
            }
        }
    }
}

/// Bad offsets in the index: pwiz rebuilds the index by scanning and reads again.
#[test]
fn bad_index_offsets_fall_back_to_scan() {
    let doc = tiny(true);
    let spectra = offsets(&doc, "spectrum");
    // point scan=20's offset at scan=19
    let wrong = doc.replace(
        &format!(">{}</offset>", spectra[1].0),
        &format!(">{}</offset>", spectra[0].0),
    );
    let path = write_file("bad-offset.mzML", wrong.as_bytes());
    let msd = read_mzml(&path).unwrap();
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    let l = sl
        .downcast_ref::<rawbridge_formats::mzml::read::SpectrumListMzML>()
        .unwrap();
    assert!(l.uses_index_list());
    let s = sl.spectrum(1, true).unwrap();
    assert_eq!(s.identity.id, "scan=20");
    assert!(!l.uses_index_list());
    assert_eq!(
        sl.spectrum(4, false).unwrap().identity.spot_id,
        "A1,42x42,4242x4242"
    );

    // an offset past the end, and a bad indexListOffset: scan at open
    for bad in [
        doc.replace(&format!(">{}</offset>", spectra[2].0), ">99999999</offset>"),
        doc.replace("<indexListOffset>", "<indexListOffset>1"),
        doc.replace("<indexListOffset>", "<indexListOffset>x"),
    ] {
        let path = write_file("bad-index.mzML", bad.as_bytes());
        let msd = read_mzml(&path).unwrap();
        let sl = msd.run.spectrum_list_ptr.clone().unwrap();
        assert_eq!(sl.size(), 5);
        for i in 0..5 {
            assert_eq!(sl.spectrum(i, true).unwrap().identity.index, i);
        }
    }
}

/// Replaces the first `from` after the start of `<spectrumList`.
fn in_spectra(doc: &str, from: &str, to: &str) -> String {
    let at = doc.find("<spectrumList").unwrap();
    format!("{}{}", &doc[..at], doc[at..].replacen(from, to, 1))
}

/// The error surfaces when the spectrum is read, or at open when the index scan
/// already meets it (pwiz's scan validates end tags too).
fn expect_spectrum_error(doc: &str, index: usize, needle: &str) {
    let path = write_file("bad.mzML", doc.as_bytes());
    let msg = match read_mzml(&path) {
        Err(e) => e.to_string(),
        Ok(msd) => {
            let sl = msd.run.spectrum_list_ptr.clone().unwrap();
            sl.spectrum(index, true).unwrap_err().what().to_string()
        }
    };
    assert!(msg.contains(needle), "{msg} does not contain {needle}");
}

#[test]
fn fail_closed() {
    let doc = tiny(false);
    // mismatched end tag
    expect_spectrum_error(
        &doc.replacen("</scanList>", "</scanlist>", 1),
        0,
        "Illegal end tag",
    );
    // unknown compression term
    expect_spectrum_error(
        &in_spectra(
            &doc,
            r#"accession="MS:1000576" name="no compression""#,
            r#"accession="MS:1003088" name="truncation and zlib compression""#,
        ),
        0,
        "Unknown compression type",
    );
    // 16-bit float is a binary data type pwiz does not implement
    expect_spectrum_error(
        &in_spectra(
            &doc,
            r#"accession="MS:1000523" name="64-bit float""#,
            r#"accession="MS:1000520" name="16-bit float""#,
        ),
        0,
        "Unknown binary data type",
    );
    // missing data type
    expect_spectrum_error(
        &in_spectra(
            &doc,
            r#"<cvParam cvRef="MS" accession="MS:1000523" name="64-bit float" value=""/>"#,
            "",
        ),
        0,
        "Missing binary data type",
    );
    // wrong array length
    expect_spectrum_error(
        &doc.replacen(
            r#"defaultArrayLength="15""#,
            r#"defaultArrayLength="14""#,
            1,
        ),
        0,
        "expected array of size 14",
    );
    // encodedLength mismatch
    let first_len = doc.find("encodedLength=\"").unwrap();
    let mut bad = doc.clone();
    bad.insert(first_len + "encodedLength=\"".len(), '9');
    expect_spectrum_error(&bad, 0, "encoded lengths differ");
    // corrupt base64
    let b = doc.find("<binary>").unwrap() + "<binary>".len();
    let mut bad = doc.clone();
    bad.replace_range(b..b + 1, "*");
    let path = write_file("bad64.mzML", bad.as_bytes());
    let msd = read_mzml(&path).unwrap();
    assert!(
        msd.run
            .spectrum_list_ptr
            .unwrap()
            .spectrum(0, true)
            .is_err()
    );
    // unknown element in a spectrum
    expect_spectrum_error(
        &doc.replacen(
            "<scanList count=\"1\">",
            "<bogus/><scanList count=\"1\">",
            1,
        ),
        0,
        "Unknown element bogus",
    );
    // invalid escape in an attribute that is read
    expect_spectrum_error(
        &doc.replacen("value=\"spectrum with no data", "value=\"&nbsp;", 1),
        2,
        "Invalid escape sequence",
    );
    // unknown MS accession
    expect_spectrum_error(
        &doc.replacen("accession=\"MS:1000511\"", "accession=\"MS:9999999\"", 1),
        0,
        "Invalid cvParam accession",
    );
    // truncated unindexed file: the index scan fails, so the open fails
    let cut = doc.find("<spectrum index=\"1\"").unwrap() + 40;
    let path = write_file("truncated.mzML", &doc.as_bytes()[..cut]);
    assert!(read_mzml(&path).is_err());
    // header errors fail the open
    let path = write_file(
        "badheader.mzML",
        doc.replacen("<sampleList", "<sampleLst", 1).as_bytes(),
    );
    assert!(read_mzml(&path).is_err());
    let path = write_file("notmzml.mzML", b"<?xml version=\"1.0\"?><mzXML></mzXML>");
    assert!(read_mzml(&path).is_err());
}

/// mzML 1.0: nativeID, legacy idRefs, softwareParam, acquisitionList, spectrumDescription.
#[test]
fn mzml_1_0() {
    let a = |d: &[f64]| {
        let e = encode(d, &Config::default(), accession::M_Z_ARRAY).unwrap();
        (e.text().unwrap().to_string(), e.text().unwrap().len())
    };
    let (mz, mzl) = a(&[1.0, 2.0]);
    let spec = |index: usize, id: &str, native: &str, extra: &str| {
        format!(
            r#"<spectrum index="{index}" id="{id}" nativeID="{native}" defaultArrayLength="2">
<cvParam cvRef="MS" accession="MS:1000580" name="MSn spectrum" value=""/>
<spectrumDescription>
<cvParam cvRef="MS" accession="MS:1000127" name="centroid mass spectrum" value=""/>
<acquisitionList count="1">
<acquisition number="{native}" externalNativeID="{native}" sourceFileRef="RAW1"/>
</acquisitionList>
<scan instrumentConfigurationRef="IC1">
<cvParam cvRef="MS" accession="MS:1000016" name="scan start time" value="1" unitCvRef="UO" unitAccession="UO:0000031" unitName="minute"/>
</scan>
</spectrumDescription>
{extra}<binaryDataArrayList count="1">
<binaryDataArray encodedLength="{mzl}">
<cvParam cvRef="MS" accession="MS:1000523" name="64-bit float" value=""/>
<cvParam cvRef="MS" accession="MS:1000576" name="no compression" value=""/>
<cvParam cvRef="MS" accession="MS:1000514" name="m/z array" value=""/>
<binary>{mz}</binary>
</binaryDataArray>
</binaryDataArrayList>
</spectrum>
"#
        )
    };
    let doc = format!(
        r#"<?xml version="1.0" encoding="ISO-8859-1"?>
<mzML xmlns="http://psi.hupo.org/schema_revision/mzML_1.0.0" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:schemaLocation="http://psi.hupo.org/schema_revision/mzML_1.0.0 mzML1.0.0.xsd" accession="" id="test10" version="1.0">
<cvList count="1"><cv id="MS" fullName="PSI-MS" version="1.0" URI="x"/></cvList>
<fileDescription>
<fileContent/>
<sourceFileList count="1"><sourceFile id="RAW1" name="a.RAW" location="file://C:/"/></sourceFileList>
</fileDescription>
<softwareList count="1">
<software id="Xcalibur">
<softwareParam cvRef="MS" accession="MS:1000532" name="Xcalibur" version="2.0.5"/>
</software>
</softwareList>
<instrumentConfigurationList count="1"><instrumentConfiguration id="IC1"/></instrumentConfigurationList>
<dataProcessingList count="1">
<dataProcessing id="XP" softwareRef="Xcalibur">
<processingMethod order="1"><cvParam cvRef="MS" accession="MS:1000033" name="deisotoping" value=""/></processingMethod>
</dataProcessing>
</dataProcessingList>
<acquisitionSettingsList count="1"><acquisitionSettings id="aS1"><sourceFileRefList count="1"><sourceFileRef ref="RAW1"/></sourceFileRefList></acquisitionSettings></acquisitionSettingsList>
<run id="Exp01" instrumentConfigurationRef="IC1">
<sourceFileRefList count="1"><sourceFileRef ref="RAW1"/></sourceFileRefList>
<spectrumList count="2">
{}{}</spectrumList>
</run>
</mzML>
"#,
        spec(0, "S19", "19", ""),
        spec(
            1,
            "S20",
            "20",
            "<precursorList count=\"1\"><precursor spectrumRef=\"S19\"><ionSelection/></precursor></precursorList>\n"
        )
        .replace("<ionSelection/>", "<selectedIonList count=\"0\"/>"),
    );
    let path = write_file("v10.mzML", doc.as_bytes());
    let msd = read_mzml(&path).unwrap();
    assert_eq!(msd.version(), "1.0.0");
    assert_eq!(msd.software_ptrs[0].version, "2.0.5");
    assert!(msd.software_ptrs[0].has_cv_param(MS_Xcalibur));
    assert_eq!(
        msd.data_processing_ptrs[0].processing_methods[0]
            .software_ptr
            .as_ref()
            .unwrap()
            .version,
        "2.0.5"
    );
    assert_eq!(msd.scan_settings_ptrs[0].id, "aS1");
    assert_eq!(
        msd.run.default_source_file_ptr.as_ref().unwrap().name,
        "a.RAW"
    );
    let sl = msd.run.spectrum_list_ptr.unwrap();
    assert_eq!(sl.size(), 2);
    assert_eq!(sl.spectrum_identity(0).unwrap().id, "scan=19");
    assert_eq!(sl.find("scan=20"), 1);
    let s = sl.spectrum(0, true).unwrap();
    assert_eq!(s.identity.id, "scan=19");
    assert!(s.has_cv_param(MS_centroid_spectrum));
    assert_eq!(s.scan_list.scans.len(), 2);
    assert_eq!(s.scan_list.scans[0].external_spectrum_id, "scan=19");
    // pwiz's References::resolve(Scan&) leaves the scan's source file a placeholder
    assert_eq!(
        s.scan_list.scans[0].source_file_ptr.as_ref().unwrap().id,
        "RAW1"
    );
    assert_eq!(
        s.scan_list.scans[0].source_file_ptr.as_ref().unwrap().name,
        ""
    );
    assert_eq!(
        s.scan_list.scans[1]
            .instrument_configuration_ptr
            .as_ref()
            .unwrap()
            .id,
        "IC1"
    );
    assert_eq!(s.binary_data_array_ptrs[0].data, vec![1.0, 2.0]);
    let s = sl.spectrum(1, false).unwrap();
    assert_eq!(s.precursors[0].spectrum_id, "scan=19");
}

/// XML details: comments, CDATA-free text, single quotes, entities, and `>` in values.
#[test]
fn xml_syntax() {
    let doc = tiny(false)
        .replacen(
            "<cvList count=\"2\">",
            "<!-- a comment with > inside --><cvList count='2'>",
            1,
        )
        .replacen(
            r#"value="Sample Batch 1""#,
            r#"value="a>b &quot;q&quot; &apos;s&apos; &#x41;""#,
            1,
        );
    let path = write_file("syntax.mzML", doc.as_bytes());
    let msd = read_mzml(&path).unwrap();
    assert_eq!(msd.run.params.cv_params[0].value, "a>b \"q\" 's' A");
}

/// Rewrites every `<spectrum index="N"` / `<chromatogram index="N"` with `f(N)`.
fn renumber(body: String, f: fn(usize) -> usize) -> String {
    let mut out = String::new();
    let mut rest = body.as_str();
    loop {
        let next = ["<spectrum index=\"", "<chromatogram index=\""]
            .iter()
            .filter_map(|t| rest.find(t).map(|i| (i, t.len())))
            .min();
        let Some((i, len)) = next else {
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..i + len]);
        rest = &rest[i + len..];
        let end = rest.find('"').unwrap();
        out.push_str(&f(rest[..end].parse().unwrap()).to_string());
        rest = &rest[end..];
    }
}

/// pwiz accepts `index` attributes that are not the position (1-based, gaps) when
/// it reads through a scanned index; identities carry the list position.
#[test]
fn index_attributes_not_positions() {
    let one_based: fn(usize) -> usize = |n| n + 1;
    let gapped: fn(usize) -> usize = |n| 10 * n + 3;
    for (name, f) in [("one-based", one_based), ("gapped", gapped)] {
        for indexed in [true, false] {
            let doc = tiny_with(indexed, |b| renumber(b, f));
            assert!(doc.contains(&format!("<spectrum index=\"{}\"", f(0))));
            let path = write_file(&format!("renumbered-{name}-{indexed}.mzML"), doc.as_bytes());
            let msd = read_mzml(&path).unwrap();
            let sl = msd.run.spectrum_list_ptr.clone().unwrap();
            assert_eq!(sl.size(), 5);
            // twice: before and after any rescan
            for _ in 0..2 {
                for i in 0..5 {
                    for bin in [false, true] {
                        let s = sl.spectrum(i, bin).unwrap();
                        assert_eq!(s.identity.index, i, "{name} indexed={indexed}");
                        assert_eq!(s.identity.id, sl.spectrum_identity(i).unwrap().id);
                        assert_eq!(sl.spectrum_identity(i).unwrap().index, i);
                    }
                }
            }
            assert_eq!(sl.spectrum(1, true).unwrap().identity.id, "scan=20");
            assert_eq!(sl.find("scan=21"), 2);
            let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
            for i in 0..2 {
                let c = cl.chromatogram(i, true).unwrap();
                assert_eq!(c.identity.index, i);
                assert_eq!(c.identity.id, cl.chromatogram_identity(i).unwrap().id);
            }
        }
    }
}

/// Source file location for relative inputs: cwd joined with the parent, not normalised.
#[test]
fn source_file_location_relative() {
    let cwd = std::env::current_dir().unwrap();
    for (input, dir) in [
        ("foo.mzML", cwd.clone()),
        ("./foo.mzML", cwd.join(".")),
        ("../x/foo.mzML", cwd.join("../x")),
        ("/abs/dir/foo.mzML", PathBuf::from("/abs/dir")),
    ] {
        // `/abs/dir` is only absolute on POSIX; Windows resolves it against the current drive.
        if input.starts_with('/') && !cfg!(unix) {
            continue;
        }
        let mut msd = MSData::new();
        fill_in_common_metadata(input, &mut msd);
        let sf = msd.file_description.source_file_ptrs.last().unwrap();
        assert_eq!(sf.name, "foo.mzML");
        assert_eq!(sf.location, format!("file:///{}", dir.display()), "{input}");
    }
}
