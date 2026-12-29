#![forbid(unsafe_code)]
//! The inputs of the fuzz targets. What they run is `rawbridge_bruker::tdf::fuzzing`, which exists
//! only with `--cfg fuzzing`.
pub use rawbridge_bruker::tdf::fuzzing::{decoder, spectrum_blobs};
use rawbridge_bruker::tdf::{
    Limits, MetadataDatabase, MetadataLimits, MetadataRow, SqlValue, TdfReader, TsfReader, fuzzing,
};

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

/// A whole SQLite file: every table through the crate's own SQLite reader, then the file as
/// `analysis.tdf`, `analysis.tsf` and `calibration.sqlite` through the readers above it.
pub fn sqlite(data: &[u8]) {
    thread_local! {
        static DIRECTORY: tempfile::TempDir = tempfile::tempdir().unwrap();
    }
    // field by field: other crates cannot write these types as literals
    let mut metadata = MetadataLimits::default();
    metadata.max_rows = 10_000;
    metadata.max_value_bytes = 1 << 20;
    metadata.max_materialized_bytes = 16 << 20;
    metadata.max_pages_read = 10_000;
    metadata.query_timeout = std::time::Duration::from_secs(2);
    let mut limits = Limits::default();
    limits.max_compressed_bytes = 1 << 20;
    limits.max_decompressed_bytes = 1 << 20;
    limits.max_peaks = 1 << 16;
    limits.max_scans = 1 << 12;
    limits.metadata = metadata;
    DIRECTORY.with(|directory| {
        let directory = directory.path();
        for name in ["analysis.tdf", "analysis.tsf", "calibration.sqlite"] {
            std::fs::write(directory.join(name), data).unwrap();
        }
        for name in ["analysis.tdf_bin", "analysis.tsf_bin"] {
            std::fs::write(directory.join(name), [0; 4096]).unwrap();
        }
        if let Ok(db) = MetadataDatabase::with_limits(directory.join("analysis.tdf"), metadata) {
            for table in db.tables().unwrap_or_default() {
                let _ = db.table(&table);
                let _ = db.row(&table, 1);
            }
        }
        if let Ok(reader) = TdfReader::with_limits(directory, limits) {
            for frame in reader.frames().take(4) {
                let _ = reader.mz_model(frame.id);
                let _ = reader.mobility_model(frame.id);
                let _ = reader.read_frame(frame.id);
            }
            let _ = reader.pasef_frame_msms_info();
            let _ = reader.precursors();
            let _ = reader.dia_frame_msms_info();
            let _ = reader.dia_frame_msms_windows();
        }
        if let Ok(reader) = TsfReader::with_limits(directory, limits) {
            for frame in reader.frames().take(4) {
                let _ = reader.mz_model(frame.id);
                let _ = reader.read_line_spectrum(frame.id);
            }
        }
    });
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

    /// The seeds of `sqlite` are the databases of the test fixtures.
    #[test]
    fn fixture_databases_are_read() {
        for file in [
            "synthetic.d/analysis.tdf",
            "lzf.d/analysis.tdf",
            "tsf.d/analysis.tsf",
        ] {
            let path = std::path::Path::new("../tests/fixtures/tdf").join(file);
            let db = super::MetadataDatabase::open(&path).unwrap();
            assert!(!db.table("Frames").unwrap().is_empty());
            super::sqlite(&std::fs::read(path).unwrap());
        }
    }
}
