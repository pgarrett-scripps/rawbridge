//! The HDF5 layer on `hdf5-pure` (pure Rust): reading for mzMLb and mz5, writing for mzMLb.
//!
//! - Reading opens the file with `hdf5-pure`'s streaming backend and checks each dataset
//!   against the file size before reading it (`H5Dataset::open`), so a damaged file cannot
//!   make it allocate more than the file could hold.
//! - Variable-length members (vlen strings and sequences, which every mz5 metadata dataset
//!   has inside its compound types) are resolved here from the global heap
//!   (`H5File::heap_object`): `hdf5-pure` returns their heap ids but not their contents.
//!   A heap id that names no object is an error, never an empty value.
//! - Blosc-compressed datasets (filter 32001, which mzdata can write) are read chunk by chunk
//!   through `hdf5-pure`'s chunk list and decoded with `blosc-decode`; `hdf5-pure` has no
//!   filter plugin hook.
//! - Writing (`SpoolWriter`) keeps each growing dataset in a temporary spool file, then
//!   builds the HDF5 file: `FileBuilder` lays out every dataset empty (chunked, unlimited,
//!   with its filters), and each one is filled from its spool by in-place appends, so memory
//!   stays bounded by a few chunks whatever the file size.

use hdf5_pure::{
    AttrValue, ChunkCacheConfig, CompoundMember, Datatype, DatatypeByteOrder, DeflateLevel,
    FileAccessProperties, FileBuilder, FileLocking, Layout, MaxExtent, SyncPolicy,
    VariableLengthType,
};
use rawbridge_msdata::io::{Error, Result};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

/// HDF5 superblock signature (`\x89HDF\r\n\x1a\n`), the identification check pwiz's
/// `Reader_mzMLb` and `Reader_mz5` start with.
pub const HDF5_SIGNATURE: [u8; 8] = [0x89, 0x48, 0x44, 0x46, 0x0d, 0x0a, 0x1a, 0x0a];

/// HDF5 filter ids handled when chunks are decoded here (Blosc datasets).
const FILTER_DEFLATE: u16 = 1;
const FILTER_SHUFFLE: u16 = 2;
const FILTER_FLETCHER32: u16 = 3;
/// The Blosc filter (registered id 32001).
pub(crate) const FILTER_BLOSC: u16 = 32001;

/// Most bytes one decoded chunk may claim, and the most a chunk may expand by on decoding
/// (deflate's ceiling is about 1032:1).
const MAX_CHUNK_BYTES: u64 = 1 << 30;
const MAX_EXPANSION: u64 = 1100;
/// Nesting limit for datatypes (compound in vlen in compound ...).
const MAX_TYPE_DEPTH: usize = 32;
/// Bytes of global heap collections kept parsed between reads.
const HEAP_CACHE_BYTES: usize = 64 << 20;

fn h5(what: &str, e: impl std::fmt::Display) -> Error {
    Error::Malformed(format!("[HDF5] {what}: {e}"))
}

/// Positioned reads of the raw file (global heap collections, Blosc chunks).
#[derive(Debug)]
struct Raw {
    file: Mutex<std::fs::File>,
    len: u64,
}

impl Raw {
    fn read_at(&self, at: u64, n: u64, what: &str) -> Result<Vec<u8>> {
        let end = at
            .checked_add(n)
            .filter(|&e| e <= self.len)
            .ok_or_else(|| {
                Error::Malformed(format!(
                    "[HDF5] {what}: {n} bytes at {at} lie past the end of the {}-byte file",
                    self.len
                ))
            })?;
        let mut buf = vec![0u8; (end - at) as usize];
        let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(&mut buf)?;
        Ok(buf)
    }
}

/// One parsed global heap collection: object index -> byte range within `bytes`.
#[derive(Debug)]
struct Collection {
    bytes: Vec<u8>,
    objects: HashMap<u16, (usize, usize)>,
}

#[derive(Debug, Default)]
struct HeapCache {
    collections: HashMap<u64, Arc<Collection>>,
    bytes: usize,
}

/// An HDF5 file open for reading.
#[derive(Debug)]
pub(crate) struct H5File {
    file: hdf5_pure::File,
    raw: Arc<Raw>,
    offset_size: usize,
    length_size: usize,
    base: u64,
    heap: Mutex<HeapCache>,
}

impl H5File {
    /// Opens `path`. `chunk_cache` is pwiz's raw-data chunk cache `(bytes, slots)`.
    pub fn open(path: &str, chunk_cache: Option<(usize, usize)>) -> Result<H5File> {
        let fs = std::fs::File::open(path)?;
        let len = fs.metadata()?.len();
        let mut access = FileAccessProperties::new().with_locking(FileLocking::Disabled);
        if let Some((bytes, slots)) = chunk_cache {
            access = access.with_chunk_cache(ChunkCacheConfig::from_h5p_cache(slots, bytes));
        }
        let file = hdf5_pure::File::open_streaming_with_options(path, access)
            .map_err(|e| h5("open", e))?;
        let sb = file.superblock();
        let offset_size = sb.offset_size.get() as usize;
        let length_size = sb.length_size.get() as usize;
        let base = sb.base_address.get();
        if !(1..=8).contains(&offset_size) || !(1..=8).contains(&length_size) {
            return Err(Error::Malformed(format!(
                "[HDF5] unsupported address widths ({offset_size}, {length_size})"
            )));
        }
        Ok(H5File {
            file,
            raw: Arc::new(Raw {
                file: Mutex::new(fs),
                len,
            }),
            offset_size,
            length_size,
            base,
            heap: Mutex::new(HeapCache::default()),
        })
    }

    /// File size in bytes.
    pub fn len(&self) -> u64 {
        self.raw.len
    }

    /// The datasets of the root group, in name order (pwiz lists them by name index).
    pub fn root_names(&self) -> Result<Vec<String>> {
        let mut names = self
            .file
            .root()
            .datasets()
            .map_err(|e| h5("listing the root group", e))?;
        names.sort();
        Ok(names)
    }

    /// Whether the root group has a dataset `name` (pwiz `H5Lexists`, for datasets).
    pub fn exists(&self, name: &str) -> bool {
        self.file.dataset(name).is_ok()
    }

    /// Opens dataset `name`, checking its storage against the file.
    pub fn dataset(&self, name: &str) -> Result<H5Dataset> {
        H5Dataset::open(self, name)
    }

    /// A fixed-length string attribute of dataset `ds`: `None` when absent, the empty string
    /// when it is not a fixed-length string (as the C reader returns). With `type_only`, only
    /// checks that it can be read.
    pub fn string_attribute(
        &self,
        ds: &H5Dataset,
        name: &str,
        type_only: bool,
    ) -> Option<Result<String>> {
        let types = match ds.ds.attr_datatypes() {
            Ok(t) => t,
            Err(e) => return Some(Err(h5("reading attributes", e))),
        };
        let dt = types.get(name)?;
        if type_only {
            return Some(Ok(String::new()));
        }
        if !matches!(dt, Datatype::String { .. }) {
            return Some(Ok(String::new()));
        }
        let attrs = match ds.ds.attrs() {
            Ok(a) => a,
            Err(e) => return Some(Err(h5("reading attributes", e))),
        };
        Some(Ok(match attrs.get(name) {
            Some(v) => attr_text(v).unwrap_or_default(),
            None => String::new(),
        }))
    }

    /// Bytes of global heap object `index` in the collection at `address`.
    pub fn heap_object(&self, address: u64, index: u32) -> Result<Vec<u8>> {
        let coll = self.collection(address)?;
        let index = u16::try_from(index).ok().filter(|&i| i != 0);
        match index.and_then(|i| coll.objects.get(&i)) {
            Some(&(s, e)) => Ok(coll.bytes[s..e].to_vec()),
            None => Err(Error::Malformed(format!(
                "[HDF5] dangling variable-length reference: global heap collection at {address} has no object {}",
                index.map_or(0, u32::from)
            ))),
        }
    }

    fn collection(&self, address: u64) -> Result<Arc<Collection>> {
        if let Some(c) = self
            .heap
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .collections
            .get(&address)
        {
            return Ok(c.clone());
        }
        let at = self.base.checked_add(address).ok_or_else(|| {
            Error::Malformed(format!("[HDF5] global heap address {address} overflows"))
        })?;
        let l = self.length_size;
        let head = self
            .raw
            .read_at(at, 8 + l as u64, "global heap collection")?;
        if &head[..4] != b"GCOL" {
            return Err(Error::Malformed(format!(
                "[HDF5] dangling variable-length reference: no global heap collection at {address}"
            )));
        }
        if head[4] != 1 {
            return Err(Error::Malformed(format!(
                "[HDF5] global heap collection at {address} has version {}",
                head[4]
            )));
        }
        let size = le(&head[8..8 + l]);
        if size < 8 + l as u64 {
            return Err(Error::Malformed(format!(
                "[HDF5] global heap collection at {address} declares {size} bytes"
            )));
        }
        let bytes = self.raw.read_at(at, size, "global heap collection")?;
        let mut objects = HashMap::new();
        let mut p = 8 + l;
        let obj_head = 8 + l;
        while p + obj_head <= bytes.len() {
            let index = u16::from_le_bytes([bytes[p], bytes[p + 1]]);
            if index == 0 {
                break; // free space: the rest of the collection
            }
            let n = le(&bytes[p + 8..p + 8 + l]);
            let start = p + obj_head;
            let end = (start as u64)
                .checked_add(n)
                .filter(|&e| e <= bytes.len() as u64);
            let Some(end) = end else {
                return Err(Error::Malformed(format!(
                    "[HDF5] global heap object {index} at {address} overruns its collection"
                )));
            };
            let end = end as usize;
            objects.insert(index, (start, end));
            p = start + (end - start).div_ceil(8) * 8;
        }
        let coll = Arc::new(Collection { bytes, objects });
        let mut cache = self.heap.lock().unwrap_or_else(|e| e.into_inner());
        if cache.bytes + coll.bytes.len() > HEAP_CACHE_BYTES {
            cache.collections.clear();
            cache.bytes = 0;
        }
        cache.bytes += coll.bytes.len();
        cache.collections.insert(address, coll.clone());
        Ok(coll)
    }

    /// Decodes one stored element of type `dt`, resolving variable-length members.
    pub fn decode(&self, dt: &Datatype, b: &[u8]) -> Result<Value> {
        self.decode_at(dt, b, 0)
    }

    fn decode_at(&self, dt: &Datatype, b: &[u8], depth: usize) -> Result<Value> {
        if depth > MAX_TYPE_DEPTH {
            return Err(Error::Malformed("[HDF5] datatype nested too deeply".into()));
        }
        let need = |n: usize| -> Result<()> {
            if b.len() < n {
                Err(Error::Malformed(format!(
                    "[HDF5] element of {} bytes, datatype needs {n}",
                    b.len()
                )))
            } else {
                Ok(())
            }
        };
        Ok(match dt {
            Datatype::FixedPoint(t) => {
                let n = t.size().get() as usize;
                need(n)?;
                let big = t.byte_order() == DatatypeByteOrder::BigEndian;
                if n > 8 {
                    return Ok(Value::Other(b[..n].to_vec()));
                }
                let raw = if big { be(&b[..n]) } else { le(&b[..n]) };
                if t.layout().signed() {
                    let shift = 64 - 8 * n as u32;
                    Value::Int(((raw << shift) as i64) >> shift)
                } else {
                    Value::UInt(raw)
                }
            }
            Datatype::FloatingPoint(t) => {
                let n = t.size().get() as usize;
                need(n)?;
                let big = t.byte_order() == DatatypeByteOrder::BigEndian;
                let raw = if big { be(&b[..n]) } else { le(&b[..n]) };
                match n {
                    4 => Value::Float(f32::from_bits(raw as u32) as f64),
                    8 => Value::Float(f64::from_bits(raw)),
                    _ => Value::Other(b[..n].to_vec()),
                }
            }
            Datatype::String { size, .. } => {
                let n = *size as usize;
                need(n)?;
                Value::Str(b[..n].to_vec())
            }
            Datatype::Opaque { size, .. } => {
                let n = *size as usize;
                need(n)?;
                Value::Opaque(b[..n].to_vec())
            }
            Datatype::Compound { size, members } => {
                need(*size as usize)?;
                let mut out = Vec::with_capacity(members.len());
                for m in members {
                    out.push((m.name.clone(), self.member(m, b, depth)?));
                }
                Value::Compound(out)
            }
            Datatype::Array {
                base_type,
                dimensions: dims,
            } => {
                let es = stored_size(base_type, self.offset_size)?;
                let count = dims
                    .iter()
                    .try_fold(1u64, |a, &d| a.checked_mul(d as u64))
                    .filter(|&c| c.saturating_mul(es as u64) <= b.len() as u64)
                    .ok_or_else(|| Error::Malformed("[HDF5] array datatype too large".into()))?;
                let mut out = Vec::with_capacity(count as usize);
                for i in 0..count as usize {
                    out.push(self.decode_at(base_type, &b[i * es..(i + 1) * es], depth + 1)?);
                }
                Value::Array(out)
            }
            Datatype::Enumeration { base_type, .. } => self.decode_at(base_type, b, depth + 1)?,
            Datatype::VariableLength(v) => {
                let o = self.offset_size;
                need(4 + o + 4)?;
                let count = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64;
                let address = le(&b[4..4 + o]);
                let index = u32::from_le_bytes([b[4 + o], b[5 + o], b[6 + o], b[7 + o]]);
                let undefined = address == 0 || (o == 8 && address == u64::MAX);
                let bytes = if count == 0 && undefined {
                    Vec::new()
                } else {
                    self.heap_object(address, index)?
                };
                match v {
                    VariableLengthType::String(_) => {
                        let n = (count as usize).min(bytes.len());
                        if (count as usize) > bytes.len() {
                            return Err(Error::Malformed(format!(
                                "[HDF5] variable-length string of {count} bytes in a heap object of {}",
                                bytes.len()
                            )));
                        }
                        Value::VStr(bytes[..n].to_vec())
                    }
                    VariableLengthType::Sequence { element_type } => {
                        let es = stored_size(element_type, o)?;
                        let total = count
                            .checked_mul(es as u64)
                            .filter(|&t| t <= bytes.len() as u64);
                        if total.is_none() {
                            return Err(Error::Malformed(format!(
                                "[HDF5] variable-length sequence of {count} elements in a heap object of {} bytes",
                                bytes.len()
                            )));
                        }
                        let mut out = Vec::with_capacity(count as usize);
                        for i in 0..count as usize {
                            out.push(self.decode_at(
                                element_type,
                                &bytes[i * es..(i + 1) * es],
                                depth + 1,
                            )?);
                        }
                        Value::Seq(out)
                    }
                }
            }
            other => {
                let n = stored_size(other, self.offset_size)?;
                need(n)?;
                Value::Other(b[..n].to_vec())
            }
        })
    }

    fn member(&self, m: &CompoundMember, b: &[u8], depth: usize) -> Result<Value> {
        let start = usize::try_from(m.byte_offset).unwrap_or(usize::MAX);
        let n = stored_size(&m.datatype, self.offset_size)?;
        let slice = start
            .checked_add(n)
            .and_then(|end| b.get(start..end))
            .ok_or_else(|| {
                Error::Malformed(format!(
                    "[HDF5] compound member {} lies outside its element",
                    m.name
                ))
            })?;
        self.decode_at(&m.datatype, slice, depth + 1)
    }
}

/// Bytes one element of `dt` takes in the file (a variable-length element is its length,
/// heap address and object index).
pub(crate) fn stored_size(dt: &Datatype, offset_size: usize) -> Result<usize> {
    match dt {
        Datatype::VariableLength(_) => Ok(4 + offset_size + 4),
        other => Ok(other.type_size() as usize),
    }
}

/// The text of a string attribute value.
pub(crate) fn attr_text(v: &AttrValue) -> Option<String> {
    let s = match v {
        AttrValue::String(s)
        | AttrValue::AsciiString(s)
        | AttrValue::VarLenString(s)
        | AttrValue::VarLenAsciiString(s) => s.clone(),
        AttrValue::StringSized { value, .. } | AttrValue::AsciiStringSized { value, .. } => {
            value.clone()
        }
        _ => return None,
    };
    Some(s.trim_end_matches('\0').to_string())
}

/// An attribute value as a [`Value`].
fn attr_value(v: &AttrValue) -> Value {
    fn arr<T: Copy>(v: &[T], f: impl Fn(T) -> Value) -> Value {
        Value::Array(v.iter().map(|&x| f(x)).collect())
    }
    let s = |x: &String| Value::Str(x.as_bytes().to_vec());
    let vs = |x: &String| Value::VStr(x.as_bytes().to_vec());
    match v {
        AttrValue::F32(x) => Value::Float(*x as f64),
        AttrValue::F64(x) => Value::Float(*x),
        AttrValue::I8(x) => Value::Int(*x as i64),
        AttrValue::I16(x) => Value::Int(*x as i64),
        AttrValue::I32(x) => Value::Int(*x as i64),
        AttrValue::I64(x) => Value::Int(*x),
        AttrValue::U8(x) => Value::UInt(*x as u64),
        AttrValue::U16(x) => Value::UInt(*x as u64),
        AttrValue::U32(x) => Value::UInt(*x as u64),
        AttrValue::U64(x) => Value::UInt(*x),
        AttrValue::F32Array(x) => arr(x, |y| Value::Float(y as f64)),
        AttrValue::F64Array(x) => arr(x, Value::Float),
        AttrValue::I8Array(x) => arr(x, |y| Value::Int(y as i64)),
        AttrValue::I16Array(x) => arr(x, |y| Value::Int(y as i64)),
        AttrValue::I32Array(x) => arr(x, |y| Value::Int(y as i64)),
        AttrValue::I64Array(x) => arr(x, Value::Int),
        AttrValue::U8Array(x) => arr(x, |y| Value::UInt(y as u64)),
        AttrValue::U16Array(x) => arr(x, |y| Value::UInt(y as u64)),
        AttrValue::U32Array(x) => arr(x, |y| Value::UInt(y as u64)),
        AttrValue::U64Array(x) => arr(x, Value::UInt),
        AttrValue::String(x) | AttrValue::AsciiString(x) => s(x),
        AttrValue::StringSized { value, .. } | AttrValue::AsciiStringSized { value, .. } => {
            s(value)
        }
        AttrValue::StringArray(x) | AttrValue::AsciiStringArray(x) => {
            Value::Array(x.iter().map(s).collect())
        }
        AttrValue::StringArraySized { values, .. }
        | AttrValue::AsciiStringArraySized { values, .. } => {
            Value::Array(values.iter().map(s).collect())
        }
        AttrValue::VarLenString(x) | AttrValue::VarLenAsciiString(x) => vs(x),
        AttrValue::VarLenStringArray(x)
        | AttrValue::VarLenAsciiStringArray(x)
        | AttrValue::VarLenAsciiCharArray(x) => Value::Array(x.iter().map(vs).collect()),
        other => Value::Other(format!("{other:?}").into_bytes()),
    }
}

fn le(b: &[u8]) -> u64 {
    b.iter().rev().fold(0u64, |a, &x| (a << 8) | x as u64)
}

fn be(b: &[u8]) -> u64 {
    b.iter().fold(0u64, |a, &x| (a << 8) | x as u64)
}

/// A decoded HDF5 element. Integers keep their signedness, floats are widened to `f64`,
/// strings keep their stored bytes (fixed-length: the whole field).
#[derive(Clone, Debug)]
pub enum Value {
    /// Signed integer.
    Int(i64),
    /// Unsigned integer.
    UInt(u64),
    /// Float (32-bit values widened).
    Float(f64),
    /// Fixed-length string, every stored byte.
    Str(Vec<u8>),
    /// Variable-length string.
    VStr(Vec<u8>),
    /// Variable-length sequence.
    Seq(Vec<Value>),
    /// Compound, members in datatype order.
    Compound(Vec<(String, Value)>),
    /// Fixed-size array.
    Array(Vec<Value>),
    /// Opaque bytes.
    Opaque(Vec<u8>),
    /// Any other class, as stored.
    Other(Vec<u8>),
}

impl PartialEq for Value {
    /// Floats compare by bits (NaN equals NaN), strings by their text up to the first NUL.
    fn eq(&self, other: &Value) -> bool {
        use Value::*;
        match (self, other) {
            (Int(a), Int(b)) => a == b,
            (UInt(a), UInt(b)) => a == b,
            (Float(a), Float(b)) => a.to_bits() == b.to_bits(),
            (Str(a), Str(b)) | (VStr(a), VStr(b)) => cstr(a) == cstr(b),
            (Seq(a), Seq(b)) | (Array(a), Array(b)) => a == b,
            (Compound(a), Compound(b)) => a == b,
            (Opaque(a), Opaque(b)) | (Other(a), Other(b)) => a == b,
            _ => false,
        }
    }
}

fn cstr(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

impl Value {
    /// Member `name` of a compound (`None` for other classes or a missing member).
    pub fn member(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Compound(m) => m.iter().find(|(n, _)| n == name).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The value as an unsigned integer, clipped to `max` as libhdf5's conversions clip
    /// (negative values become 0). Missing or non-integer: 0.
    pub fn uint(v: Option<&Value>, max: u64) -> u64 {
        match v {
            Some(Value::UInt(x)) => (*x).min(max),
            Some(Value::Int(x)) => (*x).max(0) as u64,
            Some(Value::Float(x)) => (*x as u64).min(max),
            _ => 0,
        }
        .min(max)
    }

    /// Text of a string (fixed or variable length) up to the first NUL; empty otherwise.
    pub fn text(v: Option<&Value>) -> String {
        match v {
            Some(Value::Str(b) | Value::VStr(b)) => String::from_utf8_lossy(cstr(b)).into_owned(),
            _ => String::new(),
        }
    }

    /// Bytes of a fixed-length string field (empty otherwise).
    pub fn bytes(v: Option<&Value>) -> &[u8] {
        match v {
            Some(Value::Str(b) | Value::VStr(b)) => b,
            _ => &[],
        }
    }

    /// Elements of a variable-length sequence (empty otherwise).
    pub fn seq(v: Option<&Value>) -> &[Value] {
        match v {
            Some(Value::Seq(s) | Value::Array(s)) => s,
            _ => &[],
        }
    }
}

/// Chunks decoded here rather than by `hdf5-pure` (a Blosc pipeline).
#[derive(Debug)]
struct Manual {
    /// Elements per chunk.
    chunk: u64,
    /// `(first element, file address, stored size, filter mask)`, by first element.
    chunks: Vec<(u64, u64, u64, u32)>,
    /// Filter ids in pipeline order.
    filters: Vec<u16>,
}

/// A rank-1 dataset open for reading.
#[derive(Debug)]
pub(crate) struct H5Dataset {
    name: String,
    ds: hdf5_pure::Dataset,
    dtype: Datatype,
    len: u64,
    elem: usize,
    manual: Option<Manual>,
    raw: Arc<Raw>,
    cache: Mutex<Option<(usize, Arc<Vec<u8>>)>>,
}

impl H5Dataset {
    fn open(file: &H5File, name: &str) -> Result<H5Dataset> {
        let err = |e: hdf5_pure::Error| h5(&format!("dataset {name}"), e);
        let ds = file.file.dataset(name).map_err(err)?;
        let shape = ds.shape().map_err(err)?;
        let len = match shape.as_slice() {
            [] => 1,
            [n] => *n,
            _ => {
                return Err(Error::Malformed(format!(
                    "[HDF5] dataset {name} has shape {shape:?}; expected one dimension"
                )));
            }
        };
        let dtype = ds.datatype().map_err(err)?;
        let elem = stored_size(&dtype, file.offset_size)?;
        if elem == 0 {
            return Err(Error::Malformed(format!(
                "[HDF5] dataset {name} has a zero-sized datatype"
            )));
        }
        let file_len = file.len();
        let too_big = |what: String| {
            Error::Malformed(format!(
                "[HDF5] dataset {name} {what} in a file of {file_len} bytes"
            ))
        };
        let total = len.saturating_mul(elem as u64);
        let filters: Vec<u16> = ds
            .filter_pipeline()
            .map_err(err)?
            .iter()
            .map(|f| f.id().get())
            .collect();
        let mut manual = None;
        match ds.layout().map_err(err)? {
            Layout::Compact { size } => {
                if size > file_len || total > size.max(file_len) {
                    return Err(too_big(format!(
                        "declares {total} bytes of compact storage"
                    )));
                }
            }
            Layout::Contiguous { address, size } => {
                let end = address.map_or(Some(0), |a| a.checked_add(size));
                if end.is_none_or(|e| e > file_len) || total > file_len {
                    return Err(too_big(format!(
                        "declares {size} bytes of contiguous storage"
                    )));
                }
            }
            Layout::Chunked { chunk_shape, .. } => {
                let chunk_elems = chunk_shape
                    .first()
                    .copied()
                    .filter(|&c| c > 0 && chunk_shape.len() <= 2)
                    .ok_or_else(|| too_big(format!("has chunk shape {chunk_shape:?}")))?;
                let chunk_bytes = chunk_shape
                    .iter()
                    .try_fold(elem as u64, |a, &d| a.checked_mul(d))
                    .filter(|&c| c <= MAX_CHUNK_BYTES)
                    .ok_or_else(|| too_big(format!("declares chunks of shape {chunk_shape:?}")))?;
                let chunks = ds.chunks().map_err(err)?;
                let mut stored = 0u64;
                for c in &chunks {
                    if c.address
                        .checked_add(c.storage_size)
                        .is_none_or(|e| e > file_len)
                    {
                        return Err(too_big(format!(
                            "stores a chunk of {} bytes at {}",
                            c.storage_size, c.address
                        )));
                    }
                    if chunk_bytes > c.storage_size.saturating_mul(MAX_EXPANSION).max(1 << 16) {
                        return Err(too_big(format!(
                            "stores a {}-byte chunk that would decode to {chunk_bytes}",
                            c.storage_size
                        )));
                    }
                    stored = stored.saturating_add(chunk_bytes);
                }
                // every element lies in a stored chunk (the writers here and pwiz's leave no
                // gaps), so the dataset cannot decode to more than its chunks do
                if total > stored.saturating_add(chunk_bytes) {
                    return Err(too_big(format!(
                        "declares {total} bytes in {} chunks of {chunk_bytes}",
                        chunks.len()
                    )));
                }
                if filters.contains(&FILTER_BLOSC) {
                    let mut list: Vec<(u64, u64, u64, u32)> = chunks
                        .iter()
                        .map(|c| {
                            (
                                c.offset.first().copied().unwrap_or(0),
                                c.address,
                                c.storage_size,
                                c.filter_mask().raw_bits(),
                            )
                        })
                        .collect();
                    list.sort_unstable_by_key(|c| c.0);
                    manual = Some(Manual {
                        chunk: chunk_elems,
                        chunks: list,
                        filters: filters.clone(),
                    });
                }
            }
            _ => {}
        }
        if manual.is_none() && filters.iter().any(|&f| f >= 256 && f != FILTER_BLOSC) {
            // hdf5-pure decodes its own filters; others it reports as unsupported on read
        }
        Ok(H5Dataset {
            name: name.to_string(),
            ds,
            dtype,
            len,
            elem,
            manual,
            raw: file.raw.clone(),
            cache: Mutex::new(None),
        })
    }

    /// Number of elements.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Stored bytes (file byte order) of elements `[first, first + n)`.
    pub fn read_bytes(&self, first: u64, n: u64) -> Result<Vec<u8>> {
        if first.checked_add(n).is_none_or(|e| e > self.len) {
            return Err(Error::Malformed(format!(
                "[HDF5] read of {n} elements at {first} is beyond the dataset size {} ({})",
                self.len, self.name
            )));
        }
        if n == 0 {
            return Ok(Vec::new());
        }
        let Some(m) = &self.manual else {
            let b = self
                .ds
                .read_raw_rows(first, n)
                .map_err(|e| h5(&format!("dataset {}", self.name), e))?;
            if b.len() as u64 != n.saturating_mul(self.elem as u64) {
                return Err(Error::Malformed(format!(
                    "[HDF5] dataset {}: read {} bytes for {n} elements",
                    self.name,
                    b.len()
                )));
            }
            return Ok(b);
        };
        let mut out = Vec::with_capacity((n as usize).saturating_mul(self.elem));
        let end = first + n;
        let mut at = first;
        while at < end {
            let ci = m.chunks.partition_point(|c| c.0 <= at).saturating_sub(1);
            let c0 = m.chunks.get(ci).map(|c| c.0);
            let Some(c0) = c0.filter(|&c0| at >= c0 && at < c0.saturating_add(m.chunk)) else {
                return Err(Error::Malformed(format!(
                    "[HDF5] dataset {}: element {at} lies in an unallocated chunk",
                    self.name
                )));
            };
            let data = self.chunk(m, ci)?;
            let upto = end.min(c0 + m.chunk);
            let lo = ((at - c0) as usize) * self.elem;
            let hi = ((upto - c0) as usize) * self.elem;
            let part = data.get(lo..hi).ok_or_else(|| {
                Error::Malformed(format!(
                    "[HDF5] dataset {}: chunk at element {c0} decodes to {} bytes, too short",
                    self.name,
                    data.len()
                ))
            })?;
            out.extend_from_slice(part);
            at = upto;
        }
        Ok(out)
    }

    fn chunk(&self, m: &Manual, ci: usize) -> Result<Arc<Vec<u8>>> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((i, d)) = cache.as_ref()
            && *i == ci
        {
            return Ok(d.clone());
        }
        let (_, addr, size, mask) = m.chunks[ci];
        let mut data = self.raw.read_at(addr, size, "chunk")?;
        let expect = (m.chunk as usize).saturating_mul(self.elem);
        let bad = |e: String| Error::Malformed(format!("[HDF5] dataset {}: {e}", self.name));
        for (k, id) in m.filters.iter().enumerate().rev() {
            if k < 32 && mask & (1 << k) != 0 {
                continue;
            }
            data = match *id {
                FILTER_BLOSC => {
                    let limits = blosc_decode::DecodeLimits::new(expect.max(1));
                    blosc_decode::decompress_with(&data, limits)
                        .map_err(|e| bad(format!("Blosc chunk at byte {addr}: {e}")))?
                }
                FILTER_DEFLATE => {
                    let mut out = Vec::with_capacity(expect);
                    flate2::read::ZlibDecoder::new(&data[..])
                        .take(expect as u64 + 1)
                        .read_to_end(&mut out)
                        .map_err(|e| bad(format!("deflate chunk at byte {addr}: {e}")))?;
                    out
                }
                FILTER_SHUFFLE => unshuffle(&data, self.elem),
                FILTER_FLETCHER32 => {
                    let sum = data.split_off(data.len().saturating_sub(4));
                    let computed = fletcher32(&data);
                    // HDF5 before 1.6.3 swapped the bytes of each half on little-endian
                    // machines; libhdf5 accepts both
                    let [a, b, c, d] = computed.to_le_bytes();
                    if sum != [a, b, c, d] && sum != [b, a, d, c] {
                        return Err(bad(format!(
                            "chunk at byte {addr} is damaged: its Fletcher32 checksum does not match"
                        )));
                    }
                    data
                }
                other => {
                    return Err(Error::Unsupported(format!(
                        "[HDF5] dataset {}: filter {other} is not supported",
                        self.name
                    )));
                }
            };
        }
        let d = Arc::new(data);
        *cache = Some((ci, d.clone()));
        Ok(d)
    }

    /// Elements `[first, first + n)` converted to `f64` (pwiz reads with `H5T_NATIVE_DOUBLE`).
    pub fn read_f64(&self, first: u64, n: u64) -> Result<Vec<f64>> {
        let b = self.read_bytes(first, n)?;
        self.numbers(&b, |v| match v {
            Num::I(x) => x as f64,
            Num::U(x) => x as f64,
            Num::F(x) => x,
        })
    }

    /// Elements converted to `i64` (`H5T_NATIVE_LLONG`; floats truncate, out of range clips).
    pub fn read_i64(&self, first: u64, n: u64) -> Result<Vec<i64>> {
        let b = self.read_bytes(first, n)?;
        self.numbers(&b, |v| match v {
            Num::I(x) => x,
            Num::U(x) => x.min(i64::MAX as u64) as i64,
            Num::F(x) => x as i64,
        })
    }

    /// Elements as single bytes (`H5T_NATIVE_SCHAR`): one-byte integer, string or opaque
    /// elements as stored, wider integers clipped.
    pub fn read_chars(&self, first: u64, n: u64) -> Result<Vec<u8>> {
        if self.elem == 1 {
            return self.read_bytes(first, n);
        }
        let b = self.read_bytes(first, n)?;
        self.numbers(&b, |v| match v {
            Num::I(x) => x.clamp(-128, 127) as i8 as u8,
            Num::U(x) => x.min(127) as u8,
            Num::F(x) => (x as i64).clamp(-128, 127) as i8 as u8,
        })
    }

    /// Elements of a one-byte opaque dataset (pwiz `read_opaque`).
    pub fn read_opaque(&self, first: u64, n: u64) -> Result<Vec<u8>> {
        if self.elem != 1 || !matches!(self.dtype, Datatype::Opaque { .. }) {
            return Err(Error::Malformed(format!(
                "[HDF5] dataset {} is not a one-byte opaque dataset",
                self.name
            )));
        }
        self.read_bytes(first, n)
    }

    /// The dataset's attributes, decoded (scalars as one value, arrays as [`Value::Array`]).
    pub fn attribute_values(&self) -> Result<Vec<(String, Value)>> {
        let attrs = self
            .ds
            .attrs()
            .map_err(|e| h5(&format!("attributes of {}", self.name), e))?;
        Ok(attrs
            .into_iter()
            .map(|(k, v)| (k, attr_value(&v)))
            .collect())
    }

    /// Every element, decoded (variable-length members resolved through `file`).
    pub fn read_values(&self, file: &H5File) -> Result<Vec<Value>> {
        let b = self.read_bytes(0, self.len)?;
        let mut out = Vec::with_capacity(self.len as usize);
        for e in b.chunks_exact(self.elem) {
            out.push(file.decode(&self.dtype, e)?);
        }
        Ok(out)
    }

    fn numbers<T>(&self, b: &[u8], f: impl Fn(Num) -> T) -> Result<Vec<T>> {
        let (n, big, kind) = match &self.dtype {
            Datatype::FixedPoint(t) => (
                t.size().get() as usize,
                t.byte_order() == DatatypeByteOrder::BigEndian,
                if t.layout().signed() { 1 } else { 0 },
            ),
            Datatype::FloatingPoint(t) => (
                t.size().get() as usize,
                t.byte_order() == DatatypeByteOrder::BigEndian,
                2,
            ),
            Datatype::Enumeration { base_type, .. }
                if matches!(**base_type, Datatype::FixedPoint(_)) =>
            {
                let Datatype::FixedPoint(t) = &**base_type else {
                    unreachable!()
                };
                (
                    t.size().get() as usize,
                    t.byte_order() == DatatypeByteOrder::BigEndian,
                    if t.layout().signed() { 1 } else { 0 },
                )
            }
            other => {
                return Err(Error::Malformed(format!(
                    "[HDF5] dataset {}: cannot convert {other:?} to a number",
                    self.name
                )));
            }
        };
        if n != self.elem || !matches!(n, 1 | 2 | 4 | 8) || (kind == 2 && !matches!(n, 4 | 8)) {
            return Err(Error::Malformed(format!(
                "[HDF5] dataset {}: unsupported {n}-byte numeric type",
                self.name
            )));
        }
        Ok(b.chunks_exact(n)
            .map(|e| {
                let raw = if big { be(e) } else { le(e) };
                f(match kind {
                    1 => {
                        let shift = 64 - 8 * n as u32;
                        Num::I(((raw << shift) as i64) >> shift)
                    }
                    0 => Num::U(raw),
                    _ if n == 4 => Num::F(f32::from_bits(raw as u32) as f64),
                    _ => Num::F(f64::from_bits(raw)),
                })
            })
            .collect())
    }
}

enum Num {
    I(i64),
    U(u64),
    F(f64),
}

/// HDF5's Fletcher32 (`H5_checksum_fletcher32`): big-endian 16-bit words, an odd last byte padded.
fn fletcher32(data: &[u8]) -> u32 {
    let fold = |s: u32| (s & 0xffff) + (s >> 16);
    let (mut sum1, mut sum2) = (0u32, 0u32);
    // 360 words are the most whose sums fit in 32 bits
    for block in data.chunks(720) {
        for word in block.chunks(2) {
            sum1 += u32::from(word[0]) << 8 | u32::from(word.get(1).copied().unwrap_or(0));
            sum2 += sum1;
        }
        (sum1, sum2) = (fold(sum1), fold(sum2));
    }
    fold(sum2) << 16 | fold(sum1)
}

/// HDF5 byte shuffle, undone (`elem` bytes per element).
fn unshuffle(data: &[u8], elem: usize) -> Vec<u8> {
    if elem <= 1 {
        return data.to_vec();
    }
    let n = data.len() / elem;
    let mut out = data.to_vec();
    for i in 0..n {
        for b in 0..elem {
            out[i * elem + b] = data[b * n + i];
        }
    }
    out
}

/// Element types of the mzMLb streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `H5T_NATIVE_SCHAR`.
    Char,
    /// `H5T_NATIVE_FLOAT`.
    Float,
    /// `H5T_NATIVE_DOUBLE`.
    Double,
    /// `H5T_NATIVE_LLONG`.
    Int64,
    /// `H5Tcreate(H5T_OPAQUE, 1)`.
    Opaque,
}

impl Kind {
    pub fn bytes(self) -> u64 {
        match self {
            Kind::Char | Kind::Opaque => 1,
            Kind::Float => 4,
            Kind::Double | Kind::Int64 => 8,
        }
    }

    fn datatype(self) -> Datatype {
        use hdf5_pure::{FixedPointType, FloatingPointType};
        match self {
            Kind::Char => Datatype::FixedPoint(FixedPointType::i8()),
            Kind::Int64 => Datatype::FixedPoint(FixedPointType::i64()),
            Kind::Float => Datatype::FloatingPoint(FloatingPointType::ieee754_binary32(
                DatatypeByteOrder::LittleEndian,
            )),
            Kind::Double => Datatype::FloatingPoint(FloatingPointType::ieee754_binary64(
                DatatypeByteOrder::LittleEndian,
            )),
            Kind::Opaque => Datatype::Opaque {
                size: 1,
                tag: Vec::new(),
            },
        }
    }
}

/// Creation properties of one stream: chunk (elements) and filters, in pwiz's order
/// (shuffle, deflate, fletcher32).
#[derive(Clone, Debug)]
pub(crate) struct StreamProps {
    pub kind: Kind,
    pub chunk: u64,
    pub shuffle: bool,
    pub deflate: Option<u32>,
    pub fletcher32: bool,
    /// A fixed-length (NUL-padded) string attribute `(name, value, width)`.
    pub attribute: Option<(String, String, u32)>,
}

#[derive(Debug)]
struct Spool {
    props: StreamProps,
    file: BufWriter<std::fs::File>,
    elements: u64,
}

/// Writes an HDF5 file of growing rank-1 datasets (mzMLb): appends go to spool files, and
/// [`SpoolWriter::finish`] builds the file.
#[derive(Debug)]
pub(crate) struct SpoolWriter {
    path: String,
    dir: tempfile::TempDir,
    order: Vec<String>,
    streams: BTreeMap<String, Spool>,
}

/// Elements appended per call when filling a dataset (whole chunks, about 8 MiB).
const FILL_BYTES: u64 = 8 << 20;

impl SpoolWriter {
    /// Starts a file at `path` (created, or truncated, by [`SpoolWriter::finish`]). Spools go
    /// to `$TMPDIR`.
    pub fn create(path: &str) -> Result<SpoolWriter> {
        // fail now, as H5Fcreate would, when the path cannot be written
        std::fs::File::create(path)?;
        let dir = match std::env::var_os("TMPDIR") {
            Some(d) if !d.is_empty() => std::path::PathBuf::from(d),
            _ => std::env::temp_dir(),
        };
        let dir = tempfile::Builder::new()
            .prefix(".msc-hdf5-spool-")
            .tempdir_in(dir)?;
        Ok(SpoolWriter {
            path: path.to_string(),
            dir,
            order: Vec::new(),
            streams: BTreeMap::new(),
        })
    }

    /// Declares stream `name` (once; later declarations are ignored).
    pub fn declare(&mut self, name: &str, props: StreamProps) -> Result<()> {
        if self.streams.contains_key(name) {
            return Ok(());
        }
        if name.is_empty() || name.contains('/') || name == "." {
            return Err(Error::Malformed(format!(
                "[HDF5] invalid dataset name {name:?}"
            )));
        }
        let file = std::fs::File::create(self.dir.path().join(self.order.len().to_string()))?;
        self.order.push(name.to_string());
        self.streams.insert(
            name.to_string(),
            Spool {
                props,
                file: BufWriter::with_capacity(1 << 20, file),
                elements: 0,
            },
        );
        Ok(())
    }

    /// Whether stream `name` was declared.
    pub fn has(&self, name: &str) -> bool {
        self.streams.contains_key(name)
    }

    /// Elements appended to stream `name` so far.
    pub fn elements(&self, name: &str) -> u64 {
        self.streams.get(name).map_or(0, |s| s.elements)
    }

    /// Appends little-endian element bytes to stream `name`.
    pub fn append(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        let s = self
            .streams
            .get_mut(name)
            .ok_or_else(|| Error::Malformed(format!("[HDF5] stream {name} not declared")))?;
        let size = s.props.kind.bytes();
        if !(bytes.len() as u64).is_multiple_of(size) {
            return Err(Error::Malformed(format!(
                "[HDF5] {} bytes is not a whole number of {size}-byte elements",
                bytes.len()
            )));
        }
        s.file.write_all(bytes)?;
        s.elements += bytes.len() as u64 / size;
        Ok(())
    }

    /// Builds the HDF5 file from the spools.
    pub fn finish(self) -> Result<()> {
        let SpoolWriter {
            path,
            dir,
            order,
            mut streams,
        } = self;
        let mut builder = FileBuilder::new();
        for name in &order {
            let s = &streams[name];
            let p = &s.props;
            let b = builder
                .create_dataset(name)
                .with_dtype(p.kind.datatype())
                .with_shape(&[0])
                .with_maxshape(&[MaxExtent::Unlimited])
                .with_chunks(&[p.chunk.max(1)]);
            if p.shuffle {
                b.with_shuffle();
            }
            if let Some(level) = p.deflate {
                let level = DeflateLevel::try_from(level).map_err(|e| h5("deflate level", e))?;
                b.with_deflate(level);
            }
            if p.fletcher32 {
                b.with_fletcher32();
            }
            if let Some((a, v, w)) = &p.attribute {
                let value =
                    AttrValue::ascii_string_sized(v.clone(), *w).map_err(|e| h5("attribute", e))?;
                b.set_attr(a, value);
            }
        }
        builder.write(&path).map_err(|e| h5("writing", e))?;
        let file = hdf5_pure::File::open_rw_with_options(
            &path,
            FileAccessProperties::new()
                .with_sync_policy(SyncPolicy::OnClose)
                .with_locking(FileLocking::BestEffort),
        )
        .map_err(|e| h5("reopening for appends", e))?;
        for (i, name) in order.iter().enumerate() {
            let s = streams.remove(name).expect("declared");
            if s.elements == 0 {
                continue;
            }
            let size = s.props.kind.bytes();
            let mut spool = s.file.into_inner().map_err(|e| e.into_error())?;
            spool.flush()?;
            drop(spool);
            let mut spool = std::fs::File::open(dir.path().join(i.to_string()))?;
            let chunk_bytes = s.props.chunk.max(1) * size;
            let batch = (FILL_BYTES / chunk_bytes).max(1) * chunk_bytes;
            let mut ds = file
                .dataset(name)
                .map_err(|e| h5(&format!("dataset {name}"), e))?;
            let mut left = s.elements * size;
            let mut buf = vec![0u8; batch.min(left) as usize];
            while left > 0 {
                let n = batch.min(left) as usize;
                spool.read_exact(&mut buf[..n])?;
                ds.append_raw(&buf[..n])
                    .map_err(|e| h5(&format!("appending to {name}"), e))?;
                left -= n as u64;
            }
        }
        file.close().map_err(|e| h5("closing", e))?;
        Ok(())
    }
}
