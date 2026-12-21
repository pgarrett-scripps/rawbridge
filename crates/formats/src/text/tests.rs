// Tests for the port of ProteoWizard pwiz/data/msdata/TextWriter.hpp at ed8dc8a (Apache-2.0).
// pwiz has no TextWriterTest.cpp; MSDataFileTest.cpp only writes tiny as Format_Text in
// demo(). These tests pin the formatting rules read off TextWriter.hpp and values seen in
// oracle `--text` outputs.

use super::*;
use rawbridge_msdata::io::NoProgress;
use std::sync::Arc;

fn render(f: impl FnOnce(&mut TextWriter<'_, '_>)) -> String {
    let mut buf: Vec<u8> = Vec::new();
    {
        let mut sink = Sink::new(&mut buf);
        let mut w = TextWriter::new(&mut sink, 0, -1);
        f(&mut w);
        w.finish().unwrap();
    }
    String::from_utf8(buf).unwrap()
}

fn tiny() -> MSData {
    let mut msd = MSData::default();
    rawbridge_msdata::model::examples::initialize_tiny(&mut msd);
    msd
}

#[test]
fn double_formatting_matches_ostream_precision_12() {
    // f32 values widened to f64, as an mzML 32-bit array decodes; strings from the
    // BSA-FT-ETD oracle output.
    let cases: &[(f32, &str)] = &[
        (118.805_29, "118.805290222"),
        (1_054.317_1, "1054.31713867"),
        (254.424_04, "254.424041748"),
        (94.503_975, "94.5039749146"),
        (1_008_970.3, "1008970.3125"),
        (146.977_57, "146.97756958"),
        (16.061_954, "16.0619544983"),
    ];
    for (v, want) in cases {
        assert_eq!(format_double_12(*v as f64), *want, "{v}");
    }
    // Exact float ties round away from zero, as the oracle shows (BSA-FT-ETD.txt:
    // 26488.1445313, 128439.914063); glibc and Rust would print ...312 / ...062.
    assert_eq!(format_double_12(26_488.144_531_25), "26488.1445313");
    assert_eq!(format_double_12(-26_488.144_531_25), "-26488.1445313");
    assert_eq!(format_double_12(128_439.914_062_5), "128439.914063");
    assert_eq!(format_double_12(722.516_601_562_5), "722.516601563");
    assert_eq!(format_double_12(0.0), "0");
    assert_eq!(format_double_12(-0.0), "-0");
    assert_eq!(format_double_12(2.0), "2");
    assert_eq!(format_double_12(1e20), "1e+20");
    assert_eq!(format_double_12(1.5e-5), "1.5e-05");
    assert_eq!(format_double_12(123_456_789_012.0), "123456789012");
    assert_eq!(format_double_12(1_234_567_890_123.0), "1.23456789012e+12");
    assert_eq!(format_double_12(f64::INFINITY), "inf");
    assert_eq!(format_double_12(f64::NEG_INFINITY), "-inf");
    assert_eq!(
        format_double_12(f64::from_bits(0x7FF8_0000_0000_0000)),
        "nan"
    );
    assert_eq!(
        format_double_12(f64::from_bits(0xFFF8_0000_0000_0000)),
        "-nan(ind)"
    );
    assert_eq!(
        format_double_12(f64::from_bits(0x7FF0_0000_0000_0001)),
        "nan(snan)"
    );
}

#[test]
fn params_lines() {
    let mut pc = ParamContainer::default();
    pc.set(MS_ms_level, "2", CVID_Unknown);
    pc.set(MS_scan_start_time, "16.061954736267", UO_minute);
    pc.set(MS_MSn_spectrum, "", CVID_Unknown);
    pc.user_params.push(UserParam {
        name: "u".into(),
        value: "v".into(),
        type_: "xsd:float".into(),
        units: UO_second,
    });
    pc.user_params.push(UserParam {
        name: "bare".into(),
        ..Default::default()
    });
    let got = render(|w| {
        w.child().params(&pc);
    });
    assert_eq!(
        got,
        "  cvParam: ms level, 2\n\
         \x20 cvParam: scan start time, 16.061954736267, minute\n\
         \x20 cvParam: MSn spectrum\n\
         \x20 userParam: u, v, xsd:float, second\n\
         \x20 userParam: bare\n"
    );
}

#[test]
fn binary_data_array_rules() {
    let mut a = BinaryDataArray {
        data: vec![1.0, 2.5, 3.0, 4.0],
        ..Default::default()
    };
    a.params.set(MS_m_z_array, "", MS_m_z);
    // Unlimited (msconvert's -1): every value, each followed by a space, no ellipsis.
    let got = render(|w| {
        w.binary_data_array(&a);
    });
    assert_eq!(
        got,
        "binaryDataArray:\n  cvParam: m/z array, m/z\n  binary: [4] 1 2.5 3 4 \n"
    );

    // pwiz's default arrayExampleCount of 3 truncates with "...".
    let mut buf: Vec<u8> = Vec::new();
    {
        let mut sink = Sink::new(&mut buf);
        let mut w = TextWriter::new(&mut sink, 0, 3);
        w.binary_data_array(&a);
        w.finish().unwrap();
    }
    assert_eq!(
        String::from_utf8(buf).unwrap(),
        "binaryDataArray:\n  cvParam: m/z array, m/z\n  binary: [4] 1 2.5 3 ...\n"
    );

    // An empty array (no params, data or data processing) writes nothing.
    assert_eq!(
        render(|w| {
            w.binary_data_array(&BinaryDataArray::default());
        }),
        ""
    );

    // Params but no data: header and params, no binary line.
    let mut b = BinaryDataArray::default();
    b.params.set(MS_intensity_array, "", CVID_Unknown);
    assert_eq!(
        render(|w| {
            w.binary_data_array(&b);
        }),
        "binaryDataArray:\n  cvParam: intensity array\n"
    );

    let mut i = IntegerDataArray {
        data: vec![-3, 0, 9_007_199_254_740_993],
        ..Default::default()
    };
    i.params.set(
        MS_non_standard_data_array,
        "ms level",
        UO_dimensionless_unit,
    );
    assert_eq!(
        render(|w| {
            w.integer_data_array(&i);
        }),
        "binaryDataArray:\n  cvParam: non-standard data array, ms level, dimensionless unit\n  binary: [3] -3 0 9007199254740993 \n"
    );
}

#[test]
fn component_of_unknown_type_has_no_header() {
    let mut ic = InstrumentConfiguration {
        id: "IC".into(),
        ..Default::default()
    };
    let mut c = Component {
        order: 4,
        ..Default::default()
    };
    c.params.set(MS_inductive_detector, "", CVID_Unknown);
    ic.component_list.push(c);
    assert_eq!(
        render(|w| {
            w.instrument_configuration(&ic);
        }),
        "instrumentConfiguration:\n  id: IC\n  componentList:\n      order: 4\n      cvParam: inductive detector\n"
    );
}

#[test]
fn scan_list_params_and_label_share_depth() {
    let mut s = Spectrum::default();
    s.identity.index = 7;
    s.identity.id = "scan=8".into();
    s.scan_list.params.set(MS_no_combination, "", CVID_Unknown);
    let mut scan = Scan::default();
    scan.scan_windows.push(ScanWindow::default());
    s.scan_list.scans.push(scan);
    s.precursors.push(Precursor::default());
    assert_eq!(
        render(|w| {
            w.spectrum(&s);
        }),
        "spectrum:\n\
         \x20 index: 7\n\
         \x20 id: scan=8\n\
         \x20 defaultArrayLength: 0\n\
         \x20 cvParam: no combination\n\
         \x20 scanList:\n\
         \x20   scan:\n\
         \x20     scanWindowList: \n\
         \x20       scanWindow:\n\
         \x20 precursorList: \n\
         \x20   precursor:\n\
         \x20     spectrumRef: \n"
    );
}

#[test]
fn metadata_only_lists() {
    let msd = tiny();
    let got = render(|w| {
        w.run(&msd.run, true).unwrap();
    });
    assert!(got.contains("\n  spectrumList (5 spectra)\n"), "{got}");
    assert!(
        got.contains("\n  chromatogramList (2 chromatograms)\n"),
        "{got}"
    );
    assert!(!got.contains("spectrum:\n"));
}

/// The full `--text` dump of pwiz's tiny example (`MSDataFileTest.cpp` demo() writes the
/// same document with `Format_Text`). Golden checked line by line against TextWriter.hpp.
#[test]
fn tiny_golden() {
    let msd = tiny();
    let mut out: Vec<u8> = Vec::new();
    let config = WriteConfig {
        format: Format::Text,
        ..Default::default()
    };
    TextSerializer
        .write(&msd, &mut out, &config, &mut NoProgress)
        .unwrap();
    let got = String::from_utf8(out).unwrap();
    if std::env::var_os("MSC_TEXT_BLESS").is_some() {
        std::fs::write(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/text/data/tiny.txt"),
            &got,
        )
        .unwrap();
        return;
    }
    let want = include_str!("../../tests/text/data/tiny.txt");
    if got != want {
        for (i, (g, w)) in got.lines().zip(want.lines()).enumerate() {
            assert_eq!(g, w, "first difference at line {}", i + 1);
        }
        assert_eq!(got.lines().count(), want.lines().count());
        assert_eq!(got, want);
    }
}

#[test]
fn writer_contract() {
    assert_eq!(TextSerializer.format(), Format::Text);
    let msd = tiny();
    let mut out: Vec<u8> = Vec::new();
    let config = WriteConfig::default(); // mzML
    let err = TextSerializer
        .write(&msd, &mut out, &config, &mut NoProgress)
        .unwrap_err();
    assert!(matches!(err, rawbridge_msdata::io::Error::Unsupported(_)));
}

struct FailingWriter;
impl Write for FailingWriter {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("disk full"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn io_errors_propagate() {
    let msd = tiny();
    let err = write_msdata(&msd, &mut FailingWriter).unwrap_err();
    assert!(matches!(err, rawbridge_msdata::io::Error::Io(_)), "{err}");
}

#[test]
fn shared_pointers_are_written_in_full() {
    // A scan's instrumentConfiguration and a spectrum's sourceFile are expanded, not
    // referenced (pwiz dereferences the shared_ptr).
    let mut sf = SourceFile::new("sf1", "a.raw", "file:///x");
    sf.set_cv(MS_Thermo_RAW_format);
    let mut s = Spectrum {
        source_file_ptr: Some(Arc::new(sf)),
        ..Default::default()
    };
    s.identity.index = 0;
    s.identity.id = "x".into();
    let got = render(|w| {
        w.spectrum(&s);
    });
    assert_eq!(
        got,
        "spectrum:\n  index: 0\n  id: x\n  sourceFile:\n    id: sf1\n    name: a.raw\n    location: file:///x\n    cvParam: Thermo RAW format\n  defaultArrayLength: 0\n"
    );
}
