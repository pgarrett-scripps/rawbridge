// Ported from ProteoWizard pwiz/utility/chemistry/MZTolerance.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! m/z tolerance in m/z units or ppm. pwiz: `pwiz::chemistry::MZTolerance`.

use crate::error::{FilterError, Result};
use std::fmt;

/// Tolerance units. pwiz: `MZTolerance::Units`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MzUnits {
    /// pwiz `MZ` (absolute m/z, also written Da).
    Mz,
    /// pwiz `PPM`.
    Ppm,
}

/// m/z tolerance. pwiz: `MZTolerance`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MzTolerance {
    /// pwiz `value`.
    pub value: f64,
    /// pwiz `units`.
    pub units: MzUnits,
}

impl MzTolerance {
    /// pwiz `MZTolerance(value, units)`.
    pub fn new(value: f64, units: MzUnits) -> Self {
        MzTolerance { value, units }
    }

    /// `d + tolerance`. pwiz: `operator+(double, const MZTolerance&)`.
    pub fn add_to(&self, d: f64) -> f64 {
        match self.units {
            MzUnits::Mz => d + self.value,
            MzUnits::Ppm => d + d.abs() * self.value * 1e-6,
        }
    }

    /// `d - tolerance`. pwiz: `operator-(double, const MZTolerance&)`.
    pub fn sub_from(&self, d: f64) -> f64 {
        match self.units {
            MzUnits::Mz => d - self.value,
            MzUnits::Ppm => d - d.abs() * self.value * 1e-6,
        }
    }

    /// pwiz `isWithinTolerance(a, b, tolerance)`.
    pub fn is_within_tolerance(a: f64, b: f64, tolerance: &MzTolerance) -> bool {
        a > tolerance.sub_from(b) && a < tolerance.add_to(b)
    }

    /// pwiz `lessThanTolerance(a, b, tolerance)`.
    pub fn less_than_tolerance(a: f64, b: f64, tolerance: &MzTolerance) -> bool {
        a < tolerance.sub_from(b)
    }

    /// `lexical_cast<MZTolerance>(text)`, i.e. pwiz `operator>>(istream&, MZTolerance&)`
    /// over the whole text: the value is the first run of `0123456789.-`
    /// (anything before it is ignored), the units are the rest after spaces,
    /// case-insensitive `mz`, `m/z`, `da...` or `ppm`.
    pub fn parse(text: &str) -> Result<Self> {
        let bad = || {
            FilterError::runtime(
                "bad lexical cast: source type value could not be interpreted as target",
            )
        };
        // getline on an empty stream fails, so lexical_cast fails
        let temp = text.split('\n').next().unwrap_or("");
        let temp = temp.trim_end_matches('\r');
        if text.is_empty() {
            return Err(bad());
        }
        let is_value_char = |c: char| "0123456789.-".contains(c);
        let start = temp.find(is_value_char).ok_or_else(bad)?;
        let end = temp[start..]
            .find(|c: char| !is_value_char(c))
            .map(|e| start + e)
            // pwiz reads past the value with an unbounded length: the cast fails
            .ok_or_else(bad)?;
        let value = boost_strict_double(&temp[start..end]).ok_or_else(bad)?;
        let units_start = temp[end..].find(|c: char| c != ' ').map(|u| end + u);
        let units = match units_start {
            Some(u) => temp[u..].to_ascii_lowercase(),
            None => String::new(),
        };
        let units = if units == "mz" || units == "m/z" || units.starts_with("da") {
            MzUnits::Mz
        } else if units == "ppm" {
            MzUnits::Ppm
        } else {
            return Err(FilterError::runtime(format!(
                "[MZTolerance::operator>>] Unable to parse units: {units}"
            )));
        };
        Ok(MzTolerance { value, units })
    }
}

/// Plain `boost::lexical_cast<double>(const char*, size_t)` over `[0-9.-]` text:
/// the whole text must be one decimal number.
fn boost_strict_double(s: &str) -> Option<f64> {
    let body = s.strip_prefix('-').unwrap_or(s);
    if body.is_empty() || body.contains('-') || body.matches('.').count() > 1 {
        return None;
    }
    if !body.bytes().any(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse::<f64>().ok()
}

impl fmt::Display for MzTolerance {
    /// pwiz `operator<<`: value then `mz` or `ppm`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let units = match self.units {
            MzUnits::Mz => "mz",
            MzUnits::Ppm => "ppm",
        };
        write!(
            f,
            "{}{}",
            rawbridge_msdata::model::lexical::format_g_msvc(self.value, 6),
            units
        )
    }
}

#[cfg(test)]
mod tests {
    // Ported from pwiz/utility/chemistry/MZToleranceTest.cpp at ed8dc8a.
    use super::*;

    #[test]
    fn arithmetic() {
        let mz = MzTolerance::new(0.01, MzUnits::Mz);
        assert!((mz.add_to(100.0) - 100.01).abs() < 1e-12);
        assert!((mz.sub_from(100.0) - 99.99).abs() < 1e-12);
        let ppm = MzTolerance::new(5.0, MzUnits::Ppm);
        assert!((ppm.add_to(1000.0) - 1000.005).abs() < 1e-12);
        assert!((ppm.sub_from(-1000.0) - -1000.005).abs() < 1e-12);
        assert!(MzTolerance::is_within_tolerance(1000.004, 1000.0, &ppm));
        assert!(!MzTolerance::is_within_tolerance(1000.006, 1000.0, &ppm));
        assert!(MzTolerance::less_than_tolerance(999.99, 1000.0, &ppm));
    }

    #[test]
    fn io() {
        let p = |s| MzTolerance::parse(s).unwrap();
        assert_eq!(p("10ppm"), MzTolerance::new(10.0, MzUnits::Ppm));
        assert_eq!(p("10 PPM"), MzTolerance::new(10.0, MzUnits::Ppm));
        assert_eq!(p("2.5 Da"), MzTolerance::new(2.5, MzUnits::Mz));
        assert_eq!(p("1mz"), MzTolerance::new(1.0, MzUnits::Mz));
        assert_eq!(p("1 m/z"), MzTolerance::new(1.0, MzUnits::Mz));
        assert_eq!(p("0.5daltons"), MzTolerance::new(0.5, MzUnits::Mz));
        assert!(MzTolerance::parse("10").is_err());
        assert!(MzTolerance::parse("").is_err());
        assert!(MzTolerance::parse("10 Th").is_err());
        assert!(MzTolerance::parse("1.2.3ppm").is_err());
        assert_eq!(p("10ppm").to_string(), "10ppm");
        assert_eq!(p("2.5mz").to_string(), "2.5mz");
    }
}
