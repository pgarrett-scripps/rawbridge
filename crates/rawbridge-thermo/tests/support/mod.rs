//! Finds the public RAW files the ignored tests read (sources and SHA-256 in CORPUS.md).
use std::path::PathBuf;

/// The file named by `variable`, else `~/Data/public/rawbridge/thermo/<accession>/<name>`
/// (`RAWBRIDGE_PUBLIC_THERMO` replaces the directory). A missing file fails the test.
#[track_caller]
pub fn public(variable: &str, accession: &str, name: &str) -> PathBuf {
    let path = std::env::var_os(variable).map_or_else(
        || {
            std::env::var_os("RAWBRIDGE_PUBLIC_THERMO")
                .map_or_else(
                    || {
                        PathBuf::from(std::env::var_os("HOME").expect("HOME"))
                            .join("Data/public/rawbridge/thermo")
                    },
                    PathBuf::from,
                )
                .join(accession)
                .join(name)
        },
        PathBuf::from,
    );
    assert!(path.exists(), "public RAW file missing: {}", path.display());
    path
}
