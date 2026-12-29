// Ported from ProteoWizard pwiz/data/vendor_readers/Bruker/Reader_Bruker.cpp and
// Reader_Bruker_Detail.cpp (format, translateAsAcquisitionSoftware) at ed8dc8a (Apache-2.0).
// See NOTICE.

//! What the timsTOF and the BAF reader share: telling the Bruker formats apart, and the software
//! and source file entries.

use rawbridge_msdata::io::{ReaderConfig, Result};
use rawbridge_msdata::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// pwiz `Reader_Bruker_Format`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrukerFormat {
    Unknown,
    Fid,
    Yep,
    Baf,
    U2,
    BafAndU2,
    Tdf,
    Tsf,
}

fn exists_ci(dir: &Path, names: &[&str]) -> bool {
    names.iter().any(|n| dir.join(n).exists())
}

/// pwiz `detail::Bruker::format(path)`. pwiz walks the directory in file-system order; here
/// the subdirectories are visited sorted by name.
pub fn format(path: &str) -> BrukerFormat {
    let source = Path::new(path);
    if !source.is_dir() {
        let leaf = source
            .file_name()
            .map(|f| f.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let parent = source.parent().unwrap_or(Path::new(""));
        let ext = source
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        return if leaf == "fid" && !parent.join("analysis.baf").exists() {
            BrukerFormat::Fid
        } else if ext == ".u2" {
            BrukerFormat::U2
        } else if leaf == "analysis.yep" {
            BrukerFormat::Yep
        } else if leaf == "analysis.baf" {
            BrukerFormat::Baf
        } else if leaf == "analysis.tdf" || leaf == "analysis.tdf_bin" {
            BrukerFormat::Tdf
        } else if leaf == "analysis.tsf" || leaf == "analysis.tsf_bin" {
            BrukerFormat::Tsf
        } else {
            BrukerFormat::Unknown
        };
    }
    if exists_ci(source, &["Analysis.tdf", "analysis.tdf"]) {
        return BrukerFormat::Tdf;
    }
    if exists_ci(source, &["Analysis.tsf", "analysis.tsf"]) {
        return BrukerFormat::Tsf;
    }
    // fid-based data: the first non-dotted subdirectory decides.
    if let Ok(entries) = std::fs::read_dir(source) {
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for d in dirs {
            if d.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            let fid = |p: &Path| p.join("fid").exists();
            let no_baf = |p: &Path| !exists_ci(p, &["Analysis.baf", "analysis.baf"]);
            if [
                "1/1SRef", "1SRef", "1/1SLin", "1SLin", "1/1Ref", "1Ref", "1/1Lin", "1Lin",
            ]
            .iter()
            .any(|s| fid(&d.join(s)))
                || (fid(&d) && no_baf(&d))
                || (fid(source) && no_baf(source))
            {
                return BrukerFormat::Fid;
            }
            break;
        }
    }
    if exists_ci(source, &["Analysis.yep", "analysis.yep"]) {
        return BrukerFormat::Yep;
    }
    let u2 = source
        .file_name()
        .map(|n| source.join(Path::new(n).with_extension("u2")))
        .is_some_and(|p| p.exists());
    if exists_ci(source, &["Analysis.baf", "analysis.baf"]) {
        return if u2 {
            BrukerFormat::BafAndU2
        } else {
            BrukerFormat::Baf
        };
    }
    if u2 {
        return BrukerFormat::U2;
    }
    BrukerFormat::Unknown
}

/// `dir/name`, matching the name case-insensitively.
pub(crate) fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.is_file() {
        return Some(exact);
    }
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            p.is_file()
                && p.file_name()
                    .is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(name))
        })
}

/// SHA-1 of a source file whose pwiz name ("Analysis.tdf") differs in case from the file on a
/// case-sensitive file system ("analysis.tdf"). msconvert hashes source files by
/// location + name, which finds the file on Windows; here the reader supplies the hash. Files
/// found under their pwiz name are left to msconvert.
pub(crate) fn case_insensitive_sha1(
    dir: &Path,
    name: &str,
    config: &ReaderConfig,
) -> Result<Option<String>> {
    if config.skip_source_file_sha1 || dir.join(name).is_file() {
        return Ok(None);
    }
    let Some(actual) = find_ci(dir, name) else {
        return Ok(None);
    };
    use sha1::{Digest, Sha1};
    use std::io::Read;
    let mut f = std::fs::File::open(&actual)?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(Some(
        h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    ))
}

/// pwiz `translateAsAcquisitionSoftware`; `unnamed` is its fallback by instrument family.
fn translate_as_acquisition_software(name: &str, unnamed: CVID) -> CVID {
    if name.is_empty() {
        return unnamed;
    }
    let n = name.to_lowercase();
    if n.contains("hct") {
        MS_HCTcontrol
    } else if n.contains("otofcontrol") {
        MS_micrOTOFcontrol
    } else if n.contains("compass") {
        MS_Compass
    } else if n.contains("apex") {
        MS_apexControl
    } else if n.contains("flex") {
        MS_FlexControl
    } else {
        MS_Compass
    }
}

/// The vendor API (`id`, called `name`) and the acquisition software, added to `msd`; returns the
/// acquisition software.
pub(crate) fn add_software(
    msd: &mut MSData,
    (id, name, version): (&str, &str, &str),
    acquisition: (&str, &str),
    unnamed: CVID,
) -> SoftwarePtr {
    let mut api = Software::new(id);
    api.set_cv(MS_Bruker_software);
    api.user_params
        .push(UserParam::new("software name", name, "", CVID_Unknown));
    api.version = version.into();
    msd.software_ptrs.push(Arc::new(api));
    let cvid = translate_as_acquisition_software(acquisition.0, unnamed);
    let mut software = Software::new(cv_term_info(cvid).short_name());
    software.set_cv(cvid);
    software.version = acquisition.1.into();
    let software = Arc::new(software);
    msd.software_ptrs.push(software.clone());
    software
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acquisition_software_mapping() {
        for (name, want) in [
            ("Bruker otofControl", MS_micrOTOFcontrol),
            ("micrOTOFcontrol", MS_micrOTOFcontrol),
            ("timsTOF", MS_Compass),
            ("other", MS_Compass),
            ("HCTcontrol", MS_HCTcontrol),
            ("FlexControl", MS_FlexControl),
            ("Apex Control", MS_apexControl),
            ("", MS_Bruker_software),
        ] {
            let got = translate_as_acquisition_software(name, MS_Bruker_software);
            assert_eq!(got, want, "{name}");
        }
    }
}
