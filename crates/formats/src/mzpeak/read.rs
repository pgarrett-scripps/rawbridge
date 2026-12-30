//! The mzPeak reader: members are resolved through `mzpeak_index.json`, metadata tables are
//! read eagerly, and point-layout signal data is decoded one row group at a time when a
//! spectrum or chromatogram is requested.

use crate::mzpeak::arrowx::*;
use crate::mzpeak::meta;
use crate::mzpeak::params::*;
use crate::mzpeak::tables;
use crate::mzpeak::zip::{FileSlice, list_members};
use arrow_array::cast::AsArray;
use arrow_array::types::{Float32Type, Float64Type};
use arrow_array::{Array, ArrayRef, RecordBatch};
use arrow_schema::DataType;
use parquet::arrow::arrow_reader::{
    ArrowReaderMetadata, ArrowReaderOptions, ParquetRecordBatchReaderBuilder,
};
use rawbridge_cv::*;
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::model::*;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

fn perr(e: impl std::fmt::Display) -> Error {
    Error::Malformed(format!("[mzPeak] {e}"))
}

/// The members of an archive (ZIP or unpacked directory).
pub struct Archive {
    /// With the CRC-32 a ZIP archive states.
    members: HashMap<String, (FileSlice, Option<u32>)>,
}

impl Archive {
    /// Opens a packed (ZIP) or unpacked (directory) archive.
    pub fn open(path: &Path) -> Result<Archive> {
        let mut members = HashMap::new();
        if path.is_dir() {
            for e in std::fs::read_dir(path)? {
                let e = e?;
                if e.file_type()?.is_file() {
                    let len = e.metadata()?.len();
                    let f = Arc::new(File::open(e.path())?);
                    members.insert(
                        e.file_name().to_string_lossy().into_owned(),
                        (FileSlice::new(f, 0, len), None),
                    );
                }
            }
        } else {
            let list = list_members(path)?;
            let f = Arc::new(File::open(path)?);
            for m in list {
                let slice = FileSlice::new(f.clone(), m.start, m.len);
                members.insert(m.name, (slice, Some(m.crc)));
            }
        }
        if !members.contains_key("mzpeak_index.json") {
            return Err(Error::Malformed(
                "[mzPeak] archive has no mzpeak_index.json".into(),
            ));
        }
        Ok(Archive { members })
    }

    /// True iff `path` looks like an mzPeak archive.
    pub fn is_mzpeak(path: &Path) -> bool {
        if path.is_dir() {
            return path.join("mzpeak_index.json").is_file();
        }
        list_members(path).is_ok_and(|m| m.iter().any(|m| m.name == "mzpeak_index.json"))
    }

    /// A member that is read whole when the archive is opened; its CRC-32 is checked here.
    fn member(&self, name: &str) -> Result<FileSlice> {
        let (slice, crc) = self.signal_member(name)?;
        check_crc(name, &slice, crc)?;
        Ok(slice)
    }

    /// A member of signal data, which may have many gigabytes: [`Points`] checks its CRC-32 before
    /// the first spectrum or chromatogram is read from it.
    fn signal_member(&self, name: &str) -> Result<(FileSlice, Option<u32>)> {
        self.members
            .get(name)
            .cloned()
            .ok_or_else(|| Error::Malformed(format!("[mzPeak] index lists missing member {name}")))
    }
}

fn check_crc(name: &str, slice: &FileSlice, crc: Option<u32>) -> Result<()> {
    crc.map_or(Ok(()), |crc| {
        slice
            .check(crc)
            .map_err(|e| perr(format!("member {name}: {e}")))
    })
}

/// A Parquet member with its metadata loaded.
struct Table {
    slice: FileSlice,
    meta: ArrowReaderMetadata,
}

impl Table {
    fn open(slice: FileSlice) -> Result<Table> {
        let meta = ArrowReaderMetadata::load(&slice, ArrowReaderOptions::new()).map_err(perr)?;
        Ok(Table { slice, meta })
    }

    fn kv(&self, key: &str) -> Option<String> {
        self.meta
            .metadata()
            .file_metadata()
            .key_value_metadata()?
            .iter()
            .find(|kv| kv.key == key)
            .and_then(|kv| kv.value.clone())
    }

    fn batches(&self, row_groups: Option<Vec<usize>>) -> Result<Vec<RecordBatch>> {
        let mut b = ParquetRecordBatchReaderBuilder::new_with_metadata(
            self.slice.clone(),
            self.meta.clone(),
        )
        .with_batch_size(1 << 16);
        if let Some(rg) = row_groups {
            b = b.with_row_groups(rg);
        }
        let reader = b.build().map_err(perr)?;
        reader
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(perr)
    }
}

/// Row cursor over all batches of a metadata table.
struct Rows {
    batches: Vec<RecordBatch>,
    groups: Vec<ParamGroupPtr>,
}

impl Rows {
    fn read(t: &Table, groups: &[ParamGroupPtr]) -> Result<Rows> {
        Ok(Rows {
            batches: t.batches(None)?,
            groups: groups.to_vec(),
        })
    }

    /// Calls `f(batch, row)` for every row in order.
    fn each(&self, mut f: impl FnMut(&Cols, usize) -> Result<()>) -> Result<()> {
        for b in &self.batches {
            let cols = Cols(b, &self.groups);
            for i in 0..b.num_rows() {
                f(&cols, i)?;
            }
        }
        Ok(())
    }
}

/// Column access by path within one batch.
struct Cols<'a>(&'a RecordBatch, &'a [ParamGroupPtr]);

impl Cols<'_> {
    fn get(&self, path: &str) -> Option<ArrayRef> {
        let mut parts = path.split('.');
        let mut a = self.0.column_by_name(parts.next()?)?.clone();
        for p in parts {
            a = child(a.as_ref(), p)?;
        }
        Some(a)
    }
    fn u64(&self, path: &str, i: usize) -> Option<u64> {
        self.get(path)
            .and_then(|a| get_i64(a.as_ref(), i))
            .map(|v| v as u64)
    }
    fn str(&self, path: &str, i: usize) -> Option<String> {
        self.get(path).and_then(|a| get_str(a.as_ref(), i))
    }
    fn params(&self, path: &str, i: usize) -> Vec<MzParam> {
        get_params(self.get(path).as_ref(), i)
    }
    fn order(&self, i: usize) -> OrderCursor {
        OrderCursor::new(get_list_i32(self.get("opt_param_order").as_ref(), i))
    }
    fn types(&self, i: usize) -> TypeCursor {
        TypeCursor::new(
            get_list_str(self.get("opt_user_param_types").as_ref(), i),
            get_list_str(self.get("opt_param_group_refs").as_ref(), i),
            self.1,
        )
    }
}

/// Promoted values of row `i` for `specs` under `prefix`.
fn promo_values(c: &Cols, specs: &[Promo], prefix: &str, i: usize) -> Vec<Option<PromoValue>> {
    specs
        .iter()
        .map(|s| {
            let a = c.get(&format!("{prefix}{}", s.column))?;
            match s.kind {
                Kind::Int(..) | Kind::Polarity => get_i64(a.as_ref(), i).map(PromoValue::Int),
                Kind::Float | Kind::F32 => get_f64(a.as_ref(), i).map(PromoValue::Float),
                Kind::Str | Kind::Term => get_str(a.as_ref(), i).map(PromoValue::Str),
                Kind::IonMobility => {
                    let v = get_f64(a.as_ref(), i)?;
                    let t = c
                        .str(&format!("{prefix}ion_mobility_type"), i)
                        .and_then(|t| cvid_of(&t))?;
                    Some(PromoValue::Im(v, t))
                }
            }
        })
        .collect()
}

/// Promoted values from a struct array (list items) at item `k`.
fn promo_values_in(arr: &ArrayRef, specs: &[Promo], k: usize) -> Vec<Option<PromoValue>> {
    specs
        .iter()
        .map(|s| {
            let a = child(arr.as_ref(), s.column)?;
            match s.kind {
                Kind::Int(..) | Kind::Polarity => get_i64(a.as_ref(), k).map(PromoValue::Int),
                Kind::Float | Kind::F32 => get_f64(a.as_ref(), k).map(PromoValue::Float),
                Kind::Str | Kind::Term => get_str(a.as_ref(), k).map(PromoValue::Str),
                Kind::IonMobility => None,
            }
        })
        .collect()
}

fn container(
    c: &Cols,
    specs: &[Promo],
    prefix: &str,
    i: usize,
    types: &mut TypeCursor,
    order: &mut OrderCursor,
) -> ParamContainer {
    let values = promo_values(c, specs, prefix, i);
    let rest = c.params(&format!("{prefix}parameters"), i);
    join_container(specs, &values, &rest, types, order)
}

/// Decodes the auxiliary arrays of row `i`.
fn aux_arrays(
    c: &Cols,
    i: usize,
    dps: &[DataProcessingPtr],
    types: &mut TypeCursor,
    order: &mut OrderCursor,
    floats: &mut Vec<BinaryDataArrayPtr>,
    ints: &mut Vec<IntegerDataArrayPtr>,
) -> Result<()> {
    let Some((items, s, e)) = c
        .get("auxiliary_arrays")
        .and_then(|a| get_list(a.as_ref(), i))
    else {
        return Ok(());
    };
    let data = child(items.as_ref(), "data");
    let name = child(items.as_ref(), "name");
    let data_type = child(items.as_ref(), "data_type");
    let compression = child(items.as_ref(), "compression");
    let params = child(items.as_ref(), "parameters");
    let dp = child(items.as_ref(), "data_processing_id");
    for k in s..e {
        let comp = compression
            .as_ref()
            .and_then(|a| get_str(a.as_ref(), k))
            .unwrap_or_default();
        if comp != "MS:1000576" {
            return Err(Error::Unsupported(format!(
                "[mzPeak] auxiliary array compression {comp} is not supported"
            )));
        }
        let bytes: Vec<u8> = match data.as_ref().and_then(|a| get_list(a.as_ref(), k)) {
            Some((v, a, b)) => (a..b)
                .map(|x| get_i64(v.as_ref(), x).unwrap_or(0) as u8)
                .collect(),
            None => Vec::new(),
        };
        let dt = data_type
            .as_ref()
            .and_then(|a| get_str(a.as_ref(), k))
            .unwrap_or_default();
        // name param: a single struct, read through a one-item view
        let name_param = name.as_ref().and_then(|n| {
            let st = n.as_struct_opt()?;
            let one = single_param(st, k);
            Some(one)
        });
        let mut rest = Vec::new();
        if let Some(p) = &params {
            rest = get_params(Some(p), k);
        }
        let mut pc = plain_container(&rest, types);
        if let Some(np) = name_param
            && np.accession.is_some()
            && let Ok(cv) = to_model(&np, &mut TypeCursor::default())
        {
            let pos = order
                .next()
                .and_then(|o| o.iter().position(|c| *c == 0))
                .unwrap_or(0)
                .min(pc.cv_params.len());
            pc.cv_params.insert(pos, cv);
        } else {
            order.next();
        }
        let dp = dp
            .as_ref()
            .and_then(|a| get_str(a.as_ref(), k))
            .and_then(|id| dps.iter().find(|d| d.id == id).cloned());
        match dt.as_str() {
            "MS:1000523" | "MS:1000521" => {
                let data: Vec<f64> = if dt == "MS:1000523" {
                    bytes
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|b| f64::from_le_bytes(*b))
                        .collect()
                } else {
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b) as f64)
                        .collect()
                };
                floats.push(Arc::new(BinaryDataArray {
                    data_processing_ptr: dp,
                    data,
                    params: pc,
                }));
            }
            "MS:1000522" | "MS:1000519" => {
                let data: Vec<i64> = if dt == "MS:1000522" {
                    bytes
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|b| i64::from_le_bytes(*b))
                        .collect()
                } else {
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| i32::from_le_bytes(*b) as i64)
                        .collect()
                };
                ints.push(Arc::new(IntegerDataArray {
                    data_processing_ptr: dp,
                    data,
                    params: pc,
                }));
            }
            other => {
                return Err(Error::Unsupported(format!(
                    "[mzPeak] auxiliary array data type {other} is not supported"
                )));
            }
        }
    }
    Ok(())
}

/// The parameter in row `k` of a param struct array.
fn single_param(st: &arrow_array::StructArray, k: usize) -> MzParam {
    let value = st.column_by_name("value");
    let slot = |n: &str| value.and_then(|v| child(v.as_ref(), n));
    let v = if let Some(x) = slot("integer").and_then(|a| get_i64(a.as_ref(), k)) {
        PVal::Int(x)
    } else if let Some(x) = slot("float").and_then(|a| get_f64(a.as_ref(), k)) {
        PVal::Float(x)
    } else if let Some(x) = slot("string").and_then(|a| get_str(a.as_ref(), k)) {
        PVal::Str(x)
    } else if let Some(x) = slot("boolean").and_then(|a| get_bool(a.as_ref(), k)) {
        PVal::Bool(x)
    } else {
        PVal::Null
    };
    let s = |n: &str| st.column_by_name(n).and_then(|a| get_str(a.as_ref(), k));
    MzParam {
        accession: s("accession"),
        name: s("name").unwrap_or_default(),
        value: v,
        unit: s("unit"),
    }
}

// ---------------------------------------------------------------------------------------------
// Signal data
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct SignalCol {
    name: String,
    array_type: CVID,
    unit: CVID,
}

struct Decoded {
    first_row: u64,
    cols: Vec<(Vec<f64>, Option<Vec<bool>>)>,
}

/// A point-layout signal file.
struct Points {
    table: Table,
    cols: Vec<SignalCol>,
    /// First row of each row group, plus the total.
    rg_starts: Vec<u64>,
    name: String,
    crc: Option<u32>,
    /// What is wrong with the member, once it has been looked at.
    damage: OnceLock<Option<String>>,
    cache: Mutex<Option<(usize, Arc<Decoded>)>>,
}

impl Points {
    fn open(archive: &Archive, name: &str, entity: &str) -> Result<Points> {
        let (slice, crc) = archive.signal_member(name)?;
        let table = Table::open(slice)?;
        let key = format!("{entity}_array_index");
        let index: Value = serde_json::from_str(
            &table
                .kv(&key)
                .ok_or_else(|| Error::Malformed(format!("[mzPeak] signal file has no {key}")))?,
        )
        .map_err(perr)?;
        let prefix = index.get("prefix").and_then(Value::as_str).unwrap_or("");
        if prefix != "point" {
            return Err(Error::Unsupported(format!(
                "[mzPeak] signal layout \"{prefix}\" is not supported (only the point layout)"
            )));
        }
        let mut cols = Vec::new();
        for e in index
            .get("entries")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default();
            if s("buffer_format") != "point" {
                continue;
            }
            if let Some(t) = e.get("transform").and_then(Value::as_str) {
                return Err(Error::Unsupported(format!(
                    "[mzPeak] array transform {t} is not supported"
                )));
            }
            let path = s("path");
            let name = path.strip_prefix("point.").unwrap_or(path).to_string();
            cols.push(SignalCol {
                name,
                array_type: cvid_of(s("array_type")).unwrap_or(MS_binary_data_array),
                unit: e
                    .get("unit")
                    .and_then(Value::as_str)
                    .and_then(cvid_of)
                    .unwrap_or(CVID_Unknown),
            });
        }
        let md = table.meta.metadata();
        let mut rg_starts = vec![0u64];
        for rg in md.row_groups() {
            let last = *rg_starts.last().expect("non-empty");
            rg_starts.push(last + rg.num_rows() as u64);
        }
        Ok(Points {
            table,
            cols,
            rg_starts,
            name: name.to_string(),
            crc,
            damage: OnceLock::new(),
            cache: Mutex::new(None),
        })
    }

    fn decode(&self, rg: usize) -> Result<Arc<Decoded>> {
        let damage = self.damage.get_or_init(|| {
            let checked = check_crc(&self.name, &self.table.slice, self.crc);
            checked.err().map(|e| e.to_string())
        });
        if let Some(damage) = damage {
            return Err(Error::Malformed(damage.clone()));
        }
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((r, d)) = cache.as_ref()
            && *r == rg
        {
            return Ok(d.clone());
        }
        let batches = self.table.batches(Some(vec![rg]))?;
        let mut cols: Vec<(Vec<f64>, Option<Vec<bool>>)> =
            vec![(Vec::new(), None); self.cols.len()];
        let mut rows = 0usize;
        for b in &batches {
            let point = b.column_by_name("point").ok_or_else(|| {
                Error::Malformed("[mzPeak] signal file has no point group".into())
            })?;
            for (c, col) in self.cols.iter().enumerate() {
                let arr = child(point.as_ref(), &col.name).ok_or_else(|| {
                    Error::Malformed(format!("[mzPeak] signal column {} missing", col.name))
                })?;
                let (vals, valid) = &mut cols[c];
                match arr.data_type() {
                    DataType::Float64 => {
                        vals.extend_from_slice(arr.as_primitive::<Float64Type>().values())
                    }
                    DataType::Float32 => vals.extend(
                        arr.as_primitive::<Float32Type>()
                            .values()
                            .iter()
                            .map(|v| *v as f64),
                    ),
                    _ => {
                        vals.extend((0..arr.len()).map(|k| get_f64(arr.as_ref(), k).unwrap_or(0.0)))
                    }
                }
                if arr.null_count() > 0 || valid.is_some() {
                    let v = valid.get_or_insert_with(|| vec![true; rows]);
                    v.extend((0..arr.len()).map(|k| arr.is_valid(k)));
                }
            }
            rows += b.num_rows();
        }
        let d = Arc::new(Decoded {
            first_row: self.rg_starts[rg],
            cols,
        });
        *cache = Some((rg, d.clone()));
        Ok(d)
    }

    /// Column values of rows `start..start+n`; `None` for a column that is null throughout.
    fn rows(&self, start: u64, n: u64) -> Result<Vec<Option<Vec<f64>>>> {
        let mut out: Vec<Vec<f64>> = vec![Vec::with_capacity(n as usize); self.cols.len()];
        let mut any: Vec<bool> = vec![false; self.cols.len()];
        let end = start + n;
        let mut row = start;
        while row < end {
            let rg = self.rg_starts.partition_point(|s| *s <= row) - 1;
            if rg + 1 >= self.rg_starts.len() {
                return Err(Error::Malformed("[mzPeak] point rows out of range".into()));
            }
            let d = self.decode(rg)?;
            let a = (row - d.first_row) as usize;
            let b = ((end.min(self.rg_starts[rg + 1])) - d.first_row) as usize;
            for (c, (vals, valid)) in d.cols.iter().enumerate() {
                out[c].extend_from_slice(&vals[a..b]);
                any[c] |= valid.as_ref().is_none_or(|v| v[a..b].iter().any(|x| *x));
            }
            row = d.first_row + b as u64;
        }
        Ok(out
            .into_iter()
            .zip(any)
            .map(|(v, a)| (a || n == 0).then_some(v))
            .collect())
    }
}

/// Where an entry's point rows are.
#[derive(Clone, Copy)]
struct PointRef {
    peaks: bool,
    start: u64,
    n: u64,
}

fn point_arrays(
    src: &Points,
    r: PointRef,
    time_factor: f64,
    time_unit: CVID,
) -> Result<Vec<BinaryDataArrayPtr>> {
    let cols = src.rows(r.start, r.n)?;
    let mut out = Vec::new();
    for (c, (col, data)) in src.cols.iter().zip(cols).enumerate() {
        // an empty entry has its two leading (required) arrays
        let Some(mut data) = data.filter(|_| r.n > 0 || c < 2) else {
            continue;
        };
        let mut unit = col.unit;
        if col.array_type == MS_time_array && time_factor != 1.0 {
            for x in &mut data {
                *x /= time_factor;
            }
            unit = time_unit;
        }
        out.push(Arc::new(BinaryDataArray {
            data_processing_ptr: None,
            data,
            params: ParamContainer {
                param_group_ptrs: Vec::new(),
                cv_params: vec![CVParam {
                    cvid: col.array_type,
                    value: String::new(),
                    units: unit,
                }],
                user_params: Vec::new(),
            },
        }));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Lists
// ---------------------------------------------------------------------------------------------

/// Spectrum list over an mzPeak archive.
pub struct SpectrumListMzPeak {
    spectra: Vec<Spectrum>,
    points: Vec<Option<PointRef>>,
    data: Option<Points>,
    peaks: Option<Points>,
    dp: Option<DataProcessingPtr>,
}

impl SpectrumList for SpectrumListMzPeak {
    fn size(&self) -> usize {
        self.spectra.len()
    }
    fn spectrum_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&SpectrumIdentity> {
        self.spectra.get(index).map(|s| &s.identity).ok_or_else(|| {
            rawbridge_msdata::model::Error::runtime("[SpectrumList_mzPeak::spectrum()] Bad index.")
        })
    }
    fn spectrum(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<SpectrumPtr> {
        let t = self.spectra.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::runtime("[SpectrumList_mzPeak::spectrum()] Bad index.")
        })?;
        let mut s = t.clone();
        if !get_binary_data {
            s.binary_data_array_ptrs.clear();
            s.integer_data_array_ptrs.clear();
            return Ok(Arc::new(s));
        }
        if let Some(r) = self.points[index] {
            let src = if r.peaks { &self.peaks } else { &self.data };
            let src = src.as_ref().ok_or_else(|| {
                rawbridge_msdata::model::Error::runtime("[mzPeak] signal file missing")
            })?;
            let mut arrays = point_arrays(src, r, 1.0, CVID_Unknown)
                .map_err(|e| rawbridge_msdata::model::Error::runtime(e.to_string()))?;
            arrays.append(&mut s.binary_data_array_ptrs);
            s.binary_data_array_ptrs = arrays;
        }
        Ok(Arc::new(s))
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }
}

/// Chromatogram list over an mzPeak archive.
pub struct ChromatogramListMzPeak {
    chromatograms: Vec<Chromatogram>,
    points: Vec<Option<(PointRef, CVID)>>,
    data: Option<Points>,
    dp: Option<DataProcessingPtr>,
}

impl ChromatogramList for ChromatogramListMzPeak {
    fn size(&self) -> usize {
        self.chromatograms.len()
    }
    fn chromatogram_identity(
        &self,
        index: usize,
    ) -> rawbridge_msdata::model::Result<&ChromatogramIdentity> {
        self.chromatograms
            .get(index)
            .map(|c| &c.identity)
            .ok_or_else(|| {
                rawbridge_msdata::model::Error::runtime(
                    "[ChromatogramList_mzPeak::chromatogram()] Bad index.",
                )
            })
    }
    fn chromatogram(
        &self,
        index: usize,
        get_binary_data: bool,
    ) -> rawbridge_msdata::model::Result<ChromatogramPtr> {
        let t = self.chromatograms.get(index).ok_or_else(|| {
            rawbridge_msdata::model::Error::runtime(
                "[ChromatogramList_mzPeak::chromatogram()] Bad index.",
            )
        })?;
        let mut c = t.clone();
        if !get_binary_data {
            c.binary_data_array_ptrs.clear();
            c.integer_data_array_ptrs.clear();
            return Ok(Arc::new(c));
        }
        if let Some((r, unit)) = self.points[index] {
            let src = self.data.as_ref().ok_or_else(|| {
                rawbridge_msdata::model::Error::runtime("[mzPeak] signal file missing")
            })?;
            let factor = if unit == UO_second { 1.0 / 60.0 } else { 1.0 };
            let unit = if unit == CVID_Unknown {
                UO_minute
            } else {
                unit
            };
            let mut arrays = point_arrays(src, r, factor, unit)
                .map_err(|e| rawbridge_msdata::model::Error::runtime(e.to_string()))?;
            arrays.append(&mut c.binary_data_array_ptrs);
            c.binary_data_array_ptrs = arrays;
        }
        Ok(Arc::new(c))
    }
    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.dp.clone()
    }
}

// ---------------------------------------------------------------------------------------------
// Assembly
// ---------------------------------------------------------------------------------------------

struct IndexFile {
    name: String,
    entity_type: String,
    data_kind: String,
}

fn find<'a>(files: &'a [IndexFile], entity: &str, kind: &str) -> Option<&'a IndexFile> {
    files
        .iter()
        .find(|f| f.entity_type == entity && f.data_kind == kind)
}

/// A precursor row: source entry, position in its precursor list, precursor entry index.
type PrecursorRow = (u64, Option<u32>, Option<u64>, Precursor);

fn precursor_rows(
    archive: &Archive,
    files: &[IndexFile],
    entity: &str,
    groups: &[ParamGroupPtr],
    source_files: &[SourceFilePtr],
) -> Result<Vec<PrecursorRow>> {
    let mut out = Vec::new();
    let Some(f) = find(files, entity, "precursors") else {
        return Ok(out);
    };
    let rows = Rows::read(&Table::open(archive.member(&f.name)?)?, groups)?;
    rows.each(|c, i| {
        let mut types = c.types(i);
        let mut order = c.order(i);
        let mut p = Precursor::default();
        p.isolation_window.params = container(
            c,
            tables::ISOLATION_WINDOW,
            "isolation_window.",
            i,
            &mut types,
            &mut order,
        );
        p.activation.params = container(
            c,
            tables::ACTIVATION,
            "activation.",
            i,
            &mut types,
            &mut order,
        );
        p.params = plain_container(&c.params("parameters", i), &mut types);
        p.spectrum_id = c.str("precursor_id", i).unwrap_or_default();
        p.external_spectrum_id = c.str("opt_external_spectrum_id", i).unwrap_or_default();
        p.source_file_ptr = c
            .str("opt_source_file_id", i)
            .and_then(|id| source_files.iter().find(|f| f.id == id).cloned());
        let ordinal = c.u64("opt_precursor_ordinal", i).map(|v| v as u32);
        out.push((
            c.u64("source_index", i).unwrap_or(0),
            ordinal,
            c.u64("precursor_index", i),
            p,
        ));
        Ok(())
    })?;
    Ok(out)
}

/// Attaches selected ions to precursors, matching on (source, ordinal) or else
/// (source, precursor index).
fn attach_selected_ions(
    archive: &Archive,
    files: &[IndexFile],
    entity: &str,
    groups: &[ParamGroupPtr],
    precursors: &mut [PrecursorRow],
) -> Result<()> {
    let Some(f) = find(files, entity, "selected_ions") else {
        return Ok(());
    };
    let rows = Rows::read(&Table::open(archive.member(&f.name)?)?, groups)?;
    let mut by_ordinal: HashMap<(u64, u32), usize> = HashMap::new();
    let mut by_index: HashMap<(u64, Option<u64>), usize> = HashMap::new();
    for (k, (src, ord, pidx, _)) in precursors.iter().enumerate() {
        if let Some(o) = ord {
            by_ordinal.entry((*src, *o)).or_insert(k);
        }
        by_index.entry((*src, *pidx)).or_insert(k);
    }
    rows.each(|c, i| {
        let mut types = c.types(i);
        let mut order = c.order(i);
        let params = container(c, tables::SELECTED_ION, "", i, &mut types, &mut order);
        let src = c.u64("source_index", i).unwrap_or(0);
        let target = match c.u64("opt_precursor_ordinal", i) {
            Some(o) => by_ordinal.get(&(src, o as u32)),
            None => by_index.get(&(src, c.u64("precursor_index", i))),
        };
        if let Some(&k) = target {
            precursors[k].3.selected_ions.push(SelectedIon { params });
        }
        Ok(())
    })
}

fn product_rows(
    archive: &Archive,
    files: &[IndexFile],
    entity: &str,
    groups: &[ParamGroupPtr],
) -> Result<Vec<(u64, Product)>> {
    let mut out = Vec::new();
    let Some(f) = find(files, entity, "products") else {
        return Ok(out);
    };
    let rows = Rows::read(&Table::open(archive.member(&f.name)?)?, groups)?;
    rows.each(|c, i| {
        let mut types = c.types(i);
        let mut order = c.order(i);
        let mut p = Product::default();
        p.isolation_window.params = container(
            c,
            tables::ISOLATION_WINDOW,
            "isolation_window.",
            i,
            &mut types,
            &mut order,
        );
        out.push((c.u64("source_index", i).unwrap_or(0), p));
        Ok(())
    })?;
    Ok(out)
}

/// Reads an mzPeak archive (packed or unpacked) into an [`MSData`] with lazy signal access.
pub fn read_mzpeak(path: &Path) -> Result<MSData> {
    let archive = Archive::open(path)?;
    let index: Value =
        serde_json::from_slice(&archive.member("mzpeak_index.json")?.read_all()?).map_err(perr)?;
    let version = index
        .pointer("/metadata/version")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !version.starts_with("0.") && !version.starts_with("1.") {
        return Err(Error::Unsupported(format!(
            "[mzPeak] archive version \"{version}\" is not supported"
        )));
    }
    let files: Vec<IndexFile> = index
        .get("files")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|f| {
            let s = |k: &str| {
                f.get(k)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            IndexFile {
                name: s("name"),
                entity_type: s("entity_type"),
                data_kind: s("data_kind"),
            }
        })
        .collect();
    let header = meta::parse(index.get("metadata").unwrap_or(&Value::Null));
    let mut msd = header.msd;
    let groups_owned = msd.param_group_ptrs.clone();
    let groups = groups_owned.as_slice();
    let source_files = msd.file_description.source_file_ptrs.clone();
    let dps = msd.all_data_processing_ptrs();
    let find_sf =
        |id: Option<String>| id.and_then(|id| source_files.iter().find(|f| f.id == id).cloned());
    let find_dp = |id: Option<String>| id.and_then(|id| dps.iter().find(|d| d.id == id).cloned());

    // ---- spectra
    let mut spectra: Vec<Spectrum> = Vec::new();
    let mut points: Vec<Option<PointRef>> = Vec::new();
    if let Some(f) = find(&files, "spectrum", "metadata") {
        let rows = Rows::read(&Table::open(archive.member(&f.name)?)?, groups)?;
        let (mut data_row, mut peak_row) = (0u64, 0u64);
        rows.each(|c, i| {
            let mut types = c.types(i);
            let mut order = c.order(i);
            let mut s = Spectrum::default();
            s.identity.index = c.u64("index", i).unwrap_or(spectra.len() as u64) as usize;
            s.identity.id = c.str("id", i).unwrap_or_default();
            s.identity.spot_id = c.str("opt_spot_id", i).unwrap_or_default();
            s.params = container(c, tables::SPECTRUM, "", i, &mut types, &mut order);
            let scan_list_values = promo_values(c, tables::SCAN_LIST, "", i);
            let scan_list_rest = c.params("opt_scan_list_parameters", i);
            s.scan_list.params = join_container(
                tables::SCAN_LIST,
                &scan_list_values,
                &scan_list_rest,
                &mut types,
                &mut order,
            );
            s.data_processing_ptr = find_dp(c.str("data_processing_id", i));
            s.source_file_ptr = find_sf(c.str("opt_source_file_id", i));
            let n_points = c.u64("number_of_data_points", i);
            let n_peaks = c.u64("number_of_peaks", i);
            let r = if let Some(n) = n_points.filter(|_| n_peaks.is_none()) {
                let r = PointRef {
                    peaks: false,
                    start: data_row,
                    n,
                };
                data_row += n;
                Some(r)
            } else if let Some(n) = n_peaks {
                let r = PointRef {
                    peaks: true,
                    start: peak_row,
                    n,
                };
                peak_row += n;
                Some(r)
            } else {
                None
            };
            s.default_array_length = c
                .u64("opt_default_array_length", i)
                .or(r.map(|r| r.n))
                .unwrap_or(0) as usize;
            aux_arrays(
                c,
                i,
                &dps,
                &mut types,
                &mut order,
                &mut s.binary_data_array_ptrs,
                &mut s.integer_data_array_ptrs,
            )?;
            points.push(r);
            spectra.push(s);
            Ok(())
        })?;
    }
    let ic_list = msd.instrument_configuration_ptrs.clone();
    if let Some(f) = find(&files, "spectrum", "scans") {
        let rows = Rows::read(&Table::open(archive.member(&f.name)?)?, groups)?;
        rows.each(|c, i| {
            let mut types = c.types(i);
            let mut order = c.order(i);
            let mut scan = Scan {
                params: container(c, tables::SCAN, "", i, &mut types, &mut order),
                ..Default::default()
            };
            scan.instrument_configuration_ptr = c
                .u64("instrument_configuration_id", i)
                .and_then(|k| ic_list.get(k as usize).cloned());
            scan.spectrum_id = c.str("spectrum_reference", i).unwrap_or_default();
            scan.external_spectrum_id = c.str("opt_external_spectrum_id", i).unwrap_or_default();
            scan.source_file_ptr = find_sf(c.str("opt_source_file_id", i));
            if let Some((items, a, b)) = c.get("scan_windows").and_then(|w| get_list(w.as_ref(), i))
            {
                let params = child(items.as_ref(), "parameters");
                for k in a..b {
                    let values = promo_values_in(&items, tables::SCAN_WINDOW, k);
                    let rest = get_params(params.as_ref(), k);
                    scan.scan_windows.push(ScanWindow {
                        params: join_container(
                            tables::SCAN_WINDOW,
                            &values,
                            &rest,
                            &mut types,
                            &mut order,
                        ),
                    });
                }
            }
            let src = c.u64("source_index", i).unwrap_or(0) as usize;
            if let Some(s) = spectra.get_mut(src) {
                s.scan_list.scans.push(scan);
            }
            Ok(())
        })?;
    }
    let mut precursors = precursor_rows(&archive, &files, "spectrum", groups, &source_files)?;
    attach_selected_ions(&archive, &files, "spectrum", groups, &mut precursors)?;
    for (src, _, _, p) in precursors {
        if let Some(s) = spectra.get_mut(src as usize) {
            s.precursors.push(p);
        }
    }
    for (src, p) in product_rows(&archive, &files, "spectrum", groups)? {
        if let Some(s) = spectra.get_mut(src as usize) {
            s.products.push(p);
        }
    }
    let data = match find(&files, "spectrum", "data_arrays") {
        Some(f) => Some(Points::open(&archive, &f.name, "spectrum")?),
        None => None,
    };
    let peaks = match find(&files, "spectrum", "peaks") {
        Some(f) => Some(Points::open(&archive, &f.name, "spectrum")?),
        None => None,
    };
    msd.run.spectrum_list_ptr = Some(Arc::new(SpectrumListMzPeak {
        spectra,
        points,
        data,
        peaks,
        dp: header.spectrum_dp,
    }));

    // ---- chromatograms
    let mut chromatograms: Vec<Chromatogram> = Vec::new();
    let mut cpoints: Vec<Option<(PointRef, CVID)>> = Vec::new();
    if let Some(f) = find(&files, "chromatogram", "metadata") {
        let rows = Rows::read(&Table::open(archive.member(&f.name)?)?, groups)?;
        let mut row = 0u64;
        rows.each(|c, i| {
            let mut types = c.types(i);
            let mut order = c.order(i);
            let mut ch = Chromatogram::default();
            ch.identity.index = c.u64("index", i).unwrap_or(chromatograms.len() as u64) as usize;
            ch.identity.id = c.str("id", i).unwrap_or_default();
            ch.params = container(c, tables::CHROMATOGRAM, "", i, &mut types, &mut order);
            ch.data_processing_ptr = find_dp(c.str("data_processing_id", i));
            let r = c.u64("number_of_data_points", i).map(|n| {
                let r = PointRef {
                    peaks: false,
                    start: row,
                    n,
                };
                row += n;
                let unit = c
                    .str("opt_time_unit", i)
                    .and_then(|u| cvid_of(&u))
                    .unwrap_or(CVID_Unknown);
                (r, unit)
            });
            ch.default_array_length = c
                .u64("opt_default_array_length", i)
                .or(r.map(|(r, _)| r.n))
                .unwrap_or(0) as usize;
            aux_arrays(
                c,
                i,
                &dps,
                &mut types,
                &mut order,
                &mut ch.binary_data_array_ptrs,
                &mut ch.integer_data_array_ptrs,
            )?;
            cpoints.push(r);
            chromatograms.push(ch);
            Ok(())
        })?;
    }
    let mut cprec = precursor_rows(&archive, &files, "chromatogram", groups, &source_files)?;
    attach_selected_ions(&archive, &files, "chromatogram", groups, &mut cprec)?;
    for (src, _, _, p) in cprec {
        if let Some(c) = chromatograms.get_mut(src as usize) {
            c.precursor = p;
        }
    }
    for (src, p) in product_rows(&archive, &files, "chromatogram", groups)? {
        if let Some(c) = chromatograms.get_mut(src as usize) {
            c.product = p;
        }
    }
    let cdata = match find(&files, "chromatogram", "data_arrays") {
        Some(f) => Some(Points::open(&archive, &f.name, "chromatogram")?),
        None => None,
    };
    if !chromatograms.is_empty() || header.chromatogram_dp.is_some() {
        msd.run.chromatogram_list_ptr = Some(Arc::new(ChromatogramListMzPeak {
            chromatograms,
            points: cpoints,
            data: cdata,
            dp: header.chromatogram_dp,
        }));
    }
    Ok(msd)
}
