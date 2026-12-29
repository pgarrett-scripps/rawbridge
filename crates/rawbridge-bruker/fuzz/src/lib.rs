#![forbid(unsafe_code)]
//! The inputs of the fuzz targets. What they run is `rawbridge_bruker::tdf::fuzzing`, which exists
//! only with `--cfg fuzzing`.
pub use rawbridge_bruker::tdf::fuzzing::{decoder, spectrum_blobs};
use rawbridge_bruker::tdf::{MetadataRow, SqlValue, fuzzing};

/// A JSON object is one row of a table; 80 bytes or more are also ten mobility coefficients.
pub fn schema_calibration(data: &[u8]) {
    if data.len() > 32_768 {
        return;
    }
    if let Some(row) = json_row(data) {
        fuzzing::schema_calibration(&row);
    }
    if data.len() >= 80 {
        let mut coefficients = [0.0; 10];
        for (coefficient, bytes) in coefficients.iter_mut().zip(data[..80].as_chunks::<8>().0) {
            *coefficient = f64::from_le_bytes(*bytes);
        }
        fuzzing::mobility(coefficients);
    }
}

/// A flat JSON object as one SQLite row, typed as SQLite would store it.
fn json_row(data: &[u8]) -> Option<MetadataRow> {
    let serde_json::Value::Object(object) = serde_json::from_slice(data).ok()? else {
        return None;
    };
    let mut columns = Vec::with_capacity(object.len());
    let mut values = Vec::with_capacity(object.len());
    for (name, value) in object {
        let value = match value {
            serde_json::Value::Null => SqlValue::Null,
            serde_json::Value::Bool(b) => SqlValue::Integer(i64::from(b)),
            serde_json::Value::Number(n) => match n.as_i64() {
                Some(i) => SqlValue::Integer(i),
                None => SqlValue::Real(n.as_f64()?),
            },
            serde_json::Value::String(s) => SqlValue::Text(s),
            serde_json::Value::Array(bytes) => SqlValue::Blob(
                bytes
                    .iter()
                    .map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
                    .collect::<Option<_>>()?,
            ),
            serde_json::Value::Object(_) => return None,
        };
        columns.push(name);
        values.push(value);
    }
    MetadataRow::new(columns, values).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn corpus_seeds_run_and_json_rows_parse() {
        for target in ["decoder", "schema_calibration", "spectrum_blobs"] {
            for entry in std::fs::read_dir(format!("corpus/{target}")).unwrap() {
                let data = std::fs::read(entry.unwrap().path()).unwrap();
                match target {
                    "decoder" => super::decoder(&data),
                    "spectrum_blobs" => super::spectrum_blobs(&data),
                    _ => super::schema_calibration(&data),
                }
            }
        }
        assert!(super::json_row(br#"{"Id": 1, "Time": 1.0}"#).is_some());
    }
}
