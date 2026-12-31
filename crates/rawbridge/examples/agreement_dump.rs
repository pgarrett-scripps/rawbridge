//! Every spectrum of a run as one JSON line, for the agreement test (`scripts/agreement`).
//!
//! `cargo run -p rawbridge --features all-formats --example agreement_dump -- FILE [SETTINGS_JSON] [LIMIT]`
//!
//! The first line is the run: `{"format", "len", "info"}`, the last the [`rawbridge::RunInfo`]. Then one line per spectrum (index below
//! LIMIT): the [`rawbridge::Spectrum`] as serde writes it, or `{"index", "error"}`. The last line
//! is the read report.

use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or("usage: agreement_dump FILE [SETTINGS_JSON] [LIMIT]")?;
    let settings: rawbridge::Settings = match args.next() {
        Some(json) if !json.is_empty() => serde_json::from_str(&json)?,
        _ => rawbridge::Settings::default(),
    };
    let limit: usize = args.next().map_or(Ok(usize::MAX), |n| n.parse())?;
    let run = rawbridge::open_with(&path, &settings)?;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let head = serde_json::json!({
        "format": run.format().to_string(),
        "len": run.len(),
        "info": run.info()?,
    });
    writeln!(out, "{head}")?;
    for index in 0..run.len().min(limit) {
        let line = match run.get(index) {
            Ok(s) => serde_json::to_string(&s)?,
            Err(e) => serde_json::json!({"index": index, "error": e.to_string()}).to_string(),
        };
        writeln!(out, "{line}")?;
    }
    writeln!(out, "{}", serde_json::to_string(&run.read_report())?)?;
    Ok(())
}
