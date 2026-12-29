//! The `settings` dictionary as the library's `Settings`. An error names the setting, what it takes and
//! what it was given.

use crate::exceptions::InvalidInputError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};
use serde_path_to_error::Segment;

/// The settings in `given`; what it does not name keeps its default.
pub(crate) fn settings(given: Option<&Bound<'_, PyAny>>) -> PyResult<rawbridge::Settings> {
    let Some(given) = given else {
        return Ok(rawbridge::Settings::default());
    };
    let value = json(given, "settings", 0)?;
    if !value.is_object() {
        return Err(wrong("settings", "a dictionary", given));
    }
    serde_path_to_error::deserialize(&value).map_err(|e| {
        let segments: Vec<_> = e.path().iter().collect();
        explain(given, &segments, &e.inner().to_string())
    })
}

fn invalid(text: String) -> PyErr {
    InvalidInputError::new_err(text)
}

fn wrong(name: &str, expected: &str, given: &Bound<'_, PyAny>) -> PyErr {
    invalid(format!("{name}: expected {expected}, got {}", shown(given)))
}

/// A value as Python writes it, cut when it is long.
fn shown(value: &Bound<'_, PyAny>) -> String {
    const LONGEST: usize = 60;
    let text = match value.repr() {
        Ok(text) => text.to_string(),
        Err(_) => return "a value without a repr".into(),
    };
    match text.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}

/// `value`, called `name`, as JSON. Numbers and booleans of numpy are taken like Python's.
fn json(value: &Bound<'_, PyAny>, name: &str, depth: usize) -> PyResult<Value> {
    // more than any setting needs; a dictionary can hold itself
    if depth > 16 {
        return Err(invalid(format!("{name}: nested too deeply")));
    }
    if value.is_none() {
        return Ok(Value::Null);
    }
    if let Ok(value) = value.cast::<PyBool>() {
        return Ok(Value::Bool(value.is_true()));
    }
    if let Ok(value) = value.cast::<PyString>() {
        return Ok(Value::String(value.extract()?));
    }
    if let Ok(entries) = value.cast::<PyDict>() {
        let mut map = Map::new();
        for (key, entry) in entries.iter() {
            let Ok(key) = key.extract::<String>() else {
                let key = shown(&key);
                return Err(invalid(format!("{name}: a key must be text, got {key}")));
            };
            let entry = json(&entry, &format!("{name}.{key}"), depth + 1)?;
            map.insert(key, entry);
        }
        return Ok(Value::Object(map));
    }
    if value.is_instance_of::<PyList>() || value.is_instance_of::<PyTuple>() {
        let entries = value.try_iter()?.enumerate();
        let entries = entries.map(|(i, entry)| json(&entry?, &format!("{name}[{i}]"), depth + 1));
        return entries.collect::<PyResult<_>>().map(Value::Array);
    }
    if value.is_instance(&value.py().import("numpy")?.getattr("generic")?)? {
        return json(&value.call_method0("item")?, name, depth + 1);
    }
    let number = if value.is_instance_of::<PyFloat>() {
        Number::from_f64(value.extract()?)
    } else if value.hasattr("__index__")? {
        let whole = value.extract::<i64>().map(Number::from);
        whole
            .or_else(|_| value.extract::<u64>().map(Number::from))
            .ok()
    } else {
        let expected = "text, a number, True, False, None, a list or a dictionary";
        return Err(wrong(name, expected, value));
    };
    match number {
        Some(number) => Ok(Value::Number(number)),
        None => Err(wrong(name, "a finite number of at most 64 bits", value)),
    }
}

/// serde's `message` about the value at `path` in `given`, in Python's terms.
fn explain(given: &Bound<'_, PyAny>, path: &[&Segment], message: &str) -> PyErr {
    let unknown_key = message.starts_with("unknown field");
    // the path of an unknown key ends with that key: the message is about where it stands
    let path = match path {
        [parents @ .., _] if unknown_key => parents,
        _ => path,
    };
    let mut name = String::from("settings");
    let mut value = Some(given.clone());
    for segment in path {
        let entry = match segment {
            Segment::Map { key } | Segment::Enum { variant: key } => {
                name = format!("{name}.{key}");
                value.map(|v| v.get_item(key))
            }
            Segment::Seq { index } => {
                name = format!("{name}[{index}]");
                value.map(|v| v.get_item(index))
            }
            Segment::Unknown => None,
        };
        value = entry.and_then(Result::ok);
    }
    if unknown_key {
        let rest = message.trim_start_matches("unknown field");
        return invalid(format!("{name}: unknown key{rest}"));
    }
    if let Some(rest) = message.strip_prefix("unknown variant") {
        return invalid(format!("{name}: unknown value{rest}"));
    }
    match (message.split_once(", expected "), value) {
        (Some((_, expected)), Some(value)) => wrong(&name, words(expected), &value),
        _ => invalid(format!("{name}: {message}")),
    }
}

/// What serde expects, without the names of Rust types.
fn words(expected: &str) -> &str {
    match expected {
        _ if expected.starts_with("struct ") => "a dictionary",
        "a map" | "map" => "a dictionary",
        "map with a single key" => "a dictionary with one key",
        "a sequence" => "a list",
        "a string" => "text",
        "a boolean" => "True or False",
        "string or map" => "text or a dictionary",
        "u8" => "a whole number from 0 to 255",
        "u32" => "a whole number from 0 to 4294967295",
        "u64" | "usize" => "a whole number of 0 or more",
        "f32" | "f64" => "a number",
        _ => expected,
    }
}
