//! Reads every reference mzML of the pwiz vendor-reader corpus at ed8dc8a and
//! checks it against an independent XML parse (quick-xml): spectrum and
//! chromatogram counts, order, native ids, spot ids, default array lengths,
//! direct cvParam/userParam counts, array counts and lengths, and array values
//! for arrays an independent decoder can read (32/64-bit floats and integers,
//! uncompressed or zlib, no numpress or prediction).
//!
//! Corpus locations (missing ones are skipped; the test fails if none exist unless
//! `MSC_MZML_CORPUS_OPTIONAL` is set). A gzip copy of the first file is checked too:
//! - `~/.cache/msconvert-rs/pwiz/pwiz/data/vendor_readers/*/Reader_*_Test.data/**/*.mzML`
//! - `~/.cache/msconvert-rs/fixtures/**/*.mzML` (tarballs extracted by the parity agent
//!   and to `fixtures/pwiz-corpus/`)
//!
//! Override with `MSC_MZML_CORPUS=dir1:dir2`. Data is never committed.

#[path = "../../../../tests/support/require_fixtures.rs"]
mod require_fixtures;
use base64::Engine;
use quick_xml::events::{BytesStart, Event};
use rawbridge_formats::mzml::read::ReaderMzML;
use rawbridge_msdata::io::Reader;
use rawbridge_msdata::model::*;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
struct XArray {
    accessions: Vec<String>,
    array_length: Option<usize>,
    text: Vec<u8>,
}

#[derive(Debug, Default)]
struct XItem {
    id: String,
    index: usize,
    spot_id: String,
    dal: usize,
    cv_params: usize,
    user_params: usize,
    arrays: Vec<XArray>,
}

#[derive(Debug, Default)]
struct XDoc {
    version_1_0: bool,
    spectra: Vec<XItem>,
    chromatograms: Vec<XItem>,
    source_files: usize,
    software: usize,
    instrument_configurations: usize,
    data_processing: usize,
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.try_get_attribute(name).ok().flatten().map(|a| {
        let raw = String::from_utf8(a.value.into_owned()).expect("utf-8 attribute");
        raw.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
    })
}

/// Independent parse of the whole document.
fn parse_independently(path: &Path) -> XDoc {
    let f = std::fs::File::open(path).expect("open");
    let inner: Box<dyn Read> = if path.to_string_lossy().ends_with(".gz") {
        Box::new(flate2::read::MultiGzDecoder::new(f))
    } else {
        Box::new(f)
    };
    let mut r = quick_xml::Reader::from_reader(std::io::BufReader::new(inner));
    let mut doc = XDoc::default();
    let mut stack: Vec<String> = Vec::new();
    let mut buf = Vec::new();
    let mut current: Option<(bool, XItem)> = None; // (is_spectrum, item)
    let mut in_binary = false;
    loop {
        let ev = r.read_event_into(&mut buf).expect("well-formed XML");
        let (e, empty) = match &ev {
            Event::Start(e) => (Some(e.clone()), false),
            Event::Empty(e) => (Some(e.clone()), true),
            Event::End(_) => {
                let name = stack.pop().unwrap();
                if name == "binary" {
                    in_binary = false;
                }
                if name == "spectrum" || name == "chromatogram" {
                    let (is_s, item) = current.take().unwrap();
                    if is_s {
                        doc.spectra.push(item);
                    } else {
                        doc.chromatograms.push(item);
                    }
                }
                buf.clear();
                continue;
            }
            Event::Text(t) => {
                if in_binary {
                    let item = &mut current.as_mut().unwrap().1;
                    item.arrays
                        .last_mut()
                        .unwrap()
                        .text
                        .extend(t.iter().copied().filter(|b| !b.is_ascii_whitespace()));
                }
                buf.clear();
                continue;
            }
            Event::Eof => break,
            _ => {
                buf.clear();
                continue;
            }
        };
        let e = e.unwrap();
        let name = String::from_utf8(e.name().as_ref().to_vec()).unwrap();
        let parent = stack.last().cloned().unwrap_or_default();
        match name.as_str() {
            "mzML" => {
                doc.version_1_0 = attr(&e, "version").is_some_and(|v| v.starts_with("1.0"))
                    || attr(&e, "xsi:schemaLocation").is_some_and(|v| v.contains("mzML1.0"));
            }
            "sourceFile" if parent == "sourceFileList" => doc.source_files += 1,
            "software" => doc.software += 1,
            "instrumentConfiguration" if parent == "instrumentConfigurationList" => {
                doc.instrument_configurations += 1
            }
            "dataProcessing" if parent == "dataProcessingList" => doc.data_processing += 1,
            "spectrum" | "chromatogram" if parent.ends_with("List") => {
                let item = XItem {
                    id: attr(&e, "id").unwrap_or_default(),
                    index: attr(&e, "index").unwrap().parse().unwrap(),
                    spot_id: attr(&e, "spotID").unwrap_or_default(),
                    dal: attr(&e, "defaultArrayLength").unwrap().parse().unwrap(),
                    ..Default::default()
                };
                current = Some((name == "spectrum", item));
            }
            "cvParam" | "userParam" => {
                if let Some((is_s, item)) = current.as_mut() {
                    let owner = if *is_s { "spectrum" } else { "chromatogram" };
                    if parent == owner {
                        if name == "cvParam" {
                            item.cv_params += 1;
                        } else {
                            item.user_params += 1;
                        }
                    } else if parent == "binaryDataArray" && name == "cvParam" {
                        item.arrays
                            .last_mut()
                            .unwrap()
                            .accessions
                            .push(attr(&e, "accession").unwrap());
                    }
                }
            }
            "binaryDataArray" => {
                if let Some((_, item)) = current.as_mut() {
                    item.arrays.push(XArray {
                        array_length: attr(&e, "arrayLength").map(|v| v.parse().unwrap()),
                        ..Default::default()
                    });
                }
            }
            "binary" => in_binary = !empty,
            _ => {}
        }
        if !empty {
            stack.push(name);
        }
        buf.clear();
    }
    doc
}

#[derive(PartialEq)]
enum Plain {
    F32,
    F64,
    I32,
    I64,
}

/// Independent decode for plain arrays; `None` when the encoding needs numpress etc.
fn decode_plain(a: &XArray) -> Option<(Plain, Vec<f64>)> {
    let mut kind = None;
    let mut zlib = false;
    for acc in &a.accessions {
        match acc.as_str() {
            "MS:1000521" => kind = kind.or(Some(Plain::F32)),
            "MS:1000523" => kind = kind.or(Some(Plain::F64)),
            "MS:1000519" => kind = kind.or(Some(Plain::I32)),
            "MS:1000522" => kind = kind.or(Some(Plain::I64)),
            "MS:1000574" => zlib = true,
            "MS:1000576" => {}
            a if a.starts_with("MS:10023")
                || a.starts_with("MS:10027")
                || a.starts_with("MS:10030")
                || a.starts_with("MS:10037") =>
            {
                return None;
            }
            _ => {}
        }
    }
    let kind = kind?;
    let mut bytes = base64::engine::general_purpose::STANDARD
        .decode(&a.text)
        .expect("base64");
    if zlib {
        // pwiz's zlib streams may lack the final checksum bytes when written by old
        // versions; keep whatever inflates
        let mut out = Vec::new();
        let mut d = flate2::read::ZlibDecoder::new(&bytes[..]);
        let mut chunk = [0u8; 8192];
        loop {
            match d.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(e) => {
                    eprintln!(
                        "note: independent zlib decode: {e} (text {} bytes, head {:?})",
                        a.text.len(),
                        String::from_utf8_lossy(&a.text[..a.text.len().min(40)])
                    );
                    break;
                }
            }
        }
        bytes = out;
    }
    let values = match kind {
        Plain::F32 => bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c) as f64)
            .collect(),
        Plain::F64 => bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|&c| f64::from_le_bytes(c))
            .collect(),
        Plain::I32 => bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| i32::from_le_bytes(c) as f64)
            .collect(),
        Plain::I64 => bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|&c| i64::from_le_bytes(c) as f64)
            .collect(),
    };
    Some((kind, values))
}

fn corpus_roots() -> Vec<PathBuf> {
    if let Some(v) = std::env::var_os("MSC_MZML_CORPUS") {
        return std::env::split_paths(&v).collect();
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let cache = home.join(".cache/msconvert-rs");
    vec![
        cache.join("pwiz/pwiz/data/vendor_readers"),
        cache.join("fixtures"),
    ]
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>, in_test_data: bool) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let in_data = in_test_data || name.ends_with("_Test.data") || name == "pwiz-corpus";
        if p.is_dir() {
            collect(&p, out, in_data);
        } else if in_data && (name.ends_with(".mzML") || name.ends_with(".mzML.gz")) {
            out.push(p);
        }
    }
}

/// Which items to check in detail: all for small files, else a spread.
fn sample(n: usize) -> Vec<usize> {
    if n <= 300 {
        return (0..n).collect();
    }
    let mut v: Vec<usize> = (0..100).chain(n - 10..n).collect();
    v.extend((100..n - 10).step_by(37));
    v
}

fn check_arrays(
    what: &str,
    x: &XItem,
    bdas: &[BinaryDataArrayPtr],
    idas: &[IntegerDataArrayPtr],
) -> std::result::Result<usize, String> {
    if bdas.len() + idas.len() != x.arrays.len() {
        return Err(format!(
            "{what}: {} arrays, independent parse has {}",
            bdas.len() + idas.len(),
            x.arrays.len()
        ));
    }
    let (mut fi, mut ii) = (0, 0);
    let mut values_checked = 0;
    for xa in &x.arrays {
        let expected_len = xa.array_length.unwrap_or(x.dal);
        let is_int = xa
            .accessions
            .iter()
            .any(|a| a == "MS:1000519" || a == "MS:1000522")
            && !xa.accessions.iter().any(|a| {
                a.starts_with("MS:10023") || a.starts_with("MS:10027") || a.starts_with("MS:100378")
            });
        let got: Vec<f64> = if is_int {
            ii += 1;
            idas[ii - 1].data.iter().map(|&v| v as f64).collect()
        } else {
            fi += 1;
            bdas[fi - 1].data.clone()
        };
        let empty_binary = xa.text.is_empty();
        if !(empty_binary && got.is_empty()) && got.len() != expected_len {
            return Err(format!(
                "{what}: array length {} != expected {expected_len}",
                got.len()
            ));
        }
        if let Some((_, want)) = decode_plain(xa) {
            let same = want.len() == got.len()
                && want
                    .iter()
                    .zip(&got)
                    .all(|(a, b)| a == b || (a.is_nan() && b.is_nan()));
            if !same {
                let first = want.iter().zip(&got).position(|(a, b)| a != b);
                return Err(format!(
                    "{what}: array values differ from independent decode (len {} vs {}, first difference at {first:?}: {:?} vs {:?})",
                    want.len(),
                    got.len(),
                    first.map(|i| want[i]),
                    first.map(|i| got[i]),
                ));
            }
            values_checked += 1;
        }
    }
    Ok(values_checked)
}

fn check_file(path: &Path) -> std::result::Result<String, String> {
    let p = path.to_str().unwrap();
    let head = rawbridge_msdata::io::read_head(p, 512).map_err(|e| e.to_string())?;
    let reader = ReaderMzML;
    if reader.identify(p, &head) != Some("mzML") {
        return Err("not identified as mzML".into());
    }
    let msd = reader
        .read(p, &head, 0, &rawbridge_msdata::io::ReaderConfig::default())
        .map_err(|e| format!("open: {e}"))?;
    let x = parse_independently(path);

    if msd.file_description.source_file_ptrs.len() != x.source_files + 1 {
        return Err(format!(
            "source files {} != {} + 1",
            msd.file_description.source_file_ptrs.len(),
            x.source_files
        ));
    }
    if msd.instrument_configuration_ptrs.len() != x.instrument_configurations {
        return Err("instrument configuration count".into());
    }
    if msd.data_processing_ptrs.len() != x.data_processing {
        return Err("data processing count".into());
    }
    if msd.software_ptrs.len() < x.software {
        return Err("software count".into());
    }

    let sl = msd.run.spectrum_list_ptr.clone().unwrap();
    if sl.size() != x.spectra.len() {
        return Err(format!(
            "spectrum count {} != {}",
            sl.size(),
            x.spectra.len()
        ));
    }
    let mut values = 0;
    for i in 0..sl.size() {
        let id = sl.spectrum_identity(i).map_err(|e| e.to_string())?;
        let xs = &x.spectra[i];
        if !x.version_1_0 && (id.id != xs.id || id.spot_id != xs.spot_id || id.index != i) {
            return Err(format!("spectrum {i}: identity {:?} vs {}", id, xs.id));
        }
    }
    for i in sample(sl.size()) {
        let xs = &x.spectra[i];
        let s = sl
            .spectrum(i, true)
            .map_err(|e| format!("spectrum {i} ({}): {}", xs.id, e.what()))?;
        let what = format!("spectrum {i} ({})", xs.id);
        if s.identity.index != xs.index || s.default_array_length != xs.dal {
            return Err(format!("{what}: index/defaultArrayLength"));
        }
        if !x.version_1_0
            && (s.params.cv_params.len() != xs.cv_params
                || s.params.user_params.len() != xs.user_params)
        {
            return Err(format!("{what}: param counts"));
        }
        values += check_arrays(
            &what,
            xs,
            &s.binary_data_array_ptrs,
            &s.integer_data_array_ptrs,
        )?;
        // metadata-only read agrees
        let m = sl.spectrum(i, false).map_err(|e| e.to_string())?;
        if m.params != s.params || m.binary_data_array_ptrs.len() != s.binary_data_array_ptrs.len()
        {
            return Err(format!("{what}: metadata-only read differs"));
        }
        msd.debug_assert_references_consistent(&s);
    }

    let cl = msd.run.chromatogram_list_ptr.clone().unwrap();
    if cl.size() != x.chromatograms.len() {
        return Err(format!(
            "chromatogram count {} != {}",
            cl.size(),
            x.chromatograms.len()
        ));
    }
    for i in sample(cl.size()) {
        let xc = &x.chromatograms[i];
        let c = cl
            .chromatogram(i, true)
            .map_err(|e| format!("chromatogram {i} ({}): {}", xc.id, e.what()))?;
        let what = format!("chromatogram {i} ({})", xc.id);
        if c.identity.id != xc.id || c.default_array_length != xc.dal {
            return Err(format!("{what}: identity"));
        }
        if c.params.cv_params.len() != xc.cv_params || c.params.user_params.len() != xc.user_params
        {
            return Err(format!("{what}: param counts"));
        }
        values += check_arrays(
            &what,
            xc,
            &c.binary_data_array_ptrs,
            &c.integer_data_array_ptrs,
        )?;
    }
    Ok(format!(
        "{} spectra, {} chromatograms, {values} arrays value-checked",
        x.spectra.len(),
        x.chromatograms.len()
    ))
}

#[test]
fn read_pwiz_corpus() {
    let mut files = Vec::new();
    for root in corpus_roots() {
        collect(&root, &mut files, false);
    }
    if files.is_empty() {
        assert!(
            std::env::var_os("MSC_MZML_CORPUS_OPTIONAL").is_some(),
            "no corpus found under {:?}; extract it (see the module docs) or set MSC_MZML_CORPUS_OPTIONAL=1",
            corpus_roots()
        );
        require_fixtures::skip(format!(
            "no mzML corpus under {:?} (MSC_MZML_CORPUS_OPTIONAL is set)",
            corpus_roots()
        ));
        return;
    }
    // a gzip copy of the first corpus file, checked against the plain parse
    let gz_dir = std::env::temp_dir().join(format!("msc-mzml-corpus-gz-{}", std::process::id()));
    std::fs::create_dir_all(&gz_dir).unwrap();
    let first = files
        .iter()
        .find(|f| !f.to_string_lossy().ends_with(".gz"))
        .unwrap();
    let gz = gz_dir.join(format!(
        "{}.gz",
        first.file_name().unwrap().to_string_lossy()
    ));
    {
        let mut e = flate2::write::GzEncoder::new(
            std::fs::File::create(&gz).unwrap(),
            flate2::Compression::fast(),
        );
        std::io::copy(&mut std::fs::File::open(first).unwrap(), &mut e).unwrap();
        e.finish().unwrap();
    }
    files.push(gz.clone());
    let mut failures = Vec::new();
    for f in &files {
        match check_file(f) {
            Ok(summary) => eprintln!("ok   {}: {summary}", f.display()),
            Err(e) => {
                eprintln!("FAIL {}: {e}", f.display());
                failures.push(format!("{}: {e}", f.display()));
            }
        }
    }
    eprintln!(
        "corpus: {} files read, {} failed",
        files.len() - failures.len(),
        failures.len()
    );
    std::fs::remove_dir_all(&gz_dir).ok();
    assert!(failures.is_empty(), "{failures:#?}");
}
