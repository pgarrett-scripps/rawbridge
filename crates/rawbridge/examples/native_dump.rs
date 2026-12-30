//! Spectra as the vendor's native reader crate gives them, one JSON line each, for the agreement
//! test (`scripts/agreement`): the counterpart of `agreement_dump`, which reads the same file
//! through [`rawbridge::Run`].
//!
//! `cargo run -p rawbridge --features all-formats --example native_dump -- FILE [LIMIT]`
//!
//! The first line is `{"reader", "len"}` (plus `"granularity"` where the native spectra are not
//! one per stored scan). Then one line per spectrum (the first LIMIT): only the keys the native
//! reader gives, under the names and in the units of [`rawbridge::Spectrum`]'s serde form, with
//! the native id the library gives the same spectrum; or `{"native_id" | "index", "error"}`.
//!
//! Native readers: Bruker BAF (`BafDataset`), Bruker TDF (`TdfReader`, one spectrum per mobility
//! scan), SCIEX WIFF (`SciexDataset`), Agilent MassHunter (`AgilentDataset`) and Waters
//! (`WatersRawDataset`). Every other format prints `{"reader": null, "len": 0}`.

use rawbridge::Format;
use rawbridge_core::Spectrum as Native;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::io::Write;

type Out = std::io::BufWriter<std::io::StdoutLock<'static>>;
type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> Res<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("usage: native_dump FILE [LIMIT]")?;
    let limit: usize = args.next().map_or(Ok(usize::MAX), |n| n.parse())?;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    match rawbridge::detect(&path)? {
        Format::BrukerBaf => baf(&path, limit, &mut out)?,
        Format::BrukerTdf => tdf(&path, limit, &mut out)?,
        Format::SciexWiff | Format::SciexWiff2 => sciex(&path, limit, &mut out)?,
        Format::Agilent => agilent(&path, limit, &mut out)?,
        Format::Waters => waters(&path, limit, &mut out)?,
        _ => writeln!(out, "{}", json!({"reader": null, "len": 0}))?,
    }
    out.flush()?;
    Ok(())
}

fn baf(path: &str, limit: usize, out: &mut Out) -> Res<()> {
    let ds = rawbridge_bruker::baf::BafDataset::open(path)?;
    writeln!(out, "{}", json!({"reader": "BafDataset", "len": ds.len()}))?;
    for k in 0..ds.len().min(limit) {
        line(out, k, ds.read_spectrum(0, k as u64))?;
    }
    Ok(())
}

fn sciex(path: &str, limit: usize, out: &mut Out) -> Res<()> {
    let mut ds = rawbridge_sciex::SciexDataset::open(path)?;
    let runs = ds.runs();
    writeln!(
        out,
        "{}",
        json!({"reader": "SciexDataset", "len": ds.len(), "samples": runs.len()})
    )?;
    let mut n = 0;
    'runs: for run in runs {
        for k in 0..run.scan_count {
            if n == limit {
                break 'runs;
            }
            line(out, n, ds.read_spectrum(run.index, k))?;
            n += 1;
        }
    }
    Ok(())
}

fn agilent(path: &str, limit: usize, out: &mut Out) -> Res<()> {
    let mut ds = rawbridge_agilent::AgilentDataset::open(path)?;
    let mut head = json!({"reader": "AgilentDataset", "len": ds.len()});
    // Ion mobility: the records are the drift bins (the frame sums are left out). The native
    // reader names them by their MSScan.bin scanId; the library (pwiz MIDAC) by frame index *
    // drift bins per frame + drift bin - 1, the bins per frame being the first frame method's
    // MaxMsPerFrame less the frame sum.
    let mut ims = None;
    if let Some((frames, methods)) = ds.ims_frames() {
        head["granularity"] = json!("drift_bin");
        let pos: HashMap<i32, i64> = frames
            .iter()
            .enumerate()
            .map(|(i, f)| (f.frame_id, i as i64))
            .collect();
        let bins = frames
            .first()
            .and_then(|f| methods.iter().find(|m| m.id == f.method_id))
            .and_then(|m| m.max_ms_per_frame)
            .map(|n| n - 1);
        head["drift_bins_per_frame"] = json!(bins);
        ims = bins.map(|b| (pos, b));
    }
    writeln!(out, "{head}")?;
    for k in 0..ds.len().min(limit) {
        let r = &ds.records()[k];
        let id = match (&ims, r.frame_id, r.drift_bin) {
            (Some((pos, bins)), Some(f), Some(d)) => pos
                .get(&f)
                .map(|i| format!("scanId={}", i * bins + i64::from(d) - 1)),
            _ => Some(format!("scanId={}", r.scan_id)),
        };
        let v = match ds.read_spectrum(0, k as u64) {
            Ok(sp) => {
                let mut v = core_json(&sp);
                if let Some(id) = &id {
                    v["native_id"] = json!(id);
                }
                v
            }
            Err(e) => match id {
                Some(id) => json!({"native_id": id, "error": e.to_string()}),
                None => json!({"index": k, "error": e.to_string()}),
            },
        };
        writeln!(out, "{v}")?;
    }
    Ok(())
}

fn waters(path: &str, limit: usize, out: &mut Out) -> Res<()> {
    let mut ds = rawbridge_waters::WatersRawDataset::open(path)?;
    let runs = ds.runs();
    // Run 1 holds the drift bins of the functions with a drift index; run 0 the same scans
    // summed over their bins (under the same native ids as the bins), so these are left out.
    let split: BTreeSet<u32> = ds
        .functions()
        .iter()
        .filter(|f| f.drift.is_some())
        .map(|f| f.number)
        .collect();
    let bins = runs.get(1).map_or(0, |r| r.scan_count);
    let mut head = json!({"reader": "WatersRawDataset", "len": ds.len()});
    if bins > 0 {
        head["len"] = json!(bins);
        head["granularity"] = json!("drift_bin");
        head["summed_scans"] = json!(ds.len());
        head["drift_functions"] = json!(split);
    }
    writeln!(out, "{head}")?;
    let mut n = 0;
    for k in 0..bins {
        if n == limit {
            return Ok(());
        }
        line(out, n, ds.read_spectrum(1, k))?;
        n += 1;
    }
    for k in 0..ds.len() as u64 {
        if n == limit {
            break;
        }
        let sp = ds.read_spectrum(0, k);
        let function = sp.as_ref().ok().and_then(|s| s.extra.get("function"));
        if bins > 0
            && function
                .and_then(Value::as_u64)
                .is_some_and(|f| split.contains(&(f as u32)))
        {
            continue;
        }
        line(out, n, sp)?;
        n += 1;
    }
    Ok(())
}

/// One line from a spectrum of `rawbridge_core`'s model, or its error.
fn line(out: &mut Out, index: usize, sp: rawbridge_core::Result<Native>) -> Res<()> {
    let v = match sp {
        Ok(sp) => core_json(&sp),
        Err(e) => json!({"index": index, "error": e.to_string()}),
    };
    writeln!(out, "{v}")?;
    Ok(())
}

fn put<T: serde::Serialize>(m: &mut Map<String, Value>, key: &str, v: Option<T>) {
    if let Some(v) = v {
        m.insert(key.into(), json!(v));
    }
}

/// The keys of a `rawbridge_core::Spectrum` that `rawbridge::Spectrum` also has.
fn core_json(sp: &Native) -> Value {
    let mut m = Map::new();
    m.insert(
        "native_id".into(),
        json!(
            sp.native_id
                .clone()
                .unwrap_or_else(|| format!("index={}", sp.index))
        ),
    );
    m.insert("ms_level".into(), json!(sp.ms_level));
    // `None`: the file states no time for this spectrum
    m.insert("rt".into(), json!(sp.rt_s));
    m.insert("polarity".into(), json!(sp.polarity));
    m.insert("centroided".into(), json!(sp.centroided));
    m.insert("mz".into(), json!(sp.mz));
    m.insert("intensity".into(), json!(sp.intensity));
    put(&mut m, "tic", sp.total_ion_current);
    put(&mut m, "base_peak_mz", sp.base_peak_mz);
    put(&mut m, "base_peak_intensity", sp.base_peak_intensity);
    put(&mut m, "scan_window", sp.scan_window_mz);
    // Waters and Agilent drift bins: the bin's drift time
    if let Some(t) = sp.extra.get("drift_time_ms").and_then(Value::as_f64) {
        m.insert(
            "scan_ion_mobility".into(),
            json!({"value": t, "unit": "drift_time_ms"}),
        );
    }
    let mut p = Map::new();
    put(&mut p, "selected_mz", sp.precursor_mz);
    if let Some([lo, hi]) = sp.isolation_window_mz {
        // The native model gives the window as [lower, upper]: the target is the precursor m/z
        // when it lies in the window, else the window's middle.
        let target = sp
            .precursor_mz
            .filter(|t| (lo..=hi).contains(t))
            .unwrap_or(f64::midpoint(lo, hi));
        p.insert("isolation_target_mz".into(), json!(target));
        p.insert("isolation_lower_offset".into(), json!(target - lo));
        p.insert("isolation_upper_offset".into(), json!(hi - target));
    }
    put(&mut p, "charge", sp.precursor_charge);
    put(&mut p, "intensity", sp.precursor_intensity);
    put(&mut p, "collision_energy", sp.collision_energy);
    if !p.is_empty() {
        m.insert("precursors".into(), json!([p]));
    }
    Value::Object(m)
}

/// timsTOF TDF: one spectrum per mobility scan of every frame, `frame=F scan=S` (S 1-based), as
/// the library numbers them with `combine_ion_mobility_spectra = false`.
fn tdf(path: &str, limit: usize, out: &mut Out) -> Res<()> {
    use rawbridge_bruker::tdf::{Polarity, TdfReader};
    let r = TdfReader::open(path)?;
    let scans: usize = r.frames().map(|f| f.scan_count).sum();
    writeln!(
        out,
        "{}",
        json!({"reader": "TdfReader", "len": scans, "frames": r.len(), "granularity": "scan"})
    )?;
    let g = r.global_metadata();
    let window = match (g.number("MzAcqRangeLower"), g.number("MzAcqRangeUpper")) {
        (Ok(lo), Ok(hi)) => Some([lo, hi]),
        _ => None,
    };
    // The isolations of each MS/MS frame, by scan range [begin, end).
    let mut isolations: HashMap<u64, Vec<(u32, u32, Value)>> = HashMap::new();
    let precursors: HashMap<u64, _> = r.precursors()?.into_iter().map(|p| (p.id, p)).collect();
    for row in r.pasef_frame_msms_info()? {
        let mut p = Map::new();
        if let Some(pre) = row.precursor.and_then(|id| precursors.get(&id)) {
            p.insert("selected_mz".into(), json!(pre.monoisotopic_mz));
            p.insert("charge".into(), json!(pre.charge));
            p.insert("intensity".into(), json!(pre.intensity));
        }
        p.insert("isolation_target_mz".into(), json!(row.isolation_mz));
        p.insert(
            "isolation_lower_offset".into(),
            json!(row.isolation_width / 2.0),
        );
        p.insert(
            "isolation_upper_offset".into(),
            json!(row.isolation_width / 2.0),
        );
        p.insert("collision_energy".into(), json!(row.collision_energy));
        isolations.entry(row.frame).or_default().push((
            row.scan_num_begin,
            row.scan_num_end,
            Value::Object(p),
        ));
    }
    let mut groups: HashMap<u32, Vec<(u32, u32, Value)>> = HashMap::new();
    for w in r.dia_frame_msms_windows()? {
        let p = json!({
            "isolation_target_mz": w.isolation_mz,
            "isolation_lower_offset": w.isolation_width / 2.0,
            "isolation_upper_offset": w.isolation_width / 2.0,
            "collision_energy": w.collision_energy,
        });
        groups
            .entry(w.window_group)
            .or_default()
            .push((w.scan_num_begin, w.scan_num_end, p));
    }
    for info in r.dia_frame_msms_info()? {
        if let Some(ws) = groups.get(&info.window_group) {
            isolations
                .entry(info.frame)
                .or_default()
                .extend(ws.iter().cloned());
        }
    }

    let mut n = 0;
    let frames: Vec<_> = r.frames().cloned().collect();
    for f in frames {
        if n == limit {
            break;
        }
        let id = |scan: usize| format!("frame={} scan={}", f.id, scan + 1);
        let read = r.read_frame(f.id).and_then(|fr| {
            let mz = r.mz_model(f.id)?;
            let im = r.mobility_model(f.id)?;
            Ok((fr, mz, im))
        });
        let (frame, mz_model, im_model) = match read {
            Ok(x) => x,
            Err(e) => {
                for scan in 0..f.scan_count {
                    if n == limit {
                        break;
                    }
                    let v = json!({"native_id": id(scan), "error": e.to_string()});
                    writeln!(out, "{v}")?;
                    n += 1;
                }
                continue;
            }
        };
        let empty = Vec::new();
        let iso = isolations.get(&f.id).unwrap_or(&empty);
        for scan in 0..frame.scan_count() {
            if n == limit {
                break;
            }
            n += 1;
            let span = frame.scan_offsets[scan]..frame.scan_offsets[scan + 1];
            let mz: Result<Vec<f64>, _> = frame.tof_indices[span.clone()]
                .iter()
                .map(|&t| mz_model.mz(f64::from(t)))
                .collect();
            let (mz, k0) = match (mz, im_model.one_over_k0(scan as f64)) {
                (Ok(mz), Ok(k0)) => (mz, k0),
                (Err(e), _) | (_, Err(e)) => {
                    writeln!(
                        out,
                        "{}",
                        json!({"native_id": id(scan), "error": e.to_string()})
                    )?;
                    continue;
                }
            };
            let intensity: Vec<f32> = frame.intensities[span].iter().map(|&v| v as f32).collect();
            let mut m = Map::new();
            m.insert("native_id".into(), json!(id(scan)));
            m.insert("ms_level".into(), json!(f.ms_level()));
            m.insert("rt".into(), json!(f.retention_time_seconds));
            m.insert(
                "polarity".into(),
                json!(match f.polarity {
                    Polarity::Positive => "positive",
                    Polarity::Negative => "negative",
                    _ => "unknown",
                }),
            );
            m.insert("mz".into(), json!(mz));
            m.insert("intensity".into(), json!(intensity));
            put(&mut m, "scan_window", window);
            m.insert(
                "scan_ion_mobility".into(),
                json!({"value": k0, "unit": "inverse_k0_vs_per_cm2"}),
            );
            let s = scan as u32;
            let pre: Vec<&Value> = iso
                .iter()
                .filter(|(b, e, _)| (*b..*e).contains(&s))
                .map(|(_, _, p)| p)
                .collect();
            if !pre.is_empty() {
                m.insert("precursors".into(), json!(pre));
            }
            writeln!(out, "{}", Value::Object(m))?;
        }
    }
    Ok(())
}
