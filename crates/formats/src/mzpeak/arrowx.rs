//! Arrow helpers: a small column model for building metadata tables, and type-tolerant
//! accessors for reading them (`list`≡`large_list`, `string`≡`large_string`, any integer or
//! float width), as the specification asks of readers.

use crate::mzpeak::params::{MzParam, PVal};
use arrow_array::builder::{
    BooleanBuilder, Float64Builder, Int32Builder, Int64Builder, LargeStringBuilder, StringBuilder,
    UInt8Builder,
};
use arrow_array::cast::AsArray;
use arrow_array::types::*;
use arrow_array::{Array, ArrayRef, LargeListArray, StructArray};
use arrow_buffer::{NullBuffer, OffsetBuffer};
use arrow_schema::{DataType, Field, Fields};
use std::sync::Arc;

/// A column of a metadata table being built.
pub enum Col {
    /// uint8
    U8(Vec<Option<u8>>),
    /// int8
    I8(Vec<Option<i8>>),
    /// int32
    I32(Vec<Option<i32>>),
    /// uint32
    U32(Vec<Option<u32>>),
    /// int64
    I64(Vec<Option<i64>>),
    /// uint64
    U64(Vec<Option<u64>>),
    /// float32
    F32(Vec<Option<f32>>),
    /// float64
    F64(Vec<Option<f64>>),
    /// string (CURIEs: short)
    Str(Vec<Option<String>>),
    /// large_string
    LStr(Vec<Option<String>>),
    /// The `parameters` list (never null).
    Params(Vec<Vec<MzParam>>),
    /// One parameter per row (a struct, e.g. an auxiliary array's `name`).
    ParamOne(Vec<MzParam>),
    /// A non-null struct of named children.
    Struct(Vec<(String, Col)>),
    /// A nullable list of int32.
    ListI32(Vec<Option<Vec<i32>>>),
    /// A nullable list of large_string.
    ListStr(Vec<Option<Vec<String>>>),
    /// A non-null list of structs: per-row item counts and the flattened children.
    ListStruct(Vec<usize>, Vec<(String, Col)>),
    /// A non-null list of uint8 byte strings (auxiliary array data).
    ListU8NotNull(Vec<Vec<u8>>),
}

fn opt_bytes(v: &[Option<String>], large: bool) -> ArrayRef {
    if large {
        let mut b = LargeStringBuilder::new();
        for s in v {
            b.append_option(s.as_deref());
        }
        Arc::new(b.finish())
    } else {
        let mut b = StringBuilder::new();
        for s in v {
            b.append_option(s.as_deref());
        }
        Arc::new(b.finish())
    }
}

fn offsets(counts: impl Iterator<Item = usize>) -> OffsetBuffer<i64> {
    OffsetBuffer::from_lengths(counts)
}

/// The fields of one `parameters` item.
pub fn param_fields() -> Fields {
    let value = DataType::Struct(Fields::from(vec![
        Field::new("integer", DataType::Int64, true),
        Field::new("float", DataType::Float64, true),
        Field::new("string", DataType::LargeUtf8, true),
        Field::new("boolean", DataType::Boolean, true),
    ]));
    Fields::from(vec![
        Field::new("value", value, true),
        Field::new("accession", DataType::Utf8, true),
        Field::new("name", DataType::LargeUtf8, true),
        Field::new("unit", DataType::Utf8, true),
    ])
}

/// Struct array of parameters (flattened).
pub fn params_struct(ps: &[&MzParam]) -> StructArray {
    let mut i = Int64Builder::new();
    let mut f = Float64Builder::new();
    let mut s = LargeStringBuilder::new();
    let mut b = BooleanBuilder::new();
    let mut acc = StringBuilder::new();
    let mut name = LargeStringBuilder::new();
    let mut unit = StringBuilder::new();
    for p in ps {
        i.append_option(match p.value {
            PVal::Int(x) => Some(x),
            _ => None,
        });
        f.append_option(match p.value {
            PVal::Float(x) => Some(x),
            _ => None,
        });
        s.append_option(match &p.value {
            PVal::Str(x) => Some(x.as_str()),
            _ => None,
        });
        b.append_option(match p.value {
            PVal::Bool(x) => Some(x),
            _ => None,
        });
        acc.append_option(p.accession.as_deref());
        name.append_value(&p.name);
        unit.append_option(p.unit.as_deref());
    }
    let fields = param_fields();
    let DataType::Struct(vf) = fields[0].data_type().clone() else {
        unreachable!()
    };
    let value = StructArray::new(
        vf,
        vec![
            Arc::new(i.finish()),
            Arc::new(f.finish()),
            Arc::new(s.finish()),
            Arc::new(b.finish()),
        ],
        None,
    );
    StructArray::new(
        fields,
        vec![
            Arc::new(value),
            Arc::new(acc.finish()),
            Arc::new(name.finish()),
            Arc::new(unit.finish()),
        ],
        None,
    )
}

impl Col {
    /// Builds the Arrow array (and its type).
    pub fn build(&self) -> ArrayRef {
        match self {
            Col::U8(v) => Arc::new(v.iter().copied().collect::<arrow_array::UInt8Array>()),
            Col::I8(v) => Arc::new(v.iter().copied().collect::<arrow_array::Int8Array>()),
            Col::I32(v) => Arc::new(v.iter().copied().collect::<arrow_array::Int32Array>()),
            Col::U32(v) => Arc::new(v.iter().copied().collect::<arrow_array::UInt32Array>()),
            Col::I64(v) => Arc::new(v.iter().copied().collect::<arrow_array::Int64Array>()),
            Col::U64(v) => Arc::new(v.iter().copied().collect::<arrow_array::UInt64Array>()),
            Col::F32(v) => Arc::new(v.iter().copied().collect::<arrow_array::Float32Array>()),
            Col::F64(v) => Arc::new(v.iter().copied().collect::<arrow_array::Float64Array>()),
            Col::Str(v) => opt_bytes(v, false),
            Col::LStr(v) => opt_bytes(v, true),
            Col::Params(rows) => {
                let flat: Vec<&MzParam> = rows.iter().flatten().collect();
                let values = params_struct(&flat);
                Arc::new(LargeListArray::new(
                    Arc::new(Field::new("item", DataType::Struct(param_fields()), true)),
                    offsets(rows.iter().map(Vec::len)),
                    Arc::new(values),
                    None,
                ))
            }
            Col::ParamOne(v) => {
                let refs: Vec<&MzParam> = v.iter().collect();
                Arc::new(params_struct(&refs))
            }
            Col::Struct(children) => Arc::new(build_struct(children, None)),
            Col::ListI32(rows) => {
                let mut b = Int32Builder::new();
                for r in rows.iter().flatten() {
                    b.append_slice(r);
                }
                let nulls = NullBuffer::from(rows.iter().map(Option::is_some).collect::<Vec<_>>());
                Arc::new(LargeListArray::new(
                    Arc::new(Field::new("item", DataType::Int32, true)),
                    offsets(rows.iter().map(|r| r.as_ref().map_or(0, Vec::len))),
                    Arc::new(b.finish()),
                    Some(nulls),
                ))
            }
            Col::ListStr(rows) => {
                let mut b = LargeStringBuilder::new();
                for r in rows.iter().flatten() {
                    for s in r {
                        b.append_value(s);
                    }
                }
                let nulls = NullBuffer::from(rows.iter().map(Option::is_some).collect::<Vec<_>>());
                Arc::new(LargeListArray::new(
                    Arc::new(Field::new("item", DataType::LargeUtf8, true)),
                    offsets(rows.iter().map(|r| r.as_ref().map_or(0, Vec::len))),
                    Arc::new(b.finish()),
                    Some(nulls),
                ))
            }
            Col::ListStruct(counts, children) => {
                let values = build_struct(children, None);
                Arc::new(LargeListArray::new(
                    Arc::new(Field::new("item", values.data_type().clone(), true)),
                    offsets(counts.iter().copied()),
                    Arc::new(values),
                    None,
                ))
            }
            Col::ListU8NotNull(rows) => {
                let mut b = UInt8Builder::new();
                for r in rows {
                    b.append_slice(r);
                }
                Arc::new(LargeListArray::new(
                    Arc::new(Field::new("item", DataType::UInt8, false)),
                    offsets(rows.iter().map(Vec::len)),
                    Arc::new(b.finish()),
                    None,
                ))
            }
        }
    }
}

/// Builds a struct array from named columns.
pub fn build_struct(children: &[(String, Col)], nulls: Option<NullBuffer>) -> StructArray {
    let arrays: Vec<ArrayRef> = children.iter().map(|(_, c)| c.build()).collect();
    let fields: Vec<Field> = children
        .iter()
        .zip(&arrays)
        .map(|((n, c), a)| {
            let nullable = !matches!(c, Col::ListU8NotNull(_));
            Field::new(n, a.data_type().clone(), nullable)
        })
        .collect();
    if fields.is_empty() {
        return StructArray::new_empty_fields(0, nulls);
    }
    StructArray::new(Fields::from(fields), arrays, nulls)
}

// ---------------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------------

/// Child of a struct array by name.
pub fn child(arr: &dyn Array, name: &str) -> Option<ArrayRef> {
    arr.as_struct_opt()?.column_by_name(name).cloned()
}

/// Integer at `i` from any integer column.
pub fn get_i64(arr: &dyn Array, i: usize) -> Option<i64> {
    if arr.is_null(i) {
        return None;
    }
    Some(match arr.data_type() {
        DataType::Int8 => arr.as_primitive::<Int8Type>().value(i) as i64,
        DataType::Int16 => arr.as_primitive::<Int16Type>().value(i) as i64,
        DataType::Int32 => arr.as_primitive::<Int32Type>().value(i) as i64,
        DataType::Int64 => arr.as_primitive::<Int64Type>().value(i),
        DataType::UInt8 => arr.as_primitive::<UInt8Type>().value(i) as i64,
        DataType::UInt16 => arr.as_primitive::<UInt16Type>().value(i) as i64,
        DataType::UInt32 => arr.as_primitive::<UInt32Type>().value(i) as i64,
        DataType::UInt64 => arr.as_primitive::<UInt64Type>().value(i) as i64,
        DataType::Float32 => arr.as_primitive::<Float32Type>().value(i) as i64,
        DataType::Float64 => arr.as_primitive::<Float64Type>().value(i) as i64,
        _ => return None,
    })
}

/// Float at `i` from any numeric column.
pub fn get_f64(arr: &dyn Array, i: usize) -> Option<f64> {
    if arr.is_null(i) {
        return None;
    }
    Some(match arr.data_type() {
        DataType::Float32 => arr.as_primitive::<Float32Type>().value(i) as f64,
        DataType::Float64 => arr.as_primitive::<Float64Type>().value(i),
        _ => return get_i64(arr, i).map(|v| v as f64),
    })
}

/// Bool at `i`.
pub fn get_bool(arr: &dyn Array, i: usize) -> Option<bool> {
    if arr.is_null(i) {
        return None;
    }
    arr.as_boolean_opt().map(|b| b.value(i))
}

/// String at `i` from a string, large string or string view column.
pub fn get_str(arr: &dyn Array, i: usize) -> Option<String> {
    if arr.is_null(i) {
        return None;
    }
    Some(match arr.data_type() {
        DataType::Utf8 => arr.as_string::<i32>().value(i).to_string(),
        DataType::LargeUtf8 => arr.as_string::<i64>().value(i).to_string(),
        DataType::Utf8View => arr.as_string_view().value(i).to_string(),
        _ => return None,
    })
}

/// The values array and the item range of list row `i` (list or large list).
pub fn get_list(arr: &dyn Array, i: usize) -> Option<(ArrayRef, usize, usize)> {
    if arr.is_null(i) {
        return None;
    }
    match arr.data_type() {
        DataType::List(_) => {
            let l = arr.as_list::<i32>();
            let o = l.value_offsets();
            Some((l.values().clone(), o[i] as usize, o[i + 1] as usize))
        }
        DataType::LargeList(_) => {
            let l = arr.as_list::<i64>();
            let o = l.value_offsets();
            Some((l.values().clone(), o[i] as usize, o[i + 1] as usize))
        }
        _ => None,
    }
}

/// A `parameters` list at row `i`.
pub fn get_params(arr: Option<&ArrayRef>, i: usize) -> Vec<MzParam> {
    let Some((values, start, end)) = arr.and_then(|a| get_list(a.as_ref(), i)) else {
        return Vec::new();
    };
    let value = child(values.as_ref(), "value");
    let slot = |n: &str| value.as_ref().and_then(|v| child(v.as_ref(), n));
    let (int, float, string, boolean) = (
        slot("integer"),
        slot("float"),
        slot("string"),
        slot("boolean"),
    );
    let acc = child(values.as_ref(), "accession");
    let name = child(values.as_ref(), "name");
    let unit = child(values.as_ref(), "unit");
    (start..end)
        .filter(|&k| !values.is_null(k))
        .map(|k| {
            let v = if let Some(x) = int.as_ref().and_then(|a| get_i64(a.as_ref(), k)) {
                PVal::Int(x)
            } else if let Some(x) = float.as_ref().and_then(|a| get_f64(a.as_ref(), k)) {
                PVal::Float(x)
            } else if let Some(x) = string.as_ref().and_then(|a| get_str(a.as_ref(), k)) {
                PVal::Str(x)
            } else if let Some(x) = boolean.as_ref().and_then(|a| get_bool(a.as_ref(), k)) {
                PVal::Bool(x)
            } else {
                PVal::Null
            };
            MzParam {
                accession: acc.as_ref().and_then(|a| get_str(a.as_ref(), k)),
                name: name
                    .as_ref()
                    .and_then(|a| get_str(a.as_ref(), k))
                    .unwrap_or_default(),
                value: v,
                unit: unit.as_ref().and_then(|a| get_str(a.as_ref(), k)),
            }
        })
        .collect()
}

/// A list of int32 at row `i`.
pub fn get_list_i32(arr: Option<&ArrayRef>, i: usize) -> Option<Vec<i32>> {
    let (values, s, e) = get_list(arr?.as_ref(), i)?;
    Some(
        (s..e)
            .map(|k| get_i64(values.as_ref(), k).unwrap_or(-1) as i32)
            .collect(),
    )
}

/// A list of strings at row `i`.
pub fn get_list_str(arr: Option<&ArrayRef>, i: usize) -> Option<Vec<String>> {
    let (values, s, e) = get_list(arr?.as_ref(), i)?;
    Some(
        (s..e)
            .map(|k| get_str(values.as_ref(), k).unwrap_or_default())
            .collect(),
    )
}
