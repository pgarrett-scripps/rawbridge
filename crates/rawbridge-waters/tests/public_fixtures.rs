//! Public ProteoWizard Waters acquisitions (pwiz `Reader_Waters_Test.data`), downloaded by
//! `scripts/fetch_public_fixtures.py` at the revision in `scripts/public-fixtures.json` and
//! never committed. Run with
//! `WATERS_PUBLIC_CORPUS=corpus/public cargo test -p sage-plus-waters --test public_fixtures -- --ignored`.

use std::path::PathBuf;

use rawbridge_waters::WatersRawDataset;

fn corpus() -> PathBuf {
    let corpus = PathBuf::from(
        std::env::var("WATERS_PUBLIC_CORPUS").expect("WATERS_PUBLIC_CORPUS is not set"),
    );
    if corpus.is_absolute() {
        corpus
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(corpus)
    }
}

fn open(name: &str) -> WatersRawDataset {
    WatersRawDataset::open(corpus().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// QC_LCMS2-2_23_268-1-1.raw: three functions and four `_CHROnnn.DAT` analog channels
/// (ProteoWizard msconvert 3.0.26121 lists four analog chromatograms).
#[test]
#[ignore = "needs the public corpus (scripts/fetch_public_fixtures.py)"]
fn qc_lcms2_opens_with_four_analog_channels() {
    let ds = open("QC_LCMS2-2_23_268-1-1.raw");
    assert!(!ds.is_empty());
    let traces = ds.traces();
    let analog: Vec<_> = traces
        .iter()
        .filter(|t| t.extra.contains_key("analog_channel"))
        .collect();
    assert_eq!(analog.len(), 4, "{analog:#?}");
}

/// Every analog channel of QC_LCMS2-2_23_268-1-1.raw takes its name and unit from its
/// `_CHROMS.INF` record. The file's u16 at byte 2 is 1, but four 85-byte records follow the
/// 128-byte header; msconvert-rs defect draft openreadout-5.
#[test]
#[ignore = "needs the public corpus (scripts/fetch_public_fixtures.py)"]
fn qc_lcms2_analog_channels_are_named_from_chroms_inf() {
    let ds = open("QC_LCMS2-2_23_268-1-1.raw");
    let traces = ds.traces();
    let analog: Vec<_> = traces
        .iter()
        .filter(|t| t.extra.contains_key("analog_channel"))
        .map(|t| (t.channels[0].name.trim(), t.channels[0].unit.as_deref()))
        .collect();
    assert_eq!(
        analog,
        [
            ("System Pressure", Some("psi")),
            ("% A", Some("%")),
            ("(1) CM Selected Column Temp", Some("° C")),
            ("(3) ELSD Signal", Some("LSU")),
        ]
    );
}
