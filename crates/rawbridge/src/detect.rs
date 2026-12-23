//! Format detection from the content of a path, not its extension.

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

/// An input format `open` can detect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Format {
    /// Thermo Fisher `.raw` (a single file starting with the Finnigan header).
    Thermo,
    /// Waters MassLynx `.raw` (a directory holding `_FUNC*.DAT`).
    Waters,
    /// Bruker timsTOF `.d` with `analysis.tdf`.
    BrukerTdf,
    /// Bruker timsTOF `.d` with `analysis.tsf` (no ion mobility, e.g. MALDI or timsTOF fleX).
    BrukerTsf,
    /// Bruker `.d` with `analysis.baf` (or the older FID/YEP/U2 layouts the BAF reader handles).
    BrukerBaf,
    /// Agilent MassHunter `.d` (a directory holding `AcqData/`).
    Agilent,
    /// SCIEX `.wiff` (an OLE compound file with a `SampleSubtree` storage).
    SciexWiff,
    /// SCIEX `.wiff2`.
    SciexWiff2,
    /// Shimadzu LabSolutions `.lcd` (an OLE compound file with Shimadzu raw-data storages).
    Shimadzu,
    /// UIMF, the ion mobility TOF format of Pacific Northwest National Laboratory (an SQLite
    /// file with a `Frame_Scans` table).
    Uimf,
    /// Mobilion `.mbi` (HDF5 with a `data-cubes` group).
    Mobilion,
    /// mzML (plain XML, `<mzML` or `<indexedmzML`).
    MzML,
    /// mzMLb (HDF5 with an `mzML` dataset).
    MzMLb,
    /// mz5 (HDF5 with pwiz's mz5 datasets: `FileInformation`, `Run`, `SpectrumMetaData`...).
    Mz5,
    /// Mascot Generic Format (`BEGIN IONS`).
    Mgf,
}

impl Format {
    /// The rawbridge cargo feature that reads this format.
    pub fn feature(self) -> &'static str {
        match self {
            Format::Thermo => "thermo",
            Format::Waters => "waters",
            Format::BrukerTdf | Format::BrukerTsf | Format::BrukerBaf => "bruker",
            Format::Agilent => "agilent",
            Format::SciexWiff | Format::SciexWiff2 => "sciex",
            Format::Shimadzu => "shimadzu",
            Format::Uimf => "uimf",
            Format::Mobilion => "mobilion",
            Format::MzML => "mzml",
            Format::MzMLb | Format::Mz5 => "mzmlb",
            Format::Mgf => "mgf",
        }
    }

    /// The vendor section of [`crate::Settings`] that applies to this format, if any.
    pub fn vendor(self) -> Option<&'static str> {
        match self {
            Format::Thermo => Some("thermo"),
            Format::Waters => Some("waters"),
            Format::BrukerTdf | Format::BrukerTsf | Format::BrukerBaf => Some("bruker"),
            Format::Agilent => Some("agilent"),
            Format::SciexWiff | Format::SciexWiff2 => Some("sciex"),
            Format::Shimadzu => Some("shimadzu"),
            Format::Mobilion
            | Format::Uimf
            | Format::MzML
            | Format::MzMLb
            | Format::Mz5
            | Format::Mgf => None,
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Format::Thermo => "Thermo RAW",
            Format::Waters => "Waters RAW",
            Format::BrukerTdf => "Bruker TDF",
            Format::BrukerTsf => "Bruker TSF",
            Format::BrukerBaf => "Bruker BAF",
            Format::Agilent => "Agilent MassHunter",
            Format::SciexWiff => "SCIEX WIFF",
            Format::SciexWiff2 => "SCIEX WIFF2",
            Format::Shimadzu => "Shimadzu LCD",
            Format::Uimf => "UIMF",
            Format::Mobilion => "Mobilion MBI",
            Format::MzML => "mzML",
            Format::MzMLb => "mzMLb",
            Format::Mz5 => "mz5",
            Format::Mgf => "MGF",
        })
    }
}

const CFB_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const HDF5_MAGIC: [u8; 8] = [0x89, b'H', b'D', b'F', b'\r', b'\n', 0x1A, b'\n'];
const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
/// Bytes read from the start of a file to sniff text formats.
const TEXT_HEAD: usize = 64 * 1024;

fn io_error(path: &Path, source: std::io::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn unknown(path: &Path, reason: impl Into<String>) -> Error {
    Error::UnknownFormat {
        path: path.to_path_buf(),
        reason: reason.into(),
    }
}

/// The path a reader should be given: a Bruker `analysis.tdf`/`.tsf`/`.baf` file is replaced by
/// its `.d` directory; anything else is returned unchanged.
pub(crate) fn normalise(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase());
    match (name.as_deref(), path.parent()) {
        // A bare `analysis.tdf` has an empty parent: the current directory, as `./analysis.tdf`.
        (Some("analysis.tdf" | "analysis.tsf" | "analysis.baf"), Some(parent))
            if parent.as_os_str().is_empty() =>
        {
            PathBuf::from(".")
        }
        (Some("analysis.tdf" | "analysis.tsf" | "analysis.baf"), Some(parent)) => {
            parent.to_path_buf()
        }
        _ => path.to_path_buf(),
    }
}

/// Detect the format of `path` from its content.
///
/// Directories: `_FUNC*.DAT` is Waters; `analysis.tdf`, `analysis.tsf` and `analysis.baf` are
/// Bruker (also accepted as the file itself, bare or with a directory); otherwise `AcqData/`
/// holding `MSPeak.bin` or `MSProfile.bin` is Agilent. Files: the Finnigan header is Thermo; an
/// OLE compound file is SCIEX WIFF or Shimadzu LCD by its storages; an HDF5 file is mzMLb when it
/// has an `mzML` dataset, mz5 when it has mz5's datasets and Mobilion when it has a `data-cubes`
/// group; an SQLite file with a `Frame_Scans` table is UIMF; `<mzML`/`<indexedmzML` is mzML;
/// `BEGIN IONS` is MGF. Only `.wiff2`, which has no fixed signature, is recognised by its
/// extension.
pub fn detect(path: impl AsRef<Path>) -> Result<Format> {
    let path = normalise(path.as_ref());
    let meta = std::fs::metadata(&path).map_err(|e| io_error(&path, e))?;
    if meta.is_dir() {
        return detect_dir(&path);
    }
    let mut file = std::fs::File::open(&path).map_err(|e| io_error(&path, e))?;
    let mut head = Vec::with_capacity(TEXT_HEAD);
    file.by_ref()
        .take(TEXT_HEAD as u64)
        .read_to_end(&mut head)
        .map_err(|e| io_error(&path, e))?;
    detect_file(&path, &head)
}

fn detect_dir(path: &Path) -> Result<Format> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(path).map_err(|e| io_error(path, e))? {
        let entry = entry.map_err(|e| io_error(path, e))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    let has = |want: &str| names.iter().any(|n| n.eq_ignore_ascii_case(want));
    if names.iter().any(|n| {
        let n = n.to_ascii_uppercase();
        n.starts_with("_FUNC") && n.ends_with(".DAT")
    }) {
        return Ok(Format::Waters);
    }
    // Bruker markers before AcqData/: a Bruker `.d` can carry an (empty) AcqData/ directory.
    if has("analysis.tdf") {
        return Ok(Format::BrukerTdf);
    }
    if has("analysis.tsf") {
        return Ok(Format::BrukerTsf);
    }
    if has("analysis.baf") || has("fid") || has("Analysis.yep") || has("analysis.yep") {
        return Ok(Format::BrukerBaf);
    }
    if let Some(acq) = names.iter().find(|n| n.eq_ignore_ascii_case("AcqData"))
        && has_agilent_data(&path.join(acq))
    {
        return Ok(Format::Agilent);
    }
    Err(unknown(
        path,
        "a directory without _FUNC*.DAT (Waters), analysis.tdf/.tsf/.baf (Bruker) or AcqData/ holding MSPeak.bin or MSProfile.bin (Agilent)",
    ))
}

/// Whether `acq` is a directory holding `MSPeak.bin` or `MSProfile.bin`, the files the Agilent
/// reader needs.
fn has_agilent_data(acq: &Path) -> bool {
    std::fs::read_dir(acq).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.eq_ignore_ascii_case("MSPeak.bin") || n.eq_ignore_ascii_case("MSProfile.bin")
        })
    })
}

fn detect_file(path: &Path, head: &[u8]) -> Result<Format> {
    if is_thermo(head) {
        return Ok(Format::Thermo);
    }
    if head.starts_with(&CFB_MAGIC) {
        return detect_cfb(path);
    }
    if head.starts_with(&HDF5_MAGIC) || head.get(512..520) == Some(&HDF5_MAGIC[..]) {
        return detect_hdf5(path, head);
    }
    if head.starts_with(SQLITE_MAGIC) {
        return detect_sqlite(path, head);
    }
    if head.starts_with(&[0x1F, 0x8B]) {
        return Err(Error::Unsupported {
            path: path.to_path_buf(),
            format: None,
            reason: "gzip-compressed input; decompress it first".into(),
        });
    }
    let text = String::from_utf8_lossy(head);
    if text.contains("<indexedmzML") || text.contains("<mzML") {
        return Ok(Format::MzML);
    }
    if text.lines().any(|l| l.trim() == "BEGIN IONS") {
        return Ok(Format::Mgf);
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("wiff2"))
    {
        return Ok(Format::SciexWiff2);
    }
    Err(unknown(path, "no known signature in the first 64 KiB"))
}

/// An SQLite file: UIMF when the schema, stored as SQL text in the first pages, creates its
/// `Frame_Scans` table, or by its extension when the schema lies further into the file.
fn detect_sqlite(path: &Path, head: &[u8]) -> Result<Format> {
    let table = b"create table frame_scans";
    if head
        .windows(table.len())
        .any(|w| w.eq_ignore_ascii_case(table))
        || path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("uimf"))
    {
        return Ok(Format::Uimf);
    }
    Err(unknown(
        path,
        "an SQLite file without UIMF's Frame_Scans table",
    ))
}

const UNKNOWN_HDF5: &str = "an HDF5 file with neither an mzML dataset (mzMLb), nor mz5's FileInformation/Run datasets, nor Mobilion's data-cubes group";

/// Mobilion `.mbi`: the root group's `data-cubes` link, whose name HDF5 stores as plain bytes
/// near the start of the file, or the extension when it lies further in.
fn is_mobilion(path: &Path, head: &[u8]) -> bool {
    let name = b"data-cubes";
    head.windows(name.len()).any(|w| w == name)
        || path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mbi"))
}

/// An HDF5 file: mzMLb when it has an `mzML` dataset, mz5 when it has mz5's datasets. With the
/// HDF5 reader (feature `mzmlb`, pure Rust) the readers' own checks decide.
#[cfg(feature = "mzmlb")]
fn detect_hdf5(path: &Path, head: &[u8]) -> Result<Format> {
    use rawbridge_msdata::io::Reader;
    let Some(text) = path.to_str() else {
        return Err(unknown(
            path,
            "an HDF5 file at a path that is not valid UTF-8",
        ));
    };
    // The readers check the signature at offset 0; a user block moves it to 512, which the HDF5
    // library handles itself.
    if rawbridge_formats::hdf5fmt::ReaderMzMLb
        .identify(text, &HDF5_MAGIC)
        .is_some()
    {
        return Ok(Format::MzMLb);
    }
    if rawbridge_formats::hdf5fmt::ReaderMz5
        .identify(text, &HDF5_MAGIC)
        .is_some()
    {
        return Ok(Format::Mz5);
    }
    if is_mobilion(path, head) {
        return Ok(Format::Mobilion);
    }
    Err(unknown(path, UNKNOWN_HDF5))
}

/// An HDF5 file, without the HDF5 reader (feature `mzmlb` off): the root group's link names, which HDF5 stores as
/// plain bytes near the start of the file. `FileInformation` (mz5's first dataset) is mz5;
/// otherwise `mzML` is mzMLb. Opening either then needs the `mzmlb` feature.
#[cfg(not(feature = "mzmlb"))]
fn detect_hdf5(path: &Path, head: &[u8]) -> Result<Format> {
    let has = |name: &[u8]| head.windows(name.len()).any(|w| w == name);
    // mz5 first: its datasets are never named mzML, while an mzMLb's XML never holds
    // `FileInformation`.
    if has(b"FileInformation") {
        return Ok(Format::Mz5);
    }
    if has(b"mzML") {
        return Ok(Format::MzMLb);
    }
    if is_mobilion(path, head) {
        return Ok(Format::Mobilion);
    }
    Err(unknown(path, UNKNOWN_HDF5))
}

/// `01 A1` then `Finnigan` in UTF-16LE.
fn is_thermo(head: &[u8]) -> bool {
    let finnigan: Vec<u8> = "Finnigan"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    head.len() >= 2 + finnigan.len()
        && head[..2] == [0x01, 0xA1]
        && head[2..2 + finnigan.len()] == finnigan[..]
}

fn detect_cfb(path: &Path) -> Result<Format> {
    let file = cfb::open(path).map_err(|e| io_error(path, e))?;
    let names: Vec<String> = file
        .read_root_storage()
        .map(|e| e.name().to_string())
        .collect();
    let has = |want: &str| names.iter().any(|n| n == want);
    if has("SampleSubtree") || has("MethodSubtree") || has("SampleTable") {
        return Ok(Format::SciexWiff);
    }
    if has("GUMM_Information") || names.iter().any(|n| n.ends_with("Raw Data")) {
        return Ok(Format::Shimadzu);
    }
    Err(unknown(
        path,
        format!(
            "an OLE compound file that is neither SCIEX WIFF nor Shimadzu LCD (root storages: {})",
            names.join(", ")
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thermo_header() {
        let mut head = vec![0x01, 0xA1];
        head.extend("Finnigan".encode_utf16().flat_map(u16::to_le_bytes));
        assert!(is_thermo(&head));
        assert!(!is_thermo(&head[..10]));
    }

    #[test]
    fn text_formats() {
        let p = Path::new("x.dat");
        assert_eq!(
            detect_file(p, b"<?xml version=\"1.0\"?>\n<indexedmzML xmlns=").unwrap(),
            Format::MzML
        );
        assert_eq!(
            detect_file(p, b"COM=x\nBEGIN IONS\nTITLE=a\n").unwrap(),
            Format::Mgf
        );
        assert!(matches!(
            detect_file(p, b"hello"),
            Err(Error::UnknownFormat { .. })
        ));
    }

    #[test]
    fn sqlite_with_frame_scans_is_uimf() {
        let mut head = SQLITE_MAGIC.to_vec();
        head.resize(4096, 0);
        assert!(matches!(
            detect_file(Path::new("x.db"), &head),
            Err(Error::UnknownFormat { .. })
        ));
        assert_eq!(
            detect_file(Path::new("x.UIMF"), &head).unwrap(),
            Format::Uimf
        );
        head.extend_from_slice(b"CREATE TABLE Frame_Scans ( FrameNum INT(4)");
        assert_eq!(detect_file(Path::new("x.db"), &head).unwrap(), Format::Uimf);
    }

    #[test]
    fn bruker_file_maps_to_directory() {
        assert_eq!(
            normalise(Path::new("/a/b.d/analysis.tdf")),
            PathBuf::from("/a/b.d")
        );
        assert_eq!(normalise(Path::new("/a/b.raw")), PathBuf::from("/a/b.raw"));
    }

    /// A fresh, empty scratch directory for one test.
    fn scratch_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rawbridge-detect-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"").unwrap();
    }

    #[test]
    fn bruker_marker_wins_over_acqdata() {
        for (marker, want) in [
            ("analysis.tdf", Format::BrukerTdf),
            ("analysis.tsf", Format::BrukerTsf),
            ("analysis.baf", Format::BrukerBaf),
        ] {
            let d = scratch_dir(&format!("bruker-acq-{marker}")).join("run.d");
            std::fs::create_dir_all(d.join("AcqData")).unwrap();
            touch(&d.join(marker));
            assert_eq!(detect(&d).unwrap(), want, "empty AcqData/ + {marker}");
            // Even a populated AcqData/ does not override a Bruker marker.
            touch(&d.join("AcqData/MSPeak.bin"));
            assert_eq!(detect(&d).unwrap(), want, "AcqData/MSPeak.bin + {marker}");
        }
    }

    #[test]
    fn agilent_needs_mspeak_or_msprofile() {
        let d = scratch_dir("agilent").join("run.d");
        std::fs::create_dir_all(d.join("AcqData")).unwrap();
        assert!(
            matches!(detect(&d), Err(Error::UnknownFormat { .. })),
            "an empty AcqData/ is not Agilent"
        );
        touch(&d.join("AcqData/MSProfile.bin"));
        assert_eq!(detect(&d).unwrap(), Format::Agilent);
        std::fs::remove_file(d.join("AcqData/MSProfile.bin")).unwrap();
        touch(&d.join("AcqData/mspeak.bin"));
        assert_eq!(detect(&d).unwrap(), Format::Agilent);
    }

    #[test]
    fn bare_bruker_file_is_the_current_dir() {
        for name in ["analysis.tdf", "analysis.tsf", "Analysis.BAF"] {
            assert_eq!(normalise(Path::new(name)), PathBuf::from("."), "{name}");
            assert_eq!(
                normalise(Path::new(name)),
                normalise(&Path::new(".").join(name))
            );
        }
    }

    /// An HDF5 file with neither an mzML dataset nor mz5's datasets is not mzMLb.
    #[test]
    fn hdf5_without_mzml_dataset_is_not_mzmlb() {
        let dir = scratch_dir("hdf5");
        let mut bytes = HDF5_MAGIC.to_vec();
        bytes.resize(4096, 0);
        let p = dir.join("other.h5");
        std::fs::write(&p, &bytes).unwrap();
        assert!(
            matches!(detect(&p), Err(Error::UnknownFormat { .. })),
            "{:?}",
            detect(&p)
        );
    }

    /// Without the HDF5 library the root group's link names decide: `mzML` is mzMLb,
    /// `FileInformation` is mz5.
    #[cfg(not(feature = "mzmlb"))]
    #[test]
    fn hdf5_link_names_decide_without_the_library() {
        let p = Path::new("x.h5");
        let head = |name: &[u8]| {
            let mut b = HDF5_MAGIC.to_vec();
            b.resize(800, 0);
            b.extend_from_slice(name);
            b.resize(2048, 0);
            b
        };
        assert_eq!(
            detect_file(p, &head(b"mzML\0mzML_spectrumIndex\0")).unwrap(),
            Format::MzMLb
        );
        assert_eq!(
            detect_file(p, &head(b"FileInformation\0SpectrumMetaData\0")).unwrap(),
            Format::Mz5
        );
    }

    /// With the HDF5 reader: real files written by msconvert-rs's writers.
    #[cfg(feature = "mzmlb")]
    #[test]
    fn hdf5_datasets_decide_mzmlb_or_mz5() {
        use rawbridge_msdata::io::{NoProgress, WriteConfig};
        let dir = scratch_dir("hdf5-real");
        let mut msd = rawbridge_msdata::model::MSData::new();
        rawbridge_msdata::model::examples::initialize_tiny(&mut msd);
        // mz5 written by libhdf5 (rawbridge_formats::hdf5fmt's committed fixture; writing mz5 needs the C
        // library, which this crate does not build)
        let mz5 =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../formats/tests/hdf5fmt/data/tiny.mz5");
        assert_eq!(detect(&mz5).unwrap(), Format::Mz5);
        let mzmlb = dir.join("x.mzMLb");
        rawbridge_formats::hdf5fmt::mzmlb::write_mzmlb(
            &msd,
            mzmlb.to_str().unwrap(),
            &WriteConfig::default(),
            &mut NoProgress,
        )
        .unwrap();
        assert_eq!(detect(&mzmlb).unwrap(), Format::MzMLb);
    }
}
