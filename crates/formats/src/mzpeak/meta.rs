//! File-level metadata (`mzpeak_index.json` `metadata`): mzML's header lists as the
//! specification's JSON documents, plus `opt_` keys for what mzPeak has no slot for
//! (param groups, string instrument configuration ids, the mzML version).

use crate::mzpeak::SPEC_VERSION;
use crate::mzpeak::params::{container_json, json_container};
use rawbridge_msdata::model::*;
use serde_json::{Map, Value, json};
use std::sync::Arc;

fn obj_with_params(pc: &ParamContainer) -> Map<String, Value> {
    let mut m = Map::new();
    container_json(&mut m, pc);
    m
}

fn component_type(t: ComponentType) -> &'static str {
    match t {
        ComponentType::Source => "ionsource",
        ComponentType::Analyzer => "analyzer",
        ComponentType::Detector => "detector",
        ComponentType::Unknown => "unknown",
    }
}

/// Index of an instrument configuration by id, as the integer id mzPeak uses.
pub fn ic_index(msd: &MSData, id: &str) -> Option<u32> {
    msd.instrument_configuration_ptrs
        .iter()
        .position(|ic| ic.id == id)
        .map(|i| i as u32)
}

/// The `metadata` object.
pub fn build(msd: &MSData, software: &[(String, String)]) -> Value {
    let mut m = Map::new();
    m.insert("version".into(), json!(SPEC_VERSION));
    m.insert("id".into(), json!(msd.id));
    m.insert("accession".into(), json!(msd.accession));
    m.insert("opt_mzml_version".into(), json!(msd.version()));
    m.insert(
        "cv_list".into(),
        Value::Array(
            msd.cvs
                .iter()
                .map(|c| {
                    json!({"id": c.id, "full_name": c.full_name, "uri": c.uri, "version": c.version})
                })
                .collect(),
        ),
    );
    m.insert(
        "opt_referenceable_param_group_list".into(),
        Value::Array(
            msd.param_group_ptrs
                .iter()
                .map(|g| {
                    let mut o = obj_with_params(&g.params);
                    o.insert("id".into(), json!(g.id));
                    Value::Object(o)
                })
                .collect(),
        ),
    );

    let fd = &msd.file_description;
    let mut contents = obj_with_params(&fd.file_content.params);
    let mut fdo = Map::new();
    fdo.insert(
        "contents".into(),
        contents.remove("parameters").unwrap_or(json!([])),
    );
    if let Some(r) = contents.remove("opt_param_group_refs") {
        fdo.insert("opt_contents_param_group_refs".into(), r);
    }
    fdo.insert(
        "source_files".into(),
        Value::Array(
            fd.source_file_ptrs
                .iter()
                .map(|sf| {
                    let mut o = obj_with_params(&sf.params);
                    o.insert("id".into(), json!(sf.id));
                    o.insert("name".into(), json!(sf.name));
                    o.insert("location".into(), json!(sf.location));
                    Value::Object(o)
                })
                .collect(),
        ),
    );
    fdo.insert(
        "contacts".into(),
        Value::Array(
            fd.contacts
                .iter()
                .map(|c| Value::Object(obj_with_params(&c.params)))
                .collect(),
        ),
    );
    m.insert("file_description".into(), Value::Object(fdo));

    m.insert(
        "sample_list".into(),
        Value::Array(
            msd.sample_ptrs
                .iter()
                .map(|s| {
                    let mut o = obj_with_params(&s.params);
                    o.insert("id".into(), json!(s.id));
                    o.insert("name".into(), json!(s.name));
                    Value::Object(o)
                })
                .collect(),
        ),
    );
    let mut sw: Vec<Value> = msd
        .software_ptrs
        .iter()
        .map(|s| {
            let mut o = obj_with_params(&s.params);
            o.insert("id".into(), json!(s.id));
            o.insert("version".into(), json!(s.version));
            Value::Object(o)
        })
        .collect();
    // this writer, recorded where mzPeak readers look for it but not read back as mzML software
    for (id, version) in software {
        sw.push(json!({
            "id": id,
            "version": version,
            "parameters": [{"name": "custom unreleased software tool", "accession": "MS:1000799",
                            "value": "rawbridge mzPeak writer"}],
            "opt_rawbridge_writer": true,
        }));
    }
    m.insert("software_list".into(), Value::Array(sw));
    m.insert(
        "scan_settings_list".into(),
        Value::Array(
            msd.scan_settings_ptrs
                .iter()
                .map(|s| {
                    json!({
                        "id": s.id,
                        "source_file_ids": s.source_file_ptrs.iter().map(|f| f.id.clone()).collect::<Vec<_>>(),
                        "targets": s.targets.iter().map(|t| Value::Object(obj_with_params(&t.params))).collect::<Vec<_>>(),
                        "parameters": [],
                    })
                })
                .collect(),
        ),
    );
    m.insert(
        "instrument_configuration_list".into(),
        Value::Array(
            msd.instrument_configuration_ptrs
                .iter()
                .enumerate()
                .map(|(i, ic)| {
                    let mut o = obj_with_params(&ic.params);
                    o.insert("id".into(), json!(i));
                    o.insert("opt_id".into(), json!(ic.id));
                    o.insert(
                        "components".into(),
                        Value::Array(
                            ic.component_list
                                .iter()
                                .map(|c| {
                                    let mut co = obj_with_params(&c.params);
                                    co.insert(
                                        "component_type".into(),
                                        json!(component_type(c.type_)),
                                    );
                                    co.insert("order".into(), json!(c.order));
                                    Value::Object(co)
                                })
                                .collect(),
                        ),
                    );
                    o.insert(
                        "software_id".into(),
                        json!(ic.software_ptr.as_ref().map(|s| s.id.clone())),
                    );
                    o.insert(
                        "scan_settings_id".into(),
                        json!(ic.scan_settings_ptr.as_ref().map(|s| s.id.clone())),
                    );
                    Value::Object(o)
                })
                .collect(),
        ),
    );
    m.insert(
        "data_processing_method_list".into(),
        Value::Array(
            msd.all_data_processing_ptrs()
                .iter()
                .map(|dp| {
                    json!({
                        "id": dp.id,
                        "methods": dp.processing_methods.iter().map(|pm| {
                            let mut o = obj_with_params(&pm.params);
                            o.insert("order".into(), json!(pm.order));
                            o.insert("software_id".into(), json!(pm.software_ptr.as_ref().map(|s| s.id.clone())));
                            Value::Object(o)
                        }).collect::<Vec<_>>(),
                    })
                })
                .collect(),
        ),
    );
    let run = &msd.run;
    let spectrum_dp = run
        .spectrum_list_ptr
        .as_ref()
        .and_then(|l| l.data_processing_ptr())
        .map(|d| d.id.clone());
    let chromatogram_dp = run
        .chromatogram_list_ptr
        .as_ref()
        .and_then(|l| l.data_processing_ptr())
        .map(|d| d.id.clone());
    let mut ro = obj_with_params(&run.params);
    ro.insert("id".into(), json!(run.id));
    ro.insert(
        "default_instrument_configuration_id".into(),
        json!(
            run.default_instrument_configuration_ptr
                .as_ref()
                .and_then(|ic| ic_index(msd, &ic.id))
        ),
    );
    ro.insert("default_data_processing_id".into(), json!(spectrum_dp));
    ro.insert(
        "default_source_file_id".into(),
        json!(run.default_source_file_ptr.as_ref().map(|s| s.id.clone())),
    );
    ro.insert(
        "start_time".into(),
        if run.start_time_stamp.is_empty() {
            Value::Null
        } else {
            json!(run.start_time_stamp)
        },
    );
    ro.insert(
        "opt_sample_id".into(),
        json!(run.sample_ptr.as_ref().map(|s| s.id.clone())),
    );
    ro.insert(
        "opt_chromatogram_data_processing_id".into(),
        json!(chromatogram_dp),
    );
    m.insert("run".into(), Value::Object(ro));
    Value::Object(m)
}

/// File-level metadata read back into an [`MSData`] (lists and run fields, no spectra).
pub struct Header {
    /// The document, without spectrum and chromatogram lists.
    pub msd: MSData,
    /// `run.default_data_processing_id`
    pub spectrum_dp: Option<DataProcessingPtr>,
    /// `run.opt_chromatogram_data_processing_id`
    pub chromatogram_dp: Option<DataProcessingPtr>,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// Rebuilds the header from the `metadata` object.
pub fn parse(meta: &Value) -> Header {
    let mut msd = MSData::new();
    msd.id = s(meta, "id");
    msd.accession = s(meta, "accession");
    if let Some(v) = meta.get("opt_mzml_version").and_then(Value::as_str) {
        msd.set_version(v);
    }
    msd.cvs = arr(meta, "cv_list")
        .iter()
        .map(|c| CV {
            id: s(c, "id"),
            uri: s(c, "uri"),
            full_name: s(c, "full_name"),
            version: s(c, "version"),
        })
        .collect();
    msd.param_group_ptrs = arr(meta, "opt_referenceable_param_group_list")
        .iter()
        .map(|g| {
            Arc::new(ParamGroup {
                id: s(g, "id"),
                params: json_container(g, &[]),
            })
        })
        .collect();
    let groups = msd.param_group_ptrs.clone();
    let pc = |v: &Value| json_container(v, &groups);

    let fd = meta.get("file_description").cloned().unwrap_or(json!({}));
    let mut contents = json!({ "parameters": fd.get("contents").cloned().unwrap_or(json!([])) });
    if let Some(r) = fd.get("opt_contents_param_group_refs") {
        contents["opt_param_group_refs"] = r.clone();
    }
    msd.file_description.file_content.params = pc(&contents);
    msd.file_description.source_file_ptrs = arr(&fd, "source_files")
        .iter()
        .map(|f| {
            Arc::new(SourceFile {
                id: s(f, "id"),
                name: s(f, "name"),
                location: s(f, "location"),
                params: pc(f),
            })
        })
        .collect();
    msd.file_description.contacts = arr(&fd, "contacts")
        .iter()
        .map(|c| Contact { params: pc(c) })
        .collect();
    let source_files = msd.file_description.source_file_ptrs.clone();
    let find_sf = |id: &str| source_files.iter().find(|f| f.id == id).cloned();

    msd.sample_ptrs = arr(meta, "sample_list")
        .iter()
        .map(|x| {
            Arc::new(Sample {
                id: s(x, "id"),
                name: s(x, "name"),
                params: pc(x),
            })
        })
        .collect();
    msd.software_ptrs = arr(meta, "software_list")
        .iter()
        // the second key is that of files written under the project's first name, msconvert-rs
        .filter(|x| {
            x.get("opt_rawbridge_writer").is_none() && x.get("opt_msconvert_rs_writer").is_none()
        })
        .map(|x| {
            Arc::new(Software {
                id: s(x, "id"),
                version: s(x, "version"),
                params: pc(x),
            })
        })
        .collect();
    let software = msd.software_ptrs.clone();
    let find_sw = |v: Option<&str>| v.and_then(|id| software.iter().find(|x| x.id == id).cloned());
    msd.scan_settings_ptrs = arr(meta, "scan_settings_list")
        .iter()
        .map(|x| {
            Arc::new(ScanSettings {
                id: s(x, "id"),
                source_file_ptrs: arr(x, "source_file_ids")
                    .iter()
                    .filter_map(|i| i.as_str().and_then(find_sf))
                    .collect(),
                targets: arr(x, "targets")
                    .iter()
                    .map(|t| Target { params: pc(t) })
                    .collect(),
            })
        })
        .collect();
    let scan_settings = msd.scan_settings_ptrs.clone();
    msd.instrument_configuration_ptrs = arr(meta, "instrument_configuration_list")
        .iter()
        .map(|x| {
            let id = match x.get("opt_id").and_then(Value::as_str) {
                Some(id) => id.to_string(),
                None => format!("IC{}", x.get("id").and_then(Value::as_i64).unwrap_or(0) + 1),
            };
            let components = arr(x, "components")
                .iter()
                .map(|c| Component {
                    type_: match c.get("component_type").and_then(Value::as_str) {
                        Some("ionsource") => ComponentType::Source,
                        Some("analyzer") => ComponentType::Analyzer,
                        Some("detector") => ComponentType::Detector,
                        _ => ComponentType::Unknown,
                    },
                    order: c.get("order").and_then(Value::as_i64).unwrap_or(0) as i32,
                    params: pc(c),
                })
                .collect();
            Arc::new(InstrumentConfiguration {
                id,
                component_list: ComponentList(components),
                software_ptr: find_sw(x.get("software_id").and_then(Value::as_str)),
                scan_settings_ptr: x
                    .get("scan_settings_id")
                    .and_then(Value::as_str)
                    .and_then(|id| scan_settings.iter().find(|ss| ss.id == id).cloned()),
                params: pc(x),
            })
        })
        .collect();
    msd.data_processing_ptrs = arr(meta, "data_processing_method_list")
        .iter()
        .map(|x| {
            Arc::new(DataProcessing {
                id: s(x, "id"),
                processing_methods: arr(x, "methods")
                    .iter()
                    .map(|pm| ProcessingMethod {
                        order: pm.get("order").and_then(Value::as_i64).unwrap_or(0) as i32,
                        software_ptr: find_sw(pm.get("software_id").and_then(Value::as_str)),
                        params: pc(pm),
                    })
                    .collect(),
            })
        })
        .collect();
    let dps = msd.data_processing_ptrs.clone();
    let find_dp = |v: Option<&str>| v.and_then(|id| dps.iter().find(|d| d.id == id).cloned());

    let run = meta.get("run").cloned().unwrap_or(json!({}));
    msd.run.id = s(&run, "id");
    msd.run.params = pc(&run);
    msd.run.start_time_stamp = s(&run, "start_time");
    msd.run.default_instrument_configuration_ptr = run
        .get("default_instrument_configuration_id")
        .and_then(Value::as_u64)
        .and_then(|i| msd.instrument_configuration_ptrs.get(i as usize).cloned());
    msd.run.default_source_file_ptr = run
        .get("default_source_file_id")
        .and_then(Value::as_str)
        .and_then(find_sf);
    msd.run.sample_ptr = run
        .get("opt_sample_id")
        .and_then(Value::as_str)
        .and_then(|id| msd.sample_ptrs.iter().find(|x| x.id == id).cloned());
    let spectrum_dp = find_dp(
        run.get("default_data_processing_id")
            .and_then(Value::as_str),
    );
    let chromatogram_dp = match run.get("opt_chromatogram_data_processing_id") {
        Some(v) => find_dp(v.as_str()),
        None => spectrum_dp.clone(),
    };
    Header {
        msd,
        spectrum_dp,
        chromatogram_dp,
    }
}
