//! Licence files every published msconvert-layer crate ships in its `.crate`.
//!
//! `cargo package` copies `LICENSE` and `NOTICE` from each crate directory. They must be real
//! files, not symlinks to the root: on a Windows checkout without symlink support a symlink is a
//! one-line text file holding its target path, and that is what the `.crate` would carry. CI's
//! `publish-dry-run` job checks the packaged copies on Linux, macOS and Windows; this test keeps
//! the checked-in copies equal to the root files so they cannot drift.

use std::path::{Path, PathBuf};

/// Workspace crates whose licence and notice are the root `LICENSE` (Apache-2.0) and `NOTICE`.
/// The reader crates (rawbridge-core, -thermo, -bruker, -waters, -sciex, -agilent, -shimadzu)
/// ship their own files.
const ROOT_LICENSED: &[&str] = &["app", "cv", "filters", "formats", "msdata", "rawbridge"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn licence_and_notice_are_real_copies_of_the_root_files() {
    let root = root();
    for name in ["LICENSE", "NOTICE"] {
        let want = std::fs::read(root.join(name)).unwrap();
        for krate in ROOT_LICENSED {
            let p = root.join("crates").join(krate).join(name);
            let meta =
                std::fs::symlink_metadata(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            assert!(
                meta.file_type().is_file(),
                "{} must be a regular file (a symlink packages as its target path on Windows)",
                p.display()
            );
            assert!(
                std::fs::read(&p).unwrap() == want,
                "{} differs from the root {name}",
                p.display()
            );
        }
    }
}

/// rawbridge-msdata is `Apache-2.0 AND BSL-1.0` (src/model/lexical.rs follows boost::spirit::karma).
/// The Boost licence asks that its full text travel with the source, so the crate ships it.
#[test]
fn msdata_ships_the_boost_licence_text() {
    let p = root().join("crates/msdata/LICENSE-BSL-1.0");
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    assert!(text.starts_with("Boost Software License - Version 1.0 - August 17th, 2003"));
    assert!(text.contains("THE SOFTWARE IS PROVIDED \"AS IS\""));
}

/// The UNIMOD rows of rawbridge-cv are under the Design Science License, which asks for Unimod's
/// notice and the licence text with every copy. `scripts/release.py` puts every `LICENSE*` file of a
/// linked crate into the release archives' THIRD-PARTY-LICENSES.txt.
#[test]
fn cv_ships_the_unimod_notice_and_licence() {
    let p = root().join("crates/cv/LICENSE-unimod.txt");
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    assert!(text.contains("Copyright (C) 2002-2006 Unimod"));
    assert!(text.contains("DESIGN SCIENCE LICENSE"));
    assert!(text.contains("END OF TERMS AND CONDITIONS"));
}

/// Every `crates/...` path the root NOTICE names exists, so the notice points at real files.
#[test]
fn notice_paths_exist() {
    let root = root();
    let notice = std::fs::read_to_string(root.join("NOTICE")).unwrap();
    let mut missing = Vec::new();
    for (i, _) in notice.match_indices("crates/") {
        let rest = &notice[i..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ')' | ';' | ':'))
            .unwrap_or(rest.len());
        let path = rest[..end].trim_end_matches('.');
        if path.contains(['*', '{']) {
            continue;
        }
        if !root.join(path).exists() {
            missing.push(path.to_string());
        }
    }
    assert!(
        missing.is_empty(),
        "NOTICE names missing paths: {missing:?}"
    );
}
