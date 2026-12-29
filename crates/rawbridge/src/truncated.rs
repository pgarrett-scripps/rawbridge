//! Whether a file that could not be read is shorter than it should be.
//!
//! Asked for after a failure only: what a reader says about a cut file depends on where the cut is.

use crate::{Error, Format};
use std::path::Path;

/// The error for a cut file, or `None` when it is whole or this cannot be told.
#[allow(dead_code)] // by the formats of the build
pub(crate) fn check(path: &Path, format: Format, index: Option<usize>) -> Option<Error> {
    missing(path, format).map(|detail| error(path, format, index, detail))
}

#[allow(dead_code)]
pub(crate) fn error(path: &Path, format: Format, index: Option<usize>, detail: String) -> Error {
    Error::Truncated {
        path: path.to_path_buf(),
        format,
        index,
        detail,
        source: None,
    }
}

/// What the file lacks.
#[allow(dead_code)]
pub(crate) fn missing(path: &Path, format: Format) -> Option<String> {
    match format {
        #[cfg(feature = "bruker-frames")]
        Format::BrukerTdf => frames_missing(&path.join("analysis.tdf"), "analysis.tdf_bin"),
        #[cfg(feature = "bruker-frames")]
        Format::BrukerTsf => frames_missing(&path.join("analysis.tsf"), "analysis.tsf_bin"),
        Format::MzML => end_tag_missing(path),
        _ => None,
    }
}

/// The metadata name the place of every frame, and a frame starts with its length in bytes.
#[cfg(feature = "bruker-frames")]
fn frames_missing(metadata: &Path, binary: &str) -> Option<String> {
    use rawbridge_bruker::tdf::{MetadataDatabase, SqlValue};
    use std::io::{Read, Seek, SeekFrom};
    let frames = MetadataDatabase::open(metadata)
        .ok()?
        .table("Frames")
        .ok()?;
    let offsets = frames.iter().filter_map(|row| match row.get("TimsId") {
        Some(SqlValue::Integer(offset)) => u64::try_from(*offset).ok(),
        _ => None,
    });
    let last = offsets.max()?;
    let mut file = std::fs::File::open(metadata.with_file_name(binary)).ok()?;
    let length = file.metadata().ok()?.len();
    let mut size = [0; 4];
    let whole = if last.checked_add(8)? <= length {
        file.seek(SeekFrom::Start(last)).ok()?;
        file.read_exact(&mut size).ok()?;
        last + u64::from(u32::from_le_bytes(size))
    } else {
        last + 8
    };
    (whole > length).then(|| {
        format!("{binary} has {length} bytes, and its last frame ends at byte {whole} or later")
    })
}

fn end_tag_missing(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: u64 = 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL)))
        .ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    // UTF-16 has zero bytes between the letters
    tail.retain(|b| *b != 0);
    let tail = String::from_utf8_lossy(&tail);
    let closed = ["</mzML", "</indexedmzML"]
        .iter()
        .any(|end| tail.contains(end));
    (!closed).then(|| "the end of the mzML document is missing".into())
}
