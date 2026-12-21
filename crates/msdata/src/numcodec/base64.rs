// Ported from ProteoWizard pwiz/utility/misc/Base64.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Base64 as pwiz writes it, read strictly.
//!
//! Encoding is standard RFC 4648 with `=` padding, byte-identical to pwiz. Decoding skips
//! ASCII whitespace and accepts an unpadded final group, but rejects any other byte outside
//! the alphabet and any `=` that is not final padding. (pwiz's own decoder silently treats
//! such bytes as zero bits; failing closed is deliberate here.)

const CHAR_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const INVALID: u8 = 0xff;

const fn byte_table() -> [u8; 256] {
    let mut t = [INVALID; 256];
    let mut i = 0;
    while i < 64 {
        t[CHAR_TABLE[i] as usize] = i as u8;
        i += 1;
    }
    t
}

const BYTE_TABLE: [u8; 256] = byte_table();

/// Invalid base64 input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Base64Error(pub String);

impl std::fmt::Display for Base64Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "base64: {}", self.0)
    }
}

impl std::error::Error for Base64Error {}

/// Encoded length for `byte_count` input bytes.
pub fn encoded_len(byte_count: usize) -> usize {
    byte_count.div_ceil(3) * 4
}

/// Encode bytes as base64 text.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(encoded_len(bytes.len()));
    for chunk in bytes.chunks(3) {
        let mut int24 = 0u32;
        for (i, &b) in chunk.iter().enumerate() {
            int24 |= (b as u32) << ((2 - i) * 8);
        }
        let mut group = [0u8; 4];
        for i in (0..4).rev() {
            group[i] = CHAR_TABLE[(int24 & 0x3f) as usize];
            int24 >>= 6;
        }
        let padding = 3 - chunk.len();
        if padding > 0 {
            group[3] = b'=';
        }
        if padding > 1 {
            group[2] = b'=';
        }
        out.extend_from_slice(&group);
    }
    // Only ASCII alphabet characters were written.
    String::from_utf8(out).expect("base64 output is ASCII")
}

/// Decode base64 text: ASCII whitespace is skipped, `=` is allowed only as final padding,
/// and every other byte must be in the alphabet.
pub fn decode(text: &[u8]) -> Result<Vec<u8>, Base64Error> {
    let mut out = Vec::with_capacity(text.len().div_ceil(4) * 3);
    let mut acc = 0u32;
    let mut sextets = 0usize; // sextets in the current group
    let mut padding = 0usize;
    for (pos, &c) in text.iter().enumerate() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            padding += 1;
            if sextets < 2 || sextets + padding > 4 {
                return Err(Base64Error(format!("misplaced '=' at byte {pos}")));
            }
            continue;
        }
        if padding > 0 {
            return Err(Base64Error(format!("data after '=' padding at byte {pos}")));
        }
        let v = BYTE_TABLE[c as usize];
        if v == INVALID {
            return Err(Base64Error(format!(
                "invalid character 0x{c:02x} at byte {pos}"
            )));
        }
        acc = (acc << 6) | v as u32;
        sextets += 1;
        if sextets == 4 {
            out.extend_from_slice(&[(acc >> 16) as u8, (acc >> 8) as u8, acc as u8]);
            acc = 0;
            sextets = 0;
        }
    }
    if padding > 0 && sextets + padding != 4 {
        return Err(Base64Error("incomplete padding".into()));
    }
    match sextets {
        0 => {}
        2 => out.push((acc >> 4) as u8),
        3 => out.extend_from_slice(&[(acc >> 10) as u8, (acc >> 2) as u8]),
        _ => return Err(Base64Error("truncated final group".into())),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4648_vectors() {
        let cases: [(&str, &str); 7] = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (plain, enc) in cases {
            assert_eq!(encode(plain.as_bytes()), enc);
            assert_eq!(decode(enc.as_bytes()).unwrap(), plain.as_bytes());
        }
    }

    #[test]
    fn whitespace_skipped_and_unpadded_tail_accepted() {
        assert_eq!(decode(b" Zm9v\n\tYmE=\r\n").unwrap(), b"fooba");
        assert_eq!(decode(b"Zm9vYg").unwrap(), b"foob");
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode(b"Zm9v!mFy").is_err());
        assert!(decode(b"Zm=vYmFy").is_err());
        assert!(decode(b"Zg==Zm9v").is_err());
        assert!(decode(b"Zg=").is_err());
        assert!(decode(b"Z").is_err());
        assert!(decode(b"Zm9vY").is_err());
        assert!(decode(b"=").is_err());
    }
}
