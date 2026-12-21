// Ported from ProteoWizard pwiz/data/msdata/mzmlb/Connection_mzMLb.cpp at ed8dc8a
// (Apache-2.0). See NOTICE.

//! `Connection_mzMLb`: the HDF5 file behind an mzMLb document.
//!
//! - The mzML XML lives in the 1-D `char` dataset `mzML` (chunked by `--mzMLbChunkSize`,
//!   deflated by `--mzMLbCompressionLevel` when > 0, fletcher32), with the attribute
//!   `version` = `"mzMLb 1.0"` (10-byte NUL-terminated string).
//! - Every other dataset is a stream of one element type that grows as arrays are appended;
//!   its chunk is `chunk_size / element bytes` elements, with shuffle (elements wider than one
//!   byte) and deflate when the level is > 0, and fletcher32 always.
//! - Written by hdf5-pure ([`Backend::Pure`], HDF5 1.10 format) or, with feature
//!   `hdf5-c-write`, by libhdf5 ([`Backend::C`], the default then; pwiz can read it).

#[cfg(feature = "hdf5-c-write")]
use super::c_out::CWriter;
use crate::hdf5fmt::pure::{H5Dataset, H5File, Kind, SpoolWriter, StreamProps};
use rawbridge_msdata::io::{Error, Result};
use std::collections::BTreeMap;

/// Which library writes an mzMLb file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// hdf5-pure: HDF5 1.10 format (version 3 superblock), which pwiz 3.0.26121 (HDF5 1.8.7)
    /// cannot open.
    Pure,
    /// The HDF5 C library (feature `hdf5-c-write`): HDF5 1.8 format, which pwiz reads.
    #[cfg(feature = "hdf5-c-write")]
    C,
}

impl Backend {
    /// The default: the C library when built in, else hdf5-pure.
    pub fn default_for_build() -> Backend {
        #[cfg(feature = "hdf5-c-write")]
        return Backend::C;
        #[cfg(not(feature = "hdf5-c-write"))]
        Backend::Pure
    }
}

/// The writer behind a connection open for writing.
#[derive(Debug)]
enum Out {
    Pure(SpoolWriter),
    #[cfg(feature = "hdf5-c-write")]
    C(CWriter),
}

macro_rules! out {
    ($o:expr, $w:ident => $e:expr) => {
        match $o {
            Out::Pure($w) => $e,
            #[cfg(feature = "hdf5-c-write")]
            Out::C($w) => $e,
        }
    };
}

impl Out {
    fn declare(&mut self, name: &str, props: StreamProps) -> Result<()> {
        out!(self, w => w.declare(name, props))
    }
    fn has(&self, name: &str) -> bool {
        out!(self, w => w.has(name))
    }
    fn elements(&self, name: &str) -> u64 {
        out!(self, w => w.elements(name))
    }
    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        out!(self, w => w.append(name, bytes))
    }
    fn finish(self) -> Result<()> {
        out!(self, w => w.finish())
    }
}

/// pwiz `CURRENT_VERSION`.
pub const CURRENT_VERSION: &str = "mzMLb 1.0";

/// Name of the dataset holding the mzML XML.
pub const MZML_DATASET: &str = "mzML";

/// The file behind a [`ConnectionMzMLb`].
#[derive(Debug)]
enum Mode {
    Write {
        out: Out,
        chunk_size: u64,
        compression_level: u32,
    },
    Read {
        file: Box<H5File>,
        mzml: Box<H5Dataset>,
        datasets: BTreeMap<String, H5Dataset>,
        /// Read positions (pwiz `seek`).
        pos: BTreeMap<String, u64>,
    },
}

/// An mzMLb file opened for writing or reading.
#[derive(Debug)]
pub struct ConnectionMzMLb {
    mode: Mode,
}

impl ConnectionMzMLb {
    /// pwiz `Connection_mzMLb(filename, chunk_size, compression_level)`: create (truncate)
    /// `path` for writing. The file is complete after [`ConnectionMzMLb::close`].
    pub fn create(path: &str, chunk_size: i32, compression_level: i32) -> Result<Self> {
        Self::create_with(
            path,
            chunk_size,
            compression_level,
            Backend::default_for_build(),
        )
    }

    /// [`ConnectionMzMLb::create`] with an explicit [`Backend`].
    pub fn create_with(
        path: &str,
        chunk_size: i32,
        compression_level: i32,
        backend: Backend,
    ) -> Result<Self> {
        if chunk_size <= 0 {
            return Err(Error::User(format!(
                "[Connection_mzMLb] --mzMLbChunkSize must be positive (got {chunk_size})"
            )));
        }
        if !(0..=9).contains(&compression_level) {
            return Err(Error::User(format!(
                "[Connection_mzMLb] --mzMLbCompressionLevel must be 0-9 (got {compression_level})"
            )));
        }
        let chunk_size = chunk_size as u64;
        let out = match backend {
            Backend::Pure => SpoolWriter::create(path).map(Out::Pure),
            #[cfg(feature = "hdf5-c-write")]
            Backend::C => CWriter::create(path, chunk_size).map(Out::C),
        };
        let mut out = out.map_err(|_| {
            Error::Io(std::io::Error::other(
                "[Connection_mzMLb::Connection_mzMLb()] Could not open or create mzMLb file for writing.",
            ))
        })?;
        out.declare(
            MZML_DATASET,
            StreamProps {
                kind: Kind::Char,
                chunk: chunk_size,
                shuffle: false,
                deflate: (compression_level > 0).then_some(compression_level as u32),
                fletcher32: true,
                attribute: Some(("version".into(), CURRENT_VERSION.into(), 10)),
            },
        )?;
        Ok(ConnectionMzMLb {
            mode: Mode::Write {
                out,
                chunk_size,
                compression_level: compression_level as u32,
            },
        })
    }

    /// pwiz `Connection_mzMLb(filename, identifyOnly)`: open for reading. Fails unless the
    /// file has an `mzML` dataset with a `version` attribute; unless `identify_only`, the
    /// version must be `"mzMLb 1.0"`.
    pub fn open(path: &str, identify_only: bool) -> Result<Self> {
        let file = H5File::open(path, None).map_err(|_| {
            Error::Malformed(
                "[Connection_mzMLb::open()] Could not open mzMLb file for reading.".into(),
            )
        })?;
        if !file.exists(MZML_DATASET) {
            return Err(Error::Malformed(
                "[Connection_mzMLb::open()] Could not open mzML dataset for reading.".into(),
            ));
        }
        let mzml = file.dataset(MZML_DATASET).map_err(|e| {
            Error::Malformed(format!(
                "[Connection_mzMLb::open()] Could not open mzML dataset for reading. ({e})"
            ))
        })?;
        match file.string_attribute(&mzml, "version", identify_only) {
            None => {
                return Err(Error::Malformed(
                    "[Connection_mzMLb::open()] This does not look like an mzMLb file.".into(),
                ));
            }
            Some(Err(e)) => return Err(e),
            Some(Ok(version)) => {
                if !identify_only && version != CURRENT_VERSION {
                    return Err(Error::Unsupported(format!(
                        "[Connection_mzMLb::open()] Cannot read this version of mzMLb: \"{version}\" (or version is not fixed-length string); only {CURRENT_VERSION} is supported"
                    )));
                }
            }
        }
        Ok(ConnectionMzMLb {
            mode: Mode::Read {
                file: Box::new(file),
                mzml: Box::new(mzml),
                datasets: BTreeMap::new(),
                pos: BTreeMap::new(),
            },
        })
    }

    /// Size of the `mzML` dataset in bytes.
    pub fn mzml_size(&self) -> u64 {
        match &self.mode {
            Mode::Read { mzml, .. } => mzml.len(),
            Mode::Write { out, .. } => out.elements(MZML_DATASET),
        }
    }

    /// Append XML text to the `mzML` dataset (pwiz `write(const char*, n)`).
    pub fn write_mzml(&mut self, s: &[u8]) -> Result<()> {
        self.writer()?.0.append(MZML_DATASET, s)
    }

    /// Read `buf.len()` bytes of the `mzML` dataset at `pos` (clamped to its end); returns
    /// the number of bytes read.
    pub fn read_mzml(&self, pos: u64, buf: &mut [u8]) -> Result<usize> {
        let Mode::Read { mzml, .. } = &self.mode else {
            return Err(Error::Malformed(
                "[Connection_mzMLb] not open for reading".into(),
            ));
        };
        let n = (buf.len() as u64).min(mzml.len().saturating_sub(pos));
        let b = mzml.read_chars(pos, n)?;
        buf[..b.len()].copy_from_slice(&b);
        Ok(b.len())
    }

    /// pwiz `exists(id)`.
    pub fn exists(&self, id: &str) -> bool {
        match &self.mode {
            Mode::Read { file, .. } => file.exists(id),
            Mode::Write { out, .. } => out.has(id),
        }
    }

    /// pwiz `size(id)`: number of elements of dataset `id`.
    pub fn size(&mut self, id: &str) -> Result<u64> {
        match &mut self.mode {
            Mode::Write { out, .. } => Ok(out.elements(id)),
            Mode::Read { .. } => Ok(self.dataset(id)?.len()),
        }
    }

    /// pwiz `seek(id, 0, cur)` as the writer uses it: the current element position of a
    /// stream (0 for a stream not yet written).
    pub fn tell(&mut self, id: &str) -> u64 {
        match &self.mode {
            Mode::Write { out, .. } => out.elements(id),
            Mode::Read { pos, .. } => pos.get(id).copied().unwrap_or(0),
        }
    }

    /// pwiz `seek(id, off, beg)` (reading).
    pub fn seek(&mut self, id: &str, at: u64) {
        if let Mode::Read { pos, .. } = &mut self.mode {
            pos.insert(id.to_string(), at);
        }
    }

    fn dataset(&mut self, id: &str) -> Result<&H5Dataset> {
        let Mode::Read { file, datasets, .. } = &mut self.mode else {
            return Err(Error::Malformed(
                "[Connection_mzMLb] not open for reading".into(),
            ));
        };
        if !datasets.contains_key(id) {
            let d = file.dataset(id).map_err(|e| {
                Error::Malformed(format!(
                    "[Connection_mzMLb::read()] Could not open dataset {id} for reading. ({e})"
                ))
            })?;
            datasets.insert(id.to_string(), d);
        }
        Ok(&datasets[id])
    }

    /// Reads `n` elements of `id` at its position with `f`, advancing the position.
    fn read_with<T>(
        &mut self,
        id: &str,
        n: usize,
        f: impl FnOnce(&H5Dataset, u64, u64) -> Result<Vec<T>>,
    ) -> Result<Vec<T>> {
        let at = self.tell(id);
        let d = self.dataset(id)?;
        let v = f(d, at, n as u64).map_err(|e| {
            Error::Malformed(format!(
                "[Connection_mzMLb::read()] dataset {id}: {e} (array of {n} at {at})"
            ))
        })?;
        self.seek(id, at + n as u64);
        Ok(v)
    }

    /// pwiz `read(id, double*, n)` (the dataset's type is converted to double).
    pub fn read_f64(&mut self, id: &str, n: usize) -> Result<Vec<f64>> {
        self.read_with(id, n, |d, at, n| d.read_f64(at, n))
    }

    /// pwiz `read(id, long long*, n)`.
    pub fn read_i64(&mut self, id: &str, n: usize) -> Result<Vec<i64>> {
        self.read_with(id, n, |d, at, n| d.read_i64(at, n))
    }

    /// pwiz `read(id, char*, n)`.
    pub fn read_chars(&mut self, id: &str, n: usize) -> Result<Vec<u8>> {
        self.read_with(id, n, |d, at, n| d.read_chars(at, n))
    }

    /// pwiz `read_opaque(id, buf, n)`.
    pub fn read_opaque(&mut self, id: &str, n: usize) -> Result<Vec<u8>> {
        self.read_with(id, n, |d, at, n| d.read_opaque(at, n))
    }

    fn writer(&mut self) -> Result<(&mut Out, u64, u32)> {
        match &mut self.mode {
            Mode::Write {
                out,
                chunk_size,
                compression_level,
            } => Ok((out, *chunk_size, *compression_level)),
            Mode::Read { .. } => Err(Error::Malformed(
                "[Connection_mzMLb] not open for writing".into(),
            )),
        }
    }

    /// pwiz `write(path, buf, n, native_format, format, bytes)`: append to stream `id`,
    /// creating the dataset on first use: its chunk is `chunk_size / element bytes` elements,
    /// with shuffle (elements wider than one byte) and deflate when the level is > 0, and
    /// fletcher32 always.
    fn write_typed(&mut self, id: &str, kind: Kind, bytes: &[u8]) -> Result<()> {
        let (out, chunk_size, level) = self.writer()?;
        if !out.has(id) {
            let size = kind.bytes();
            let chunk = chunk_size / size;
            if chunk == 0 {
                return Err(Error::User(format!(
                    "[Connection_mzMLb] --mzMLbChunkSize {chunk_size} is smaller than one {size}-byte element"
                )));
            }
            out.declare(
                id,
                StreamProps {
                    kind,
                    chunk,
                    shuffle: level > 0 && size > 1,
                    deflate: (level > 0).then_some(level),
                    fletcher32: true,
                    attribute: None,
                },
            )?;
        }
        out.append(id, bytes)
    }

    /// pwiz `write(id, const float*, n)`.
    pub fn write_f32(&mut self, id: &str, v: &[f32]) -> Result<()> {
        let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.write_typed(id, Kind::Float, &b)
    }
    /// pwiz `write(id, const double*, n)`.
    pub fn write_f64(&mut self, id: &str, v: &[f64]) -> Result<()> {
        let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.write_typed(id, Kind::Double, &b)
    }
    /// pwiz `write(id, const long long*, n)`.
    pub fn write_i64(&mut self, id: &str, v: &[i64]) -> Result<()> {
        let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.write_typed(id, Kind::Int64, &b)
    }
    /// pwiz `write(id, const char*, n)`.
    pub fn write_chars(&mut self, id: &str, v: &[u8]) -> Result<()> {
        self.write_typed(id, Kind::Char, v)
    }
    /// pwiz `write_opaque(id, buf, n)`.
    pub fn write_opaque(&mut self, id: &str, v: &[u8]) -> Result<()> {
        self.write_typed(id, Kind::Opaque, v)
    }

    /// Writes the file (pwiz closes it, which flushes). A connection open for reading just
    /// closes.
    pub fn close(self) -> Result<()> {
        match self.mode {
            Mode::Write { out, .. } => out.finish(),
            Mode::Read { .. } => Ok(()),
        }
    }
}
