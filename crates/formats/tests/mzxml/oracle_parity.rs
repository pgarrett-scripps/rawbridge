//! Parity of the mzXML writer against pwiz 3.0.26121 (`msconvert --mzXML`) output.
//!
//! For every cached oracle cell written with `--mzXML` from an mzML input
//! (`~/.cache/msconvert-rs/oracle/<input sha>/<cell>/`), the input mzML is parsed into an
//! `MSData` with a minimal test-only parser (copied from `crates/formats/tests/mzml/write_oracle.rs`,
//! since the mzML reader is not merged yet), given the metadata pwiz's `Reader_mzML` adds
//! (`fillInCommonMetadata`), and written with this crate's writer using msconvert's defaults
//! (64-bit, zlib). The result must be byte-identical to the oracle, or identical after
//! masking only what depends on the compressed bytes (peaks text, compressedLen, offsets,
//! indexOffset, sha1) with equal decoded peaks and a valid index and sha1 of our own.
//!
//! A second test reads each oracle mzXML with this crate's reader, writes it back, and
//! compares scan by scan, masking only what pwiz's reader itself drops or adds (listed in
//! `reader_round_trip`).
//!
//! Set `MSC_ORACLE_DIR` to point at another cache and `MSC_ORACLE_MAX_BYTES` to change the
//! input size cap (default 40 MB). The tests pass vacuously when no oracle cache exists.

#![allow(clippy::field_reassign_with_default)]

#[path = "../../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge_formats::mzxml::{MzXMLWriter, Source};
use rawbridge_msdata::io::{NoProgress, WriteConfig, Writer};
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
                instrument_configuration_ptr: opt_ref(
                    sc,
                    "instrumentConfigurationRef",
                    &refs.ics,
                    "instrumentConfiguration",
                )?,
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

fn parse(text: &str) -> R<MSData> {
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
    let _ = (&refs.codec, refs.codec_set);
    Ok(msd)
}

/// In-memory spectrum list whose identities are given separately, as a file reader's are.
#[derive(Clone)]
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

// ---------------------------------------------------------------------------
// oracle cells
// ---------------------------------------------------------------------------

struct Cell {
    input: PathBuf,
    output: PathBuf,
}

fn oracle_dir() -> PathBuf {
    std::env::var("MSC_ORACLE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default())
                .join(".cache/msconvert-rs/oracle")
        })
}

/// Oracle cells converted with exactly `--mzXML`, whose mzML input is still on disk.
fn mzxml_cells() -> Vec<Cell> {
    let max: u64 = std::env::var("MSC_ORACLE_MAX_BYTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40_000_000);
    let mut out = Vec::new();
    let Ok(inputs) = std::fs::read_dir(oracle_dir()) else {
        return out;
    };
    for input in inputs.flatten() {
        let Ok(cells) = std::fs::read_dir(input.path()) else {
            continue;
        };
        for cell in cells.flatten() {
            let Ok(meta) = std::fs::read_to_string(cell.path().join("meta.json")) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<serde_json::Value>(&meta) else {
                continue;
            };
            if meta["exit_code"] != 0 || meta["args"] != serde_json::json!(["--mzXML"]) {
                continue;
            }
            let Some(input_name) = meta["input_name"].as_str() else {
                continue;
            };
            let docker: Vec<&str> = meta["docker_argv"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            let Some(mount) = docker.iter().find_map(|a| a.strip_suffix(":/in:ro")) else {
                continue;
            };
            let input = Path::new(mount).join(input_name);
            let Ok(files) = std::fs::read_dir(cell.path().join("out")) else {
                continue;
            };
            for f in files.flatten() {
                let p = f.path();
                if p.extension().is_some_and(|e| e == "mzXML")
                    && input
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("mzML"))
                    && std::fs::metadata(&input).is_ok_and(|m| m.len() <= max)
                {
                    out.push(Cell {
                        input: input.clone(),
                        output: p,
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| a.output.cmp(&b.output));
    out
}

/// What pwiz's `Reader_mzML` adds to the parsed document (`fillInCommonMetadata`): an
/// input source file, the ProteoWizard software and the `pwiz_Reader_conversion` data
/// processing as the lists' default.
fn as_reader_mzml(mut msd: MSData, input: &Path) -> MSData {
    let dp = rawbridge_formats::mzxml::fill_in_common_metadata(&input.to_string_lossy(), &mut msd);
    // pwiz's mzML reader always has a spectrum list (empty without <spectrumList>)
    let sl = msd.run.spectrum_list_ptr.take().unwrap_or_else(|| {
        Arc::new(SourceSpectrumList {
            spectra: Vec::new(),
            identities: Vec::new(),
            dp: None,
        })
    });
    {
        let mut l = sl
            .downcast_ref::<SourceSpectrumList>()
            .expect("parsed list")
            .clone();
        l.dp = Some(dp.clone());
        // pwiz's mzML reader resolves references, e.g. scans without an
        // instrumentConfigurationRef get the run's default
        let referents = msd.referents();
        for s in &mut l.spectra {
            Arc::make_mut(s).resolve(&referents).expect("resolve");
        }
        msd.run.spectrum_list_ptr = Some(Arc::new(l));
    }
    if let Some(cl) = msd.run.chromatogram_list_ptr.take() {
        let mut l = cl
            .downcast_ref::<ChromatogramListSimple>()
            .expect("parsed list")
            .clone();
        l.dp = Some(dp);
        msd.run.chromatogram_list_ptr = Some(Arc::new(l));
    }
    msd
}

/// msconvert's default write config for `--mzXML`: 64-bit, zlib, indexed.
fn msconvert_mzxml_config() -> WriteConfig {
    let mut c = WriteConfig {
        format: rawbridge_msdata::io::Format::MzXML,
        ..WriteConfig::default()
    };
    c.binary_encoder = rawbridge_msdata::numcodec::Config::msconvert_defaults();
    c.binary_encoder.compression = rawbridge_msdata::numcodec::Compression::Zlib;
    c
}

fn write(msd: &MSData) -> R<String> {
    let mut out = Vec::new();
    MzXMLWriter
        .write(msd, &mut out, &msconvert_mzxml_config(), &mut NoProgress)
        .map_err(|e| e.to_string())?;
    String::from_utf8(out).map_err(|e| e.to_string())
}

fn first_difference(a: &str, b: &str) -> String {
    for (i, (la, lb)) in a.lines().zip(b.lines()).enumerate() {
        if la != lb {
            return format!("line {}:\n  oracle: {la}\n  ours:   {lb}", i + 1);
        }
    }
    format!("length {} vs {}", a.len(), b.len())
}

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

/// Masks what depends on the compressed bytes: the peaks payload, compressedLen, the index
/// offsets, indexOffset and sha1.
fn mask(text: &str) -> String {
    let mut t = mask_between(text, "contentType=\"m/z-int\">", "</peaks>");
    t = mask_between(&t, "compressedLen=\"", "\"");
    t = t
        .split_inclusive('\n')
        .map(|l| {
            if l.contains("<offset id=") {
                mask_between(l, "\">", "</offset>")
            } else {
                l.to_string()
            }
        })
        .collect();
    t = mask_between(&t, "<indexOffset>", "<");
    mask_between(&t, "<sha1>", "<")
}

/// Decoded peaks of every scan, in document order.
fn all_peaks(text: &str) -> R<Vec<Vec<f64>>> {
    let doc = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for p in doc.descendants().filter(|n| n.has_tag_name("peaks")) {
        let mut c = rawbridge_msdata::numcodec::Config::default();
        c.byte_order = rawbridge_msdata::numcodec::ByteOrder::BigEndian;
        c.precision = if p.attribute("precision") == Some("32") {
            rawbridge_msdata::numcodec::Precision::Bits32
        } else {
            rawbridge_msdata::numcodec::Precision::Bits64
        };
        if p.attribute("compressionType") == Some("zlib") {
            c.compression = rawbridge_msdata::numcodec::Compression::Zlib;
        }
        let t = p.text().unwrap_or("");
        out.push(
            rawbridge_msdata::numcodec::Encoder::new(c)
                .decode(t.as_bytes(), None)
                .map_err(|e| e.to_string())?,
        );
    }
    Ok(out)
}

/// Our index and sha1 must be valid: each offset at `<scan num="id"`, indexOffset at
/// `<index`, sha1 = SHA-1 of everything through `<sha1>`.
fn verify_index(text: &str) -> R<()> {
    let si = text.find("<sha1>").ok_or("no sha1")? + "<sha1>".len();
    let want = sha1_hex(&text.as_bytes()[..si]);
    if text[si..si + 40] != want {
        return Err("sha1 mismatch".into());
    }
    let Some(io) = text.find("<indexOffset>") else {
        return Ok(());
    };
    let io = io + "<indexOffset>".len();
    let pos: usize = text[io..io + text[io..].find('<').unwrap()]
        .parse()
        .unwrap();
    if !text[pos..].starts_with("<index name=\"scan\">") {
        return Err("indexOffset wrong".into());
    }
    for line in text[pos..].lines().filter(|l| l.contains("<offset id=")) {
        let id = &line[line.find("id=\"").unwrap() + 4..line.find("\">").unwrap()];
        let v = &line[line.find("\">").unwrap() + 2..line.find("</offset>").unwrap()];
        let off: usize = v.parse().unwrap();
        if !text[off..].starts_with(&format!("<scan num=\"{id}\"")) {
            return Err(format!("offset {off} for scan {id} wrong"));
        }
    }
    Ok(())
}

fn sha1_hex(bytes: &[u8]) -> String {
    // independent SHA-1 (FIPS 180-1), so the check does not reuse the writer's hasher
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = bytes.to_vec();
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[4 * i..4 * i + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

enum Outcome {
    Identical,
    Canonical,
}

fn check_writer(cell: &Cell) -> R<Outcome> {
    let oracle = std::fs::read_to_string(&cell.output).map_err(|e| e.to_string())?;
    let input = std::fs::read_to_string(&cell.input).map_err(|e| e.to_string())?;
    let msd = as_reader_mzml(
        parse(&input).map_err(|e| format!("parse input: {e}"))?,
        &cell.input,
    );
    let ours = write(&msd)?;
    if ours == oracle {
        return Ok(Outcome::Identical);
    }
    verify_index(&ours)?;
    let (a, b) = (mask(&oracle), mask(&ours));
    if a != b {
        return Err(first_difference(&a, &b));
    }
    if all_peaks(&oracle)? != all_peaks(&ours)? {
        return Err("decoded peaks differ".into());
    }
    Ok(Outcome::Canonical)
}

#[test]
fn oracle_mzxml_writer_parity() {
    let cells = mzxml_cells();
    if cells.is_empty() {
        require_fixtures::skip(
            "no --mzXML oracle cell under MSC_ORACLE_DIR or ~/.cache/msconvert-rs/oracle",
        );
        return;
    }
    let (mut identical, mut canonical) = (0, 0);
    let mut failures = Vec::new();
    for c in &cells {
        match check_writer(c) {
            Ok(Outcome::Identical) => identical += 1,
            Ok(Outcome::Canonical) => canonical += 1,
            Err(e) => failures.push(format!("{}: {e}", c.output.display())),
        }
    }
    eprintln!(
        "mzXML writer vs oracle, {} cells: {identical} byte-identical, {canonical} identical \
         except compressed payloads (peaks equal, own index valid), {} failed",
        cells.len(),
        failures.len()
    );
    for f in &failures {
        eprintln!("{f}");
    }
    assert!(
        failures.is_empty(),
        "{} oracle cells differ",
        failures.len()
    );
}

#[test]
fn sha1_helper_matches_known_vector() {
    assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    // the oracle file's own sha1 must check out with the same helper
    if let Some(c) = mzxml_cells().first() {
        let t = std::fs::read_to_string(&c.output).unwrap();
        verify_index(&t).unwrap();
    }
}

// ---------------------------------------------------------------------------
// reader round trip: oracle mzXML -> our reader -> our writer -> compare with the oracle
// ---------------------------------------------------------------------------

/// Counts of the differences the round trip allows, each because pwiz's own reader
/// behaves that way (so pwiz `msconvert --mzXML` on the oracle file gives the same):
#[derive(Default, Debug)]
struct Masked {
    /// `filterLine` / `compensationVoltage`: HandlerScan does not read them.
    unread_scan_attrs: usize,
    /// `startMz`/`endMz` written from the lowMz/highMz window HandlerScan substitutes when
    /// endMz is absent, or reformatted by `ScanWindow(double, double)`.
    scan_window: usize,
    /// `precursorScanNum` from `getPrecursorID` (nearest preceding MS(n-1) scan).
    precursor_scan_num: usize,
    /// `activationMethod="CID"`: HandlerPrecursor assumes CID when it is absent.
    assumed_cid: usize,
    /// `nameValue` after `<peaks>`: HandlerPeaks ends the parse at `</peaks>`.
    name_values_after_peaks: usize,
    /// `compressedLen` of zlib payloads that differ in bytes (values are compared decoded).
    compressed_len: usize,
    /// parentFile `fileType` RAWData read back as processedData: pwiz's reader gives WIFF,
    /// Waters, FID, T2D, PKL and mzML parents the scan-number-only nativeID format.
    parent_file_type: usize,
}

fn attrs<'a>(n: Node<'a, '_>) -> Vec<(&'a str, &'a str)> {
    n.attributes().map(|a| (a.name(), a.value())).collect()
}

fn element_children<'a, 'i>(n: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    n.children().filter(|c| c.is_element()).collect()
}

fn same_number(a: &str, b: &str) -> bool {
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn get_attr<'a>(v: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    v.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

fn compare_scan(
    o: Node,
    c: Node,
    masked: &mut Masked,
    ms_levels: &HashMap<String, String>,
) -> R<()> {
    let num = o.attribute("num").unwrap_or("?");
    let ctx = |m: String| format!("scan {num}: {m}");
    let mut oa = attrs(o);
    let mut ca = attrs(c);
    for unread in ["filterLine", "compensationVoltage"] {
        if get_attr(&oa, unread).is_some() && get_attr(&ca, unread).is_none() {
            oa.retain(|(n, _)| *n != unread);
            masked.unread_scan_attrs += 1;
        }
    }
    for (name, observed) in [("startMz", "lowMz"), ("endMz", "highMz")] {
        match (get_attr(&oa, name), get_attr(&ca, name)) {
            (Some(x), Some(y)) if x != y && same_number(x, y) => {
                masked.scan_window += 1;
                ca.retain(|(n, _)| *n != name);
                oa.retain(|(n, _)| *n != name);
            }
            (None, Some(y)) if get_attr(&oa, observed).is_some_and(|l| same_number(l, y)) => {
                masked.scan_window += 1;
                ca.retain(|(n, _)| *n != name);
            }
            _ => {}
        }
    }
    if oa != ca {
        return Err(ctx(format!(
            "attributes\n  oracle: {oa:?}\n  ours:   {ca:?}"
        )));
    }
    let ok = element_children(o);
    let mut ck = element_children(c);
    let o_has_peaks_before_nv = ok.iter().any(|n| n.has_tag_name("nameValue"));
    if o_has_peaks_before_nv && !ck.iter().any(|n| n.has_tag_name("nameValue")) {
        masked.name_values_after_peaks += 1;
    }
    let ok: Vec<_> = ok
        .into_iter()
        .filter(|n| !n.has_tag_name("nameValue"))
        .collect();
    ck.retain(|n| !n.has_tag_name("nameValue"));
    if ok.len() != ck.len() {
        return Err(ctx(format!("{} children vs {}", ok.len(), ck.len())));
    }
    let ms_level: i32 = o
        .attribute("msLevel")
        .unwrap_or("1")
        .trim()
        .parse()
        .unwrap_or(1);
    for (a, b) in ok.iter().zip(&ck) {
        if a.tag_name().name() != b.tag_name().name() {
            return Err(ctx(format!(
                "child {} vs {}",
                a.tag_name().name(),
                b.tag_name().name()
            )));
        }
        let mut aa = attrs(*a);
        let mut ba = attrs(*b);
        match a.tag_name().name() {
            "precursorMz" => {
                if get_attr(&aa, "precursorScanNum").is_none()
                    && let Some(p) = get_attr(&ba, "precursorScanNum")
                {
                    // must name a scan of MS level n-1
                    let want = (ms_level - 1).to_string();
                    if ms_levels.get(p).map(|l| l.trim()) != Some(want.as_str()) {
                        return Err(ctx(format!("precursorScanNum {p} is not an MS{want} scan")));
                    }
                    masked.precursor_scan_num += 1;
                    ba.retain(|(n, _)| *n != "precursorScanNum");
                }
                if get_attr(&aa, "activationMethod").is_none()
                    && get_attr(&ba, "activationMethod") == Some("CID")
                {
                    masked.assumed_cid += 1;
                    ba.retain(|(n, _)| *n != "activationMethod");
                }
                if let (Some(x), Some(y)) = (
                    get_attr(&aa, "windowWideness"),
                    get_attr(&ba, "windowWideness"),
                ) && x != y
                    && same_number(x, y)
                {
                    aa.retain(|(n, _)| *n != "windowWideness");
                    ba.retain(|(n, _)| *n != "windowWideness");
                }
                if a.text() != b.text() {
                    return Err(ctx(format!("precursorMz {:?} vs {:?}", a.text(), b.text())));
                }
            }
            "peaks"
                if get_attr(&aa, "compressedLen") != get_attr(&ba, "compressedLen")
                    && a.text() != b.text() =>
            {
                masked.compressed_len += 1;
                aa.retain(|(n, _)| *n != "compressedLen");
                ba.retain(|(n, _)| *n != "compressedLen");
            }
            _ => {}
        }
        if aa != ba {
            return Err(ctx(format!(
                "<{}> attributes\n  oracle: {aa:?}\n  ours:   {ba:?}",
                a.tag_name().name()
            )));
        }
    }
    Ok(())
}

fn check_reader_round_trip(cell: &Cell, masked: &mut Masked) -> R<usize> {
    let oracle = std::fs::read_to_string(&cell.output).map_err(|e| e.to_string())?;
    let msd = rawbridge_formats::mzxml::read_mzxml(&cell.output.to_string_lossy(), 0)
        .map_err(|e| format!("read: {e}"))?;
    let ours = write(&msd)?;
    verify_index(&ours)?;

    let od = roxmltree::Document::parse(&oracle).map_err(|e| e.to_string())?;
    let cd = roxmltree::Document::parse(&ours).map_err(|e| e.to_string())?;
    let (or, cr) = (od.root_element(), cd.root_element());
    if attrs(or) != attrs(cr) {
        return Err("mzXML attributes".into());
    }
    let orun = kid(or, "msRun").ok_or("no msRun")?;
    let crun = kid(cr, "msRun").ok_or("no msRun")?;
    if attrs(orun) != attrs(crun) {
        return Err(format!("msRun {:?} vs {:?}", attrs(orun), attrs(crun)));
    }

    // parentFile: the oracle's, then the mzXML file itself (pwiz's reader appends it)
    let opf: Vec<_> = kids(orun, "parentFile").map(attrs).collect();
    let mut cpf: Vec<_> = kids(crun, "parentFile").map(attrs).collect();
    for (o, c) in opf.iter().zip(cpf.iter_mut()) {
        let name = get_attr(o, "fileName").unwrap_or("").to_lowercase();
        let scan_number_only = [
            ".dat", ".wiff", ".wiff2", ".t2d", ".pkl", ".mzml", "\\fid", "/fid",
        ]
        .iter()
        .any(|e| name.ends_with(e));
        if scan_number_only
            && get_attr(o, "fileType") == Some("RAWData")
            && get_attr(c, "fileType") == Some("processedData")
        {
            for a in c.iter_mut().filter(|(n, _)| *n == "fileType") {
                a.1 = "RAWData";
            }
            masked.parent_file_type += 1;
        }
    }
    let input_name = cell
        .output
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    if cpf.len() != opf.len() + 1
        || cpf[..opf.len()] != opf[..]
        || !get_attr(&cpf[opf.len()], "fileName").is_some_and(|f| f.ends_with(&input_name))
        || get_attr(&cpf[opf.len()], "fileType") != Some("processedData")
    {
        return Err(format!("parentFile\n  oracle: {opf:?}\n  ours:   {cpf:?}"));
    }

    // msInstrument: identical
    let oi: Vec<_> = kids(orun, "msInstrument").collect();
    let ci: Vec<_> = kids(crun, "msInstrument").collect();
    if oi.len() != ci.len() {
        return Err("msInstrument count".into());
    }
    for (a, b) in oi.iter().zip(&ci) {
        let ea: Vec<_> = element_children(*a)
            .into_iter()
            .map(|n| (n.tag_name().name(), attrs(n)))
            .collect();
        let eb: Vec<_> = element_children(*b)
            .into_iter()
            .map(|n| (n.tag_name().name(), attrs(n)))
            .collect();
        if attrs(*a) != attrs(*b) || ea != eb {
            return Err(format!("msInstrument\n  oracle: {ea:?}\n  ours:   {eb:?}"));
        }
    }

    // dataProcessing: pwiz's reader rebuilds it (LegacyAdapter user params, no
    // processingOperation), so only its software (name, version) must survive
    let sw = |run: Node| -> Vec<(String, String)> {
        kids(run, "dataProcessing")
            .flat_map(|d| kids(d, "software"))
            .map(|s| (attr(s, "name"), attr(s, "version")))
            .collect()
    };
    let (osw, csw) = (sw(orun), sw(crun));
    if let Some(missing) = osw.iter().find(|s| !csw.contains(s)) {
        return Err(format!("dataProcessing software {missing:?} lost: {csw:?}"));
    }

    // scans
    let os: Vec<_> = kids(orun, "scan").collect();
    let cs: Vec<_> = kids(crun, "scan").collect();
    if os.len() != cs.len() {
        return Err(format!("{} scans vs {}", os.len(), cs.len()));
    }
    let ms_levels: HashMap<String, String> = os
        .iter()
        .map(|s| (attr(*s, "num"), attr(*s, "msLevel")))
        .collect();
    for (o, c) in os.iter().zip(&cs) {
        compare_scan(*o, *c, masked, &ms_levels)?;
    }
    if all_peaks(&oracle)? != all_peaks(&ours)? {
        return Err("decoded peaks differ".into());
    }

    // index entries
    let ids = |d: &roxmltree::Document| -> Vec<String> {
        d.descendants()
            .filter(|n| n.has_tag_name("offset"))
            .map(|n| attr(n, "id"))
            .collect()
    };
    if ids(&od) != ids(&cd) {
        return Err("index ids differ".into());
    }
    Ok(os.len())
}

#[test]
fn oracle_mzxml_reader_round_trip() {
    let cells = mzxml_cells();
    if cells.is_empty() {
        require_fixtures::skip(
            "no --mzXML oracle cell under MSC_ORACLE_DIR or ~/.cache/msconvert-rs/oracle",
        );
        return;
    }
    let mut masked = Masked::default();
    let mut scans = 0;
    let mut failures = Vec::new();
    for c in &cells {
        match check_reader_round_trip(c, &mut masked) {
            Ok(n) => scans += n,
            Err(e) => failures.push(format!("{}: {e}", c.output.display())),
        }
    }
    eprintln!(
        "mzXML reader round trip, {} oracle files ({scans} scans): {} failed; allowed pwiz-reader differences: {masked:?}",
        cells.len(),
        failures.len()
    );
    for f in &failures {
        eprintln!("{f}");
    }
    assert!(
        failures.is_empty(),
        "{} oracle files differ after the round trip",
        failures.len()
    );
}

// keep the Source re-export exercised (used by the reader round trip below)
#[allow(dead_code)]
fn _source(b: Vec<u8>) -> Source {
    Source::from_bytes(b)
}
