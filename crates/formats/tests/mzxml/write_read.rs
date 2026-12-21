//! Writer and reader behaviour beyond pwiz's own unit tests: the branches of
//! Serializer_mzXML.cpp and SpectrumList_mzXML.cpp that the oracle corpus does not reach.

use rawbridge_formats::mzxml::{
    MzXMLReader, MzXMLWriter, SerializerConfig, Source, read_mzxml, read_mzxml_source,
    serializer_read, write_mzxml,
};
use rawbridge_msdata::io::{NoProgress, Reader, WriteConfig, Writer};
use rawbridge_msdata::model::examples::initialize_tiny;
use rawbridge_msdata::model::*;
use std::sync::Arc;

fn write_with(msd: &MSData, config: &SerializerConfig) -> String {
    let mut out = Vec::new();
    write_mzxml(msd, &mut out, config, &mut NoProgress).unwrap();
    String::from_utf8(out).unwrap()
}

fn write(msd: &MSData) -> String {
    write_with(msd, &SerializerConfig::default())
}

fn spectrum(id: &str, index: usize, ms_level: i32, pairs: &[(f64, f64)]) -> SpectrumPtr {
    let mut s = Spectrum::default();
    s.identity.id = id.into();
    s.identity.index = index;
    s.set(MS_ms_level, ms_level, CVID_Unknown);
    s.set_cv(if ms_level == 1 {
        MS_MS1_spectrum
    } else {
        MS_MSn_spectrum
    });
    s.set_cv(MS_centroid_spectrum);
    let mut scan = Scan::default();
    scan.set(MS_scan_start_time, 60.0 * index as f64 + 1.5, UO_second);
    s.scan_list.scans.push(scan);
    let p: Vec<MZIntensityPair> = pairs
        .iter()
        .map(|&(m, i)| MZIntensityPair::new(m, i))
        .collect();
    s.set_mz_intensity_pairs(&p, MS_number_of_detector_counts);
    Arc::new(s)
}

fn msd_with(source_file: Option<(CVID, CVID, &str)>, spectra: Vec<SpectrumPtr>) -> MSData {
    let mut msd = MSData::new();
    if let Some((format, native_id, name)) = source_file {
        let mut sf = SourceFile::new("SF1", name, "file:///data");
        sf.set_cv(format);
        sf.set_cv(native_id);
        let sf = Arc::new(sf);
        msd.file_description.source_file_ptrs.push(sf.clone());
        msd.run.default_source_file_ptr = Some(sf);
    }
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple { spectra, dp: None }));
    msd
}

fn sha1_ok(text: &str) -> bool {
    let i = text.find("<sha1>").unwrap() + "<sha1>".len();
    let h = &text[i..i + 40];
    // the writer's own hash, recomputed over the same prefix with a second writer pass is
    // not independent; the oracle tests check sha1 independently. Here: well-formed hex.
    h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

#[test]
fn tiny_document_layout() {
    let mut tiny = MSData::new();
    initialize_tiny(&mut tiny);
    let text = write(&tiny);
    assert!(text.starts_with(
        "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n<mzXML xmlns=\"http://sashimi.sourceforge.net/schema_revision/mzXML_3.2\"\n       xmlns:xsi="
    ));
    // 5 spectra in the list, scan 23 skipped (not from the default source file)
    assert!(text.contains("<msRun scanCount=\"5\" startTime=\"PT353.43S\" endTime=\"PT"));
    // tiny1.yep has no .d location, so no run id: only tiny.wiff is a parentFile, joined
    // with '\\' as pwiz on Windows does for a drive-letter location
    assert_eq!(text.matches("<parentFile").count(), 1);
    assert!(text.contains("<parentFile fileName=\"file://F:/data/Exp01\\tiny.wiff\"\n                fileType=\"RAWData\"\n                fileSha1=\"2345678901234567890123456789012345678901\"/>"));
    assert_eq!(text.matches("<scan num=").count(), 4);
    assert!(text.contains("<scan num=\"19\"\n          scanType=\"Full\"\n          centroided=\"1\"\n          msLevel=\"1\""));
    // tiny's filter string is on the scan, not the spectrum, so no filterLine
    assert!(!text.contains("filterLine"));
    assert!(
        text.contains("<msManufacturer category=\"msManufacturer\" value=\"Thermo Finnigan\"/>")
    );
    assert!(text.contains("<msModel category=\"msModel\" value=\"LCQ Deca\"/>"));
    assert!(text.contains("<precursorMz precursorScanNum=\"19\" precursorIntensity=\"120053\" precursorCharge=\"2\" activationMethod=\"CID\" windowWideness=\"1.0\">445.34</precursorMz>"));
    assert!(text.contains("collisionEnergy=\"35.0\""));
    assert!(text.contains("<nameValue name=\"example\" value=\"spectrum with no data\"/>"));
    assert!(text.contains("activationMethod=\"ETD+SA\""));
    assert!(text.contains("xsi:nil=\"true\""));
    assert!(text.contains("<index name=\"scan\">\n    <offset id=\"19\">"));
    assert!(sha1_ok(&text));
    // offsets point at their scans
    for (id, off) in text.lines().filter(|l| l.contains("<offset id=")).map(|l| {
        let id = &l[l.find("id=\"").unwrap() + 4..l.find("\">").unwrap()];
        let off: usize = l[l.find("\">").unwrap() + 2..l.find("</offset>").unwrap()]
            .parse()
            .unwrap();
        (id.to_string(), off)
    }) {
        assert!(text[off..].starts_with(&format!("<scan num=\"{id}\"")));
    }
    let io = text.find("<indexOffset>").unwrap() + 13;
    let pos: usize = text[io..io + text[io..].find('<').unwrap()]
        .parse()
        .unwrap();
    assert!(text[pos..].starts_with("<index name=\"scan\">"));
}

#[test]
fn no_index_keeps_sha1() {
    let mut tiny = MSData::new();
    initialize_tiny(&mut tiny);
    let text = write_with(
        &tiny,
        &SerializerConfig {
            indexed: false,
            ..Default::default()
        },
    );
    assert!(!text.contains("<index"));
    assert!(!text.contains("<indexOffset>"));
    assert!(text.contains("  <sha1>"));
    assert!(text.ends_with("</sha1>\n</mzXML>\n"));
}

#[test]
fn empty_and_missing_lists() {
    let mut msd = MSData::new();
    let text = write(&msd);
    assert!(text.contains("<msRun scanCount=\"\" startTime=\"\">"));
    assert!(!text.contains("<index"));

    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple::default()));
    let text = write(&msd);
    assert!(text.contains("<msRun scanCount=\"0\" startTime=\"\">"));
    assert!(!text.contains("<index"));
    assert!(text.contains("<sha1>"));
}

#[test]
fn thermo_controller_skip_and_scan_numbers() {
    let msd = msd_with(
        Some((MS_Thermo_RAW_format, MS_Thermo_nativeID_format, "x.raw")),
        vec![
            spectrum(
                "controllerType=0 controllerNumber=1 scan=7",
                0,
                1,
                &[(1.0, 2.0)],
            ),
            spectrum(
                "controllerType=4 controllerNumber=1 scan=1",
                1,
                1,
                &[(1.0, 2.0)],
            ),
            spectrum(
                "controllerType=0 controllerNumber=1 scan=9",
                2,
                2,
                &[(1.0, 2.0)],
            ),
        ],
    );
    let text = write(&msd);
    assert!(text.contains("<msRun scanCount=\"3\""));
    assert!(text.contains("<scan num=\"7\""));
    assert!(text.contains("<scan num=\"9\""));
    assert_eq!(text.matches("<scan num=").count(), 2);
    assert!(text.contains("<parentFile fileName=\"file:///data/x.raw\"\n                fileType=\"RAWData\"\n                fileSha1=\"\"/>"));
    assert!(text.contains("<offset id=\"7\">") && text.contains("<offset id=\"9\">"));
}

#[test]
fn index_native_ids_and_unnumbered_ids() {
    // MGF nativeIDs are 0-based indexes: mzXML numbers them index+1
    let msd = msd_with(
        Some((
            MS_Mascot_MGF_format,
            MS_multiple_peak_list_nativeID_format,
            "x.mgf",
        )),
        vec![
            spectrum("index=0", 0, 2, &[(1.0, 2.0)]),
            spectrum("index=1", 1, 2, &[]),
        ],
    );
    let text = write(&msd);
    assert!(text.contains("<scan num=\"1\"") && text.contains("<scan num=\"2\""));
    assert!(text.contains("fileType=\"processedData\""));
    // the empty spectrum
    assert!(text.contains("peaksCount=\"0\""));
    assert!(text.contains("<peaks xsi:nil=\"true\"\n             compressionType=\"none\"\n             compressedLen=\"0\""));

    // ids without a scan number fall back to index+1
    let msd = msd_with(
        Some((
            MS_Bruker_TDF_format,
            MS_Bruker_TDF_nativeID_format,
            "analysis.tdf",
        )),
        vec![spectrum("frame=1 scan=3", 0, 1, &[(1.0, 2.0)])],
    );
    let text = write(&msd);
    assert!(text.contains("<scan num=\"1\""));
    // analysis.tdf without a .d location has no run id, so no parentFile
    assert!(!text.contains("<parentFile"));
}

#[test]
fn encodings() {
    let msd = msd_with(
        None,
        vec![spectrum("scan=1", 0, 1, &[(100.5, 7.0), (200.25, 9.0)])],
    );
    let mut config = SerializerConfig::default();
    config.binary_encoder.precision = rawbridge_msdata::numcodec::Precision::Bits32;
    let text = write_with(&msd, &config);
    assert!(text.contains("compressionType=\"none\"\n             compressedLen=\"0\"\n             precision=\"32\"\n             byteOrder=\"network\"\n             contentType=\"m/z-int\">"));
    // big-endian floats 100.5, 7, 200.25, 9
    let b64 = rawbridge_msdata::numcodec::base64::encode(
        &[100.5f32, 7.0, 200.25, 9.0]
            .iter()
            .flat_map(|f| f.to_be_bytes())
            .collect::<Vec<u8>>(),
    );
    assert!(text.contains(&format!(">{b64}</peaks>")));

    config.binary_encoder.precision = rawbridge_msdata::numcodec::Precision::Bits64;
    config.binary_encoder.compression = rawbridge_msdata::numcodec::Compression::Zlib;
    // per-array overrides and numpress overrides do not apply to mzXML
    config.binary_encoder.precision_overrides.insert(
        rawbridge_msdata::numcodec::accession::INTENSITY_ARRAY.into(),
        rawbridge_msdata::numcodec::Precision::Bits32,
    );
    config.binary_encoder.numpress_overrides.insert(
        rawbridge_msdata::numcodec::accession::M_Z_ARRAY.into(),
        rawbridge_msdata::numcodec::Numpress::Linear,
    );
    let text = write_with(&msd, &config);
    assert!(text.contains("compressionType=\"zlib\""));
    assert!(text.contains("precision=\"64\""));
    let back = serializer_read(Arc::new(Source::from_bytes(text.into_bytes())), true).unwrap();
    let s = back
        .run
        .spectrum_list_ptr
        .unwrap()
        .spectrum(0, true)
        .unwrap();
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(
        pairs,
        vec![
            MZIntensityPair::new(100.5, 7.0),
            MZIntensityPair::new(200.25, 9.0)
        ]
    );
}

#[test]
fn unrepresentable_encodings_fail_closed() {
    let msd = msd_with(None, vec![spectrum("scan=1", 0, 1, &[(1.0, 2.0)])]);
    for c in [
        rawbridge_msdata::numcodec::Compression::Zstd,
        rawbridge_msdata::numcodec::Compression::ByteShuffleZstd,
        rawbridge_msdata::numcodec::Compression::DictZstd,
    ] {
        let mut config = SerializerConfig::default();
        config.binary_encoder.compression = c;
        let mut out = Vec::new();
        let e = write_mzxml(&msd, &mut out, &config, &mut NoProgress).unwrap_err();
        assert!(
            matches!(e, rawbridge_msdata::io::Error::Unsupported(_)),
            "{e}"
        );
    }
    let mut config = SerializerConfig::default();
    config.binary_encoder.numpress = rawbridge_msdata::numcodec::Numpress::Linear;
    let mut out = Vec::new();
    assert!(write_mzxml(&msd, &mut out, &config, &mut NoProgress).is_err());

    // the Writer trait refuses other formats
    let mut out = Vec::new();
    let wc = WriteConfig::default(); // mzML
    assert!(
        MzXMLWriter
            .write(&msd, &mut out, &wc, &mut NoProgress)
            .is_err()
    );
    assert_eq!(MzXMLWriter.format(), rawbridge_msdata::io::Format::MzXML);
}

#[test]
fn spectra_from_other_source_files_are_skipped() {
    let mut msd = msd_with(
        Some((
            MS_ISB_mzXML_format,
            MS_scan_number_only_nativeID_format,
            "a.mzXML",
        )),
        vec![],
    );
    let other = Arc::new(SourceFile::new("SF2", "b.mzXML", "file:///data"));
    let mut s1 = (*spectrum("scan=1", 0, 1, &[(1.0, 2.0)])).clone();
    s1.source_file_ptr = Some(other);
    let mut s2 = (*spectrum("scan=2", 1, 1, &[(1.0, 2.0)])).clone();
    s2.source_file_ptr = msd.run.default_source_file_ptr.clone();
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListSimple {
        spectra: vec![Arc::new(s1), Arc::new(s2)],
        dp: None,
    }));
    let text = write(&msd);
    assert!(!text.contains("<scan num=\"1\""));
    assert!(text.contains("<scan num=\"2\""));
}

// ---------------------------------------------------------------------------
// reader
// ---------------------------------------------------------------------------

const DOC: &str = r#"<?xml version="1.0" encoding="ISO-8859-1"?>
<mzXML xmlns="http://sashimi.sourceforge.net/schema_revision/mzXML_3.2">
  <msRun scanCount="4" startTime="PT1S" endTime="PT4S">
    <parentFile fileName="C:\data\run7.RAW" fileType="RAWData" fileSha1="abc"/>
    <msInstrument msInstrumentID="IC9">
      <msManufacturer category="msManufacturer" value="Acme"/>
      <msModel category="msModel" value="Widget 3000"/>
      <msIonisation category="msIonisation" value="electrospray ionization"/>
      <msMassAnalyzer category="msMassAnalyzer" value="FTMS"/>
      <msDetector category="msDetector" value="magic"/>
      <software type="acquisition" name="Xcalibur" version="2.0"/>
    </msInstrument>
    <dataProcessing centroided="1">
      <software type="conversion" name="ReAdW" version="4.0"/>
      <processingOperation name="x"/>
      <comment>hello</comment>
    </dataProcessing>
    <scan num="1" msLevel="1" peaksCount="2" polarity="-" retentionTime="PT1S" lowMz="100" highMz="200" basePeakMz="100" basePeakIntensity="5" totIonCurrent="12">
      <peaks precision="32" byteOrder="network" pairOrder="m/z-int">QsgAAEBAAABDSAAAQOAAAA==</peaks>
      <scan num="2" msLevel="2" peaksCount="0" retentionTime="PT2S">
        <precursorMz precursorIntensity="0" possibleCharges="2,3">150.5</precursorMz>
        <peaks precision="32" byteOrder="network" pairOrder="m/z-int"></peaks>
      </scan>
    </scan>
    <scan num="3" msLevel="2" peaksCount="0" retentionTime="PT3S" scanType="zoom" collisionEnergy="35">
      <precursorMz precursorScanNum="1" precursorIntensity="10" precursorCharge="2" activationMethod="ETD+SA" windowWideness="2.0">151.5</precursorMz>
      <peaks precision="32"></peaks>
      <nameValue name="k" value="v"/>
    </scan>
    <scan num="4" msLevel="2" peaksCount="0" retentionTime="PT4S" scanType="bogus">
      <precursorMz>152.5</precursorMz>
      <peaks precision="32"></peaks>
    </scan>
  </msRun>
</mzXML>
"#;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("msc-mzxml-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn reader_unindexed_document() {
    let path = scratch("run7.mzXML");
    std::fs::write(&path, DOC).unwrap();
    let head = rawbridge_msdata::io::read_head(path.to_str().unwrap(), 512).unwrap();
    assert_eq!(
        MzXMLReader.identify(path.to_str().unwrap(), &head),
        Some("mzXML")
    );
    assert_eq!(MzXMLReader.identify("x.mgf", b"BEGIN IONS"), None);
    assert_eq!(MzXMLReader.identify("x", b"<msRun>"), Some("mzXML"));
    let msd = MzXMLReader
        .read(path.to_str().unwrap(), &head, 0, &Default::default())
        .unwrap();
    assert!(
        MzXMLReader
            .read(path.to_str().unwrap(), &head, 1, &Default::default())
            .is_err()
    );

    // header
    assert_eq!(msd.id, "run7");
    assert_eq!(msd.run.id, "run7");
    let sfs = &msd.file_description.source_file_ptrs;
    assert_eq!(sfs.len(), 2);
    assert_eq!(
        (sfs[0].name.as_str(), sfs[0].location.as_str()),
        ("run7.RAW", "C:\\data")
    );
    assert!(sfs[0].has_cv_param(MS_Thermo_RAW_format));
    assert!(sfs[0].has_cv_param(MS_Thermo_nativeID_format));
    assert_eq!(sfs[0].cv_param(MS_SHA_1).value, "abc");
    assert!(sfs[1].has_cv_param(MS_ISB_mzXML_format));
    assert!(sfs[1].has_cv_param(MS_scan_number_only_nativeID_format));
    let fc = &msd.file_description.file_content;
    assert!(fc.has_cv_param(MS_MS1_spectrum) && fc.has_cv_param(MS_MSn_spectrum));
    assert!(fc.has_cv_param(MS_centroid_spectrum)); // global dataProcessing centroided="1"

    let ic = &msd.instrument_configuration_ptrs[0];
    assert_eq!(ic.id, "IC9");
    assert_eq!(ic.user_param("msManufacturer").value, "Acme");
    assert_eq!(ic.user_param("msModel").value, "Widget 3000");
    assert!(
        ic.component_list
            .source(0)
            .unwrap()
            .has_cv_param(MS_electrospray_ionization)
    );
    assert!(
        ic.component_list
            .analyzer(0)
            .unwrap()
            .has_cv_param(MS_FT_ICR)
    );
    assert_eq!(
        ic.component_list
            .detector(0)
            .unwrap()
            .user_param("msDetector")
            .value,
        "magic"
    );
    assert!(ic.software_ptr.as_ref().unwrap().has_cv_param(MS_Xcalibur));
    // ReAdW is a CV term; its processing method carries the type
    let dp_ids: Vec<_> = msd
        .data_processing_ptrs
        .iter()
        .map(|d| d.id.as_str())
        .collect();
    assert_eq!(dp_ids, ["dataProcessing", "ReAdW software processing"]);
    assert!(msd.data_processing_ptrs[0].processing_methods[0].has_cv_param(MS_peak_picking));

    // spectra: nested scans are listed, ids use the Thermo nativeID format
    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    assert_eq!(sl.size(), 4);
    assert_eq!(
        sl.spectrum_identity(1).unwrap().id,
        "controllerType=0 controllerNumber=1 scan=2"
    );
    assert_eq!(sl.find("scan=3"), 2); // secondary map of raw scan numbers
    assert_eq!(
        sl.data_processing_ptr().unwrap().id,
        "pwiz_Reader_conversion"
    );

    let s = sl.spectrum(0, true).unwrap();
    assert!(s.has_cv_param(MS_negative_scan));
    assert!(s.has_cv_param(MS_centroid_spectrum));
    assert_eq!(s.cv_param(MS_total_ion_current).value, "12");
    let w = &s.scan_list.scans[0].scan_windows[0];
    assert_eq!(
        w.cv_param(MS_scan_window_lower_limit)
            .value_as::<f64>()
            .unwrap(),
        100.0
    );
    assert_eq!(
        s.scan_list.scans[0]
            .instrument_configuration_ptr
            .as_ref()
            .unwrap()
            .id,
        "IC9"
    );
    let mut pairs = Vec::new();
    s.get_mz_intensity_pairs(&mut pairs).unwrap();
    assert_eq!(
        pairs,
        vec![
            MZIntensityPair::new(100.0, 3.0),
            MZIntensityPair::new(200.0, 7.0)
        ]
    );

    // the nested scan; no precursorScanNum: the preceding MS1 scan is the precursor
    let s = sl.spectrum(1, false).unwrap();
    let p = &s.precursors[0];
    assert_eq!(p.spectrum_id, "controllerType=0 controllerNumber=1 scan=1");
    assert!(p.activation.has_cv_param(MS_CID)); // assumed
    let si = &p.selected_ions[0];
    assert_eq!(si.cv_params[0].cvid, MS_selected_ion_m_z);
    assert_eq!(si.cv_params[0].value, "150.5");
    assert!(!si.has_cv_param(MS_peak_intensity)); // "0" is not an intensity
    // pwiz sets each possible charge with set(), so only the last survives
    assert_eq!(si.cv_param(MS_possible_charge_state).value, "3");

    let s = sl.spectrum(2, false).unwrap();
    assert!(s.scan_list.scans[0].has_cv_param(MS_zoom_scan));
    assert!(s.has_cv_param(MS_MSn_spectrum));
    let p = &s.precursors[0];
    assert_eq!(p.spectrum_id, "controllerType=0 controllerNumber=1 scan=1");
    assert_eq!(p.activation.cv_params[0].cvid, MS_CID);
    assert_eq!(p.activation.cv_params[1].cvid, MS_ETD);
    assert_eq!(p.activation.cv_param(MS_collision_energy).value, "35");
    assert_eq!(
        p.isolation_window
            .cv_param(MS_isolation_window_lower_offset)
            .value,
        "1.0"
    );
    assert_eq!(
        p.isolation_window
            .cv_param(MS_isolation_window_target_m_z)
            .value,
        "151.5"
    );
    assert_eq!(s.user_param("k").value, "v"); // no binary data: nameValue is read

    // invalid scanType: warned, treated as a full scan
    let s = sl.spectrum(3, true).unwrap();
    assert!(s.has_cv_param(MS_MSn_spectrum));

    // gzip input reads the same
    let gz = scratch("run7.mzXML.gz");
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut enc, DOC.as_bytes()).unwrap();
    std::fs::write(&gz, enc.finish().unwrap()).unwrap();
    let msd2 = read_mzxml(gz.to_str().unwrap(), 0).unwrap();
    assert_eq!(msd2.run.spectrum_list_ptr.unwrap().size(), 4);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn reader_errors_fail_closed() {
    let bad_rt = DOC.replace("retentionTime=\"PT3S\"", "retentionTime=\"3\"");
    let msd =
        read_mzxml_source(Arc::new(Source::from_bytes(bad_rt.into_bytes())), "x.mzXML").unwrap();
    let e = msd
        .run
        .spectrum_list_ptr
        .unwrap()
        .spectrum(2, false)
        .unwrap_err();
    assert!(
        e.to_string().contains("Invalid retention time in scan 3"),
        "{e}"
    );

    let bad_count = DOC.replace("peaksCount=\"2\"", "peaksCount=\"3\"");
    let msd = read_mzxml_source(
        Arc::new(Source::from_bytes(bad_count.into_bytes())),
        "x.mzXML",
    )
    .unwrap();
    assert!(
        msd.run
            .spectrum_list_ptr
            .unwrap()
            .spectrum(0, true)
            .is_err()
    );

    let bad_element = DOC.replace("<nameValue name", "<bogus name");
    let msd = read_mzxml_source(
        Arc::new(Source::from_bytes(bad_element.into_bytes())),
        "x.mzXML",
    )
    .unwrap();
    let e = msd
        .run
        .spectrum_list_ptr
        .unwrap()
        .spectrum(2, false)
        .unwrap_err();
    assert!(
        e.to_string()
            .contains("Unexpected element name \"bogus\" in scan 3"),
        "{e}"
    );

    let bad_header = DOC.replace("<msInstrument ", "<separation/>\n    <msInstrument ");
    let e = read_mzxml_source(
        Arc::new(Source::from_bytes(bad_header.into_bytes())),
        "x.mzXML",
    )
    .unwrap_err();
    assert!(
        e.to_string()
            .contains("Unexpected element name: separation"),
        "{e}"
    );

    let bad_type = DOC.replace("fileType=\"RAWData\"", "fileType=\"other\"");
    assert!(
        read_mzxml_source(
            Arc::new(Source::from_bytes(bad_type.into_bytes())),
            "x.mzXML"
        )
        .is_err()
    );
}

#[test]
fn read_index_and_fallbacks() {
    let mut tiny = MSData::new();
    initialize_tiny(&mut tiny);
    let text = write(&tiny);

    // indexed: identities come from <index>
    let msd = serializer_read(
        Arc::new(Source::from_bytes(text.clone().into_bytes())),
        true,
    )
    .unwrap();
    let sl = msd.run.spectrum_list_ptr.unwrap();
    assert_eq!(sl.size(), 4);
    let pos = sl.spectrum_identity(3).unwrap().source_file_position as usize;
    assert!(text[pos..].starts_with("<scan num=\"22\""));

    // a broken index offset falls back to scanning the document
    let io = text.find("<indexOffset>").unwrap() + 13;
    let end = io + text[io..].find('<').unwrap();
    let broken = format!("{}{}{}", &text[..io], "12", &text[end..]);
    let msd = serializer_read(Arc::new(Source::from_bytes(broken.into_bytes())), true).unwrap();
    assert_eq!(msd.run.spectrum_list_ptr.unwrap().size(), 4);

    // an index offset that does not point at a <scan> is an error
    let o = text.find("<offset id=\"20\">").unwrap() + 16;
    let oe = o + text[o..].find('<').unwrap();
    let wrong = format!("{}{}{}", &text[..o], "0", &text[oe..]);
    assert!(serializer_read(Arc::new(Source::from_bytes(wrong.into_bytes())), true).is_err());

    // round trip through the writer again gives the same scans
    let back = write(
        &serializer_read(
            Arc::new(Source::from_bytes(text.clone().into_bytes())),
            true,
        )
        .unwrap(),
    );
    let scans = |t: &str| t.matches("<scan num=").count();
    assert_eq!(scans(&back), scans(&text));
}
