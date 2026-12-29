//! Library crates must not turn on features that change behaviour for every crate in a
//! downstream build. `serde_json/preserve_order` and `schemars/preserve_order` are unified
//! by cargo into the whole dependency graph, so enabling them in a library reorders the JSON of
//! every crate that links it. Only the `rawbridge-cli`
//! binary crate (`crates/app`) may enable them.

#![allow(missing_docs)]

use std::path::Path;

#[test]
fn library_crates_do_not_enable_preserve_order() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut offenders = Vec::new();
    for entry in std::fs::read_dir(&crates).unwrap() {
        let dir = entry.unwrap().path();
        let manifest = dir.join("Cargo.toml");
        if dir.file_name().is_some_and(|n| n == "app") || !manifest.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&manifest).unwrap();
        if text.contains("preserve_order") {
            offenders.push(manifest.display().to_string());
        }
    }
    let root = std::fs::read_to_string(crates.join("../Cargo.toml")).unwrap();
    if root.contains("preserve_order") {
        offenders.push("workspace Cargo.toml".into());
    }
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "library manifests enable preserve_order: {offenders:?}"
    );
}
