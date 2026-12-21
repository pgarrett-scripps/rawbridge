//! Parity of the mzML writer against pwiz 3.0.26121 output.
//!
//! For every cached oracle mzML (`~/.cache/msconvert-rs/oracle/*/*/out/*.mzML`, written by
//! the pinned msconvert image), parse it back into an `MSData` with a minimal test-only
//! parser, write it with this crate's writer using the encoding the file declares, and
//! require the same document: byte-identical where the compressed payloads match, and
//! otherwise identical text after masking payload-dependent fields, equal decoded arrays and
//! a valid index of our own. This exercises the
//! writer on real pwiz output without depending on the S1-mzml-read reader.
//!
//! Files using MS-Numpress are skipped: numpress is lossy, so decoding and re-encoding does
//! not reproduce the bytes (the codec has its own tests). Set `MSC_ORACLE_DIR` to point at
//! another cache, and `MSC_ORACLE_MAX_BYTES` to change the size cap (default 3 MB). The test
//! passes vacuously when no oracle cache exists.

#![allow(clippy::field_reassign_with_default)]

#[path = "../../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge_formats::mzml::write::{SerializerConfig, write_mzml};
use rawbridge_msdata::io::NoProgress;
use rawbridge_msdata::model::cv::{CVID, CVID_Unknown, cv_term_info_by_id};
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::{
    DecodedArray, Format, TermClass, builtin_term_class, config_from_terms, decode,
};
use roxmltree::Node;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

type R<T> = std::result::Result<T, String>;

#[derive(Default)]
struct Refs {
    groups: HashMap<String, ParamGroupPtr>,
    source_files: HashMap<String, SourceFilePtr>,
    software: HashMap<String, SoftwarePtr>,
    ics: HashMap<String, InstrumentConfigurationPtr>,
    dps: HashMap<String, DataProcessingPtr>,
    samples: HashMap<String, SamplePtr>,
    codec: rawbridge_msdata::numcodec::Config,
    codec_set: bool,
}

/// pwiz `decode_xml_id`: `_xHHHH_` back to the byte it encodes.
fn decode_xml_id(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b.len() - i >= 7
            && &b[i..i + 2] == b"_x"
            && b[i + 6] == b'_'
            && b[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
        {
            let v =
                u32::from_str_radix(std::str::from_utf8(&b[i + 2..i + 6]).unwrap(), 16).unwrap();
            if v < 256 {
                out.push(v as u8);
                i += 7;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).expect("decoded id is UTF-8")
}

/// An xml:ID / IDREF attribute, decoded as pwiz's reader does.
fn xid(n: Node, name: &str) -> String {
    decode_xml_id(&attr(n, name))
}

fn get<T>(map: &HashMap<String, Arc<T>>, id: &str, what: &str) -> R<Arc<T>> {
    let id = &decode_xml_id(id);
    map.get(id)
        .cloned()
        .ok_or_else(|| format!("unresolved {what} ref {id}"))
}

fn cvid(acc: &str) -> R<CVID> {
    cv_term_info_by_id(acc)
        .map(|t| t.cvid)
        .map_err(|e| format!("{acc}: {e}"))
}

fn units(n: Node) -> R<CVID> {
    match n.attribute("unitAccession") {
        Some(a) => cvid(a),
        None => Ok(CVID_Unknown),
    }
}

fn kids<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| c.has_tag_name(name))
}

fn kid<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> Option<Node<'a, 'i>> {
    kids(n, name).next()
}

fn attr(n: Node, name: &str) -> String {
    n.attribute(name).unwrap_or("").to_string()
}

fn cv_param(c: Node) -> R<CVParam> {
    Ok(CVParam {
        cvid: cvid(c.attribute("accession").unwrap_or(""))?,
        value: attr(c, "value"),
        units: units(c)?,
    })
}

fn params(n: Node, refs: &Refs) -> R<ParamContainer> {
    let mut pc = ParamContainer::default();
    for c in n.children().filter(|c| c.is_element()) {
        match c.tag_name().name() {
            "referenceableParamGroupRef" => {
                pc.param_group_ptrs
                    .push(get(&refs.groups, &attr(c, "ref"), "paramGroup")?)
            }
            "cvParam" => pc.cv_params.push(cv_param(c)?),
            "userParam" => pc.user_params.push(UserParam::new(
                attr(c, "name"),
                attr(c, "value"),
                attr(c, "type"),
                units(c)?,
            )),
            _ => {}
        }
    }
    Ok(pc)
}

fn opt_ref<T>(n: Node, a: &str, map: &HashMap<String, Arc<T>>, what: &str) -> R<Option<Arc<T>>> {
    match n.attribute(a) {
        Some(id) => get(map, id, what).map(Some),
        None => Ok(None),
    }
}

fn precursor(n: Node, refs: &Refs) -> R<Precursor> {
    let mut p = Precursor {
        spectrum_id: attr(n, "spectrumRef"),
        external_spectrum_id: attr(n, "externalSpectrumID"),
        source_file_ptr: opt_ref(n, "sourceFileRef", &refs.source_files, "sourceFile")?,
        params: params(n, refs)?,
        ..Default::default()
    };
    if let Some(iw) = kid(n, "isolationWindow") {
        p.isolation_window.params = params(iw, refs)?;
    }
    if let Some(l) = kid(n, "selectedIonList") {
        for si in kids(l, "selectedIon") {
            let mut s = SelectedIon::default();
            s.params = params(si, refs)?;
            p.selected_ions.push(s);
        }
    }
    if let Some(a) = kid(n, "activation") {
        p.activation.params = params(a, refs)?;
    }
    Ok(p)
}

fn product(n: Node, refs: &Refs) -> R<Product> {
    let mut p = Product::default();
    if let Some(iw) = kid(n, "isolationWindow") {
        p.isolation_window.params = params(iw, refs)?;
    }
    Ok(p)
}

enum Arr {
    F(BinaryDataArray),
    I(IntegerDataArray),
}

fn binary_array(n: Node, refs: &mut Refs, default_len: usize) -> R<Arr> {
    let mut codec_terms = Vec::new();
    let mut pc = ParamContainer::default();
    for c in n.children().filter(|c| c.is_element()) {
        match c.tag_name().name() {
            "cvParam" => {
                let acc = c.attribute("accession").unwrap_or("");
                if builtin_term_class(acc) == TermClass::Other {
                    pc.cv_params.push(cv_param(c)?);
                } else {
                    codec_terms.push(acc.to_string());
                }
            }
            "userParam" => pc.user_params.push(UserParam::new(
                attr(c, "name"),
                attr(c, "value"),
                attr(c, "type"),
                units(c)?,
            )),
            "referenceableParamGroupRef" => {
                pc.param_group_ptrs
                    .push(get(&refs.groups, &attr(c, "ref"), "paramGroup")?)
            }
            _ => {}
        }
    }
    let terms = codec_terms.iter().map(String::as_str);
    let (cfg, _) = config_from_terms(terms.clone(), Format::MzML, builtin_term_class)
        .map_err(|e| e.to_string())?;
    if cfg.numpress != rawbridge_msdata::numcodec::Numpress::None {
        return Err("SKIP numpress".into());
    }
    // record the declared encoding as a per-array override
    let array_type = pc
        .cv_param_child(rawbridge_msdata::model::cv::MS_binary_data_array)
        .cvid;
    if !refs.codec_set {
        refs.codec.precision = cfg.precision;
        refs.codec.compression = cfg.compression;
        refs.codec_set = true;
    }
    if array_type != CVID_Unknown {
        let acc = rawbridge_msdata::model::cv::cv_term_info(array_type)
            .id
            .to_string();
        refs.codec
            .precision_overrides
            .insert(acc.clone(), cfg.precision);
        refs.codec
            .compression_overrides
            .insert(acc, cfg.compression);
    }
    let len = match n.attribute("arrayLength") {
        Some(l) => l.parse().map_err(|_| "arrayLength")?,
        None => default_len,
    };
    let text = kid(n, "binary").and_then(|b| b.text()).unwrap_or("");
    let decoded = decode(
        text.as_bytes(),
        terms,
        Format::MzML,
        builtin_term_class,
        Some(len),
    )
    .map_err(|e| e.to_string())?;
    let dp = opt_ref(n, "dataProcessingRef", &refs.dps, "dataProcessing")?;
    Ok(match decoded {
        DecodedArray::Float(data) => Arr::F(BinaryDataArray {
            data_processing_ptr: dp,
            data,
            params: pc,
        }),
        DecodedArray::Integer(data) => Arr::I(IntegerDataArray {
            data_processing_ptr: dp,
            data,
            params: pc,
        }),
    })
}

fn arrays(
    n: Node,
    refs: &mut Refs,
    len: usize,
) -> R<(Vec<BinaryDataArrayPtr>, Vec<IntegerDataArrayPtr>)> {
    let (mut f, mut i) = (Vec::new(), Vec::new());
    if let Some(l) = kid(n, "binaryDataArrayList") {
        for b in kids(l, "binaryDataArray") {
            match binary_array(b, refs, len)? {
                Arr::F(a) => f.push(Arc::new(a)),
                Arr::I(a) => i.push(Arc::new(a)),
            }
        }
    }
    Ok((f, i))
}

fn spectrum(n: Node, refs: &mut Refs) -> R<Spectrum> {
    let mut s = Spectrum::default();
    s.identity.index = attr(n, "index").parse().map_err(|_| "index")?;
    s.identity.id = attr(n, "id");
    s.identity.spot_id = attr(n, "spotID");
    s.default_array_length = attr(n, "defaultArrayLength").parse().map_err(|_| "dal")?;
    s.data_processing_ptr = opt_ref(n, "dataProcessingRef", &refs.dps, "dataProcessing")?;
    s.source_file_ptr = opt_ref(n, "sourceFileRef", &refs.source_files, "sourceFile")?;
    s.params = params(n, refs)?;
    if let Some(sl) = kid(n, "scanList") {
        s.scan_list.params = params(sl, refs)?;
        for sc in kids(sl, "scan") {
            let mut scan = Scan {
                spectrum_id: attr(sc, "spectrumRef"),
                external_spectrum_id: attr(sc, "externalSpectrumID"),
                source_file_ptr: opt_ref(sc, "sourceFileRef", &refs.source_files, "sourceFile")?,
                // pwiz writes the ref only when the scan's object is not the run default's
                // (it compares pointers), so an explicit ref is held as its own copy, even
                // when it names the default (SpectrumList_DiaUmpire spectra)
                instrument_configuration_ptr: opt_ref(
                    sc,
                    "instrumentConfigurationRef",
                    &refs.ics,
                    "instrumentConfiguration",
                )?
                .map(|ic| Arc::new((*ic).clone())),
                params: params(sc, refs)?,
                ..Default::default()
            };
            if let Some(wl) = kid(sc, "scanWindowList") {
                for w in kids(wl, "scanWindow") {
                    let mut sw = ScanWindow::default();
                    sw.params = params(w, refs)?;
                    scan.scan_windows.push(sw);
                }
            }
            s.scan_list.scans.push(scan);
        }
    }
    if let Some(pl) = kid(n, "precursorList") {
        for p in kids(pl, "precursor") {
            s.precursors.push(precursor(p, refs)?);
        }
    }
    if let Some(pl) = kid(n, "productList") {
        for p in kids(pl, "product") {
            s.products.push(product(p, refs)?);
        }
    }
    let (f, i) = arrays(n, refs, s.default_array_length)?;
    s.binary_data_array_ptrs = f;
    s.integer_data_array_ptrs = i;
    Ok(s)
}

fn chromatogram(n: Node, refs: &mut Refs) -> R<Chromatogram> {
    let mut c = Chromatogram::default();
    c.identity.index = attr(n, "index").parse().map_err(|_| "index")?;
    c.identity.id = attr(n, "id");
    c.default_array_length = attr(n, "defaultArrayLength").parse().map_err(|_| "dal")?;
    c.data_processing_ptr = opt_ref(n, "dataProcessingRef", &refs.dps, "dataProcessing")?;
    c.params = params(n, refs)?;
    if let Some(p) = kid(n, "precursor") {
        c.precursor = precursor(p, refs)?;
    }
    if let Some(p) = kid(n, "product") {
        c.product = product(p, refs)?;
    }
    let (f, i) = arrays(n, refs, c.default_array_length)?;
    c.binary_data_array_ptrs = f;
    c.integer_data_array_ptrs = i;
    Ok(c)
}

fn parse(text: &str) -> R<(MSData, SerializerConfig)> {
    let doc = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let indexed = root.has_tag_name("indexedmzML");
    let m = if indexed {
        kid(root, "mzML").ok_or("no mzML")?
    } else {
        root
    };
    let mut refs = Refs::default();
    let mut msd = MSData::new();
    msd.id = attr(m, "id");
    msd.accession = attr(m, "accession");
    msd.set_version(attr(m, "version"));
    if let Some(l) = kid(m, "cvList") {
        for c in kids(l, "cv") {
            msd.cvs.push(CV {
                id: xid(c, "id"),
                uri: attr(c, "URI"),
                full_name: attr(c, "fullName"),
                version: attr(c, "version"),
            });
        }
    }
    if let Some(l) = kid(m, "referenceableParamGroupList") {
        for g in kids(l, "referenceableParamGroup") {
            let mut pg = ParamGroup::new(xid(g, "id"));
            pg.params = params(g, &refs)?;
            let pg = Arc::new(pg);
            refs.groups.insert(pg.id.clone(), pg.clone());
            msd.param_group_ptrs.push(pg);
        }
    }
    let fd = kid(m, "fileDescription").ok_or("no fileDescription")?;
    if let Some(fc) = kid(fd, "fileContent") {
        msd.file_description.file_content.params = params(fc, &refs)?;
    }
    if let Some(l) = kid(fd, "sourceFileList") {
        for s in kids(l, "sourceFile") {
            let mut sf = SourceFile::new(xid(s, "id"), attr(s, "name"), attr(s, "location"));
            sf.params = params(s, &refs)?;
            let sf = Arc::new(sf);
            refs.source_files.insert(sf.id.clone(), sf.clone());
            msd.file_description.source_file_ptrs.push(sf);
        }
    }
    for c in kids(fd, "contact") {
        let mut contact = Contact::default();
        contact.params = params(c, &refs)?;
        msd.file_description.contacts.push(contact);
    }
    if let Some(l) = kid(m, "sampleList") {
        for s in kids(l, "sample") {
            let mut sa = Sample::new(xid(s, "id"), attr(s, "name"));
            sa.params = params(s, &refs)?;
            let sa = Arc::new(sa);
            refs.samples.insert(sa.id.clone(), sa.clone());
            msd.sample_ptrs.push(sa);
        }
    }
    if let Some(l) = kid(m, "softwareList") {
        for s in kids(l, "software") {
            let mut sw = Software::new(xid(s, "id"));
            sw.version = attr(s, "version");
            sw.params = params(s, &refs)?;
            let sw = Arc::new(sw);
            refs.software.insert(sw.id.clone(), sw.clone());
            msd.software_ptrs.push(sw);
        }
    }
    if let Some(l) = kid(m, "scanSettingsList") {
        for s in kids(l, "scanSettings") {
            let mut ss = ScanSettings::new(xid(s, "id"));
            if let Some(rl) = kid(s, "sourceFileRefList") {
                for r in kids(rl, "sourceFileRef") {
                    ss.source_file_ptrs.push(get(
                        &refs.source_files,
                        &attr(r, "ref"),
                        "sourceFile",
                    )?);
                }
            }
            if let Some(tl) = kid(s, "targetList") {
                for t in kids(tl, "target") {
                    let mut target = Target::default();
                    target.params = params(t, &refs)?;
                    ss.targets.push(target);
                }
            }
            msd.scan_settings_ptrs.push(Arc::new(ss));
        }
    }
    if let Some(l) = kid(m, "instrumentConfigurationList") {
        for i in kids(l, "instrumentConfiguration") {
            let mut ic = InstrumentConfiguration::new(xid(i, "id"));
            ic.params = params(i, &refs)?;
            if let Some(cl) = kid(i, "componentList") {
                for c in cl.children().filter(|c| c.is_element()) {
                    let t = match c.tag_name().name() {
                        "source" => ComponentType::Source,
                        "analyzer" => ComponentType::Analyzer,
                        "detector" => ComponentType::Detector,
                        other => return Err(format!("component {other}")),
                    };
                    let mut comp = Component::new(t, attr(c, "order").parse().unwrap_or(0));
                    comp.params = params(c, &refs)?;
                    ic.component_list.push(comp);
                }
            }
            ic.software_ptr = match kid(i, "softwareRef") {
                Some(r) => Some(get(&refs.software, &attr(r, "ref"), "software")?),
                None => None,
            };
            let ic = Arc::new(ic);
            refs.ics.insert(ic.id.clone(), ic.clone());
            msd.instrument_configuration_ptrs.push(ic);
        }
    }
    if let Some(l) = kid(m, "dataProcessingList") {
        for d in kids(l, "dataProcessing") {
            let mut dp = DataProcessing::new(xid(d, "id"));
            for p in kids(d, "processingMethod") {
                let mut pm = ProcessingMethod {
                    order: attr(p, "order").parse().unwrap_or(0),
                    software_ptr: opt_ref(p, "softwareRef", &refs.software, "software")?,
                    ..Default::default()
                };
                pm.params = params(p, &refs)?;
                dp.processing_methods.push(pm);
            }
            let dp = Arc::new(dp);
            refs.dps.insert(dp.id.clone(), dp.clone());
            msd.data_processing_ptrs.push(dp);
        }
    }
    let run = kid(m, "run").ok_or("no run")?;
    msd.run.id = xid(run, "id");
    msd.run.default_instrument_configuration_ptr = opt_ref(
        run,
        "defaultInstrumentConfigurationRef",
        &refs.ics,
        "instrumentConfiguration",
    )?;
    msd.run.sample_ptr = opt_ref(run, "sampleRef", &refs.samples, "sample")?;
    msd.run.start_time_stamp = attr(run, "startTimeStamp");
    msd.run.default_source_file_ptr = opt_ref(
        run,
        "defaultSourceFileRef",
        &refs.source_files,
        "sourceFile",
    )?;
    msd.run.params = params(run, &refs)?;
    if let Some(sl) = kid(run, "spectrumList") {
        let mut list = SourceSpectrumList {
            spectra: Vec::new(),
            identities: Vec::new(),
            dp: opt_ref(sl, "defaultDataProcessingRef", &refs.dps, "dataProcessing")?,
        };
        for s in kids(sl, "spectrum") {
            list.spectra.push(Arc::new(spectrum(s, &mut refs)?));
        }
        // Like a pwiz reader, the list's identities come from the source index, which can
        // differ from the spectrum element (the Bruker TSF reader's identities carry no
        // spotID while its spectra do); the writer's index uses the identities.
        let index: Vec<SpectrumIdentity> = if indexed {
            root.descendants()
                .filter(|n| n.has_tag_name("index") && n.attribute("name") == Some("spectrum"))
                .flat_map(|n| kids(n, "offset"))
                .enumerate()
                .map(|(i, o)| SpectrumIdentity {
                    index: i,
                    id: attr(o, "idRef"),
                    spot_id: attr(o, "spotID"),
                    ..Default::default()
                })
                .collect()
        } else {
            Vec::new()
        };
        list.identities = if index.len() == list.spectra.len() {
            index
        } else {
            list.spectra.iter().map(|s| s.identity.clone()).collect()
        };
        msd.run.spectrum_list_ptr = Some(Arc::new(list));
    }
    if let Some(cl) = kid(run, "chromatogramList") {
        let mut list = ChromatogramListSimple {
            chromatograms: Vec::new(),
            dp: opt_ref(cl, "defaultDataProcessingRef", &refs.dps, "dataProcessing")?,
        };
        for c in kids(cl, "chromatogram") {
            list.chromatograms
                .push(Arc::new(chromatogram(c, &mut refs)?));
        }
        msd.run.chromatogram_list_ptr = Some(Arc::new(list));
    }
    Ok((
        msd,
        SerializerConfig {
            binary_encoder: refs.codec,
            indexed,
            continue_on_error: false,
            threads: 1,
        },
    ))
}

/// In-memory spectrum list whose identities are given separately, as a file reader's are.
struct SourceSpectrumList {
    spectra: Vec<SpectrumPtr>,
    identities: Vec<SpectrumIdentity>,
    dp: Option<DataProcessingPtr>,
}

impl SpectrumList for SourceSpectrumList {
    fn size(&self) -> usize {
        self.spectra.len()
    }
    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        Ok(&self.identities[index])
    }
    fn spectrum(&self, index: usize, _: bool) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        Ok(self.spectra[index].clone())
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }
}

fn oracle_files() -> Vec<PathBuf> {
    let dir = std::env::var("MSC_ORACLE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join(".cache/msconvert-rs/oracle")
        });
    let max: u64 = std::env::var("MSC_ORACLE_MAX_BYTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3_000_000);
    let mut out = Vec::new();
    let Ok(inputs) = std::fs::read_dir(&dir) else {
        return out;
    };
    for input in inputs.flatten() {
        let Ok(cells) = std::fs::read_dir(input.path()) else {
            continue;
        };
        for cell in cells.flatten() {
            // skip cells where the oracle itself failed (partial output)
            let meta = std::fs::read_to_string(cell.path().join("meta.json")).unwrap_or_default();
            if !meta.contains("\"exit_code\": 0") {
                continue;
            }
            let Ok(files) = std::fs::read_dir(cell.path().join("out")) else {
                continue;
            };
            for f in files.flatten() {
                let p = f.path();
                if p.extension().is_some_and(|e| e == "mzML")
                    && f.metadata().is_ok_and(|m| m.len() <= max)
                {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    out
}

fn first_difference(a: &str, b: &str) -> String {
    for (i, (la, lb)) in a.lines().zip(b.lines()).enumerate() {
        if la != lb {
            return format!("line {}:\n  oracle: {la}\n  ours:   {lb}", i + 1);
        }
    }
    format!("length {} vs {}", a.len(), b.len())
}

/// Replace what depends on compressed bytes (binary payloads, encodedLength, offsets,
/// indexListOffset, fileChecksum) so the rest can be compared exactly.
fn mask(text: &str) -> String {
    fn mask_between(s: &str, open: &str, close: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(i) = rest.find(open) {
            let after = &rest[i + open.len()..];
            let j = after.find(close).unwrap_or(after.len());
            out.push_str(&rest[..i + open.len()]);
            out.push('#');
            rest = &after[j..];
        }
        out.push_str(rest);
        out
    }
    let mut t = mask_between(text, "<binary>", "</binary>");
    t = mask_between(&t, "encodedLength=\"", "\"");
    t = t
        .split_inclusive('\n')
        .map(|l| {
            if l.contains("<offset ") {
                mask_between(l, "\">", "</offset>")
            } else {
                l.to_string()
            }
        })
        .collect();
    t = mask_between(&t, "<indexListOffset>", "<");
    mask_between(&t, "<fileChecksum>", "<")
}

/// All array values, in document order.
fn all_arrays(msd: &MSData) -> (Vec<Vec<f64>>, Vec<Vec<i64>>) {
    let (mut f, mut i) = (Vec::new(), Vec::new());
    if let Some(sl) = &msd.run.spectrum_list_ptr {
        for k in 0..sl.size() {
            let s = sl.spectrum(k, true).unwrap();
            f.extend(s.binary_data_array_ptrs.iter().map(|a| a.data.clone()));
            i.extend(s.integer_data_array_ptrs.iter().map(|a| a.data.clone()));
        }
    }
    if let Some(cl) = &msd.run.chromatogram_list_ptr {
        for k in 0..cl.size() {
            let c = cl.chromatogram(k, true).unwrap();
            f.extend(c.binary_data_array_ptrs.iter().map(|a| a.data.clone()));
            i.extend(c.integer_data_array_ptrs.iter().map(|a| a.data.clone()));
        }
    }
    (f, i)
}

/// Our own index must be valid: offsets at the named elements, indexListOffset at
/// `<indexList`, fileChecksum = SHA-1 through `<fileChecksum>`.
fn verify_index(text: &str) -> R<()> {
    use sha1::{Digest, Sha1};
    let Some(ci) = text.find("<fileChecksum>") else {
        return Ok(()); // not indexed
    };
    let end = ci + "<fileChecksum>".len();
    let want: String = Sha1::digest(&text.as_bytes()[..end])
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if text[end..end + 40] != want {
        return Err("fileChecksum mismatch".into());
    }
    let ilo = text.find("<indexListOffset>").ok_or("no indexListOffset")? + 17;
    let pos: usize = text[ilo..ilo + text[ilo..].find('<').unwrap()]
        .parse()
        .unwrap();
    if !text[pos..].starts_with("<indexList ") {
        return Err("indexListOffset wrong".into());
    }
    for line in text[pos..].lines().filter(|l| l.contains("<offset idRef=")) {
        let v = &line[line.find("\">").unwrap() + 2..line.find("</offset>").unwrap()];
        let off: usize = v.parse().unwrap();
        if !(text[off..].starts_with("<spectrum ") || text[off..].starts_with("<chromatogram ")) {
            return Err(format!("offset {off} wrong"));
        }
    }
    Ok(())
}

enum Outcome {
    Identical,
    Canonical,
    Skipped,
}

fn check(path: &Path) -> R<Outcome> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let (msd, config) = match parse(&text) {
        Ok(x) => x,
        Err(e) if e.starts_with("SKIP") => return Ok(Outcome::Skipped),
        Err(e) => return Err(format!("parse: {e}")),
    };
    let mut out = Vec::new();
    write_mzml(&msd, &mut out, &config, &mut NoProgress).map_err(|e| e.to_string())?;
    let ours = String::from_utf8(out).map_err(|e| e.to_string())?;
    if ours == text {
        return Ok(Outcome::Identical);
    }
    verify_index(&ours)?;
    let (a, b) = (mask(&text), mask(&ours));
    if a != b {
        return Err(first_difference(&a, &b));
    }
    let (msd2, _) = parse(&ours).map_err(|e| format!("reparse: {e}"))?;
    if all_arrays(&msd) != all_arrays(&msd2) {
        return Err("decoded arrays differ".into());
    }
    Ok(Outcome::Canonical)
}

#[test]
fn oracle_mzml_rewrite_parity() {
    let files = oracle_files();
    if files.is_empty() {
        require_fixtures::skip(
            "no mzML oracle output under MSC_ORACLE_DIR or ~/.cache/msconvert-rs/oracle",
        );
        return;
    }
    let (mut identical, mut canonical, mut skipped) = (0, 0, 0);
    let mut failures = Vec::new();
    for f in &files {
        match check(f) {
            Ok(Outcome::Identical) => identical += 1,
            Ok(Outcome::Canonical) => canonical += 1,
            Ok(Outcome::Skipped) => skipped += 1,
            Err(e) => failures.push(format!("{}: {e}", f.display())),
        }
    }
    eprintln!(
        "oracle rewrite of {} files: {identical} byte-identical, {canonical} identical except \
         compressed payloads (arrays equal, own index valid), {skipped} skipped (numpress), {} failed",
        files.len(),
        failures.len()
    );
    for f in failures.iter().take(15) {
        eprintln!("{f}");
    }
    assert!(
        failures.is_empty(),
        "{} oracle files differ",
        failures.len()
    );
}

#[test]
fn mask_touches_only_payload_fields() {
    let doc = "<indexedmzML a=\"b\">\n  <mzML id=\"x\">\n    <binaryDataArray encodedLength=\"12\">\n      <binary>AAAA</binary>\n  <offset idRef=\"s\">123</offset>\n  <indexListOffset>9</indexListOffset>\n  <fileChecksum>ab</fileChecksum>\n";
    assert_eq!(
        mask(doc),
        "<indexedmzML a=\"b\">\n  <mzML id=\"x\">\n    <binaryDataArray encodedLength=\"#\">\n      <binary>#</binary>\n  <offset idRef=\"s\">#</offset>\n  <indexListOffset>#</indexListOffset>\n  <fileChecksum>#</fileChecksum>\n"
    );
}

#[test]
fn xml_id_decode_round_trip() {
    for s in ["20perc.d\\a", "a b", "é", "plain_id"] {
        let enc = rawbridge_formats::mzml::write::xml::encode_xml_id(s).unwrap();
        assert_eq!(decode_xml_id(&enc), s);
    }
}
