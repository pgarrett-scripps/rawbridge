//! The mzPeak writer: spectra and chromatograms are pulled in index order, signal arrays are
//! streamed to point-layout Parquet files in a temporary directory, metadata rows are kept in
//! memory and written at the end, then everything is packed into a stored ZIP on the output
//! stream with `mzpeak_index.json` last.

use crate::mzpeak::arrowx::Col;
use crate::mzpeak::params::*;
use crate::mzpeak::tables;
use crate::mzpeak::zip::ZipOut;
use crate::mzpeak::{SPEC_VERSION, meta};
use arrow_array::{ArrayRef, Float32Array, Float64Array, RecordBatch, StructArray, UInt64Array};
use arrow_buffer::NullBuffer;
use arrow_schema::{DataType, Field, Fields, Schema};
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, Encoding, ZstdLevel};
use parquet::file::metadata::KeyValue;
use parquet::file::properties::{EnabledStatistics, WriterProperties};
use parquet::schema::types::ColumnPath;
use rawbridge_cv::*;
use rawbridge_msdata::io::{Error, Progress, Result, WriteConfig};
use rawbridge_msdata::model::*;
use rawbridge_msdata::numcodec::Precision;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn perr(e: impl std::fmt::Display) -> Error {
    Error::Malformed(format!("[mzPeak] {e}"))
}

/// Write sink that hashes (CRC-32 for the ZIP entry, SHA-512 for the index) as it writes.
struct Hashing {
    inner: BufWriter<File>,
    crc: crc32fast::Hasher,
    sha: Sha512,
    len: u64,
}

impl Hashing {
    fn create(path: &Path) -> std::io::Result<Self> {
        Ok(Hashing {
            inner: BufWriter::with_capacity(1 << 20, File::create(path)?),
            crc: crc32fast::Hasher::new(),
            sha: Sha512::new(),
            len: 0,
        })
    }
}

impl Write for Hashing {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.crc.update(&buf[..n]);
        self.sha.update(&buf[..n]);
        self.len += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// A finished member file.
struct Member {
    name: String,
    entity_type: &'static str,
    data_kind: &'static str,
    mapping: Vec<Value>,
    path: PathBuf,
    crc: u32,
    sha512: String,
    len: u64,
}

fn finish_hashing(h: Hashing) -> std::io::Result<(u32, String, u64)> {
    let Hashing {
        mut inner,
        crc,
        sha,
        len,
    } = h;
    inner.flush()?;
    inner.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    let digest = sha.finalize();
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    Ok((crc.finalize(), hex, len))
}

fn props(
    kv: Vec<(String, String)>,
    tune: impl FnOnce(
        parquet::file::properties::WriterPropertiesBuilder,
    ) -> parquet::file::properties::WriterPropertiesBuilder,
) -> WriterProperties {
    let b = WriterProperties::builder()
        .set_compression(Compression::ZSTD(
            ZstdLevel::try_new(3).expect("valid level"),
        ))
        .set_statistics_enabled(EnabledStatistics::Page)
        .set_max_row_group_row_count(Some(1 << 20))
        .set_created_by(format!(
            "msconvert-rs {} (mzPeak {SPEC_VERSION})",
            env!("CARGO_PKG_VERSION")
        ))
        .set_key_value_metadata(Some(
            kv.into_iter().map(|(k, v)| KeyValue::new(k, v)).collect(),
        ));
    tune(b).build()
}

/// Writes one metadata table.
fn write_table(
    dir: &Path,
    name: &str,
    entity_type: &'static str,
    data_kind: &'static str,
    cols: Vec<(String, Col)>,
    mapping: Vec<Value>,
    kv: Vec<(String, String)>,
) -> Result<Member> {
    let arrays: Vec<ArrayRef> = cols.iter().map(|(_, c)| c.build()).collect();
    let fields: Vec<Field> = cols
        .iter()
        .zip(&arrays)
        .map(|((n, _), a)| {
            let required = n == "index" || n == "source_index";
            Field::new(n, a.data_type().clone(), !required)
        })
        .collect();
    let schema = Arc::new(Schema::new(fields));
    let batch = RecordBatch::try_new(schema.clone(), arrays).map_err(perr)?;
    let path = dir.join(name);
    let sink = Hashing::create(&path)?;
    let mut w = ArrowWriter::try_new(sink, schema, Some(props(kv, |b| b))).map_err(perr)?;
    w.write(&batch).map_err(perr)?;
    let sink = w.into_inner().map_err(perr)?;
    let (crc, sha512, len) = finish_hashing(sink)?;
    Ok(Member {
        name: name.to_string(),
        entity_type,
        data_kind,
        mapping,
        path,
        crc,
        sha512,
        len,
    })
}

// ---------------------------------------------------------------------------------------------
// Signal data (point layout)
// ---------------------------------------------------------------------------------------------

/// A point-layout column.
#[derive(Clone, Debug)]
struct ArrayCol {
    array_type: CVID,
    unit: CVID,
    f32: bool,
    column: String,
    sorting_rank: Option<u32>,
}

/// Recommended column names (signal-data.md, "Buffer priority and naming").
fn column_name(t: CVID) -> String {
    let named = [
        (MS_m_z_array, "mz"),
        (MS_intensity_array, "intensity"),
        (MS_charge_array, "charge"),
        (MS_signal_to_noise_array, "signal_to_noise"),
        (MS_time_array, "time"),
        (MS_wavelength_array, "wavelength"),
        (MS_ion_mobility_array, "ion_mobility"),
        (MS_raw_ion_mobility_array, "raw_ion_mobility"),
        (MS_mean_ion_mobility_array, "mean_ion_mobility"),
        (
            MS_deconvoluted_ion_mobility_array,
            "deconvoluted_ion_mobility",
        ),
        (
            MS_raw_inverse_reduced_ion_mobility_array,
            "raw_inverse_reduced_ion_mobility",
        ),
        (
            MS_mean_inverse_reduced_ion_mobility_array,
            "mean_inverse_reduced_ion_mobility",
        ),
        (
            MS_deconvoluted_inverse_reduced_ion_mobility_array,
            "deconvoluted_inverse_reduced_ion_mobility",
        ),
        (MS_raw_ion_mobility_drift_time_array, "raw_drift_time"),
        (MS_mean_ion_mobility_drift_time_array, "mean_drift_time"),
        (
            MS_deconvoluted_ion_mobility_drift_time_array,
            "deconvoluted_drift_time",
        ),
    ];
    named
        .iter()
        .find(|(c, _)| *c == t)
        .map(|(_, n)| n.to_string())
        .unwrap_or_else(|| {
            cv_term_info(t)
                .name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect()
        })
}

/// Streams one signal file.
struct SignalWriter {
    entity: &'static str,
    name: &'static str,
    data_kind: &'static str,
    path: PathBuf,
    cols: Option<Vec<ArrayCol>>,
    writer: Option<ArrowWriter<Hashing>>,
    schema: Option<Arc<Schema>>,
    idx: Vec<u64>,
    values: Vec<Vec<f64>>,
    valid: Vec<Vec<bool>>,
    points: u64,
    entries: u64,
    all_sorted: bool,
}

const FLUSH_ROWS: usize = 1 << 18;

impl SignalWriter {
    fn new(dir: &Path, entity: &'static str, name: &'static str, data_kind: &'static str) -> Self {
        SignalWriter {
            entity,
            name,
            data_kind,
            path: dir.join(name),
            cols: None,
            writer: None,
            schema: None,
            idx: Vec::new(),
            values: Vec::new(),
            valid: Vec::new(),
            points: 0,
            entries: 0,
            all_sorted: true,
        }
    }

    fn index_column(&self) -> String {
        format!("{}_index", self.entity)
    }

    fn open(&mut self, cols: Vec<ArrayCol>) -> Result<()> {
        let mut fields = vec![Field::new(self.index_column(), DataType::UInt64, false)];
        for c in &cols {
            let t = if c.f32 {
                DataType::Float32
            } else {
                DataType::Float64
            };
            fields.push(Field::new(&c.column, t, true));
        }
        let schema = Arc::new(Schema::new(vec![Field::new(
            "point",
            DataType::Struct(Fields::from(fields)),
            false,
        )]));
        let index_path = ColumnPath::new(vec!["point".into(), self.index_column()]);
        let float_paths: Vec<ColumnPath> = cols
            .iter()
            .map(|c| ColumnPath::new(vec!["point".into(), c.column.clone()]))
            .collect();
        // the array index is written at the end, once the sorting rank is known
        let p = props(Vec::new(), |mut b| {
            b = b
                .set_column_dictionary_enabled(index_path.clone(), false)
                .set_column_encoding(index_path, Encoding::DELTA_BINARY_PACKED);
            for fp in float_paths {
                b = b
                    .set_column_dictionary_enabled(fp.clone(), false)
                    .set_column_encoding(fp, Encoding::BYTE_STREAM_SPLIT);
            }
            b
        });
        let sink = Hashing::create(&self.path)?;
        self.writer = Some(ArrowWriter::try_new(sink, schema.clone(), Some(p)).map_err(perr)?);
        self.schema = Some(schema);
        self.values = vec![Vec::new(); cols.len()];
        self.valid = vec![Vec::new(); cols.len()];
        self.cols = Some(cols);
        Ok(())
    }

    fn array_index(&self, cols: &[ArrayCol]) -> Value {
        let mut entries = vec![json!({
            "context": self.entity,
            "path": format!("point.{}", self.index_column()),
            "data_type": "MS:1000522",
            "array_type": "MS:1003870",
            "array_name": "index array",
            "unit": null,
            "buffer_format": "index",
            "transform": null,
            "data_processing_id": null,
            "buffer_priority": "primary",
            "sorting_rank": 0,
        })];
        for c in cols {
            entries.push(json!({
                "context": self.entity,
                "path": format!("point.{}", c.column),
                "data_type": if c.f32 { "MS:1000521" } else { "MS:1000523" },
                "array_type": cv_term_info(c.array_type).id,
                "array_name": cv_term_info(c.array_type).name,
                "unit": curie(c.unit),
                "buffer_format": "point",
                "transform": null,
                "data_processing_id": null,
                "buffer_priority": "primary",
                "sorting_rank": c.sorting_rank,
            }));
        }
        json!({ "prefix": "point", "entries": entries })
    }

    /// Appends one entry's arrays (`arrays[c]` for column `c`, `None` = null).
    fn push(&mut self, index: u64, n: usize, arrays: &[Option<Vec<f64>>]) -> Result<()> {
        self.entries += 1;
        if let Some(Some(axis)) = arrays.first() {
            self.all_sorted &= sorted(axis);
        }
        self.points += n as u64;
        self.idx.extend(std::iter::repeat_n(index, n));
        for (c, a) in arrays.iter().enumerate() {
            match a {
                Some(v) => {
                    self.values[c].extend_from_slice(v);
                    self.valid[c].extend(std::iter::repeat_n(true, n));
                }
                None => {
                    self.values[c].extend(std::iter::repeat_n(0.0, n));
                    self.valid[c].extend(std::iter::repeat_n(false, n));
                }
            }
        }
        if self.idx.len() >= FLUSH_ROWS {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        let (Some(cols), Some(schema), Some(w)) = (&self.cols, &self.schema, &mut self.writer)
        else {
            return Ok(());
        };
        if self.idx.is_empty() {
            return Ok(());
        }
        let mut arrays: Vec<ArrayRef> =
            vec![Arc::new(UInt64Array::from(std::mem::take(&mut self.idx)))];
        for (c, col) in cols.iter().enumerate() {
            let values = std::mem::take(&mut self.values[c]);
            let valid = std::mem::take(&mut self.valid[c]);
            let nulls = (!valid.iter().all(|v| *v)).then(|| NullBuffer::from(valid));
            arrays.push(if col.f32 {
                Arc::new(Float32Array::new(
                    values.iter().map(|v| *v as f32).collect(),
                    nulls,
                ))
            } else {
                Arc::new(Float64Array::new(values.into(), nulls))
            });
        }
        let DataType::Struct(fields) = schema.field(0).data_type().clone() else {
            unreachable!()
        };
        let point = StructArray::new(fields, arrays, None);
        let batch = RecordBatch::try_new(schema.clone(), vec![Arc::new(point)]).map_err(perr)?;
        w.write(&batch).map_err(perr)?;
        Ok(())
    }

    fn finish(mut self) -> Result<Option<Member>> {
        self.flush()?;
        let Some(mut w) = self.writer.take() else {
            return Ok(None);
        };
        // the first array is the sorting-rank-1 axis only if every entry has it ascending
        let mut cols = self.cols.clone().unwrap_or_default();
        if !self.all_sorted
            && let Some(c) = cols.first_mut()
        {
            c.sorting_rank = None;
        }
        w.append_key_value_metadata(KeyValue::new(
            format!("{}_array_index", self.entity),
            self.array_index(&cols).to_string(),
        ));
        w.append_key_value_metadata(KeyValue::new(
            format!("{}_count", self.entity),
            self.entries.to_string(),
        ));
        w.append_key_value_metadata(KeyValue::new(
            format!("{}_data_point_count", self.entity),
            self.points.to_string(),
        ));
        let sink = w.into_inner().map_err(perr)?;
        let (crc, sha512, len) = finish_hashing(sink)?;
        Ok(Some(Member {
            name: self.name.to_string(),
            entity_type: self.entity,
            data_kind: self.data_kind,
            mapping: Vec::new(),
            path: self.path,
            crc,
            sha512,
            len,
        }))
    }
}

/// The array-type cvParam of a data array (a child of "binary data array").
fn array_type(pc: &ParamContainer) -> Option<(usize, &CVParam)> {
    pc.cv_params
        .iter()
        .enumerate()
        .find(|(_, p)| cv_is_a(p.cvid, MS_binary_data_array) && p.cvid != MS_binary_data_array)
}

/// The array is a plain column candidate: only its type, no data processing of its own.
fn plain_array(a: &BinaryDataArray) -> Option<(CVID, CVID)> {
    if a.data_processing_ptr.is_some()
        || a.params.cv_params.len() != 1
        || !a.params.user_params.is_empty()
        || !a.params.param_group_ptrs.is_empty()
    {
        return None;
    }
    let p = &a.params.cv_params[0];
    if !cv_is_a(p.cvid, MS_binary_data_array)
        || p.cvid == MS_non_standard_data_array
        || !p.value.is_empty()
    {
        return None;
    }
    Some((p.cvid, p.units))
}

fn sorted(v: &[f64]) -> bool {
    v.windows(2).all(|w| w[0] <= w[1])
}

/// An auxiliary array row.
struct Aux {
    data: Vec<u8>,
    name: MzParam,
    data_type: &'static str,
    items: i64,
    unit: Option<String>,
    parameters: Vec<MzParam>,
    data_processing_id: Option<String>,
}

fn precision_of(config: &WriteConfig, t: CVID) -> Precision {
    let bde = &config.binary_encoder;
    bde.precision_overrides
        .get(cv_term_info(t).id)
        .copied()
        .unwrap_or(bde.precision)
}

/// The name param of an auxiliary array (its type), its position, and the other params.
fn aux_params(
    pc: &ParamContainer,
    types: &mut TypeSink,
    order: &mut OrderSink,
) -> (MzParam, Option<String>, Vec<MzParam>) {
    types.refs(pc);
    let mut all = ParamContainer {
        param_group_ptrs: Vec::new(),
        cv_params: Vec::new(),
        user_params: Vec::new(),
    };
    for g in &pc.param_group_ptrs {
        all.cv_params.extend(g.params.cv_params.iter().cloned());
        all.user_params.extend(g.params.user_params.iter().cloned());
    }
    all.cv_params.extend(pc.cv_params.iter().cloned());
    all.user_params.extend(pc.user_params.iter().cloned());
    let (name, unit) = match array_type(&all) {
        Some((pos, p)) => {
            let name = from_cv(p);
            let unit = name.unit.clone();
            order.push((pos != 0).then(|| {
                (0..all.cv_params.len())
                    .map(|i| if i == pos { 0 } else { -1 })
                    .collect()
            }));
            all.cv_params.remove(pos);
            (name, unit)
        }
        None => {
            order.push(None);
            (
                MzParam {
                    accession: None,
                    name: String::new(),
                    value: PVal::Null,
                    unit: None,
                },
                None,
            )
        }
    };
    let mut rest: Vec<MzParam> = all.cv_params.iter().map(from_cv).collect();
    for u in &all.user_params {
        types.push(&u.type_);
        rest.push(from_user(u));
    }
    (name, unit, rest)
}

fn aux_float(
    a: &BinaryDataArray,
    config: &WriteConfig,
    types: &mut TypeSink,
    order: &mut OrderSink,
) -> Aux {
    let t = array_type(&a.params).map_or(CVID_Unknown, |(_, p)| p.cvid);
    let f32 = precision_of(config, t) == Precision::Bits32;
    let mut data = Vec::with_capacity(a.data.len() * if f32 { 4 } else { 8 });
    for v in &a.data {
        if f32 {
            data.extend_from_slice(&(*v as f32).to_le_bytes());
        } else {
            data.extend_from_slice(&v.to_le_bytes());
        }
    }
    let (name, unit, parameters) = aux_params(&a.params, types, order);
    Aux {
        data,
        name,
        data_type: if f32 { "MS:1000521" } else { "MS:1000523" },
        items: a.data.len() as i64,
        unit,
        parameters,
        data_processing_id: a.data_processing_ptr.as_ref().map(|d| d.id.clone()),
    }
}

fn aux_int(a: &IntegerDataArray, types: &mut TypeSink, order: &mut OrderSink) -> Aux {
    let mut data = Vec::with_capacity(a.data.len() * 8);
    for v in &a.data {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let (name, unit, parameters) = aux_params(&a.params, types, order);
    Aux {
        data,
        name,
        data_type: "MS:1000522",
        items: a.data.len() as i64,
        unit,
        parameters,
        data_processing_id: a.data_processing_ptr.as_ref().map(|d| d.id.clone()),
    }
}

/// Auxiliary arrays column under construction.
#[derive(Default)]
struct AuxCol {
    counts: Vec<usize>,
    data: Vec<Vec<u8>>,
    name: Vec<MzParam>,
    data_type: Vec<Option<String>>,
    compression: Vec<Option<String>>,
    items: Vec<Option<i64>>,
    unit: Vec<Option<String>>,
    parameters: Vec<Vec<MzParam>>,
    dp: Vec<Option<String>>,
}

impl AuxCol {
    fn push_row(&mut self, rows: Vec<Aux>) {
        self.counts.push(rows.len());
        for a in rows {
            self.data.push(a.data);
            self.name.push(a.name);
            self.data_type.push(Some(a.data_type.to_string()));
            self.compression.push(Some("MS:1000576".to_string()));
            self.items.push(Some(a.items));
            self.unit.push(a.unit);
            self.parameters.push(a.parameters);
            self.dp.push(a.data_processing_id);
        }
    }

    fn into_cols(self) -> (Col, Col) {
        let n: Vec<Option<u32>> = self.counts.iter().map(|c| Some(*c as u32)).collect();
        let list = Col::ListStruct(
            self.counts,
            vec![
                ("data".into(), Col::ListU8NotNull(self.data)),
                ("name".into(), Col::ParamOne(self.name)),
                ("data_type".into(), Col::Str(self.data_type)),
                ("compression".into(), Col::Str(self.compression)),
                ("items".into(), Col::I64(self.items)),
                ("unit".into(), Col::Str(self.unit)),
                ("parameters".into(), Col::Params(self.parameters)),
                ("data_processing_id".into(), Col::LStr(self.dp)),
            ],
        );
        (list, Col::U32(n))
    }
}

// ---------------------------------------------------------------------------------------------
// Promoted columns
// ---------------------------------------------------------------------------------------------

/// Storage of promoted values for a spec list.
struct PromoCols {
    specs: &'static [Promo],
    values: Vec<Vec<Option<PromoValue>>>,
}

impl PromoCols {
    fn new(specs: &'static [Promo]) -> Self {
        PromoCols {
            specs,
            values: vec![Vec::new(); specs.len()],
        }
    }

    fn push(&mut self, row: Vec<Option<PromoValue>>) {
        for (j, v) in row.into_iter().enumerate() {
            self.values[j].push(v);
        }
    }

    fn into_cols(self) -> Vec<(String, Col)> {
        let mut out = Vec::new();
        for (spec, vals) in self.specs.iter().zip(self.values) {
            let name = spec.column.to_string();
            match spec.kind {
                Kind::Int(lo, hi) => {
                    let ints = vals.iter().map(|v| match v {
                        Some(PromoValue::Int(i)) => Some(*i),
                        _ => None,
                    });
                    out.push((
                        name,
                        if lo >= 0 && hi <= 255 {
                            Col::U8(ints.map(|i| i.map(|i| i as u8)).collect())
                        } else if lo >= 0 && hi <= u32::MAX as i64 {
                            Col::U32(ints.map(|i| i.map(|i| i as u32)).collect())
                        } else if lo >= i32::MIN as i64 && hi <= i32::MAX as i64 {
                            Col::I32(ints.map(|i| i.map(|i| i as i32)).collect())
                        } else {
                            Col::I64(ints.collect())
                        },
                    ));
                }
                Kind::Polarity => out.push((
                    name,
                    Col::I8(
                        vals.iter()
                            .map(|v| match v {
                                Some(PromoValue::Int(i)) => Some(*i as i8),
                                _ => None,
                            })
                            .collect(),
                    ),
                )),
                Kind::Float => out.push((
                    name,
                    Col::F64(
                        vals.iter()
                            .map(|v| match v {
                                Some(PromoValue::Float(f)) => Some(*f),
                                _ => None,
                            })
                            .collect(),
                    ),
                )),
                Kind::F32 => out.push((
                    name,
                    Col::F32(
                        vals.iter()
                            .map(|v| match v {
                                Some(PromoValue::Float(f)) => Some(*f as f32),
                                _ => None,
                            })
                            .collect(),
                    ),
                )),
                Kind::Str => out.push((
                    name,
                    Col::LStr(
                        vals.iter()
                            .map(|v| match v {
                                Some(PromoValue::Str(s)) => Some(s.clone()),
                                _ => None,
                            })
                            .collect(),
                    ),
                )),
                Kind::Term => out.push((
                    name,
                    Col::Str(
                        vals.iter()
                            .map(|v| match v {
                                Some(PromoValue::Str(s)) => Some(s.clone()),
                                _ => None,
                            })
                            .collect(),
                    ),
                )),
                Kind::IonMobility => {
                    out.push((
                        name,
                        Col::F64(
                            vals.iter()
                                .map(|v| match v {
                                    Some(PromoValue::Im(f, _)) => Some(*f),
                                    _ => None,
                                })
                                .collect(),
                        ),
                    ));
                    out.push((
                        "ion_mobility_type".to_string(),
                        Col::Str(
                            vals.iter()
                                .map(|v| match v {
                                    Some(PromoValue::Im(_, t)) => curie(*t),
                                    _ => None,
                                })
                                .collect(),
                        ),
                    ));
                }
            }
        }
        out
    }
}

/// `isolation_window` group rows.
struct IsolationCols {
    promo: PromoCols,
    params: Vec<Vec<MzParam>>,
}

impl IsolationCols {
    fn new() -> Self {
        IsolationCols {
            promo: PromoCols::new(tables::ISOLATION_WINDOW),
            params: Vec::new(),
        }
    }
    fn push(&mut self, iw: &IsolationWindow, types: &mut TypeSink, order: &mut OrderSink) {
        let (v, rest) = split_container(&iw.params, tables::ISOLATION_WINDOW, types, order);
        self.promo.push(v);
        self.params.push(rest);
    }
    fn into_col(self) -> Col {
        let mut c = self.promo.into_cols();
        c.push(("parameters".into(), Col::Params(self.params)));
        Col::Struct(c)
    }
}

/// Precursor (or chromatogram precursor) table.
struct PrecursorTable {
    source_index: Vec<Option<u64>>,
    precursor_id: Vec<Option<String>>,
    ordinal: Vec<Option<u32>>,
    iw: IsolationCols,
    act_promo: PromoCols,
    act_params: Vec<Vec<MzParam>>,
    params: Vec<Vec<MzParam>>,
    external: Vec<Option<String>>,
    source_file: Vec<Option<String>>,
    order: Vec<Option<Vec<i32>>>,
    types: Vec<Option<Vec<String>>>,
    groups: Vec<Option<Vec<String>>>,
}

/// Selected ion table.
struct SelectedIonTable {
    source_index: Vec<Option<u64>>,
    precursor_id: Vec<Option<String>>,
    ordinal: Vec<Option<u32>>,
    selected_ion_index: Vec<Option<u64>>,
    promo: PromoCols,
    params: Vec<Vec<MzParam>>,
    order: Vec<Option<Vec<i32>>>,
    types: Vec<Option<Vec<String>>>,
    groups: Vec<Option<Vec<String>>>,
}

/// Product table.
struct ProductTable {
    source_index: Vec<Option<u64>>,
    product_index: Vec<Option<u64>>,
    iw: IsolationCols,
    order: Vec<Option<Vec<i32>>>,
    types: Vec<Option<Vec<String>>>,
    groups: Vec<Option<Vec<String>>>,
}

fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

impl PrecursorTable {
    fn new() -> Self {
        PrecursorTable {
            source_index: Vec::new(),
            precursor_id: Vec::new(),
            ordinal: Vec::new(),
            iw: IsolationCols::new(),
            act_promo: PromoCols::new(tables::ACTIVATION),
            act_params: Vec::new(),
            params: Vec::new(),
            external: Vec::new(),
            source_file: Vec::new(),
            order: Vec::new(),
            types: Vec::new(),
            groups: Vec::new(),
        }
    }

    fn push(&mut self, source: u64, ordinal: u32, p: &Precursor, si: &mut SelectedIonTable) {
        let mut types = TypeSink::default();
        let mut order = OrderSink::default();
        self.source_index.push(Some(source));
        self.precursor_id.push(non_empty(&p.spectrum_id));
        self.ordinal.push(Some(ordinal));
        self.iw.push(&p.isolation_window, &mut types, &mut order);
        let (v, rest) = split_container(
            &p.activation.params,
            tables::ACTIVATION,
            &mut types,
            &mut order,
        );
        self.act_promo.push(v);
        self.act_params.push(rest);
        self.params.push(container_params(&p.params, &mut types));
        self.external.push(non_empty(&p.external_spectrum_id));
        self.source_file
            .push(p.source_file_ptr.as_ref().map(|f| f.id.clone()));
        self.order.push(order.finish());
        let (t, g) = types.finish();
        self.types.push(t);
        self.groups.push(g);
        for ion in &p.selected_ions {
            si.push(source, ordinal, &p.spectrum_id, ion);
        }
    }

    fn into_cols(self, ids: &dyn Fn(&str) -> Option<u64>) -> Vec<(String, Col)> {
        let precursor_index: Vec<Option<u64>> = self
            .precursor_id
            .iter()
            .map(|id| id.as_deref().and_then(ids))
            .collect();
        let mut act = self.act_promo.into_cols();
        act.push(("parameters".into(), Col::Params(self.act_params)));
        vec![
            ("source_index".into(), Col::U64(self.source_index)),
            ("precursor_index".into(), Col::U64(precursor_index)),
            ("precursor_id".into(), Col::LStr(self.precursor_id)),
            ("isolation_window".into(), self.iw.into_col()),
            ("activation".into(), Col::Struct(act)),
            ("parameters".into(), Col::Params(self.params)),
            ("opt_precursor_ordinal".into(), Col::U32(self.ordinal)),
            ("opt_external_spectrum_id".into(), Col::LStr(self.external)),
            ("opt_source_file_id".into(), Col::LStr(self.source_file)),
            ("opt_param_order".into(), Col::ListI32(self.order)),
            ("opt_user_param_types".into(), Col::ListStr(self.types)),
            ("opt_param_group_refs".into(), Col::ListStr(self.groups)),
        ]
    }

    fn mapping() -> Vec<Value> {
        let mut m = tables::mappings(tables::ISOLATION_WINDOW, "isolation_window.");
        m.extend(tables::mappings(tables::ACTIVATION, "activation."));
        m.push(tables::opt_mapping(
            "opt_precursor_ordinal",
            "msconvert-rs: position of the precursor in its entry's precursor list",
        ));
        m.push(tables::opt_mapping(
            "opt_external_spectrum_id",
            "msconvert-rs: mzML precursor externalSpectrumID",
        ));
        m.push(tables::opt_mapping(
            "opt_source_file_id",
            "msconvert-rs: mzML precursor sourceFileRef",
        ));
        m.extend(tables::sidecar_mappings(""));
        m
    }
}

impl SelectedIonTable {
    fn new() -> Self {
        SelectedIonTable {
            source_index: Vec::new(),
            precursor_id: Vec::new(),
            ordinal: Vec::new(),
            selected_ion_index: Vec::new(),
            promo: PromoCols::new(tables::SELECTED_ION),
            params: Vec::new(),
            order: Vec::new(),
            types: Vec::new(),
            groups: Vec::new(),
        }
    }

    fn push(&mut self, source: u64, ordinal: u32, precursor_id: &str, ion: &SelectedIon) {
        let mut types = TypeSink::default();
        let mut order = OrderSink::default();
        let n = self.source_index.len() as u64;
        self.source_index.push(Some(source));
        self.precursor_id.push(non_empty(precursor_id));
        self.ordinal.push(Some(ordinal));
        self.selected_ion_index.push(Some(n));
        let (v, rest) = split_container(&ion.params, tables::SELECTED_ION, &mut types, &mut order);
        self.promo.push(v);
        self.params.push(rest);
        self.order.push(order.finish());
        let (t, g) = types.finish();
        self.types.push(t);
        self.groups.push(g);
    }

    fn into_cols(self, ids: &dyn Fn(&str) -> Option<u64>) -> Vec<(String, Col)> {
        let precursor_index: Vec<Option<u64>> = self
            .precursor_id
            .iter()
            .map(|id| id.as_deref().and_then(ids))
            .collect();
        let mut out = vec![
            ("source_index".into(), Col::U64(self.source_index)),
            ("precursor_index".into(), Col::U64(precursor_index)),
            (
                "selected_ion_index".into(),
                Col::U64(self.selected_ion_index),
            ),
        ];
        out.extend(self.promo.into_cols());
        out.push(("parameters".into(), Col::Params(self.params)));
        out.push(("opt_precursor_ordinal".into(), Col::U32(self.ordinal)));
        out.push(("opt_param_order".into(), Col::ListI32(self.order)));
        out.push(("opt_user_param_types".into(), Col::ListStr(self.types)));
        out.push(("opt_param_group_refs".into(), Col::ListStr(self.groups)));
        out
    }

    fn mapping() -> Vec<Value> {
        let mut m = tables::mappings(tables::SELECTED_ION, "");
        m.push(tables::opt_mapping(
            "opt_precursor_ordinal",
            "msconvert-rs: position of the precursor in its entry's precursor list",
        ));
        m.extend(tables::sidecar_mappings(""));
        m
    }
}

impl ProductTable {
    fn new() -> Self {
        ProductTable {
            source_index: Vec::new(),
            product_index: Vec::new(),
            iw: IsolationCols::new(),
            order: Vec::new(),
            types: Vec::new(),
            groups: Vec::new(),
        }
    }

    fn push(&mut self, source: u64, p: &Product) {
        let mut types = TypeSink::default();
        let mut order = OrderSink::default();
        let n = self.source_index.len() as u64;
        self.source_index.push(Some(source));
        self.product_index.push(Some(n));
        self.iw.push(&p.isolation_window, &mut types, &mut order);
        self.order.push(order.finish());
        let (t, g) = types.finish();
        self.types.push(t);
        self.groups.push(g);
    }

    fn into_cols(self) -> Vec<(String, Col)> {
        vec![
            ("source_index".into(), Col::U64(self.source_index)),
            ("product_index".into(), Col::U64(self.product_index)),
            ("isolation_window".into(), self.iw.into_col()),
            ("opt_param_order".into(), Col::ListI32(self.order)),
            ("opt_user_param_types".into(), Col::ListStr(self.types)),
            ("opt_param_group_refs".into(), Col::ListStr(self.groups)),
        ]
    }

    fn mapping() -> Vec<Value> {
        let mut m = tables::mappings(tables::ISOLATION_WINDOW, "isolation_window.");
        m.extend(tables::sidecar_mappings(""));
        m
    }
}

/// How an entry's float arrays are stored.
struct Plan<'a> {
    /// Column arrays (`None`: null for this entry), when the entry has point rows.
    columns: Option<(usize, Vec<Option<&'a BinaryDataArray>>)>,
    /// Arrays stored as auxiliary arrays.
    aux: Vec<&'a BinaryDataArray>,
}

/// Decides which arrays become point columns. `required` are the array types every entry
/// with point rows must have (m/z and intensity, or time and intensity); `optional` accepts
/// further column types (ion mobility arrays). `convert` maps (type, unit) to the column unit
/// and factor, or rejects the unit.
fn plan<'a>(
    arrays: &'a [BinaryDataArrayPtr],
    cols: &[ArrayCol],
    default_array_length: usize,
) -> Plan<'a> {
    let all_aux = || Plan {
        columns: None,
        aux: arrays.iter().map(|a| a.as_ref()).collect(),
    };
    let mut chosen: Vec<Option<&BinaryDataArray>> = vec![None; cols.len()];
    let mut next_col = 0usize;
    let mut split = arrays.len();
    for (k, a) in arrays.iter().enumerate() {
        let hit = plain_array(a).and_then(|(t, u)| {
            (next_col..cols.len()).find(|&c| cols[c].array_type == t && cols[c].unit == u)
        });
        match hit {
            Some(c) => {
                chosen[c] = Some(a);
                next_col = c + 1;
            }
            None => {
                split = k;
                break;
            }
        }
    }
    // the first two columns are required; all column arrays have one length
    if chosen.len() < 2 || chosen[0].is_none() || chosen[1].is_none() {
        return all_aux();
    }
    let n = chosen[0].map_or(0, |a| a.data.len());
    if chosen.iter().flatten().any(|a| a.data.len() != n) {
        return all_aux();
    }
    // an empty entry is read back with the required columns only
    if n == 0 && chosen.iter().skip(2).any(Option::is_some) {
        return all_aux();
    }
    let _ = default_array_length;
    Plan {
        columns: Some((n, chosen)),
        aux: arrays[split..].iter().map(|a| a.as_ref()).collect(),
    }
}

/// Chooses the columns of a signal file from its first entry.
fn columns_from(
    arrays: &[BinaryDataArrayPtr],
    required: [CVID; 2],
    optional: CVID,
    config: &WriteConfig,
) -> Option<Vec<ArrayCol>> {
    let mut cols: Vec<ArrayCol> = Vec::new();
    for a in arrays {
        let Some((t, u)) = plain_array(a) else { break };
        let ok = match cols.len() {
            0 => t == required[0],
            1 => t == required[1],
            _ => cv_is_a(t, optional) && cols.iter().all(|c| c.array_type != t),
        };
        if !ok {
            break;
        }
        cols.push(ArrayCol {
            array_type: t,
            unit: u,
            f32: precision_of(config, t) == Precision::Bits32,
            column: column_name(t),
            sorting_rank: (cols.is_empty()).then_some(1),
        });
    }
    (cols.len() >= 2).then_some(cols)
}

// ---------------------------------------------------------------------------------------------
// The writer
// ---------------------------------------------------------------------------------------------

struct SpectrumTable {
    index: Vec<Option<u64>>,
    id: Vec<Option<String>>,
    time: Vec<Option<f64>>,
    promo: PromoCols,
    scan_list_promo: PromoCols,
    n_points: Vec<Option<u64>>,
    n_peaks: Vec<Option<u64>>,
    dp: Vec<Option<String>>,
    params: Vec<Vec<MzParam>>,
    scan_list_params: Vec<Vec<MzParam>>,
    aux: AuxCol,
    spot_id: Vec<Option<String>>,
    source_file: Vec<Option<String>>,
    default_array_length: Vec<Option<u64>>,
    order: Vec<Option<Vec<i32>>>,
    types: Vec<Option<Vec<String>>>,
    groups: Vec<Option<Vec<String>>>,
}

struct ScanTable {
    source_index: Vec<Option<u64>>,
    scan_index: Vec<Option<u64>>,
    promo: PromoCols,
    ic: Vec<Option<u32>>,
    reference: Vec<Option<String>>,
    external: Vec<Option<String>>,
    source_file: Vec<Option<String>>,
    params: Vec<Vec<MzParam>>,
    window_counts: Vec<usize>,
    windows: PromoCols,
    window_params: Vec<Vec<MzParam>>,
    order: Vec<Option<Vec<i32>>>,
    types: Vec<Option<Vec<String>>>,
    groups: Vec<Option<Vec<String>>>,
}

struct ChromatogramTable {
    index: Vec<Option<u64>>,
    id: Vec<Option<String>>,
    promo: PromoCols,
    dp: Vec<Option<String>>,
    n_points: Vec<Option<u64>>,
    params: Vec<Vec<MzParam>>,
    aux: AuxCol,
    time_unit: Vec<Option<String>>,
    default_array_length: Vec<Option<u64>>,
    order: Vec<Option<Vec<i32>>>,
    types: Vec<Option<Vec<String>>>,
    groups: Vec<Option<Vec<String>>>,
}

/// Writes `msd` as an mzPeak archive (a stored ZIP) to `out`.
pub fn write_mzpeak(
    msd: &MSData,
    out: &mut dyn Write,
    config: &WriteConfig,
    progress: &mut dyn Progress,
) -> Result<()> {
    let tmp_root = match std::env::var_os("TMPDIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => std::env::temp_dir(),
    };
    let tmp = tempfile::Builder::new()
        .prefix(".msc-mzpeak-")
        .tempdir_in(tmp_root)?;
    let dir = tmp.path();

    let mut data = SignalWriter::new(dir, "spectrum", "spectra_data.parquet", "data_arrays");
    let mut peaks = SignalWriter::new(dir, "spectrum", "spectra_peaks.parquet", "peaks");
    let mut chrom_data = SignalWriter::new(
        dir,
        "chromatogram",
        "chromatograms_data.parquet",
        "data_arrays",
    );

    let mut st = SpectrumTable {
        index: Vec::new(),
        id: Vec::new(),
        time: Vec::new(),
        promo: PromoCols::new(tables::SPECTRUM),
        scan_list_promo: PromoCols::new(tables::SCAN_LIST),
        n_points: Vec::new(),
        n_peaks: Vec::new(),
        dp: Vec::new(),
        params: Vec::new(),
        scan_list_params: Vec::new(),
        aux: AuxCol::default(),
        spot_id: Vec::new(),
        source_file: Vec::new(),
        default_array_length: Vec::new(),
        order: Vec::new(),
        types: Vec::new(),
        groups: Vec::new(),
    };
    let mut scans = ScanTable {
        source_index: Vec::new(),
        scan_index: Vec::new(),
        promo: PromoCols::new(tables::SCAN),
        ic: Vec::new(),
        reference: Vec::new(),
        external: Vec::new(),
        source_file: Vec::new(),
        params: Vec::new(),
        window_counts: Vec::new(),
        windows: PromoCols::new(tables::SCAN_WINDOW),
        window_params: Vec::new(),
        order: Vec::new(),
        types: Vec::new(),
        groups: Vec::new(),
    };
    let mut precursors = PrecursorTable::new();
    let mut selected = SelectedIonTable::new();
    let mut products = ProductTable::new();
    let mut ids: std::collections::HashMap<String, u64> = std::collections::HashMap::new();

    if let Some(list) = &msd.run.spectrum_list_ptr {
        let size = list.size();
        // spectra are read ahead on worker threads and consumed strictly in index order, so the
        // archive is the same for every thread count (rawbridge_msdata::model::workers)
        let threads = if config.use_worker_threads {
            config.worker_threads.max(1)
        } else {
            1
        };
        rawbridge_msdata::model::workers::with_spectra(
            list.as_ref(),
            threads,
            |s| s,
            |fetch| -> Result<()> {
                let mut skipped = 0usize;
                for i in 0..size {
                    if !progress.update(i, size, "writing spectra") {
                        break;
                    }
                    let s = match fetch(i) {
                        Ok(s) => s,
                        Err(_) if config.continue_on_error => {
                            skipped += 1;
                            continue;
                        }
                        Err(e) => return Err(e.into()),
                    };
                    let index = (i - skipped) as u64;
                    ids.entry(s.identity.id.clone()).or_insert(index);
                    add_spectrum(
                        msd,
                        &s,
                        index,
                        config,
                        &mut st,
                        &mut scans,
                        &mut precursors,
                        &mut selected,
                        &mut products,
                        &mut data,
                        &mut peaks,
                    )?;
                }
                Ok(())
            },
        )?;
    }

    let mut ct = ChromatogramTable {
        index: Vec::new(),
        id: Vec::new(),
        promo: PromoCols::new(tables::CHROMATOGRAM),
        dp: Vec::new(),
        n_points: Vec::new(),
        params: Vec::new(),
        aux: AuxCol::default(),
        time_unit: Vec::new(),
        default_array_length: Vec::new(),
        order: Vec::new(),
        types: Vec::new(),
        groups: Vec::new(),
    };
    let mut chrom_precursors = PrecursorTable::new();
    let mut chrom_selected = SelectedIonTable::new();
    let mut chrom_products = ProductTable::new();
    let mut chrom_ids: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    if let Some(list) = &msd.run.chromatogram_list_ptr {
        let size = list.size();
        let mut skipped = 0usize;
        for i in 0..size {
            if !progress.update(i, size, "writing chromatograms") {
                break;
            }
            let c = match list.chromatogram(i, true) {
                Ok(c) => c,
                Err(_) if config.continue_on_error => {
                    skipped += 1;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let index = (i - skipped) as u64;
            chrom_ids.entry(c.identity.id.clone()).or_insert(index);
            add_chromatogram(
                &c,
                index,
                config,
                &mut ct,
                &mut chrom_precursors,
                &mut chrom_selected,
                &mut chrom_products,
                &mut chrom_data,
            )?;
        }
    }

    let header = meta::build(
        msd,
        &[(
            "msconvert_rs_mzpeak".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
        )],
    );
    let header_kv: Vec<(String, String)> = header
        .as_object()
        .expect("object")
        .iter()
        .filter(|(k, _)| k.as_str() != "version" && k.as_str() != "cv_list")
        .map(|(k, v)| (k.clone(), v.to_string()))
        .collect();

    let mut members: Vec<Member> = Vec::new();
    members.extend(data.finish()?);
    members.extend(peaks.finish()?);

    // spectra_metadata.parquet
    let n_spectra = st.index.len();
    let mut cols: Vec<(String, Col)> = vec![
        ("index".into(), Col::U64(st.index)),
        ("id".into(), Col::LStr(st.id)),
        ("time".into(), Col::F64(st.time)),
    ];
    cols.extend(st.promo.into_cols());
    cols.extend(st.scan_list_promo.into_cols());
    let (aux_list, aux_n) = st.aux.into_cols();
    cols.extend([
        ("number_of_data_points".into(), Col::U64(st.n_points)),
        ("number_of_peaks".into(), Col::U64(st.n_peaks)),
        ("data_processing_id".into(), Col::LStr(st.dp)),
        ("parameters".into(), Col::Params(st.params)),
        ("auxiliary_arrays".into(), aux_list),
        ("number_of_auxiliary_arrays".into(), aux_n),
        (
            "opt_scan_list_parameters".into(),
            Col::Params(st.scan_list_params),
        ),
        ("opt_spot_id".into(), Col::LStr(st.spot_id)),
        ("opt_source_file_id".into(), Col::LStr(st.source_file)),
        (
            "opt_default_array_length".into(),
            Col::U64(st.default_array_length),
        ),
        ("opt_param_order".into(), Col::ListI32(st.order)),
        ("opt_user_param_types".into(), Col::ListStr(st.types)),
        ("opt_param_group_refs".into(), Col::ListStr(st.groups)),
    ]);
    let mut mapping = tables::mappings(tables::SPECTRUM, "");
    mapping.extend(tables::mappings(tables::SCAN_LIST, ""));
    mapping.push(tables::mapping(
        MS_number_of_data_points,
        "number_of_data_points",
    ));
    mapping.push(tables::mapping(MS_number_of_peaks, "number_of_peaks"));
    mapping.extend([
        tables::opt_mapping(
            "opt_scan_list_parameters",
            "msconvert-rs: mzML scanList parameters",
        ),
        tables::opt_mapping("opt_spot_id", "msconvert-rs: mzML spectrum spotID"),
        tables::opt_mapping(
            "opt_source_file_id",
            "msconvert-rs: mzML spectrum sourceFileRef",
        ),
        tables::opt_mapping(
            "opt_default_array_length",
            "msconvert-rs: mzML defaultArrayLength when it differs from the stored point count",
        ),
    ]);
    mapping.extend(tables::sidecar_mappings(""));
    let mut kv = header_kv.clone();
    kv.push(("spectrum_count".into(), n_spectra.to_string()));
    members.push(write_table(
        dir,
        "spectra_metadata.parquet",
        "spectrum",
        "metadata",
        cols,
        mapping,
        kv,
    )?);

    // scans
    let mut cols: Vec<(String, Col)> = vec![
        ("source_index".into(), Col::U64(scans.source_index)),
        ("scan_index".into(), Col::U64(scans.scan_index)),
    ];
    cols.extend(scans.promo.into_cols());
    let mut window_children = scans.windows.into_cols();
    window_children.push(("parameters".into(), Col::Params(scans.window_params)));
    cols.extend([
        ("instrument_configuration_id".into(), Col::U32(scans.ic)),
        ("spectrum_reference".into(), Col::LStr(scans.reference)),
        ("parameters".into(), Col::Params(scans.params)),
        (
            "scan_windows".into(),
            Col::ListStruct(scans.window_counts, window_children),
        ),
        ("opt_external_spectrum_id".into(), Col::LStr(scans.external)),
        ("opt_source_file_id".into(), Col::LStr(scans.source_file)),
        ("opt_param_order".into(), Col::ListI32(scans.order)),
        ("opt_user_param_types".into(), Col::ListStr(scans.types)),
        ("opt_param_group_refs".into(), Col::ListStr(scans.groups)),
    ]);
    let mut mapping = tables::mappings(tables::SCAN, "");
    mapping.extend(tables::mappings(tables::SCAN_WINDOW, "scan_windows."));
    mapping.extend([
        tables::opt_mapping(
            "opt_external_spectrum_id",
            "msconvert-rs: mzML scan externalSpectrumID",
        ),
        tables::opt_mapping(
            "opt_source_file_id",
            "msconvert-rs: mzML scan sourceFileRef",
        ),
    ]);
    mapping.extend(tables::sidecar_mappings(""));
    members.push(write_table(
        dir,
        "spectra_metadata_scans.parquet",
        "spectrum",
        "scans",
        cols,
        mapping,
        Vec::new(),
    )?);

    let lookup = |id: &str| ids.get(id).copied();
    members.push(write_table(
        dir,
        "spectra_metadata_precursors.parquet",
        "spectrum",
        "precursors",
        precursors.into_cols(&lookup),
        PrecursorTable::mapping(),
        Vec::new(),
    )?);
    members.push(write_table(
        dir,
        "spectra_metadata_selected_ions.parquet",
        "spectrum",
        "selected_ions",
        selected.into_cols(&lookup),
        SelectedIonTable::mapping(),
        Vec::new(),
    )?);
    if !products.source_index.is_empty() {
        members.push(write_table(
            dir,
            "spectra_metadata_products.parquet",
            "spectrum",
            "products",
            products.into_cols(),
            ProductTable::mapping(),
            Vec::new(),
        )?);
    }

    // chromatograms
    members.extend(chrom_data.finish()?);
    let n_chrom = ct.index.len();
    let mut cols: Vec<(String, Col)> = vec![
        ("index".into(), Col::U64(ct.index)),
        ("id".into(), Col::LStr(ct.id)),
    ];
    cols.extend(ct.promo.into_cols());
    let (aux_list, aux_n) = ct.aux.into_cols();
    cols.extend([
        ("data_processing_id".into(), Col::LStr(ct.dp)),
        ("number_of_data_points".into(), Col::U64(ct.n_points)),
        ("parameters".into(), Col::Params(ct.params)),
        ("auxiliary_arrays".into(), aux_list),
        ("number_of_auxiliary_arrays".into(), aux_n),
        ("opt_time_unit".into(), Col::Str(ct.time_unit)),
        (
            "opt_default_array_length".into(),
            Col::U64(ct.default_array_length),
        ),
        ("opt_param_order".into(), Col::ListI32(ct.order)),
        ("opt_user_param_types".into(), Col::ListStr(ct.types)),
        ("opt_param_group_refs".into(), Col::ListStr(ct.groups)),
    ]);
    let mut mapping = tables::mappings(tables::CHROMATOGRAM, "");
    mapping.push(tables::mapping(
        MS_number_of_data_points,
        "number_of_data_points",
    ));
    mapping.extend([
        tables::opt_mapping(
            "opt_time_unit",
            "msconvert-rs: unit of the source time array when not minutes (stored in minutes)",
        ),
        tables::opt_mapping(
            "opt_default_array_length",
            "msconvert-rs: mzML defaultArrayLength when it differs from the stored point count",
        ),
    ]);
    mapping.extend(tables::sidecar_mappings(""));
    let mut kv = header_kv;
    kv.push(("chromatogram_count".into(), n_chrom.to_string()));
    members.push(write_table(
        dir,
        "chromatograms_metadata.parquet",
        "chromatogram",
        "metadata",
        cols,
        mapping,
        kv,
    )?);
    let chrom_lookup = |id: &str| chrom_ids.get(id).copied();
    members.push(write_table(
        dir,
        "chromatograms_metadata_precursors.parquet",
        "chromatogram",
        "precursors",
        chrom_precursors.into_cols(&chrom_lookup),
        PrecursorTable::mapping(),
        Vec::new(),
    )?);
    members.push(write_table(
        dir,
        "chromatograms_metadata_selected_ions.parquet",
        "chromatogram",
        "selected_ions",
        chrom_selected.into_cols(&chrom_lookup),
        SelectedIonTable::mapping(),
        Vec::new(),
    )?);
    if !chrom_products.source_index.is_empty() {
        members.push(write_table(
            dir,
            "chromatograms_metadata_products.parquet",
            "chromatogram",
            "products",
            chrom_products.into_cols(),
            ProductTable::mapping(),
            Vec::new(),
        )?);
    }

    let index = json!({
        "files": members.iter().map(|m| json!({
            "name": m.name,
            "entity_type": m.entity_type,
            "data_kind": m.data_kind,
            "column_mapping": m.mapping,
            "parameters": [],
            "checksum": m.sha512,
        })).collect::<Vec<_>>(),
        "metadata": header,
    });
    let index_text = serde_json::to_string_pretty(&index).map_err(perr)?;

    let mut zip = ZipOut::new(out);
    for m in &members {
        let mut f = std::io::BufReader::with_capacity(1 << 20, File::open(&m.path)?);
        zip.add(&m.name, m.crc, m.len, &mut f)?;
    }
    zip.add_bytes("mzpeak_index.json", index_text.as_bytes())?;
    zip.finish()?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn add_spectrum(
    msd: &MSData,
    s: &Spectrum,
    index: u64,
    config: &WriteConfig,
    st: &mut SpectrumTable,
    scans: &mut ScanTable,
    precursors: &mut PrecursorTable,
    selected: &mut SelectedIonTable,
    products: &mut ProductTable,
    data: &mut SignalWriter,
    peaks: &mut SignalWriter,
) -> Result<()> {
    let mut types = TypeSink::default();
    let mut order = OrderSink::default();
    st.index.push(Some(index));
    st.id.push(Some(s.identity.id.clone()));
    let (v, rest) = split_container(&s.params, tables::SPECTRUM, &mut types, &mut order);
    st.promo.push(v);
    st.params.push(rest);
    let (v, rest) = split_container(
        &s.scan_list.params,
        tables::SCAN_LIST,
        &mut types,
        &mut order,
    );
    st.scan_list_promo.push(v);
    st.scan_list_params.push(rest);
    st.dp
        .push(s.data_processing_ptr.as_ref().map(|d| d.id.clone()));
    st.spot_id.push(non_empty(&s.identity.spot_id));
    st.source_file
        .push(s.source_file_ptr.as_ref().map(|f| f.id.clone()));

    // signal
    let centroid = s.params.has_cv_param(MS_centroid_spectrum);
    let sink = if centroid { peaks } else { data };
    if sink.cols.is_none()
        && let Some(cols) = columns_from(
            &s.binary_data_array_ptrs,
            [MS_m_z_array, MS_intensity_array],
            MS_ion_mobility_array,
            config,
        )
    {
        sink.open(cols)?;
    }
    let plan = match &sink.cols {
        Some(cols) => plan(&s.binary_data_array_ptrs, cols, s.default_array_length),
        None => Plan {
            columns: None,
            aux: s
                .binary_data_array_ptrs
                .iter()
                .map(|a| a.as_ref())
                .collect(),
        },
    };
    let stored = plan.columns.as_ref().map(|(n, _)| *n as u64);
    if let Some((n, chosen)) = plan.columns {
        let arrays: Vec<Option<Vec<f64>>> =
            chosen.iter().map(|a| a.map(|a| a.data.clone())).collect();
        sink.push(index, n, &arrays)?;
    }
    if centroid {
        st.n_points.push(None);
        st.n_peaks.push(stored);
    } else {
        st.n_points.push(stored);
        st.n_peaks.push(None);
    }
    let dal = s.default_array_length as u64;
    st.default_array_length
        .push((dal != stored.unwrap_or(0)).then_some(dal));
    let mut aux: Vec<Aux> = plan
        .aux
        .iter()
        .map(|a| aux_float(a, config, &mut types, &mut order))
        .collect();
    aux.extend(
        s.integer_data_array_ptrs
            .iter()
            .map(|a| aux_int(a, &mut types, &mut order)),
    );
    st.aux.push_row(aux);
    st.order.push(order.finish());
    let (t, g) = types.finish();
    st.types.push(t);
    st.groups.push(g);

    // scans
    let mut time = None;
    for scan in &s.scan_list.scans {
        let mut types = TypeSink::default();
        let mut order = OrderSink::default();
        let n = scans.source_index.len() as u64;
        scans.source_index.push(Some(index));
        scans.scan_index.push(Some(n));
        let (v, rest) = split_container(&scan.params, tables::SCAN, &mut types, &mut order);
        if time.is_none()
            && let Some(PromoValue::Float(t)) = &v[0]
        {
            time = Some(*t);
        }
        scans.promo.push(v);
        scans.params.push(rest);
        scans.ic.push(
            scan.instrument_configuration_ptr
                .as_ref()
                .and_then(|ic| meta::ic_index(msd, &ic.id)),
        );
        scans.reference.push(non_empty(&scan.spectrum_id));
        scans.external.push(non_empty(&scan.external_spectrum_id));
        scans
            .source_file
            .push(scan.source_file_ptr.as_ref().map(|f| f.id.clone()));
        scans.window_counts.push(scan.scan_windows.len());
        for w in &scan.scan_windows {
            let (v, rest) = split_container(&w.params, tables::SCAN_WINDOW, &mut types, &mut order);
            scans.windows.push(v);
            scans.window_params.push(rest);
        }
        scans.order.push(order.finish());
        let (t, g) = types.finish();
        scans.types.push(t);
        scans.groups.push(g);
    }
    st.time.push(time);

    for (k, p) in s.precursors.iter().enumerate() {
        precursors.push(index, k as u32, p, selected);
    }
    for p in &s.products {
        products.push(index, p);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn add_chromatogram(
    c: &Chromatogram,
    index: u64,
    config: &WriteConfig,
    ct: &mut ChromatogramTable,
    precursors: &mut PrecursorTable,
    selected: &mut SelectedIonTable,
    products: &mut ProductTable,
    sink: &mut SignalWriter,
) -> Result<()> {
    let mut types = TypeSink::default();
    let mut order = OrderSink::default();
    ct.index.push(Some(index));
    ct.id.push(Some(c.identity.id.clone()));
    let (v, rest) = split_container(&c.params, tables::CHROMATOGRAM, &mut types, &mut order);
    ct.promo.push(v);
    ct.params.push(rest);
    ct.dp
        .push(c.data_processing_ptr.as_ref().map(|d| d.id.clone()));

    // time is stored in minutes: seconds are converted (and recorded), other units go auxiliary
    let time_factor = |a: &BinaryDataArray| -> Option<(f64, Option<String>)> {
        let (t, u) = plain_array(a)?;
        if t != MS_time_array {
            return None;
        }
        if u == UO_minute {
            Some((1.0, None))
        } else if u == UO_second {
            Some((1.0 / 60.0, curie(UO_second)))
        } else {
            None
        }
    };
    // a converted view of the arrays: the time array relabelled in minutes
    let first_factor = c
        .binary_data_array_ptrs
        .first()
        .and_then(|a| time_factor(a));
    let converted: Vec<BinaryDataArrayPtr> = c
        .binary_data_array_ptrs
        .iter()
        .enumerate()
        .map(|(k, a)| {
            if k == 0
                && let Some((f, Some(_))) = &first_factor
            {
                let mut b = (**a).clone();
                for x in &mut b.data {
                    *x *= f;
                }
                b.params.cv_params[0].units = UO_minute;
                Arc::new(b)
            } else {
                a.clone()
            }
        })
        .collect();
    let arrays: &[BinaryDataArrayPtr] = if first_factor.is_some() {
        &converted
    } else {
        &c.binary_data_array_ptrs
    };
    if sink.cols.is_none()
        && first_factor.is_some()
        && let Some(mut cols) = columns_from(
            arrays,
            [MS_time_array, MS_intensity_array],
            MS_binary_data_array,
            config,
        )
    {
        cols.truncate(2);
        cols[0].f32 = precision_of(config, MS_time_array) == Precision::Bits32;
        sink.open(cols)?;
    }
    let p = match (&sink.cols, &first_factor) {
        (Some(cols), Some(_)) => plan(arrays, cols, c.default_array_length),
        _ => Plan {
            columns: None,
            aux: Vec::new(),
        },
    };
    let stored = p.columns.as_ref().map(|(n, _)| *n as u64);
    let aux_arrays: Vec<&BinaryDataArray> = if p.columns.is_some() {
        p.aux.clone()
    } else {
        c.binary_data_array_ptrs
            .iter()
            .map(|a| a.as_ref())
            .collect()
    };
    if let Some((n, chosen)) = &p.columns {
        let arrays: Vec<Option<Vec<f64>>> =
            chosen.iter().map(|a| a.map(|a| a.data.clone())).collect();
        sink.push(index, *n, &arrays)?;
        ct.time_unit
            .push(first_factor.as_ref().and_then(|(_, u)| u.clone()));
    } else {
        ct.time_unit.push(None);
    }
    ct.n_points.push(stored);
    let dal = c.default_array_length as u64;
    ct.default_array_length
        .push((dal != stored.unwrap_or(0)).then_some(dal));
    let mut aux: Vec<Aux> = aux_arrays
        .iter()
        .map(|a| aux_float(a, config, &mut types, &mut order))
        .collect();
    aux.extend(
        c.integer_data_array_ptrs
            .iter()
            .map(|a| aux_int(a, &mut types, &mut order)),
    );
    ct.aux.push_row(aux);
    ct.order.push(order.finish());
    let (t, g) = types.finish();
    ct.types.push(t);
    ct.groups.push(g);

    if !c.precursor.empty() {
        precursors.push(index, 0, &c.precursor, selected);
    }
    if !c.product.empty() {
        products.push(index, &c.product);
    }
    Ok(())
}
