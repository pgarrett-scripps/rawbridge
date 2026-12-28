//! Regression tests on public SCIEX acquisitions from the ProteoWizard test corpus
//! (`scripts/public-fixtures.json`, fetched by `scripts/fetch_public_fixtures.py`).
//! Ignored by default; run with
//! `SCIEX_PUBLIC_CORPUS=corpus/public cargo test --test public_fixtures -- --ignored`.

use std::path::{Path, PathBuf};

use rawbridge_sciex::SciexDataset;
use serde_json::Value;

fn corpus(name: &str) -> PathBuf {
    let dir = std::env::var("SCIEX_PUBLIC_CORPUS").expect("set SCIEX_PUBLIC_CORPUS");
    Path::new(&dir).join(name)
}

fn vendor(name: &str) -> Value {
    let ds = SciexDataset::open(corpus(name)).unwrap();
    ds.vendor_metadata().unwrap()
}

fn mass_ranges(v: &Value) -> &Vec<Value> {
    v["experiments"][0]["mass_ranges"].as_array().unwrap()
}

/// Mean seconds per cycle of sample 1: the index time span over the number of cycles.
fn cycle_s(name: &str) -> f64 {
    let ds = SciexDataset::open(corpus(name)).unwrap();
    let runs = ds.runs();
    let run = &runs[0];
    let [start, end] = run.rt_range_s.unwrap();
    let cycles = run.extra["cycles"].as_f64().unwrap();
    (end - start) / (cycles - 1.0)
}

/// Unscheduled MRM (`sMRM` flag 0), `MassRangeEx` layout: the 4th value of each transition is
/// its dwell time in ms, not an expected retention time. The cycle time confirms it: 33
/// transitions of 20 ms dwell plus a 5 ms pause each is 0.825 s, the measured cycle.
#[test]
#[ignore = "needs SCIEX_PUBLIC_CORPUS"]
fn unscheduled_mass_range_ex_value_is_dwell_time() {
    let v = vendor("PressureTrace1.wiff");
    let ranges = mass_ranges(&v);
    assert_eq!(ranges.len(), 33);
    for r in ranges {
        assert!(r["expected_rt_min"].is_null(), "{r}");
        assert_eq!(r["parameters"]["dwell_ms"], 20.0, "{r}");
    }
    let expected = 33.0 * (0.020 + 0.005);
    assert!((cycle_s("PressureTrace1.wiff") - expected).abs() < 0.005);
}

/// Older `MassRange` layout (Analyst 1.4.2): the 4th value is also the dwell time in ms, as
/// upstream reads it. 6 transitions of 100 ms plus a 5 ms pause each is 0.630 s, the measured
/// cycle, so the value is not a target time (ProteoWizard reports it as one through the
/// vendor API).
#[test]
#[ignore = "needs SCIEX_PUBLIC_CORPUS"]
fn mass_range_value_is_dwell_time() {
    let v = vendor("Enolase_repeats_AQv1.4.2.wiff");
    let ranges = mass_ranges(&v);
    assert_eq!(ranges.len(), 6);
    for r in ranges {
        assert!(r["expected_rt_min"].is_null(), "{r}");
        assert_eq!(r["parameters"]["dwell_ms"], 100.0, "{r}");
    }
    let expected = 6.0 * (0.100 + 0.005);
    assert!((cycle_s("Enolase_repeats_AQv1.4.2.wiff") - expected).abs() < 0.005);
}

/// Every sample of a multi-sample `.wiff` has its own acquisition start (`SampleTable` holds
/// one record per sample), on the clock and UTC offset of sample 1.
#[test]
#[ignore = "needs SCIEX_PUBLIC_CORPUS"]
fn every_sample_has_its_start_time() {
    let v = vendor("Enolase_repeats_AQv1.4.2.wiff");
    let samples = v["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 10);
    let starts: Vec<&str> = samples
        .iter()
        .map(|s| s["started_at"].as_str().unwrap_or_else(|| panic!("{s}")))
        .collect();
    assert_eq!(starts[0], "2007-09-18T21:59:06.000-07:00");
    // ProteoWizard 3.0.26121 reports 2007-09-18T22:56:59Z for sample 2 (the local clock).
    assert_eq!(starts[1], "2007-09-18T22:56:59.000-07:00");
    assert!(starts.windows(2).all(|w| w[0] < w[1]), "{starts:?}");
    assert!(starts.iter().all(|s| s.ends_with("-07:00")), "{starts:?}");
}
