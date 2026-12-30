//! A profile mass spectrum whose file states no MS level has MS level 1 in the library, and peak
//! picking of MS level 1 centroids it (review O-library-5).

#![cfg(feature = "mzml")]
#![allow(missing_docs)]

use std::path::Path;

const MZML: &str = "../app/tests/data/mini-parity/inputs/BSA-FT-HCD.mzML";

#[test]
fn a_profile_without_ms_level_is_picked_as_ms1() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(MZML)).unwrap();
    let level = r#"<cvParam cvRef="MS" accession="MS:1000511" name="ms level" value="2"/>"#;
    assert_eq!(text.matches(level).count(), 1);
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-ms-level.mzML");
    // the offsets of the index no longer fit: drop it, the reader then scans the file
    let text = text.replace(level, "");
    let text = match (text.find("<indexedmzML"), text.find("<mzML")) {
        (Some(_), Some(start)) => {
            let end = text.find("</mzML>").unwrap() + "</mzML>".len();
            format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n{}\n",
                &text[start..end]
            )
        }
        _ => text,
    };
    std::fs::write(&path, text).unwrap();

    let profile = rawbridge::open(&path).unwrap().get(0).unwrap();
    assert_eq!(profile.ms_level, 1);
    assert!(!profile.centroided);

    let mut settings = rawbridge::Settings::default();
    settings.peak_picking.enabled = true;
    let picked = rawbridge::open_with(&path, &settings)
        .unwrap()
        .get(0)
        .unwrap();
    assert_eq!(picked.ms_level, 1);
    assert!(picked.centroided, "the library's MS level 1 is picked");
    assert!(picked.len() < profile.len());
}
