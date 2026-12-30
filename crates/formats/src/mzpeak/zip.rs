//! Minimal ZIP container for mzPeak archives: members are *stored* (method 0, never
//! compressed or encrypted, as the specification requires), names are UTF-8, and ZIP64
//! records are written when a member, the central directory or its offset needs them.
//!
//! The writer streams to any `Write` (no seeking): every member's CRC-32 and size are known
//! before its local header is written, so no data descriptors are needed. The reader parses the
//! central directory and hands out byte ranges of the archive file.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

const LOCAL_SIG: u32 = 0x0403_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;
const EOCD64_SIG: u32 = 0x0606_4b50;
const EOCD64_LOCATOR_SIG: u32 = 0x0706_4b50;
const UTF8_FLAG: u16 = 0x0800;
const ZIP64_EXTRA: u16 = 0x0001;
/// DOS date 1980-01-01, time 00:00: fixed so equal input gives byte-identical output.
const DOS_DATE: u16 = 0x0021;
const DOS_TIME: u16 = 0;
const U32_MAX: u64 = 0xFFFF_FFFF;

/// A member already written, kept for the central directory.
struct Entry {
    name: String,
    crc: u32,
    size: u64,
    offset: u64,
}

/// Streaming writer of a stored ZIP archive.
pub struct ZipOut<'w> {
    out: &'w mut dyn Write,
    pos: u64,
    entries: Vec<Entry>,
}

fn put16(b: &mut Vec<u8>, v: u16) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn put64(b: &mut Vec<u8>, v: u64) {
    b.extend_from_slice(&v.to_le_bytes());
}

impl<'w> ZipOut<'w> {
    /// Starts an archive on `out`.
    pub fn new(out: &'w mut dyn Write) -> Self {
        ZipOut {
            out,
            pos: 0,
            entries: Vec::new(),
        }
    }

    fn emit(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.out.write_all(bytes)?;
        self.pos += bytes.len() as u64;
        Ok(())
    }

    /// Writes one member whose `size` bytes and CRC-32 are known, copying the bytes from `data`.
    pub fn add(&mut self, name: &str, crc: u32, size: u64, data: &mut dyn Read) -> io::Result<()> {
        let offset = self.pos;
        let zip64 = size >= U32_MAX;
        let mut h = Vec::with_capacity(64 + name.len());
        put32(&mut h, LOCAL_SIG);
        put16(&mut h, if zip64 { 45 } else { 20 });
        put16(&mut h, UTF8_FLAG);
        put16(&mut h, 0); // stored
        put16(&mut h, DOS_TIME);
        put16(&mut h, DOS_DATE);
        put32(&mut h, crc);
        let small = if zip64 { U32_MAX as u32 } else { size as u32 };
        put32(&mut h, small);
        put32(&mut h, small);
        put16(&mut h, name.len() as u16);
        put16(&mut h, if zip64 { 20 } else { 0 });
        h.extend_from_slice(name.as_bytes());
        if zip64 {
            put16(&mut h, ZIP64_EXTRA);
            put16(&mut h, 16);
            put64(&mut h, size);
            put64(&mut h, size);
        }
        self.emit(&h)?;
        let copied = io::copy(&mut data.take(size), &mut CountingWrite(self))?;
        if copied != size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("[mzPeak] member {name}: expected {size} bytes, got {copied}"),
            ));
        }
        self.entries.push(Entry {
            name: name.to_string(),
            crc,
            size,
            offset,
        });
        Ok(())
    }

    /// Writes an in-memory member.
    pub fn add_bytes(&mut self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let crc = crc32fast::hash(bytes);
        self.add(name, crc, bytes.len() as u64, &mut &bytes[..])
    }

    /// Writes the central directory and the end records.
    pub fn finish(mut self) -> io::Result<()> {
        let cd_start = self.pos;
        let entries = std::mem::take(&mut self.entries);
        for e in &entries {
            let big_size = e.size >= U32_MAX;
            let big_offset = e.offset >= U32_MAX;
            let mut extra = Vec::new();
            if big_size {
                put64(&mut extra, e.size);
                put64(&mut extra, e.size);
            }
            if big_offset {
                put64(&mut extra, e.offset);
            }
            let mut h = Vec::with_capacity(64 + e.name.len());
            put32(&mut h, CENTRAL_SIG);
            put16(&mut h, 45 | (3 << 8)); // made by: ZIP 4.5, Unix
            put16(&mut h, if big_size || big_offset { 45 } else { 20 });
            put16(&mut h, UTF8_FLAG);
            put16(&mut h, 0);
            put16(&mut h, DOS_TIME);
            put16(&mut h, DOS_DATE);
            put32(&mut h, e.crc);
            let small = if big_size {
                U32_MAX as u32
            } else {
                e.size as u32
            };
            put32(&mut h, small);
            put32(&mut h, small);
            put16(&mut h, e.name.len() as u16);
            put16(
                &mut h,
                if extra.is_empty() {
                    0
                } else {
                    extra.len() as u16 + 4
                },
            );
            put16(&mut h, 0); // comment
            put16(&mut h, 0); // disk
            put16(&mut h, 0); // internal attributes
            put32(&mut h, 0o100644 << 16); // regular file, rw-r--r--
            put32(
                &mut h,
                if big_offset {
                    U32_MAX as u32
                } else {
                    e.offset as u32
                },
            );
            h.extend_from_slice(e.name.as_bytes());
            if !extra.is_empty() {
                put16(&mut h, ZIP64_EXTRA);
                put16(&mut h, extra.len() as u16);
                h.extend_from_slice(&extra);
            }
            self.emit(&h)?;
        }
        let cd_size = self.pos - cd_start;
        let n = entries.len() as u64;
        let zip64 = n >= 0xFFFF || cd_size >= U32_MAX || cd_start >= U32_MAX;
        let mut t = Vec::new();
        if zip64 {
            let eocd64 = self.pos;
            put32(&mut t, EOCD64_SIG);
            put64(&mut t, 44);
            put16(&mut t, 45 | (3 << 8));
            put16(&mut t, 45);
            put32(&mut t, 0);
            put32(&mut t, 0);
            put64(&mut t, n);
            put64(&mut t, n);
            put64(&mut t, cd_size);
            put64(&mut t, cd_start);
            put32(&mut t, EOCD64_LOCATOR_SIG);
            put32(&mut t, 0);
            put64(&mut t, eocd64);
            put32(&mut t, 1);
        }
        put32(&mut t, EOCD_SIG);
        put16(&mut t, 0);
        put16(&mut t, 0);
        let n16 = if zip64 { 0xFFFF } else { n as u16 };
        put16(&mut t, n16);
        put16(&mut t, n16);
        put32(
            &mut t,
            if zip64 {
                U32_MAX as u32
            } else {
                cd_size as u32
            },
        );
        put32(
            &mut t,
            if zip64 {
                U32_MAX as u32
            } else {
                cd_start as u32
            },
        );
        put16(&mut t, 0);
        self.emit(&t)?;
        self.out.flush()
    }
}

/// Forwards to a [`ZipOut`], counting the bytes.
struct CountingWrite<'a, 'w>(&'a mut ZipOut<'w>);

impl Write for CountingWrite<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.0.out.write(buf)?;
        self.0.pos += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.out.flush()
    }
}

/// A member of an archive on disk: a byte range of a file.
#[derive(Clone, Debug)]
pub struct Member {
    /// Member name.
    pub name: String,
    /// Absolute offset of the member's first data byte.
    pub start: u64,
    /// Member length in bytes.
    pub len: u64,
    /// CRC-32 of the member, from the central directory.
    pub crc: u32,
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("4 bytes"))
}
fn le64(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn read_at(file: &mut File, at: u64, len: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(at))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// Lists the members of the ZIP archive at `path` (stored members only).
pub fn list_members(path: &Path) -> io::Result<Vec<Member>> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let tail_len = file_len.min(65_535 + 22) as usize;
    let tail_start = file_len - tail_len as u64;
    let tail = read_at(&mut file, tail_start, tail_len)?;
    let eocd = (0..tail_len.saturating_sub(21))
        .rev()
        .find(|&i| le32(&tail, i) == EOCD_SIG)
        .ok_or_else(|| bad("[mzPeak] not a ZIP archive (no end of central directory)"))?;
    let mut entries = le16(&tail, eocd + 10) as u64;
    let mut cd_size = le32(&tail, eocd + 12) as u64;
    let mut cd_start = le32(&tail, eocd + 16) as u64;
    if entries == 0xFFFF || cd_size == U32_MAX || cd_start == U32_MAX {
        let loc_at = tail_start + eocd as u64;
        if loc_at < 20 {
            return Err(bad("[mzPeak] truncated ZIP64 locator"));
        }
        let loc = read_at(&mut file, loc_at - 20, 20)?;
        if le32(&loc, 0) != EOCD64_LOCATOR_SIG {
            return Err(bad(
                "[mzPeak] missing ZIP64 end of central directory locator",
            ));
        }
        let rec = read_at(&mut file, le64(&loc, 8), 56)?;
        if le32(&rec, 0) != EOCD64_SIG {
            return Err(bad("[mzPeak] bad ZIP64 end of central directory"));
        }
        entries = le64(&rec, 32);
        cd_size = le64(&rec, 40);
        cd_start = le64(&rec, 48);
    }
    if cd_start
        .checked_add(cd_size)
        .is_none_or(|end| end > file_len)
    {
        return Err(bad("[mzPeak] central directory out of range"));
    }
    let cd = read_at(&mut file, cd_start, cd_size as usize)?;
    let mut members = Vec::with_capacity(entries as usize);
    let mut p = 0usize;
    for _ in 0..entries {
        if p + 46 > cd.len() || le32(&cd, p) != CENTRAL_SIG {
            return Err(bad("[mzPeak] bad central directory entry"));
        }
        let flags = le16(&cd, p + 8);
        let method = le16(&cd, p + 10);
        let crc = le32(&cd, p + 16);
        let mut csize = le32(&cd, p + 20) as u64;
        let mut usize_ = le32(&cd, p + 24) as u64;
        let name_len = le16(&cd, p + 28) as usize;
        let extra_len = le16(&cd, p + 30) as usize;
        let comment_len = le16(&cd, p + 32) as usize;
        let mut offset = le32(&cd, p + 42) as u64;
        let end = p + 46 + name_len + extra_len + comment_len;
        if end > cd.len() {
            return Err(bad("[mzPeak] truncated central directory entry"));
        }
        let name = String::from_utf8_lossy(&cd[p + 46..p + 46 + name_len]).into_owned();
        // ZIP64 extended information: only the fields saturated in the header, in order
        let mut x = p + 46 + name_len;
        let xend = x + extra_len;
        while x + 4 <= xend {
            let id = le16(&cd, x);
            let len = le16(&cd, x + 2) as usize;
            let mut f = x + 4;
            if id == ZIP64_EXTRA {
                for v in [&mut usize_, &mut csize, &mut offset] {
                    if *v == U32_MAX && f + 8 <= x + 4 + len {
                        *v = le64(&cd, f);
                        f += 8;
                    }
                }
            }
            x += 4 + len;
        }
        if flags & 1 != 0 {
            return Err(bad(format!(
                "[mzPeak] member {name} is encrypted (ZIP encryption must not be used)"
            )));
        }
        if method != 0 || csize != usize_ {
            return Err(bad(format!(
                "[mzPeak] member {name} is compressed (mzPeak members must be stored)"
            )));
        }
        let local = read_at(&mut file, offset, 30)?;
        if le32(&local, 0) != LOCAL_SIG {
            return Err(bad(format!("[mzPeak] bad local header for {name}")));
        }
        let start = offset + 30 + le16(&local, 26) as u64 + le16(&local, 28) as u64;
        if start.checked_add(csize).is_none_or(|e| e > file_len) {
            return Err(bad(format!("[mzPeak] member {name} out of range")));
        }
        members.push(Member {
            name,
            start,
            len: csize,
            crc,
        });
        p = end;
    }
    Ok(members)
}

/// A byte range of a file, readable by the Parquet reader.
#[derive(Clone)]
pub struct FileSlice {
    file: Arc<File>,
    start: u64,
    len: u64,
}

impl FileSlice {
    /// The range `start..start+len` of `file`.
    pub fn new(file: Arc<File>, start: u64, len: u64) -> Self {
        FileSlice { file, start, len }
    }

    /// `len` bytes at `at` of the file.
    fn read_exact_at(&self, at: u64, len: usize) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; len];
        let file = self.file.clone();
        FileAt { file, pos: at }.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// Reads the whole range and compares its CRC-32 with `crc`.
    pub fn check(&self, crc: u32) -> io::Result<()> {
        let mut rest = FileAt {
            file: self.file.clone(),
            pos: self.start,
        }
        .take(self.len);
        let mut hasher = crc32fast::Hasher::new();
        let mut buf = vec![0; (1 << 20).min(self.len as usize).max(1)];
        let mut read = 0;
        while let n @ 1.. = rest.read(&mut buf)? {
            hasher.update(&buf[..n]);
            read += n as u64;
        }
        if read != self.len || hasher.finalize() != crc {
            return Err(bad("the data are damaged (CRC-32 mismatch)"));
        }
        Ok(())
    }

    /// Reads the whole range.
    pub fn read_all(&self) -> io::Result<Vec<u8>> {
        self.read_exact_at(self.start, self.len as usize)
    }
}

/// Reads the shared file from its own position: the slices of an archive are read by several
/// threads, and clones of a [`File`] share one cursor.
pub struct FileAt {
    file: Arc<File>,
    pos: u64,
}

impl Read for FileAt {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(&*self.file, buf, self.pos)?;
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(&*self.file, buf, self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl parquet::file::reader::Length for FileSlice {
    fn len(&self) -> u64 {
        self.len
    }
}

impl parquet::file::reader::ChunkReader for FileSlice {
    type T = io::Take<FileAt>;

    fn get_read(&self, start: u64) -> parquet::errors::Result<Self::T> {
        let f = FileAt {
            file: self.file.clone(),
            pos: self.start + start,
        };
        Ok(f.take(self.len.saturating_sub(start)))
    }

    fn get_bytes(&self, start: u64, length: usize) -> parquet::errors::Result<bytes::Bytes> {
        if start + length as u64 > self.len {
            return Err(parquet::errors::ParquetError::EOF(format!(
                "read of {length} bytes at {start} beyond member end {}",
                self.len
            )));
        }
        Ok(self.read_exact_at(self.start + start, length)?.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_archive_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        {
            let mut f = std::io::BufWriter::new(File::create(&path).unwrap());
            let mut z = ZipOut::new(&mut f);
            z.add_bytes("one.txt", b"hello").unwrap();
            z.add_bytes("two/three.bin", &[1, 2, 3, 4]).unwrap();
            z.add_bytes("empty", b"").unwrap();
            z.finish().unwrap();
        }
        let members = list_members(&path).unwrap();
        let names: Vec<_> = members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["one.txt", "two/three.bin", "empty"]);
        let file = Arc::new(File::open(&path).unwrap());
        let got = FileSlice::new(file.clone(), members[1].start, members[1].len)
            .read_all()
            .unwrap();
        assert_eq!(got, [1, 2, 3, 4]);
        assert_eq!(members[2].len, 0);
    }

    /// Every read has its own position in the shared file.
    #[test]
    fn concurrent_reads_keep_their_ranges() {
        use parquet::file::reader::ChunkReader;
        const LEN: usize = 512;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        let bytes: Vec<u8> = (0..16u8).flat_map(|i| [i; LEN]).collect();
        std::fs::write(&path, bytes).unwrap();
        let file = Arc::new(File::open(&path).unwrap());
        std::thread::scope(|scope| {
            for t in 0..16u8 {
                let slice = FileSlice::new(file.clone(), u64::from(t) * LEN as u64, LEN as u64);
                scope.spawn(move || {
                    for _ in 0..2000 {
                        assert_eq!(slice.read_all().unwrap(), [t; LEN]);
                        assert_eq!(slice.get_bytes(12, 100).unwrap()[..], [t; 100]);
                        let mut rest = Vec::new();
                        slice.get_read(12).unwrap().read_to_end(&mut rest).unwrap();
                        assert_eq!(rest, [t; LEN - 12]);
                    }
                });
            }
        });
    }

    #[test]
    fn rejects_non_zip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        std::fs::write(&path, b"not a zip at all, just text that is long enough").unwrap();
        assert!(list_members(&path).is_err());
    }
}
