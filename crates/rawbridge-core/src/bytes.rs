//! Bounds-checked access to byte buffers read from a file, and capped reads.
//!
//! Every accessor returns `None` past the end of the buffer, so a truncated file never panics.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::error::{Error, Result};
use crate::source::Fs;

/// The `N` bytes at `at`, if the buffer holds them.
pub fn array<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at.checked_add(N)?)?.try_into().ok()
}

macro_rules! scalar_readers {
    ($($name:ident: $t:ident, $from:ident;)*) => {
        $(
            #[doc = concat!("`", stringify!($t), "` at byte offset `at` (`", stringify!($from), "`).")]
            pub fn $name(b: &[u8], at: usize) -> Option<$t> {
                array(b, at).map(<$t>::$from)
            }
        )*
    };
}

scalar_readers! {
    le_u16: u16, from_le_bytes;
    le_i16: i16, from_le_bytes;
    le_u32: u32, from_le_bytes;
    le_i32: i32, from_le_bytes;
    le_u64: u64, from_le_bytes;
    le_i64: i64, from_le_bytes;
    le_f32: f32, from_le_bytes;
    le_f64: f64, from_le_bytes;
    be_u32: u32, from_be_bytes;
}

/// The bytes before the first NUL (all of `b` when there is none).
pub fn until_nul(b: &[u8]) -> &[u8] {
    b.iter().position(|&c| c == 0).map_or(b, |end| &b[..end])
}

/// Every byte as the Latin-1 character of the same value (no cut, no trim).
pub fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| char::from(c)).collect()
}

/// The little-endian UTF-16 code units of `b`; a trailing odd byte is ignored.
pub fn utf16le_units(b: &[u8]) -> impl Iterator<Item = u16> + '_ {
    b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]))
}

/// Little-endian UTF-16 text, every code unit kept (NULs included); unpaired surrogates become
/// U+FFFD.
pub fn utf16le(b: &[u8]) -> String {
    decode(utf16le_units(b))
}

/// Little-endian UTF-16 text up to the first NUL code unit; unpaired surrogates become U+FFFD.
pub fn utf16le_z(b: &[u8]) -> String {
    decode(utf16le_units(b).take_while(|&u| u != 0))
}

fn decode(units: impl Iterator<Item = u16>) -> String {
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Position of the first occurrence of `needle` in `hay` (`None` for an empty needle).
pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Read a whole (small) file such as a sidecar or companion document from `fs`, refusing one
/// larger than `limit` bytes instead of loading it: the read itself stops after `limit + 1`
/// bytes, so a file that grows, or a path that is not what its name suggests, cannot exhaust
/// memory. `format` and `what` name the file in the error (exit 6, with a hint).
pub fn read_file_capped_in(
    fs: &Fs,
    path: &Path,
    limit: u64,
    format: &'static str,
    what: &str,
) -> Result<Vec<u8>> {
    let f = fs.open(path).map_err(|e| Error::io(path, e))?;
    let mut bytes = Vec::new();
    f.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| Error::io(path, e))?;
    if bytes.len() as u64 > limit {
        return Err(Error::unsupported(
            format,
            format!("{what} larger than {limit} bytes"),
            format!(
                "{} is too large to be a {what}; check that it is the right file.",
                path.display()
            ),
        ));
    }
    Ok(bytes)
}

/// Read up to `len` bytes at `offset` (fewer at the end of the file), without knowing the file
/// length.
pub fn read_range<R: Read + Seek + ?Sized>(
    f: &mut R,
    path: &Path,
    offset: u64,
    len: u64,
) -> Result<Vec<u8>> {
    f.seek(SeekFrom::Start(offset))
        .map_err(|e| Error::io(path, e))?;
    let cap = usize::try_from(len).map_err(|_| Error::Other("read too large".into()))?;
    let mut buf = Vec::with_capacity(cap.min(1 << 26));
    f.take(len)
        .read_to_end(&mut buf)
        .map_err(|e| Error::io(path, e))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalars_and_text() {
        let b = [0x01, 0x02, 0x03, 0x04, b'h', 0, b'i', 0, 0, 0, b'x', 0];
        assert_eq!(le_u32(&b, 0), Some(0x0403_0201));
        assert_eq!(be_u32(&b, 0), Some(0x0102_0304));
        assert_eq!(le_u32(&b, 9), None);
        assert_eq!(le_u32(&b, usize::MAX), None);
        assert_eq!(utf16le_z(&b[4..]), "hi");
        assert_eq!(utf16le(&b[4..10]), "hi\0");
        assert_eq!(until_nul(b"ab\0c"), b"ab");
        assert_eq!(latin1(&[0xB5, b'V']), "\u{b5}V");
        assert_eq!(find(b"abcabc", b"ca"), Some(2));
        assert_eq!(find(b"abc", b""), None);
    }

    #[test]
    fn capped_read_refuses_large_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.meta");
        std::fs::write(&p, [7u8; 100]).unwrap();
        assert_eq!(
            read_file_capped_in(&Fs::local(), &p, 100, "test", "sidecar")
                .unwrap()
                .len(),
            100
        );
        let e = read_file_capped_in(&Fs::local(), &p, 99, "test", "sidecar").unwrap_err();
        assert!(
            e.to_string().contains("sidecar larger than 99 bytes"),
            "{e}"
        );
    }
}
