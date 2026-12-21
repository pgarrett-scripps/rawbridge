// Ported from ProteoWizard pwiz/utility/misc/IntegerSet.cpp at ed8dc8a (Apache-2.0). See NOTICE.
//! `pwiz::util::IntegerSet`: the parser and printer msconvert uses for `--runIndexSet`.
//!
//! The filter crates will need the same type; this copy covers only what the command line uses
//! (parse, insert with merging, contains, print).

use std::fmt;

/// A closed interval `[begin, end]`. `end == i32::MAX` prints as `begin-`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    pub begin: i32,
    pub end: i32,
}

impl Interval {
    pub fn contains(&self, n: i32) -> bool {
        n >= self.begin && n <= self.end
    }
}

impl fmt::Display for Interval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.end == i32::MAX {
            write!(f, "{}-", self.begin)
        } else if self.begin == i32::MIN {
            write!(f, "-{}", self.end)
        } else {
            write!(f, "[{},{}]", self.begin, self.end)
        }
    }
}

/// A sorted set of non-overlapping, non-adjacent intervals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IntegerSet {
    intervals: Vec<Interval>,
}

/// Reads an int the way `istream >> int` does: optional sign then digits; returns the value and
/// the number of bytes consumed, or `None` (failbit) if no digits or on overflow.
fn read_int(s: &[u8]) -> Option<(i32, usize)> {
    let mut i = 0;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        i += 1;
    }
    let start = i;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    let text = std::str::from_utf8(&s[..i]).ok()?;
    text.parse::<i32>().ok().map(|v| (v, i))
}

/// Skips leading whitespace like a formatted `istream` extraction.
fn skip_ws(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && s[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// `operator>>(istream&, IntegerSet::Interval&)` applied to one whitespace-free token.
fn parse_interval(buffer: &str) -> Result<Interval, String> {
    let b = buffer.as_bytes();
    // Format [a,b]: `iss >> open >> a >> comma >> b >> close` (chars skip whitespace; none here).
    {
        let mut i = 0;
        let open = b.first().copied();
        i += 1;
        if open == Some(b'[')
            && let Some((a, n)) = read_int(&b[i.min(b.len())..])
        {
            i += n;
            if b.get(i) == Some(&b',') {
                i += 1;
                if let Some((bb, n)) = read_int(&b[i.min(b.len())..]) {
                    i += n;
                    if b.get(i) == Some(&b']') {
                        return Ok(Interval { begin: a, end: bb });
                    }
                }
            }
        }
    }
    // Format a[-][b].
    if !b.iter().all(|c| c.is_ascii_digit() || *c == b'-') {
        return Err(format!(
            "invalid syntax \"{buffer}\" for IntegerSet interval; should be [Start,End], Start-End, Start- or just Start, where Start and End are integers"
        ));
    }
    // The pwiz code leaves `interval` untouched where extraction fails; a fresh Interval is (0,0).
    let mut interval = Interval { begin: 0, end: 0 };
    let mut i = match read_int(b) {
        Some((a, n)) => {
            interval.begin = a;
            interval.end = a;
            n
        }
        None => {
            // failbit set: every later extraction fails too
            return Ok(interval);
        }
    };
    let j = skip_ws(b, i);
    if b.get(j) == Some(&b'-') {
        interval.end = i32::MAX;
        i = j + 1;
    } else if j >= b.len() {
        return Ok(interval);
    } else {
        // `iss2 >> dash` consumed a non-dash char; then `>> b` from there
        i = j + 1;
    }
    if let Some((e, _)) = read_int(&b[i.min(b.len())..]) {
        interval.end = e;
    }
    Ok(interval)
}

impl IntegerSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.intervals.is_empty()
    }

    pub fn intervals(&self) -> &[Interval] {
        &self.intervals
    }

    /// `IntegerSet::insert(Interval)`
    pub fn insert(&mut self, mut interval: Interval) {
        // lower_bound by begin < interval.begin
        let erase_begin = self.intervals.partition_point(|i| i.begin < interval.begin);
        // lower_bound by end < interval.end
        let erase_end = self.intervals.partition_point(|i| i.end < interval.end);

        let contains = |idx: usize, v: &Vec<Interval>| {
            idx < v.len() && v[idx].begin <= interval.begin && v[idx].end >= interval.end
        };
        if contains(erase_begin, &self.intervals) || contains(erase_end, &self.intervals) {
            return;
        }

        let mut insertion = erase_begin;
        if erase_begin < erase_end {
            self.intervals.drain(erase_begin..erase_end);
        }

        if !self.intervals.is_empty() && insertion != 0 {
            let left = self.intervals[insertion - 1];
            if i64::from(left.end) >= i64::from(interval.begin) - 1 {
                interval.begin = left.begin;
                self.intervals.remove(insertion - 1);
                insertion -= 1;
            }
        }

        if !self.intervals.is_empty() && insertion != self.intervals.len() {
            let right = self.intervals[insertion];
            if i64::from(right.begin) <= i64::from(interval.end) + 1 {
                interval.end = right.end;
                self.intervals.remove(insertion);
            }
        }

        self.intervals.insert(insertion, interval);
    }

    /// `IntegerSet::parse`: whitespace-separated intervals. Errors carry pwiz's
    /// `runtime_error` text.
    pub fn parse(&mut self, interval_list: &str) -> Result<(), String> {
        let mut parsed = Vec::new();
        for token in interval_list.split_ascii_whitespace() {
            parsed.push(parse_interval(token)?);
        }
        for i in parsed {
            self.insert(i);
        }
        Ok(())
    }

    pub fn contains(&self, n: i32) -> bool {
        self.intervals.iter().any(|i| i.contains(n))
    }
}

impl fmt::Display for IntegerSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (k, i) in self.intervals.iter().enumerate() {
            if k > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{i}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(s: &str) -> IntegerSet {
        let mut x = IntegerSet::new();
        x.parse(s).unwrap();
        x
    }

    // Cases from pwiz/utility/misc/IntegerSetTest.cpp (testParse, testInsert).
    #[test]
    fn parse_forms() {
        assert_eq!(set("[-3,2]").to_string(), "[-3,2]");
        assert_eq!(set("5").to_string(), "[5,5]");
        assert_eq!(set("5-").to_string(), "5-");
        assert_eq!(set("5-7").to_string(), "[5,7]");
        assert_eq!(set("0-2 5 [7,9]").to_string(), "[0,2] [5,5] [7,9]");
        assert_eq!(set("[0,2] 3 4-5").to_string(), "[0,5]");
        assert_eq!(set("-5").to_string(), "[-5,-5]");
    }

    #[test]
    fn insert_merges() {
        let mut s = IntegerSet::new();
        s.insert(Interval { begin: 2, end: 2 });
        s.insert(Interval { begin: 0, end: 0 });
        s.insert(Interval { begin: 1, end: 1 });
        assert_eq!(s.to_string(), "[0,2]");
        s.insert(Interval { begin: 5, end: 7 });
        s.insert(Interval { begin: 4, end: 10 });
        assert_eq!(s.to_string(), "[0,2] [4,10]");
        assert!(s.contains(9) && !s.contains(3));
    }

    #[test]
    fn integer_set_test_parse() {
        let a = set(" [-3,2] [5,5] [8,9] ");
        assert_eq!(a.intervals().len(), 3);
        assert_eq!(a.to_string(), "[-3,2] [5,5] [8,9]");
        let b = set(" [-3,2] 5  8-9 10- ");
        assert_eq!(b.intervals().len(), 3);
        assert_eq!(b.to_string(), "[-3,2] [5,5] 8-");
        assert_eq!(set("420").to_string(), "[420,420]");
        assert_eq!(set("420-").to_string(), "420-");
        assert_eq!(set("420-666").to_string(), "[420,666]");
        assert_eq!(set("[-2,5]").to_string(), "[-2,5]");
        let mut s = IntegerSet::new();
        assert_eq!(
            s.parse("420-goober").unwrap_err(),
            "invalid syntax \"420-goober\" for IntegerSet interval; should be [Start,End], Start-End, Start- or just Start, where Start and End are integers"
        );
    }

    #[test]
    fn invalid_syntax() {
        let mut s = IntegerSet::new();
        let e = s.parse("abc").unwrap_err();
        assert!(e.starts_with("invalid syntax \"abc\" for IntegerSet interval"));
    }
}
