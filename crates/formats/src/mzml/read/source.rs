// Ported from ProteoWizard pwiz/data/msdata/DefaultReaderList.cpp (Reader_mzML::read's use of
// pwiz::util::random_access_compressed_ifstream) at ed8dc8a (Apache-2.0). See NOTICE.

//! Random-access byte source for an mzML file, plain or gzip-compressed.
//!
//! pwiz opens every mzML input through `random_access_compressed_ifstream`, which
//! reads `.gz` content with a seekable gzip decoder so the index offsets (which
//! refer to the uncompressed text) can be followed. Here a gzip input is
//! decompressed once into an anonymous temporary file in the system temp
//! directory (`$TMPDIR` if set, else `std::env::temp_dir()`; the file is unlinked
//! at creation, so it disappears when the reader is dropped), and all offsets refer
//! to that file. The whole file is decompressed at open even for a header-only
//! read: the index (`<indexList>` sits at the end of the file, and the fallback
//! scan covers all of it) is built at open, as pwiz does, and the lazy lists need
//! random access afterwards. Reads use positioned I/O
//! (`pread`), so the file can be shared between threads without a lock.

use crate::mzml::read::sax::{Encoding, XmlReader, io_err};
use rawbridge_msdata::model::{Error, Result};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

/// Directory for the decompressed copy of a gzip input: `$TMPDIR` if set, else
/// `std::env::temp_dir()`.
fn temp_dir() -> std::path::PathBuf {
    match std::env::var_os("TMPDIR") {
        Some(d) if !d.is_empty() => d.into(),
        _ => std::env::temp_dir(),
    }
}

/// gzip magic bytes.
pub(crate) const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

/// An opened mzML input: offsets refer to the (decompressed) XML text.
#[derive(Debug)]
pub(crate) struct Source {
    file: File,
    len: u64,
    encoding: Encoding,
}

impl Source {
    /// Opens `path`, decompressing gzip input to an anonymous temporary file.
    pub fn open(path: &Path) -> Result<Source> {
        let mut file = File::open(path).map_err(|e| {
            Error::Runtime(format!(
                "[Reader_mzML::read] Unable to open file {}: {e}",
                path.display()
            ))
        })?;
        let mut magic = [0u8; 2];
        let n = read_fully(&mut file, &mut magic)?;
        let file = if n == 2 && magic == GZIP_MAGIC {
            let src = File::open(path).map_err(io_err)?;
            let mut decoder = flate2::read::MultiGzDecoder::new(BufReader::new(src));
            let mut tmp = tempfile::tempfile_in(temp_dir()).map_err(|e| {
                Error::Runtime(format!(
                    "[Reader_mzML::read] cannot create temporary file for gzip input: {e}"
                ))
            })?;
            std::io::copy(&mut decoder, &mut tmp).map_err(|e| {
                Error::Runtime(format!(
                    "[Reader_mzML::read] error decompressing {}: {e}",
                    path.display()
                ))
            })?;
            tmp
        } else {
            file
        };
        let len = file.metadata().map_err(io_err)?.len();
        let mut source = Source {
            file,
            len,
            encoding: Encoding::Utf8,
        };
        let mut head = [0; 512];
        let n = source.read_at(0, &mut head)?;
        source.encoding = Encoding::of(&head[..n]);
        Ok(source)
    }

    /// The tags and text from `offset` on.
    pub fn xml_at(&self, offset: u64) -> XmlReader<BufReader<At<'_>>> {
        XmlReader::new(self.reader_at(offset), offset, self.encoding)
    }

    /// Length of the (decompressed) text in bytes.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// A buffered reader starting at `offset`.
    pub fn reader_at(&self, offset: u64) -> BufReader<At<'_>> {
        BufReader::with_capacity(
            1 << 16,
            At {
                file: &self.file,
                pos: offset,
            },
        )
    }

    /// Reads up to `buf.len()` bytes at `offset`.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        let mut r = At {
            file: &self.file,
            pos: offset,
        };
        read_fully(&mut r, buf)
    }
}

fn read_fully(r: &mut impl Read, buf: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(io_err(e)),
        }
    }
    Ok(n)
}

/// Positioned reader over a shared file.
pub(crate) struct At<'a> {
    file: &'a File,
    pos: u64,
}

impl Read for At<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(self.file, buf, self.pos)?;
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(self.file, buf, self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

/// The first `n` bytes of the decompressed content of `path` (pwiz reads the
/// identification head through `random_access_compressed_ifstream` too).
pub(crate) fn decompressed_head(path: &Path, n: usize) -> Option<Vec<u8>> {
    let f = File::open(path).ok()?;
    let mut d = flate2::read::MultiGzDecoder::new(BufReader::new(f));
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        match d.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(k) => got += k,
            Err(_) => break,
        }
    }
    buf.truncate(got);
    Some(buf)
}
