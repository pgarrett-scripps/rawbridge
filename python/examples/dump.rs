//! Every spectrum of a run as the Rust library gives it, for `tests/test_equality.py`:
//! `dump FILE SETTINGS_JSON OUT` writes `OUT.json` (one line per spectrum: its fields without the
//! arrays, their lengths, or the error; then the chromatograms) and `OUT.bin` (the arrays, little-endian, in that order).

use std::io::{BufWriter, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, settings, out] = &args[..] else {
        return Err("usage: dump FILE SETTINGS_JSON OUT".into());
    };
    let settings: rawbridge::Settings = serde_json::from_str(settings)?;
    let run = rawbridge::open_with(path, &settings)?;
    let mut lines = BufWriter::new(std::fs::File::create(format!("{out}.json"))?);
    let mut arrays = BufWriter::new(std::fs::File::create(format!("{out}.bin"))?);
    for spectrum in run.spectra() {
        let mut s = match spectrum {
            Ok(s) => s,
            Err(e) => {
                writeln!(lines, "{}", serde_json::json!({ "error": e.to_string() }))?;
                continue;
            }
        };
        for v in std::mem::take(&mut s.mz) {
            arrays.write_all(&v.to_le_bytes())?;
        }
        let peaks = s.intensity.len();
        for v in std::mem::take(&mut s.intensity) {
            arrays.write_all(&v.to_le_bytes())?;
        }
        let mobility = s.ion_mobility.take();
        let unit = mobility.as_ref().map(|array| array.unit);
        for v in mobility.into_iter().flat_map(|array| array.values) {
            arrays.write_all(&v.to_le_bytes())?;
        }
        let quadrupole = s.quadrupole_range.take();
        let ranges = quadrupole.is_some();
        for v in quadrupole
            .into_iter()
            .flat_map(|q| [q.lower, q.upper])
            .flatten()
        {
            arrays.write_all(&v.to_le_bytes())?;
        }
        let analyzer = s.mass_analyzer.take();
        let analyzer = analyzer.map(|a| (a.accession().to_string(), a.name().to_string()));
        let line = serde_json::json!({
            "spectrum": s, "peaks": peaks, "mobility_unit": unit, "mass_analyzer": analyzer,
            "quadrupole_range": ranges,
        });
        writeln!(lines, "{line}")?;
    }
    for chromatogram in run.chromatograms()?.iter() {
        let mut c = chromatogram?;
        let points = c.time.len();
        for v in std::mem::take(&mut c.time)
            .into_iter()
            .chain(std::mem::take(&mut c.values))
        {
            arrays.write_all(&v.to_le_bytes())?;
        }
        let line = serde_json::json!({ "chromatogram": c, "points": points });
        writeln!(lines, "{line}")?;
    }
    let report = serde_json::json!({ "report": run.read_report() });
    writeln!(lines, "{report}")?;
    Ok(())
}
