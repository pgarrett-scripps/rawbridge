//! The `.mbi` file: HDF5, read with `hdf5-pure`.
//!
//! pwiz reads it through Mobilion's MBI SDK. No SDK code, header or binary was used: the layout
//! and the formulas below were worked out from public data files and msconvert's output for them
//! (`docs/differences/reader-mobilion.md`). A value never seen in a file checked against
//! msconvert is refused.
//!
//! - `/data-description/global-description` and `/data-description/frame-N-metadata`: string
//!   attributes.
//! - `/data-cubes/frame-N-data`: one frame (N from 1) as compressed sparse rows, one row per
//!   drift scan. `index-positions[s]` and `index-counts[s]` are the first row of
//!   `data-positions` and the first value of `data-counts` of scan `s`. Each row of
//!   `data-positions` is a run `[start, end)` of TOF sample indices, and `data-counts` holds the
//!   intensities of all runs in order.

use hdf5_pure::{
    AttrValue, DType, Dataset, File, FileAccessProperties, FileLocking, Group, Layout,
};
use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::warning::{optional, warn};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

const WHO: &str = "[Reader_Mobilion]";
/// Most bytes one decoded chunk may take, and the most a chunk may expand by (deflate's ceiling
/// is about 1032:1).
const MAX_CHUNK_BYTES: u64 = 1 << 30;
const MAX_EXPANSION: u64 = 1100;

pub(crate) fn unsupported(msg: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("{WHO} {msg}"))
}

pub(crate) fn malformed(msg: impl std::fmt::Display) -> Error {
    Error::Malformed(format!("{WHO} {msg}"))
}

/// String attributes of a group.
struct Attributes {
    group: String,
    values: HashMap<String, AttrValue>,
}

impl Attributes {
    fn read(file: &File, group: &str) -> Result<Self> {
        let values = file
            .group(group)
            .and_then(|g| g.attrs())
            .map_err(|e| malformed(format!("group {group}: {e}")))?;
        // Numbers are stored as text, but some writers store a few as numbers.
        let as_text = |v: AttrValue| match &v {
            AttrValue::F32(x) => AttrValue::VarLenString(x.to_string()),
            AttrValue::F64(x) => AttrValue::VarLenString(x.to_string()),
            AttrValue::I32(x) => AttrValue::VarLenString(x.to_string()),
            AttrValue::I64(x) => AttrValue::VarLenString(x.to_string()),
            AttrValue::U32(x) => AttrValue::VarLenString(x.to_string()),
            AttrValue::U64(x) => AttrValue::VarLenString(x.to_string()),
            _ => v,
        };
        Ok(Attributes {
            group: group.to_string(),
            values: values.into_iter().map(|(k, v)| (k, as_text(v))).collect(),
        })
    }

    /// The text of attribute `name`; `None` when it is absent.
    fn optional(&self, name: &str) -> Result<Option<&str>> {
        match self.values.get(name) {
            None => Ok(None),
            Some(
                AttrValue::String(s)
                | AttrValue::AsciiString(s)
                | AttrValue::VarLenString(s)
                | AttrValue::VarLenAsciiString(s),
            ) => Ok(Some(s.trim_end_matches('\0'))),
            Some(_) => Err(unsupported(format!(
                "attribute {name} of {} is not a string",
                self.group
            ))),
        }
    }

    fn text(&self, name: &str) -> Result<&str> {
        self.optional(name)?
            .filter(|s| !s.is_empty())
            .ok_or_else(|| unsupported(format!("{} has no attribute {name}", self.group)))
    }

    fn number(&self, name: &str) -> Result<f64> {
        let text = self.text(name)?;
        text.trim()
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite())
            .ok_or_else(|| {
                malformed(format!(
                    "attribute {name} of {} is not a number: {text:?}",
                    self.group
                ))
            })
    }

    /// Refuses a value for `name` other than absent, empty or one of `seen`.
    fn only(&self, name: &str, seen: &[&str]) -> Result<()> {
        match self.optional(name)? {
            Some(v) if !v.is_empty() && !seen.contains(&v) => Err(unsupported(format!(
                "attribute {name} of {} is {v:.60?}; no file with this could be checked against msconvert",
                self.group
            ))),
            _ => Ok(()),
        }
    }
}

/// m/z of a TOF sample index: `(slope * (t - intercept))^2 * (1 - P(t) * 1e-6)`, with t the
/// sample's time in microseconds and P the polynomial `mz_residual_terms` (ppm).
#[derive(Clone, Debug)]
struct Calibration {
    slope: f64,
    intercept: f64,
    residual_ppm: Vec<f64>,
    /// The file has a residual correction that is not applied, as in msconvert: non-zero
    /// `residual_terms` without `mz_residual_terms`.
    residual_not_applied: bool,
}

impl Calibration {
    /// Parses `cal-ms-traditional` (JSON).
    fn parse(text: &str) -> Result<Self> {
        let bad = || malformed("cal-ms-traditional is not a mass calibration");
        let json: serde_json::Value = serde_json::from_str(text).map_err(|_| bad())?;
        let object = json.as_object().ok_or_else(bad)?;
        let number = |name: &str| {
            object
                .get(name)
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite())
                .ok_or_else(bad)
        };
        let mut residual_ppm = Vec::new();
        let mut old_terms = false;
        for (key, value) in object {
            match key.as_str() {
                "slope" | "intercept" => {}
                // The older key: msconvert does not apply it (ExampleTuneMix_binned5.mbi).
                "residual_terms" => {
                    old_terms = !value
                        .as_array()
                        .is_some_and(|terms| terms.iter().all(|t| t.as_f64() == Some(0.0)));
                }
                "mz_residual_terms" => {
                    residual_ppm = value
                        .as_array()
                        .ok_or_else(bad)?
                        .iter()
                        .map(|v| v.as_f64().filter(|v| v.is_finite()).ok_or_else(bad))
                        .collect::<Result<_>>()?;
                }
                _ => {
                    return Err(unsupported(format!(
                        "cal-ms-traditional has the unknown term {key:?}"
                    )));
                }
            }
        }
        Ok(Calibration {
            slope: number("slope")?,
            intercept: number("intercept")?,
            residual_not_applied: old_terms && residual_ppm.is_empty(),
            residual_ppm,
        })
    }

    /// The order of operations matters: this one gives msconvert's m/z to the last bit on 99.8%
    /// of points, and within a few units in the last place on the rest.
    fn mz(&self, index: i64, sample_rate: f64) -> f64 {
        let t = index as f64 * (1e6 / sample_rate);
        let root = self.slope * (t - self.intercept);
        let ppm = self.residual_ppm.iter().rev().fold(0.0, |p, c| p * t + c);
        let mz = root * root;
        mz - mz * ppm * 1e-6
    }
}

/// The MS level and collision energy of a frame from `frm-collision-energy`: absent or empty (MS1,
/// 0), or JSON with setpoints. Several of them, all above 0, are MS2 with an unknown energy.
fn collision_energy(text: Option<&str>) -> Result<(i32, Option<f64>)> {
    let Some(text) = text.filter(|t| !t.is_empty()) else {
        return Ok((1, Some(0.0)));
    };
    let json: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| unsupported(format!("frm-collision-energy {text:.60?} is not JSON")))?;
    let setpoints = json.get("setpoints").and_then(|s| s.as_array());
    let energies = setpoints
        .into_iter()
        .flatten()
        .map(|s| {
            s.get("collision_energy_v")
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
        })
        .collect::<Option<Vec<f64>>>()
        .filter(|e| !e.is_empty())
        .ok_or_else(|| {
            unsupported("frm-collision-energy has no collision energy of 0 V or more")
        })?;
    match energies.as_slice() {
        [e] => Ok((if *e > 0.0 { 2 } else { 1 }, Some(*e))),
        several if several.iter().all(|e| *e > 0.0) => Ok((2, None)),
        several => Err(unsupported(format!(
            "frm-collision-energy {several:?} is partly 0 V: the frame is neither MS1 nor MS2"
        ))),
    }
}

/// Metadata of one frame.
#[derive(Clone, Debug)]
pub struct Frame {
    /// Start time in seconds.
    pub start_time: f64,
    /// 2 for a frame with a collision energy (all-ions fragmentation), else 1.
    ms_level: i32,
    /// Collision energy in V; `None` when it was stepped.
    pub collision_energy: Option<f64>,
    pub negative: bool,
    drift_period: f64,
    calibration: Calibration,
}

impl Frame {
    /// 2 for a frame with a collision energy, else 1.
    pub fn ms_level(&self) -> i32 {
        self.ms_level
    }

    /// True when the frame stores a residual m/z correction that is not applied, as in
    /// msconvert (see [`super::RESIDUAL_WARNING`]).
    pub fn residual_not_applied(&self) -> bool {
        self.calibration.residual_not_applied
    }

    /// Drift time of a drift scan in milliseconds.
    pub fn drift_time(&self, scan: usize) -> f64 {
        scan as f64 * self.drift_period
    }
}

/// The stored points of one frame.
#[derive(Debug)]
pub struct FrameData {
    /// TOF sample index of each point.
    pub tof: Vec<i64>,
    /// Intensity of each point.
    pub counts: Vec<i32>,
    /// First point of each drift scan, then the number of points.
    pub starts: Vec<usize>,
}

impl FrameData {
    /// The drift scans with stored points, 0-based.
    pub fn scans(&self) -> impl Iterator<Item = usize> + '_ {
        scans_with_points(&self.starts)
    }

    /// Sum of the intensities.
    pub fn total(&self) -> f64 {
        self.counts.iter().map(|&c| i64::from(c)).sum::<i64>() as f64
    }
}

fn scans_with_points(starts: &[usize]) -> impl Iterator<Item = usize> + '_ {
    starts
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[1] > w[0])
        .map(|(s, _)| s)
}

/// An open `.mbi` file.
pub struct MbiFile {
    file: File,
    file_len: u64,
    frames: Vec<Frame>,
    sample_rate: f64,
    /// `adc-mass-spec-range`: the upper end of the scan window.
    pub max_mz: f64,
    /// `acq-software-version`.
    pub software_version: String,
    /// `acq-ms-model`.
    pub instrument_model: String,
    /// `acq-timestamp` without its fraction, as an XML dateTime.
    pub start_time_stamp: String,
    last: Mutex<Option<(usize, Arc<FrameData>)>>,
}

/// `acq-timestamp` ("2024-02-16 21:02:20.178720+00:00") as msconvert writes it.
fn xml_date_time(text: &str) -> Result<String> {
    let bad = || {
        unsupported(format!(
            "acq-timestamp {text:.60?} is not in the known format"
        ))
    };
    // as pwiz: the fraction and what follows it are not looked at
    let whole = text.split('.').next().unwrap_or_default();
    let pattern = b"0000-00-00 00:00:00";
    let matches = whole.len() == pattern.len()
        && whole.bytes().zip(pattern).all(|(b, &p)| match p {
            b'0' => b.is_ascii_digit(),
            _ => b == p,
        });
    if !matches {
        return Err(bad());
    }
    Ok(format!("{}T{}Z", &whole[..10], &whole[11..]))
}

impl MbiFile {
    /// Opens `path` and checks the metadata of every frame.
    pub fn open(path: &Path) -> Result<Self> {
        let file_len = std::fs::metadata(path)?.len();
        let access = FileAccessProperties::new().with_locking(FileLocking::Disabled);
        let file = File::open_streaming_with_options(path, access)
            .map_err(|e| malformed(format!("not a readable HDF5 file: {e}")))?;
        let global = Attributes::read(&file, "data-description/global-description")?;
        let sample_rate = global.number("adc-sample-rate")?;
        if sample_rate <= 0.0 {
            return Err(malformed(format!("adc-sample-rate is {sample_rate}")));
        }
        let max_mz = global.number("adc-mass-spec-range")?;

        let cubes = file
            .group("data-cubes")
            .and_then(|g: Group| g.groups())
            .map_err(|e| malformed(format!("group data-cubes: {e}")))?;
        let count = cubes.len();
        let named = global.text("acq-num-frames");
        if named.as_ref().ok().and_then(|n| n.trim().parse().ok()) != Some(count) {
            warn(&format!(
                "{WHO} the run names {} frames, but the file holds {count}; those are read",
                named.unwrap_or("no number of")
            ));
        }
        let frames = (1..=count)
            .map(|n| {
                Attributes::read(&file, &format!("data-description/frame-{n}-metadata"))
                    .and_then(|m| parse_frame(&m))
                    .map_err(|e| in_frame(n, e))
            })
            .collect::<Result<Vec<Frame>>>()?;
        if let Some(n) = frames.iter().position(|f| f.negative) {
            warn(&format!(
                "{WHO} negative polarity (first: frame {}) is written as msconvert's code does, but was not compared with its output",
                n + 1
            ));
        }
        if let Some(n) = frames.iter().position(|f| f.collision_energy.is_none()) {
            warn(&format!(
                "{WHO} collision energy left out where it was stepped (first: frame {})",
                n + 1
            ));
        }
        let label = |name: &str| {
            optional(&format!("{WHO} {name}"), global.text(name))
                .unwrap_or_default()
                .to_string()
        };
        Ok(MbiFile {
            sample_rate,
            max_mz,
            software_version: label("acq-software-version"),
            instrument_model: label("acq-ms-model"),
            start_time_stamp: optional(
                &format!("{WHO} start time"),
                global.text("acq-timestamp").and_then(xml_date_time),
            )
            .unwrap_or_default(),
            file,
            file_len,
            frames,
            last: Mutex::new(None),
        })
    }

    /// The frames in order; frame N of the file is at N - 1.
    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    /// m/z of a TOF sample index in `frame`.
    pub fn mz(&self, frame: &Frame, tof: i64) -> f64 {
        frame.calibration.mz(tof, self.sample_rate)
    }

    /// The drift scans of frame `n` (from 1) that have stored points.
    pub fn scans(&self, n: usize) -> Result<Vec<usize>> {
        let starts = self
            .row_starts(n, "index-counts", self.dataset(n, "data-counts", 1)?.1)
            .map_err(|e| in_frame(n, e))?;
        Ok(scans_with_points(&starts).collect())
    }

    /// The points of frame `n` (from 1). The last frame read is kept: drift scans of one frame
    /// are read one after another.
    pub fn frame_data(&self, n: usize) -> Result<Arc<FrameData>> {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((held, data)) = &*last
            && *held == n
        {
            return Ok(data.clone());
        }
        let data = Arc::new(self.read_data(n).map_err(|e| in_frame(n, e))?);
        *last = Some((n, data.clone()));
        Ok(data)
    }

    fn read_data(&self, n: usize) -> Result<FrameData> {
        let (counts, points) = self.dataset(n, "data-counts", 1)?;
        let counts = read_i32(&counts, "data-counts")?;
        let (positions, runs) = self.dataset(n, "data-positions", 2)?;
        let positions = read_i32(&positions, "data-positions")?;
        let starts = self.row_starts(n, "index-counts", points)?;
        let run_starts = self.row_starts(n, "index-positions", runs)?;
        if starts.len() != run_starts.len() {
            return Err(malformed(
                "index-counts and index-positions differ in length",
            ));
        }
        if counts.iter().any(|&c| c < 0) {
            return Err(unsupported("data-counts has a negative intensity"));
        }
        // The runs must hold exactly one index per intensity, which also bounds `tof`.
        let mut tof = Vec::with_capacity(counts.len());
        for scan in 0..starts.len() - 1 {
            for run in run_starts[scan]..run_starts[scan + 1] {
                let (from, to) = (positions[2 * run], positions[2 * run + 1]);
                let after = tof.last().filter(|_| tof.len() > starts[scan]);
                if from < 0 || to < from || after.is_some_and(|&t| i64::from(from) <= t) {
                    return Err(malformed(format!(
                        "data-positions run {run} ({from}..{to}) is not in order"
                    )));
                }
                if (to - from) as usize > starts[scan + 1] - tof.len() {
                    return Err(malformed(format!(
                        "drift scan {scan} has more TOF samples than intensities"
                    )));
                }
                tof.extend(i64::from(from)..i64::from(to));
            }
            if tof.len() != starts[scan + 1] {
                return Err(malformed(format!(
                    "drift scan {scan} has fewer TOF samples than intensities"
                )));
            }
        }
        Ok(FrameData {
            tof,
            counts,
            starts,
        })
    }

    /// The row starts in `name`, checked to rise from 0 to at most `len`, then `len`.
    fn row_starts(&self, n: usize, name: &str, len: usize) -> Result<Vec<usize>> {
        let (dataset, _) = self.dataset(n, name, 1)?;
        let mut starts = read_i32(&dataset, name)?
            .into_iter()
            .map(|v| usize::try_from(v).map_err(|_| malformed(format!("{name} is negative"))))
            .collect::<Result<Vec<_>>>()?;
        starts.push(len);
        if starts[0] != 0 || starts.windows(2).any(|w| w[1] < w[0]) {
            return Err(malformed(format!("{name} does not rise from 0 to {len}")));
        }
        Ok(starts)
    }

    /// Dataset `name` of frame `n`, 32-bit integers in rows of `width`, and its row count. Its
    /// size is checked against its stored chunks before anything is allocated for it.
    fn dataset(&self, n: usize, name: &str, width: u64) -> Result<(Dataset, usize)> {
        let err = |e: hdf5_pure::Error| malformed(format!("dataset {name}: {e}"));
        let dataset = self
            .file
            .dataset(&format!("data-cubes/frame-{n}-data/{name}"))
            .map_err(err)?;
        let shape = dataset.shape().map_err(err)?;
        let rows = match (shape.as_slice(), width) {
            ([rows], 1) => *rows,
            ([rows, w], _) if *w == width => *rows,
            _ => {
                return Err(unsupported(format!("dataset {name} has shape {shape:?}")));
            }
        };
        if !matches!(dataset.dtype().map_err(err)?, DType::I32) {
            return Err(unsupported(format!(
                "dataset {name} is not 32-bit integers"
            )));
        }
        let too_big = || malformed(format!("dataset {name} is larger than its stored data"));
        let bytes = rows.checked_mul(4 * width).ok_or_else(too_big)?;
        match dataset.layout().map_err(err)? {
            Layout::Chunked { chunk_shape, .. } => {
                let chunk_bytes = chunk_shape
                    .iter()
                    .try_fold(4u64, |a, &d| a.checked_mul(d))
                    .filter(|&c| c > 0 && c <= MAX_CHUNK_BYTES)
                    .ok_or_else(too_big)?;
                let mut stored = 0u64;
                for chunk in dataset.chunks().map_err(err)? {
                    let end = chunk.address.checked_add(chunk.storage_size);
                    if end.is_none_or(|e| e > self.file_len)
                        || chunk_bytes
                            > chunk
                                .storage_size
                                .saturating_mul(MAX_EXPANSION)
                                .max(1 << 16)
                    {
                        return Err(too_big());
                    }
                    stored = stored.saturating_add(chunk_bytes);
                }
                if bytes > stored {
                    return Err(too_big());
                }
            }
            _ if bytes <= self.file_len => {}
            _ => return Err(too_big()),
        }
        let rows = usize::try_from(rows).map_err(|_| too_big())?;
        Ok((dataset, rows))
    }
}

fn read_i32(dataset: &Dataset, name: &str) -> Result<Vec<i32>> {
    dataset
        .read_i32()
        .map_err(|e| malformed(format!("dataset {name}: {e}")))
}

/// Names the frame an error comes from.
fn in_frame(n: usize, e: Error) -> Error {
    match e {
        Error::Unsupported(m) => Error::Unsupported(format!("{m} (frame {n})")),
        Error::Malformed(m) => Error::Malformed(format!("{m} (frame {n})")),
        other => other,
    }
}

fn parse_frame(m: &Attributes) -> Result<Frame> {
    let polarity = m.text("frm-polarity")?;
    // pwiz `translatePolarity`
    let negative = polarity.eq_ignore_ascii_case("negative");
    if !negative && !polarity.eq_ignore_ascii_case("positive") {
        return Err(unsupported(format!("unknown polarity {polarity:.20?}")));
    }
    // Multiplexed frames, and calibration fields that are empty in every file checked. The
    // frm-frag-* fields describe the method; nothing here depends on them.
    m.only("frm-mux-gate", &["0"])?;
    for name in [
        "frm-mux-sequence",
        "cal-ms-polynomial",
        "cal-ms-power-flags",
    ] {
        m.only(name, &[])?;
    }
    let drift_period = m.number("frm-dt-period")?;
    if drift_period <= 0.0 {
        return Err(malformed(format!("frm-dt-period is {drift_period}")));
    }
    let (ms_level, collision_energy) = collision_energy(m.optional("frm-collision-energy")?)?;
    Ok(Frame {
        start_time: m.number("frm-start-time")?,
        ms_level,
        collision_energy,
        negative,
        drift_period,
        calibration: Calibration::parse(m.text("cal-ms-traditional")?)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collision_energy_and_level() {
        let json =
            |setpoints: &str| format!(r#"{{"interval_ms": 1.0, "setpoints": [{setpoints}]}}"#);
        let one = r#"{"interval_count": 1, "collision_energy_v": 21.0}"#;
        assert_eq!(collision_energy(None).unwrap(), (1, Some(0.0)));
        assert_eq!(collision_energy(Some("")).unwrap(), (1, Some(0.0)));
        assert_eq!(collision_energy(Some(&json(one))).unwrap(), (2, Some(21.0)));
        let stepped = json(&format!("{one}, {one}"));
        assert_eq!(collision_energy(Some(&stepped)).unwrap(), (2, None));
        for bad in [
            json(&format!("{one}, {}", r#"{"collision_energy_v": 0.0}"#)),
            json(""),
            json(r#"{"interval_count": 1}"#),
            json(r#"{"collision_energy_v": -5.0}"#),
            "21.0".into(),
            "x".into(),
        ] {
            assert!(collision_energy(Some(&bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_unapplied_residual_correction_is_reported() {
        let parse = |terms: &str| {
            Calibration::parse(&format!(r#"{{"slope": 0.4, "intercept": 0.1{terms}}}"#))
                .unwrap()
                .residual_not_applied
        };
        assert!(parse(r#", "residual_terms": [0.0, 1.5]"#));
        assert!(parse(
            r#", "residual_terms": [1.5], "mz_residual_terms": []"#
        ));
        assert!(!parse(""));
        assert!(!parse(r#", "residual_terms": []"#));
        assert!(!parse(r#", "residual_terms": [0.0, 0]"#));
        assert!(!parse(r#", "mz_residual_terms": [1.5]"#));
        assert!(!parse(
            r#", "residual_terms": [1.5], "mz_residual_terms": [1.5]"#
        ));
    }

    #[test]
    fn calibration_applies_only_mz_residual_terms() {
        let old = r#"{"slope": 0.4, "intercept": 0.1, "residual_terms": [100.0]}"#;
        let new = r#"{"slope": 0.4, "intercept": 0.1, "mz_residual_terms": [100.0, 1.0]}"#;
        let plain = (0.4f64 * (50.0 - 0.1)).powi(2);
        let mz = |text| Calibration::parse(text).unwrap().mz(100_000, 2e9);
        assert_eq!(mz(old), plain);
        assert!((mz(new) / plain - (1.0 - 150e-6)).abs() < 1e-14);
        for bad in [
            r#"{"slope": 0.4}"#,
            r#"{"slope": 0.4, "intercept": 0.1, "quadratic": 1.0}"#,
            r#"{"slope": 0.4, "intercept": 0.1, "mz_residual_terms": ["x"]}"#,
            "[]",
        ] {
            assert!(Calibration::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn frames_never_checked_against_msconvert_are_refused() {
        let frame = |changes: &[(&str, &str)]| {
            let mut m = Attributes {
                group: "frame-1-metadata".into(),
                values: HashMap::new(),
            };
            for (k, v) in [
                ("frm-polarity", "Positive"),
                ("frm-mux-gate", "0"),
                ("frm-mux-sequence", ""),
                ("frm-dt-period", "0.1"),
                ("frm-start-time", "1.5"),
                (
                    "cal-ms-traditional",
                    r#"{"slope": 0.4, "intercept": 0.1, "mz_residual_terms": []}"#,
                ),
            ]
            .iter()
            .chain(changes)
            {
                m.values
                    .insert(k.to_string(), AttrValue::VarLenString(v.to_string()));
            }
            parse_frame(&m)
        };
        assert_eq!(frame(&[]).unwrap().ms_level(), 1);
        assert!(!frame(&[]).unwrap().negative);
        assert!(frame(&[("frm-polarity", "Negative")]).unwrap().negative);
        assert!(frame(&[("frm-frag-energy", "20")]).is_ok());
        for change in [
            ("frm-polarity", "both"),
            ("frm-polarity", ""),
            ("frm-mux-gate", "1"),
            ("frm-mux-sequence", "0101"),
            ("cal-ms-polynomial", "{}"),
            ("frm-dt-period", "0"),
            ("frm-dt-period", "NaN"),
            ("frm-start-time", ""),
            ("cal-ms-traditional", ""),
        ] {
            assert!(frame(&[change]).is_err(), "{change:?}");
        }
    }

    #[test]
    fn timestamp() {
        assert_eq!(
            xml_date_time("2024-02-16 21:02:20.178720+00:00").unwrap(),
            "2024-02-16T21:02:20Z"
        );
        for text in ["2024-02-16 21:02:20", "2024-02-16 21:02:20.1-05:00"] {
            assert_eq!(xml_date_time(text).unwrap(), "2024-02-16T21:02:20Z");
        }
        for bad in ["", "2024-02-16 21:02:20+00:00", "16.02.2024 21:02"] {
            assert!(xml_date_time(bad).is_err(), "{bad}");
        }
    }
}
