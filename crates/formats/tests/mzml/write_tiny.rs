// Ported from ProteoWizard pwiz/data/msdata/IOTest.cpp and Serializer_mzML_Test.cpp
// (write-side cases) at ed8dc8a (Apache-2.0). See NOTICE.

use rawbridge_formats::mzml::write::io::{
    ListWriteOptions, write_chromatogram_list, write_spectrum_list,
};
use rawbridge_formats::mzml::write::xml::{XmlWriter, XmlWriterConfig, encode_xml_id};
use rawbridge_formats::mzml::write::{
    MzMLWriter, PWIZ_VERSION, SerializerConfig, get_software_pwiz, strip_software_version,
    write_mzml, write_mzml_with_log,
};
use rawbridge_msdata::io::{NoProgress, Progress, WriteConfig, Writer};
use rawbridge_msdata::model::cv::*;
use rawbridge_msdata::model::examples::initialize_tiny;
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::{Compression, Numpress, Precision, accession};
use sha1::{Digest, Sha1};
use std::sync::Arc;

fn tiny() -> MSData {
    let mut msd = MSData::new();
    initialize_tiny(&mut msd);
    msd
}

fn write(msd: &MSData, config: &SerializerConfig) -> String {
    let mut out = Vec::new();
    write_mzml(msd, &mut out, config, &mut NoProgress).unwrap();
    String::from_utf8(out).unwrap()
}

/// Check the index: offsets point at the right elements, indexListOffset at `<indexList`,
/// and fileChecksum is the SHA-1 of every byte through `<fileChecksum>`.
fn check_index(text: &str) {
    let doc = roxmltree::Document::parse(text).expect("well-formed XML");
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "indexedmzML");
    let bytes = text.as_bytes();
    let mut n_offsets = 0;
    for index in root.descendants().filter(|n| n.has_tag_name("index")) {
        let elem = match index.attribute("name").unwrap() {
            "spectrum" => "<spectrum ",
            "chromatogram" => "<chromatogram ",
            other => panic!("index {other}"),
        };
        for off in index.children().filter(|n| n.has_tag_name("offset")) {
            let pos: usize = off.text().unwrap().parse().unwrap();
            assert!(text[pos..].starts_with(elem), "offset {pos}");
            let id = off.attribute("idRef").unwrap();
            let tag_end = pos + text[pos..].find('>').unwrap();
            let tag_text = format!("{}/>", text[pos..tag_end].trim_end_matches('/'));
            let start_tag = roxmltree::Document::parse(&tag_text).unwrap();
            assert_eq!(start_tag.root_element().attribute("id"), Some(id));
            n_offsets += 1;
        }
    }
    let ilo = root
        .children()
        .find(|n| n.has_tag_name("indexListOffset"))
        .unwrap();
    let pos: usize = ilo.text().unwrap().parse().unwrap();
    assert!(text[pos..].starts_with("<indexList "));
    let checksum = root
        .children()
        .find(|n| n.has_tag_name("fileChecksum"))
        .unwrap()
        .text()
        .unwrap();
    let end = text.find("<fileChecksum>").unwrap() + "<fileChecksum>".len();
    let expected: String = Sha1::digest(&bytes[..end])
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(checksum, expected);
    assert!(n_offsets > 0);
}

#[test]
fn tiny_indexed_structure() {
    let msd = tiny();
    let text = write(&msd, &SerializerConfig::default());
    assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<indexedmzML xmlns=\"http://psi.hupo.org/ms/mzml\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"http://psi.hupo.org/ms/mzml http://psidev.info/files/ms/mzML/xsd/mzML1.1.2_idx.xsd\">\n  <mzML xmlns="));
    assert!(text.ends_with("</fileChecksum>\n</indexedmzML>\n"));
    check_index(&text);
    // pwiz layout details
    assert!(text.contains("\n      <cv id=\"MS\" fullName="));
    assert!(text.contains("<spectrum index=\"0\" id=\"scan=19\" defaultArrayLength=\"15\">"));
    assert!(text.contains(
        "<cvParam cvRef=\"MS\" accession=\"MS:1000523\" name=\"64-bit float\" value=\"\"/>"
    ));
    assert!(text.contains(
        "<cvParam cvRef=\"MS\" accession=\"MS:1000576\" name=\"no compression\" value=\"\"/>"
    ));
    let doc = roxmltree::Document::parse(&text).unwrap();
    let sl = doc
        .descendants()
        .find(|n| n.has_tag_name("spectrumList"))
        .unwrap();
    let n = sl.children().filter(|c| c.has_tag_name("spectrum")).count();
    assert_eq!(sl.attribute("count").unwrap(), n.to_string());
    // every binary is base64 of the declared length
    for b in doc
        .descendants()
        .filter(|n| n.has_tag_name("binaryDataArray"))
    {
        let el: usize = b.attribute("encodedLength").unwrap().parse().unwrap();
        let bin = b.children().find(|c| c.has_tag_name("binary")).unwrap();
        assert_eq!(bin.text().unwrap_or("").len(), el);
    }
    // binary is inline
    assert!(!text.contains("<binary>\n"));
}

#[test]
fn tiny_non_indexed() {
    let msd = tiny();
    let config = SerializerConfig {
        indexed: false,
        ..Default::default()
    };
    let text = write(&msd, &config);
    assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<mzML xmlns="));
    assert!(text.ends_with("</mzML>\n"));
    assert!(!text.contains("indexList"));
    roxmltree::Document::parse(&text).unwrap();
}

#[test]
fn writer_trait_matches_serializer() {
    let msd = tiny();
    let mut out = Vec::new();
    MzMLWriter
        .write(&msd, &mut out, &WriteConfig::default(), &mut NoProgress)
        .unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        write(&msd, &SerializerConfig::default())
    );
    let cfg = WriteConfig {
        format: rawbridge_msdata::io::Format::MzXML,
        ..WriteConfig::default()
    };
    assert!(
        MzMLWriter
            .write(&msd, &mut Vec::new(), &cfg, &mut NoProgress)
            .is_err()
    );
}

fn terms_of(text: &str) -> Vec<Vec<String>> {
    let doc = roxmltree::Document::parse(text).unwrap();
    doc.descendants()
        .filter(|n| n.has_tag_name("binaryDataArray"))
        .map(|b| {
            b.children()
                .filter(|c| c.has_tag_name("cvParam"))
                .map(|c| c.attribute("accession").unwrap().to_string())
                .collect()
        })
        .collect()
}

#[test]
fn encoding_configs() {
    // Serializer_mzML_Test testWriteRead configs: precision, zlib, numpress, overrides.
    let msd = tiny();
    let mut config = SerializerConfig::default();
    config.binary_encoder.precision = Precision::Bits32;
    config.binary_encoder.compression = Compression::Zlib;
    let t = terms_of(&write(&msd, &config));
    assert_eq!(t[0][..2], ["MS:1000521", "MS:1000574"]);
    check_index(&write(&msd, &config));

    config.binary_encoder.numpress = Numpress::Linear;
    let t = terms_of(&write(&msd, &config));
    // numpress: no precision term first; compression term folded; 32-bit float added
    assert_eq!(t[0][..2], ["MS:1000521", "MS:1002746"]);

    config.binary_encoder.numpress = Numpress::None;
    config.binary_encoder.compression = Compression::None;
    config
        .binary_encoder
        .numpress_overrides
        .insert(accession::INTENSITY_ARRAY.into(), Numpress::Slof);
    config
        .binary_encoder
        .precision_overrides
        .insert(accession::M_Z_ARRAY.into(), Precision::Bits64);
    let text = write(&msd, &config);
    let t = terms_of(&text);
    let mz = t
        .iter()
        .find(|v| v.contains(&"MS:1000514".to_string()))
        .unwrap();
    assert_eq!(mz[..2], ["MS:1000523", "MS:1000576"]);
    let inten = t
        .iter()
        .find(|v| v.contains(&"MS:1000515".to_string()))
        .unwrap();
    assert_eq!(inten[..2], ["MS:1000521", "MS:1002314"]);
}

#[test]
fn big_endian_is_forced_little() {
    let msd = tiny();
    let mut config = SerializerConfig::default();
    config.binary_encoder.byte_order = rawbridge_msdata::numcodec::ByteOrder::BigEndian;
    // pwiz forces little-endian for mzML
    check_index(&write(&msd, &config));
}

fn spectrum(id: &str, index: usize, len: usize, user: &str) -> SpectrumPtr {
    let mut s = Spectrum::default();
    s.identity.id = id.into();
    s.identity.index = index;
    s.default_array_length = len;
    if !user.is_empty() {
        s.user_params.push(UserParam::named(user));
    }
    Arc::new(s)
}

#[test]
fn spectrum_list_with_positions() {
    // IOTest testSpectrumListWithPositions
    let list = SpectrumListSimple {
        spectra: vec![
            spectrum("goober", 0, 666, "description1"),
            spectrum("raisinet", 1, 667, "description2"),
        ],
        dp: None,
    };
    let mut out = Vec::new();
    let mut w = XmlWriter::new(&mut out, XmlWriterConfig::default());
    let mut positions = Vec::new();
    let dummy = MSData::new();
    let mut opts = ListWriteOptions {
        progress: &mut NoProgress,
        continue_on_error: false,
        log: &mut |_| {},
        threads: 1,
    };
    write_spectrum_list(
        &mut w,
        &list,
        &dummy,
        &rawbridge_msdata::numcodec::Config::default(),
        Some(&mut positions),
        &mut opts,
    )
    .unwrap();
    assert_eq!(positions, [27, 179]);
}

#[test]
fn chromatogram_list_with_positions() {
    // IOTest testChromatogramListWithPositions
    let mk = |id: &str, index, len| {
        let mut c = Chromatogram::default();
        c.identity.id = id.into();
        c.identity.index = index;
        c.default_array_length = len;
        Arc::new(c)
    };
    let list = ChromatogramListSimple {
        chromatograms: vec![mk("goober", 0, 666), mk("raisinet", 1, 667)],
        dp: None,
    };
    let mut out = Vec::new();
    let mut w = XmlWriter::new(&mut out, XmlWriterConfig::default());
    let mut positions = Vec::new();
    let mut opts = ListWriteOptions {
        progress: &mut NoProgress,
        continue_on_error: false,
        log: &mut |_| {},
        threads: 1,
    };
    write_chromatogram_list(
        &mut w,
        &list,
        &rawbridge_msdata::numcodec::Config::default(),
        Some(&mut positions),
        &mut opts,
    )
    .unwrap();
    assert_eq!(positions, [31, 113]);
}

struct Recorder {
    indices: Vec<usize>,
    cancel_at: Option<usize>,
}
impl Progress for Recorder {
    fn update(&mut self, index: usize, count: usize, message: &str) -> bool {
        if message != "writing spectra" {
            return self.cancel_at.is_none();
        }
        assert_eq!(count, 11);
        if Some(index) == self.cancel_at {
            return false;
        }
        self.indices.push(index);
        true
    }
}

#[test]
fn spectrum_list_write_progress() {
    // IOTest testSpectrumListWriteProgress. pwiz's registry period filtering belongs to the
    // driver; the writer reports every index, and a cancel stops the loop.
    let list = SpectrumListSimple {
        spectra: (0..11)
            .map(|i| spectrum(&format!("goober_{i}"), i, 666, ""))
            .collect(),
        dp: None,
    };
    let dummy = MSData::new();
    for (cancel_at, expected) in [
        (None, (0..11).collect::<Vec<_>>()),
        (Some(5), (0..5).collect()),
    ] {
        let mut rec = Recorder {
            indices: Vec::new(),
            cancel_at,
        };
        let mut out = Vec::new();
        let mut w = XmlWriter::new(&mut out, XmlWriterConfig::default());
        let mut opts = ListWriteOptions {
            progress: &mut rec,
            continue_on_error: false,
            log: &mut |_| {},
            threads: 1,
        };
        write_spectrum_list(
            &mut w,
            &list,
            &dummy,
            &rawbridge_msdata::numcodec::Config::default(),
            None,
            &mut opts,
        )
        .unwrap();
        assert_eq!(rec.indices, expected);
    }
}

/// Serializer_mzML_Test SpectrumListError: spectrum 1 throws.
struct SpectrumListError(SpectrumListPtr);
impl SpectrumList for SpectrumListError {
    fn size(&self) -> usize {
        self.0.size()
    }
    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.0.spectrum_identity(index)
    }
    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        if index == 1 {
            return Err(rawbridge_msdata::model::Error::Runtime(
                "the index you are asking for is not available, please try again later".into(),
            ));
        }
        self.0.spectrum(index, get_binary_data)
    }
}

/// The tiny example's spectra over and over, read in batches, one of them failing if asked.
struct Repeated {
    spectra: Vec<SpectrumPtr>,
    batch: usize,
    fails: Option<usize>,
}
impl SpectrumList for Repeated {
    fn size(&self) -> usize {
        self.spectra.len()
    }
    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        Ok(&self.spectra[index].identity)
    }
    fn spectrum(&self, index: usize, _: bool) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        if self.fails == Some(index) {
            return Err(rawbridge_msdata::model::Error::Runtime("damaged".into()));
        }
        Ok(self.spectra[index].clone())
    }
    fn read_ahead_batch(&self) -> usize {
        self.batch
    }
}

#[test]
fn worker_threads_and_batches_write_the_same_bytes() {
    let mut msd = tiny();
    let tiny = msd.run.spectrum_list_ptr.take().unwrap();
    let spectra: Vec<SpectrumPtr> = (0..203)
        .map(|i| {
            let mut s = (*tiny.spectrum(i % tiny.size(), true).unwrap()).clone();
            s.identity.index = i;
            s.identity.id = format!("scan={i}");
            Arc::new(s)
        })
        .collect();
    let mut write = |threads, batch, fails, continue_on_error| {
        msd.run.spectrum_list_ptr = Some(Arc::new(Repeated {
            spectra: spectra.clone(),
            batch,
            fails,
        }));
        let mut config = SerializerConfig {
            threads,
            continue_on_error,
            ..Default::default()
        };
        config.binary_encoder.compression = Compression::Zlib;
        let (mut out, mut log) = (Vec::new(), Vec::new());
        let result = write_mzml_with_log(&msd, &mut out, &config, &mut NoProgress, &mut |m| {
            log.push(m.to_string())
        });
        (
            String::from_utf8(out).unwrap(),
            log,
            result.map_err(|e| e.to_string()),
        )
    };
    for (fails, continue_on_error) in [(None, false), (Some(77), false), (Some(77), true)] {
        let expected = write(1, 1, fails, continue_on_error);
        assert_eq!(expected.2.is_err(), fails.is_some() && !continue_on_error);
        if expected.2.is_ok() {
            check_index(&expected.0);
        }
        for (threads, batch) in [(4, 1), (4, 16), (3, 500)] {
            let got = write(threads, batch, fails, continue_on_error);
            assert!(got == expected, "{threads} threads, {batch} at once");
        }
    }
}

#[test]
fn write_skip_error() {
    let mut msd = tiny();
    let inner = msd.run.spectrum_list_ptr.take().unwrap();
    let n = inner.size();
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListError(inner)));

    let config = SerializerConfig {
        continue_on_error: true,
        ..Default::default()
    };
    let mut logged = Vec::new();
    let mut out = Vec::new();
    write_mzml_with_log(&msd, &mut out, &config, &mut NoProgress, &mut |m| {
        logged.push(m.to_string())
    })
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(
        logged,
        [
            "Skipping spectrum 1 \"scan=20\": the index you are asking for is not available, please try again later"
        ]
    );
    check_index(&text);
    let doc = roxmltree::Document::parse(&text).unwrap();
    let sl = doc
        .descendants()
        .find(|n| n.has_tag_name("spectrumList"))
        .unwrap();
    // count stays the pre-skip count; indexes are renumbered
    assert_eq!(sl.attribute("count").unwrap(), n.to_string());
    let idx: Vec<&str> = sl
        .children()
        .filter(|c| c.has_tag_name("spectrum"))
        .map(|c| c.attribute("index").unwrap())
        .collect();
    assert_eq!(idx.len(), n - 1);
    assert_eq!(idx, (0..n - 1).map(|i| i.to_string()).collect::<Vec<_>>());
    let offsets = doc
        .descendants()
        .filter(|n| n.has_tag_name("index") && n.attribute("name") == Some("spectrum"))
        .flat_map(|n| n.children().filter(|c| c.has_tag_name("offset")))
        .count();
    assert_eq!(offsets, n - 1);

    let mut out = Vec::new();
    let err = write_mzml(
        &msd,
        &mut out,
        &SerializerConfig::default(),
        &mut NoProgress,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("the index you are asking for is not available"),
        "{err}"
    );
}

#[test]
fn xml_id_encoding() {
    assert_eq!(
        encode_xml_id("20perc.d\\a").unwrap(),
        "_x0032_0perc.d_x005c_a"
    );
    assert_eq!(encode_xml_id("a b").unwrap(), "a_x0020_b");
    assert_eq!(encode_xml_id("abc_1.2-3").unwrap(), "abc_1.2-3");
    assert_eq!(encode_xml_id("é").unwrap(), "_x00c3__x00a9_");
    assert!(encode_xml_id("").is_err());
}

#[test]
fn escaping() {
    let mut msd = tiny();
    msd.id = "a&b<c>\"d'".into();
    let text = write(&msd, &SerializerConfig::default());
    assert!(text.contains("id=\"a&amp;b&lt;c&gt;&quot;d&apos;\""));
    let doc = roxmltree::Document::parse(&text).unwrap();
    let mzml = doc.descendants().find(|n| n.has_tag_name("mzML")).unwrap();
    assert_eq!(mzml.attribute("id"), Some("a&b<c>\"d'"));
}

#[test]
fn empty_run_id_fails_closed() {
    let mut msd = tiny();
    msd.run.id.clear();
    let mut out = Vec::new();
    let err = write_mzml(
        &msd,
        &mut out,
        &SerializerConfig::default(),
        &mut NoProgress,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("cannot be empty"));
}

#[test]
fn synthetic_instrument_configuration() {
    let mut msd = tiny();
    msd.instrument_configuration_ptrs.clear();
    msd.run.default_instrument_configuration_ptr = None;
    let text = write(&msd, &SerializerConfig::default());
    assert!(text.contains("<instrumentConfigurationList count=\"1\">\n      <instrumentConfiguration id=\"IC\">\n        <cvParam cvRef=\"MS\" accession=\"MS:1000031\" name=\"instrument model\" value=\"\"/>\n      </instrumentConfiguration>"));
    assert!(text.contains("defaultInstrumentConfigurationRef=\"IC\""));
}

#[test]
fn software_helpers() {
    let mut msd = tiny();
    let n = msd.software_ptrs.len();
    let sw = get_software_pwiz(&mut msd.software_ptrs, PWIZ_VERSION);
    assert_eq!(sw.id, "pwiz_3.0.26121");
    assert!(sw.has_cv_param(MS_pwiz));
    assert_eq!(msd.software_ptrs.len(), n + 1);
    let again = get_software_pwiz(&mut msd.software_ptrs, PWIZ_VERSION);
    assert!(Arc::ptr_eq(&sw, &again));
    strip_software_version(&mut msd);
    assert!(msd.software_ptrs.iter().all(|s| s.version.is_empty()));
    let text = write(&msd, &SerializerConfig::default());
    assert!(text.contains("<software id=\"pwiz_3.0.26121\" version=\"\">"));
}
