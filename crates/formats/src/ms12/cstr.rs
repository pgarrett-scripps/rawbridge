// Ported from ProteoWizard pwiz/data/msdata/SpectrumList_MSn.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! `std::string` search helpers with C++ semantics (`npos`, `substr` bounds), so the ported
//! line parsing reads like pwiz's and fails where pwiz throws.

use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::model::LexicalCast;

/// `std::string::npos`.
pub(crate) const NPOS: usize = usize::MAX;

/// `s.find_first_of(chars, pos)`.
pub(crate) fn find_first_of(s: &[u8], chars: &[u8], pos: usize) -> usize {
    if pos >= s.len() {
        return NPOS;
    }
    s[pos..]
        .iter()
        .position(|c| chars.contains(c))
        .map_or(NPOS, |i| i + pos)
}

/// `s.find_first_not_of(chars, pos)`.
pub(crate) fn find_first_not_of(s: &[u8], chars: &[u8], pos: usize) -> usize {
    if pos >= s.len() {
        return NPOS;
    }
    s[pos..]
        .iter()
        .position(|c| !chars.contains(c))
        .map_or(NPOS, |i| i + pos)
}

/// `s.find_last_of(chars, pos)`: searches `[0, min(pos, len-1)]` backwards.
pub(crate) fn find_last_of(s: &[u8], chars: &[u8], pos: usize) -> usize {
    if s.is_empty() {
        return NPOS;
    }
    let end = pos.min(s.len() - 1);
    s[..=end]
        .iter()
        .rposition(|c| chars.contains(c))
        .unwrap_or(NPOS)
}

/// `s.substr(pos, n)`: throws `out_of_range` if `pos > size()`, clamps `n`.
pub(crate) fn substr(s: &[u8], pos: usize, n: usize) -> Result<&[u8]> {
    if pos > s.len() {
        return Err(Error::Malformed(format!(
            "invalid string position (basic_string::substr: __pos (which is {}) > this->size() (which is {}))",
            pos as isize,
            s.len()
        )));
    }
    let n = n.min(s.len() - pos);
    Ok(&s[pos..pos + n])
}

/// `lexical_cast<T>(std::string)` with pwiz's optimized casts.
pub(crate) fn lexical<T: LexicalCast>(s: &[u8]) -> Result<T> {
    let text = String::from_utf8_lossy(s);
    T::lexical_cast(&text).map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpp_semantics() {
        let s = b"S\t116\t116\t536.39";
        assert_eq!(find_first_of(s, b"123456789", 0), 2);
        assert_eq!(find_first_of(s, b" \t", 2), 5);
        assert_eq!(find_last_of(s, b"0123456789", NPOS), s.len() - 1);
        assert_eq!(find_last_of(s, b" \t", s.len() - 1), 9);
        assert_eq!(find_first_of(s, b"x", 0), NPOS);
        assert_eq!(find_first_of(s, b"S", 100), NPOS);
        assert_eq!(find_first_not_of(b"  a", b" ", 0), 2);
        assert_eq!(find_last_of(b"", b"a", NPOS), NPOS);
        assert_eq!(substr(s, 2, 5usize.wrapping_sub(2)).unwrap(), b"116");
        assert_eq!(substr(s, 10, NPOS).unwrap(), b"536.39");
        assert!(substr(s, NPOS, 1).is_err());
        // npos + 1 wraps to 0, as in C++
        assert_eq!(substr(s, NPOS.wrapping_add(1), 1).unwrap(), b"S");
    }
}
