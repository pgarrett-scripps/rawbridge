//! The streams of an `.lcd` file (an OLE2 compound file).

use std::collections::HashMap;
use std::fmt::Display;
use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rawbridge_core::cfb::{Cfb, CfbEntry};

use crate::error::Result;
use crate::lcd::malformed;

/// Stream and storage paths start with `/`; upper and lower case are the same.
pub(crate) struct Container<F = File> {
    file: F,
    path: PathBuf,
    cfb: Cfb,
    /// Sectors of the streams read in parts (`None`: a small stream, in the mini stream).
    sectors: HashMap<u32, Option<Arc<[u32]>>>,
}

fn not_compound(e: impl Display) -> crate::Error {
    malformed(format!("not an OLE2 compound file ({e})"))
}

impl Container {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        Self::new(File::open(path).map_err(not_compound)?, path)
    }
}

impl<F: Read + Seek> Container<F> {
    fn new(mut file: F, path: &Path) -> Result<Self> {
        let cfb = Cfb::open(&mut file, path, "Shimadzu").map_err(not_compound)?;
        if let Some(problem) = cfb.problems.first() {
            return Err(not_compound(problem));
        }
        Ok(Self {
            file,
            path: path.to_path_buf(),
            cfb,
            sectors: HashMap::new(),
        })
    }

    fn entry(&self, path: &str) -> Option<&CfbEntry> {
        let path = path.trim_start_matches('/');
        let mut entries = self.cfb.entries.iter();
        entries.find(|e| e.path.eq_ignore_ascii_case(path))
    }

    pub(crate) fn exists(&self, path: &str) -> bool {
        self.entry(path).is_some()
    }

    pub(crate) fn is_stream(&self, path: &str) -> bool {
        self.entry(path).is_some_and(|e| e.is_stream)
    }

    pub(crate) fn is_storage(&self, path: &str) -> bool {
        self.entry(path).is_some_and(|e| !e.is_stream)
    }

    fn stream(&self, path: &str) -> Result<CfbEntry> {
        self.entry(path)
            .filter(|e| e.is_stream)
            .cloned()
            .ok_or_else(|| malformed(format!("cannot open stream {path}: no such stream")))
    }

    pub(crate) fn stream_len(&self, path: &str) -> Result<u64> {
        Ok(self.stream(path)?.size)
    }

    /// A whole stream.
    pub(crate) fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        let entry = self.stream(path)?;
        self.cfb
            .read(&mut self.file, &self.path, &entry, u64::MAX)
            .map_err(|e| malformed(format!("cannot read stream {path}: {e}")))
    }

    /// `len` bytes at `offset` of a stream. Reads no more of the file than these.
    pub(crate) fn read_at(&mut self, path: &str, offset: u64, len: usize) -> Result<Vec<u8>> {
        let entry = self.stream(path)?;
        // Check the claimed size against the stream before allocating for it.
        let end = offset.checked_add(len as u64).filter(|&e| e <= entry.size);
        let Some(end) = end else {
            return Err(malformed(format!(
                "{path}: scan record past end of stream ({len} bytes at {offset})"
            )));
        };
        let failed = |e| malformed(format!("cannot read stream {path}: {e}"));
        let sectors = match self.sectors.get(&entry.id) {
            Some(known) => known.clone(),
            None => {
                let sectors = self.cfb.sectors(&entry).map_err(failed)?.map(Arc::from);
                self.sectors.insert(entry.id, sectors.clone());
                sectors
            }
        };
        match sectors {
            Some(sectors) => self
                .cfb
                .read_range(
                    &mut self.file,
                    &self.path,
                    &sectors,
                    entry.size,
                    offset,
                    len as u64,
                )
                .map_err(failed),
            None => Ok(self.read(path)?[offset as usize..end as usize].to_vec()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, SeekFrom, Write};

    /// Counts the seeks and the bytes read.
    struct Counting {
        inner: Cursor<Vec<u8>>,
        seeks: usize,
        bytes: usize,
    }

    impl Read for Counting {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.bytes += n;
            Ok(n)
        }
    }

    impl Seek for Counting {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.seeks += 1;
            self.inner.seek(to)
        }
    }

    /// Opening a run reads every scan header. Each one took up to 1 MiB of the file with it:
    /// 15 GB and 597,883 seeks for a 101 MB file.
    #[test]
    fn a_header_costs_one_seek_and_its_own_bytes() {
        // two streams written in turns, so that neither is in one piece
        let mut c = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        c.create_storage("/QTFL RawData").unwrap();
        let mut a = c.create_stream("/QTFL RawData/Profile Data").unwrap();
        let mut b = c.create_stream("/QTFL RawData/Centroid Data").unwrap();
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
        for part in data.chunks(10_000) {
            for s in [&mut a, &mut b] {
                s.write_all(part).unwrap();
                s.flush().unwrap();
            }
        }
        drop((a, b));
        c.create_stream("/Small")
            .unwrap()
            .write_all(b"small stream")
            .unwrap();
        let file = Counting {
            inner: c.into_inner(),
            seeks: 0,
            bytes: 0,
        };
        let mut c = Container::new(file, Path::new("x.lcd")).unwrap();
        assert!(c.is_storage("/qtfl rawdata") && !c.is_stream("/QTFL RawData"));
        assert!(!c.exists("/Profile Data"));

        (c.file.seeks, c.file.bytes) = (0, 0);
        let stream = "/QTFL RawData/Profile Data";
        // at the start of a sector, where no gap can fall inside a header
        for offset in (0..1_000_000).step_by(4096) {
            let header = c.read_at(stream, offset, 64).unwrap();
            assert_eq!(header, data[offset as usize..offset as usize + 64]);
        }
        assert_eq!((c.file.seeks, c.file.bytes), (245, 245 * 64));

        assert_eq!(c.read(stream).unwrap(), data);
        assert_eq!(c.read_at("/Small", 6, 6).unwrap(), b"stream");
        for (path, offset, len) in [
            (stream, 999_990, 11),
            (stream, 32, u32::MAX as usize),
            ("/Small", u64::MAX, 2),
        ] {
            let e = c.read_at(path, offset, len).unwrap_err().to_string();
            assert!(e.contains("past end of stream"), "{e}");
        }
    }
}
