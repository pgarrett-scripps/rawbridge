// Ported from ProteoWizard pwiz/data/msdata/SpectrumList_MSn.hpp (MSnHeader) and
// Serializer_MSn.cpp (file headers) at ed8dc8a (Apache-2.0). See NOTICE.

//! The `MSnHeader` block of the binary formats and the `ctime()` creation date.

/// pwiz `MSnHeader`: 16 lines of 128 chars (2048 bytes) after the file type and version.
#[derive(Clone, PartialEq, Eq)]
pub struct MSnHeader {
    /// The raw block. pwiz leaves bytes after each line's NUL uninitialised; here they are 0.
    pub bytes: [u8; MSnHeader::SIZE],
}

impl Default for MSnHeader {
    fn default() -> Self {
        MSnHeader {
            bytes: [0; MSnHeader::SIZE],
        }
    }
}

impl std::fmt::Debug for MSnHeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries((0..MSnHeader::LINES).map(|i| self.line(i)))
            .finish()
    }
}

impl MSnHeader {
    /// Number of lines.
    pub const LINES: usize = 16;
    /// Line width.
    pub const LINE_SIZE: usize = 128;
    /// `sizeof(MSnHeader)`.
    pub const SIZE: usize = Self::LINES * Self::LINE_SIZE;

    /// `sprintf(header.header[i], "%s", text)`: writes `text` and a NUL at line `i`. Like
    /// pwiz's `sprintf`, a line longer than 127 bytes runs on into the following lines
    /// (pwiz overflows the same way); bytes past the block are dropped.
    pub fn set_line(&mut self, i: usize, text: &str) {
        let start = i * Self::LINE_SIZE;
        for (k, &b) in text
            .as_bytes()
            .iter()
            .chain(std::iter::once(&0u8))
            .enumerate()
        {
            if let Some(slot) = self.bytes.get_mut(start + k) {
                *slot = b;
            } else {
                break;
            }
        }
    }

    /// Line `i` up to its NUL (lossy UTF-8).
    pub fn line(&self, i: usize) -> String {
        let row = &self.bytes[i * Self::LINE_SIZE..(i + 1) * Self::LINE_SIZE];
        let end = row.iter().position(|&b| b == 0).unwrap_or(row.len());
        String::from_utf8_lossy(&row[..end]).into_owned()
    }
}

/// `ctime(&now)`: local time as `"Www Mmm dd hh:mm:ss yyyy\n"`. The oracle is a Windows
/// build (MSVC CRT), which zero-pads the day of the month; glibc pads it with a space.
pub fn ctime_now() -> String {
    chrono::Local::now()
        .format("%a %b %d %H:%M:%S %Y\n")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_overflow() {
        let mut h = MSnHeader::default();
        h.set_line(1, "Extractor\tProteoWizard\n");
        assert_eq!(h.line(1), "Extractor\tProteoWizard\n");
        assert_eq!(h.line(0), "");
        let long = "x".repeat(130);
        h.set_line(15, &long);
        assert_eq!(h.line(15).len(), 128);
        h.set_line(2, &long);
        assert_eq!(h.line(3), "xx");
        let c = ctime_now();
        assert_eq!(c.len(), 25);
        assert!(c.ends_with('\n'));
    }
}
