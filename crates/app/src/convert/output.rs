// Ported from ProteoWizard pwiz/data/msdata/MSDataFile.cpp (write, openFile, writeStream) at
// ed8dc8a (Apache-2.0). See NOTICE.

//! `MSDataFile::write`: writer dispatch by format, gzip, stdout, and (unlike pwiz) a
//! temporary file renamed into place only after the writer succeeds.

use rawbridge_msdata::io::{Error, Format, Progress, Result, WriteConfig, Writer};
use rawbridge_msdata::model::MSData;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Finds the writer for `format`.
fn writer_for(writers: &[Box<dyn Writer>], format: Format) -> Result<&dyn Writer> {
    writers
        .iter()
        .find(|w| w.format() == format)
        .map(|w| w.as_ref())
        .ok_or_else(|| {
            Error::Unsupported(format!(
                "[MSDataFile::write()] Format not implemented: no {format} writer is available"
            ))
        })
}

/// `MSDataFile::write(msd, ostream, config)`: stream output (msconvert `-o -`). gzip is
/// switched off; mzMLb is written as plain mzML (pwiz's `writeStream` serializes both with
/// `Serializer_mzML`); mz5 is an error.
pub fn write_stream(
    writers: &[Box<dyn Writer>],
    msd: &MSData,
    out: &mut dyn Write,
    config: &WriteConfig,
    progress: &mut dyn Progress,
) -> Result<()> {
    let mut config = config.clone();
    config.gzipped = false;
    let writer = match config.format {
        Format::Mz5 => {
            return Err(Error::Unsupported(
                "[MSDataFile::write()] mz5 does not support writing with an output stream."
                    .to_string(),
            ));
        }
        Format::MzMLb => {
            config.format = Format::MzML;
            writer_for(writers, Format::MzML)?
        }
        f => writer_for(writers, f)?,
    };
    writer.write(msd, out, &config, progress)?;
    out.flush()?;
    Ok(())
}

/// Longest file name component (POSIX `NAME_MAX` on Linux, macOS and Windows NTFS).
const NAME_MAX: usize = 255;

/// Follows symlinks at `path` (a dangling link resolves to the path it names), so the
/// temporary file and the rename land next to, and replace, the link's target.
fn resolve_symlink(path: &Path) -> PathBuf {
    let mut p = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::read_link(&p) {
            Ok(t) => {
                p = if t.is_absolute() {
                    t
                } else {
                    p.parent().map(|d| d.join(&t)).unwrap_or(t)
                };
            }
            Err(_) => break,
        }
    }
    p
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A sibling temporary path for `target`: `.<name>.msc-partial-<pid>-<n>`.
fn temp_path(target: &Path) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = target
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = format!(".{name}.msc-partial-{}-{n}", std::process::id());
    match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.join(tmp),
        _ => PathBuf::from(tmp),
    }
}

/// Removes the temporary file unless disarmed.
struct TempGuard(Option<PathBuf>);
impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// `MSDataFile::write(msd, filename, config)`.
///
/// pwiz opens `filename` (truncating it) before serializing, so a failure leaves a partial,
/// corrupt file. Here the output goes to a temporary file in the same directory and is renamed
/// over `filename` only after the writer and the gzip trailer succeed; on failure nothing is
/// left and an existing file of that name is untouched (DIFFERENCES.md). A symlink at
/// `filename` is followed (its target is replaced); an existing output that cannot be opened
/// for writing fails before anything is written; when the temporary name would exceed
/// `NAME_MAX` the file is written in place, as pwiz does.
///
/// gzip (level 9, as boost's `gzip_compressor(9)`) applies to every format except mz5 and
/// mzMLb, whose pwiz branches never gzip, and mzPeak (a rawbridge extra). For mzMLb, zlib array compression with level 0
/// becomes level 4, as in pwiz.
pub fn write_file(
    writers: &[Box<dyn Writer>],
    msd: &MSData,
    filename: &str,
    config: &WriteConfig,
    progress: &mut dyn Progress,
) -> Result<()> {
    let mut config = config.clone();
    // mzPeak (a rawbridge extra) is a ZIP of compressed Parquet files: never gzipped
    let gzip =
        config.gzipped && !matches!(config.format, Format::Mz5 | Format::MzMLb | Format::MzPeak);
    if config.format == Format::MzMLb
        && config.binary_encoder.compression == rawbridge_msdata::numcodec::Compression::Zlib
        && config.mzmlb_compression_level == 0
    {
        config.mzmlb_compression_level = 4;
    }
    let writer = writer_for(writers, config.format)?;

    let open_error = |e: std::io::Error| {
        Error::Io(std::io::Error::new(
            e.kind(),
            format!("[MSDataFile::openFile()] Unable to open file {filename}"),
        ))
    };

    // write through a symlink to its target, as an ofstream would
    let target = resolve_symlink(Path::new(filename));
    // an existing output that cannot be opened for writing (read-only, a directory) fails like
    // pwiz's ofstream; opening without truncation leaves it intact
    if target.exists() {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&target)
            .map_err(open_error)?;
    }

    let tmp = temp_path(&target);
    let direct = tmp.file_name().is_none_or(|n| n.len() > NAME_MAX);
    let mut guard = TempGuard(None);
    let file = if direct {
        // the temporary name would be too long: write in place like pwiz
        std::fs::File::create(&target).map_err(open_error)?
    } else {
        let f = std::fs::File::create(&tmp).map_err(open_error)?;
        guard.0 = Some(tmp.clone());
        f
    };

    let buffered = BufWriter::with_capacity(1 << 20, file);
    let file = if gzip {
        let mut gz = flate2::GzBuilder::new().write(buffered, flate2::Compression::new(9));
        writer.write(msd, &mut gz, &config, progress)?;
        gz.finish()?
    } else {
        let mut b = buffered;
        writer.write(msd, &mut b, &config, progress)?;
        b
    };
    let file = file.into_inner().map_err(|e| Error::Io(e.into_error()))?;
    file.sync_all()?;
    drop(file);
    if !direct {
        std::fs::rename(&tmp, &target).map_err(|e| {
            Error::Io(std::io::Error::new(
                e.kind(),
                format!("[MSDataFile::openFile()] Unable to open file {filename} ({e})"),
            ))
        })?;
        guard.0 = None;
    }
    Ok(())
}
