//! Minimal timestamp helpers (no chrono dependency in the core).

/// Convert Unix seconds plus milliseconds to ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
pub fn unix_to_iso8601(secs: i64, millis: u32) -> String {
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}

/// Wall-clock seconds since 1970-01-01 as ISO-8601 without a time zone
/// (`YYYY-MM-DDTHH:MM:SS`), for a clock whose zone the file does not state.
pub fn wall_clock_to_iso8601(secs: i64) -> String {
    let mut text = unix_to_iso8601(secs, 0);
    text.truncate("YYYY-MM-DDTHH:MM:SS".len());
    text
}

/// Days since 1970-01-01 of a (year, month, day) in the proleptic Gregorian calendar (Howard
/// Hinnant's civil-to-days algorithm; inverse of [`civil_from_days`]).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// (year, month, day) of a count of days since 1970-01-01 in the proleptic Gregorian calendar
/// (Howard Hinnant's days-to-civil algorithm).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Month number (1-12) of an English three-letter month abbreviation (`Jan`, `FEB`, ...),
/// ignoring case.
pub fn month_from_abbrev(s: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let i = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(s))?;
    u32::try_from(i + 1).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_epoch() {
        assert_eq!(unix_to_iso8601(0, 0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            unix_to_iso8601(1_700_000_000, 5),
            "2023-11-14T22:13:20.005Z"
        );
        assert_eq!(wall_clock_to_iso8601(1_700_000_000), "2023-11-14T22:13:20");
    }

    #[test]
    fn civil_dates() {
        for days in [-1, 0, 365, 14_371, 20_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(civil_from_days(19_000), (2022, 1, 8));
        assert_eq!(month_from_abbrev("Nov"), Some(11));
        assert_eq!(month_from_abbrev("november"), None);
    }
}
