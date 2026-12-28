//! Checks on the public ProteoWizard Agilent test corpus (`Reader_Agilent_Test.data`). The
//! files are not in this repository: set `AGILENT_PUBLIC_CORPUS` to the extracted
//! `Reader_Agilent_Test.data` directory and run `cargo test --test public_fixtures -- --ignored`.
//! `python scripts/fetch_public_fixtures.py DEST` downloads and hash-checks them into
//! `DEST/Reader_Agilent_Test.data`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use rawbridge_agilent::AgilentDataset;

fn fixture(name: &str) -> PathBuf {
    let root = std::env::var_os("AGILENT_PUBLIC_CORPUS")
        .expect("set AGILENT_PUBLIC_CORPUS to the Reader_Agilent_Test.data directory (absolute: tests run from the crate directory)");
    PathBuf::from(root).join(name)
}

fn signal_devices(name: &str) -> Vec<(String, String, i64)> {
    let ds = AgilentDataset::open(fixture(name)).unwrap();
    ds.traces()
        .iter()
        .filter_map(|t| {
            Some((
                t.extra.get("device_file")?.as_str()?.to_owned(),
                t.extra.get("device")?.as_str()?.to_owned(),
                t.extra.get("device_id")?.as_i64()?,
            ))
        })
        .collect()
}

/// `DAD1.cd` holds device word 4; `Devices.xml` lists the DAD as `DeviceID` 3.
#[test]
#[ignore = "needs AGILENT_PUBLIC_CORPUS"]
fn dad_signal_is_attributed_to_the_dad() {
    let devs = signal_devices("TOFsulfasMS4GHzDualMode+DADSpectra+UVSignal272-NoProfile.d");
    assert!(
        devs.contains(&("DAD1.cd".into(), "DAD".into(), 3)),
        "{devs:?}"
    );
    assert!(
        devs.contains(&("TCC1.cd".into(), "TCC".into(), 2)),
        "{devs:?}"
    );
    assert!(
        devs.iter().all(|(f, d, _)| f.starts_with(d.as_str())),
        "{devs:?}"
    );
}

/// This `TCC1.cd` holds device word 1, the TandemQuadrupole's `DeviceID`; the TCC is 2.
#[test]
#[ignore = "needs AGILENT_PUBLIC_CORPUS"]
fn tcc_signal_is_not_attributed_to_the_mass_spectrometer() {
    let devs = signal_devices("GFb_4Scan_TimeSegs_1530_100ng.d");
    assert!(!devs.is_empty());
    assert!(
        devs.iter()
            .all(|d| d.0 == "TCC1.cd" && d.1 == "TCC" && d.2 == 2),
        "{devs:?}"
    );
}

/// The MRM transitions follow the method, not per-scan product m/z jitter: the scans grouped by
/// scan method, time segment, precursor and collision energy, one transition per product. The GFb
/// method (`192_1.xml`) lists two MRM compounds (y7 813.16, y4 480.24); msconvert 3.0.26121
/// lists 3 SRM chromatograms for GFb and 16 for Thyrxox because the recorded product m/z of
/// one transition differs by about 0.002 between scans. Expected: 2 and 8 (4 products in each
/// of 2 time segments).
#[test]
#[ignore = "needs AGILENT_PUBLIC_CORPUS"]
fn mrm_transition_counts_follow_the_method() {
    for (name, want) in [
        ("GFb_4Scan_TimeSegs_1530_100ng.d", 2),
        ("Thyrxox 5 TS Diff Scan B.d", 8),
    ] {
        let mut ds = AgilentDataset::open(fixture(name)).unwrap();
        let mrm: Vec<_> = (0u64..)
            .zip(ds.records())
            .filter(|(_, r)| r.scan_type == 256)
            .map(|(i, r)| {
                let bits = |v: Option<f64>| v.map(f64::to_bits);
                let group = (
                    r.scan_method_id.expect("scan method"),
                    r.time_segment_id,
                    bits(r.mz_of_interest),
                    bits(r.collision_energy),
                );
                (i, group)
            })
            .collect();
        let mut products = BTreeMap::new();
        for (i, group) in mrm {
            let n = ds.read_spectrum(0, i).unwrap().mz.len();
            let most = products.entry(group).or_insert(0);
            *most = n.max(*most);
        }
        let count: usize = products.values().sum();
        assert_eq!(count, want, "{name}: {products:?}");
    }
}
