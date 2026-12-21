// Ported from ProteoWizard pwiz/data/msdata/mzmlb/Connection_mzMLb.cpp (write side) at ed8dc8a
// (Apache-2.0). See NOTICE.

//! mzMLb output through the HDF5 C library (feature `hdf5-c-write`): libhdf5's HDF5 1.8
//! file format (superblock version 2, version 1 B-tree chunk indexes), which
//! pwiz 3.0.26121 (HDF5 1.8.7) reads. Same interface as [`crate::hdf5fmt::pure::SpoolWriter`]; each
//! append goes straight to the file (`H5Dset_extent` + hyperslab write), as in pwiz.

use crate::hdf5fmt::h5::{self, Dataset, DatasetCreate, File, Hid};
use crate::hdf5fmt::pure::{Kind, StreamProps};
use hdf5_sys::h5i::hid_t;
use rawbridge_msdata::io::{Error, Result};
use std::collections::BTreeMap;
use std::ffi::c_void;

struct Stream {
    kind: Kind,
    dataset: Dataset,
    elements: u64,
}

/// An mzMLb file being written by libhdf5.
pub(crate) struct CWriter {
    file: File,
    opaque: Hid,
    streams: BTreeMap<String, Stream>,
}

impl std::fmt::Debug for CWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CWriter").finish_non_exhaustive()
    }
}

impl CWriter {
    /// `H5Fcreate(path, H5F_ACC_TRUNC)` with pwiz's cache (`nbytes >= chunk_size`, `w0 = 1`).
    pub fn create(path: &str, chunk_size: u64) -> Result<CWriter> {
        Ok(CWriter {
            file: File::create(path, chunk_size as usize, None, 1.0)?,
            opaque: h5::opaque_type()?,
            streams: BTreeMap::new(),
        })
    }

    fn memory_type(&self, kind: Kind) -> hid_t {
        match kind {
            Kind::Char => h5::t_schar(),
            Kind::Float => h5::t_float(),
            Kind::Double => h5::t_double(),
            Kind::Int64 => h5::t_llong(),
            Kind::Opaque => self.opaque.id(),
        }
    }

    /// Creates dataset `name` (once): empty, unlimited, chunked, pwiz's filters.
    pub fn declare(&mut self, name: &str, props: StreamProps) -> Result<()> {
        if self.streams.contains_key(name) {
            return Ok(());
        }
        let dcpl = DatasetCreate {
            chunk: Some(props.chunk.max(1)),
            shuffle: props.shuffle,
            deflate: props.deflate,
            fletcher32: props.fletcher32,
        };
        let t = self.memory_type(props.kind);
        let dataset = self.file.create_dataset(name, t, 0, None, &dcpl)?;
        if let Some((a, v, w)) = &props.attribute {
            dataset.write_string_attribute(a, v, *w as usize)?;
        }
        self.streams.insert(
            name.to_string(),
            Stream {
                kind: props.kind,
                dataset,
                elements: 0,
            },
        );
        Ok(())
    }

    pub fn has(&self, name: &str) -> bool {
        self.streams.contains_key(name)
    }

    pub fn elements(&self, name: &str) -> u64 {
        self.streams.get(name).map_or(0, |s| s.elements)
    }

    /// Appends little-endian element bytes to stream `name`.
    pub fn append(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        let kind = self
            .streams
            .get(name)
            .map(|s| s.kind)
            .ok_or_else(|| Error::Malformed(format!("[HDF5] stream {name} not declared")))?;
        let t = self.memory_type(kind);
        let size = kind.bytes();
        if !(bytes.len() as u64).is_multiple_of(size) {
            return Err(Error::Malformed(format!(
                "[HDF5] {} bytes is not a whole number of {size}-byte elements",
                bytes.len()
            )));
        }
        let n = bytes.len() as u64 / size;
        if n == 0 {
            return Ok(());
        }
        // native memory types are little-endian on every supported target
        const _: () = assert!(cfg!(target_endian = "little"));
        // hyperslab writes need aligned element buffers
        let (buf8, buf4);
        let ptr: *const c_void = match size {
            8 => {
                buf8 = bytes
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|b| u64::from_le_bytes(*b))
                    .collect::<Vec<u64>>();
                buf8.as_ptr() as *const c_void
            }
            4 => {
                buf4 = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect::<Vec<u32>>();
                buf4.as_ptr() as *const c_void
            }
            _ => bytes.as_ptr() as *const c_void,
        };
        let s = self.streams.get_mut(name).expect("declared");
        s.dataset.extend(s.elements + n)?;
        // SAFETY: `ptr` holds `n` elements of memory type `t`
        unsafe { s.dataset.write_raw(t, s.elements, n, ptr)? };
        s.elements += n;
        Ok(())
    }

    /// Flushes the file (pwiz closes it).
    pub fn finish(self) -> Result<()> {
        let CWriter { file, streams, .. } = self;
        drop(streams);
        file.flush()
    }
}
