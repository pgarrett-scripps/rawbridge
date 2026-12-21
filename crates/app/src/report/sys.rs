//! Platform helpers: peak resident set size, file sizes and hashes, UTC timestamps.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// What a peak RSS value covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RssScope {
    /// The peak since [`reset_peak_rss`] (Linux: `/proc/self/clear_refs`).
    File,
    /// The peak of the whole process so far (`getrusage`, `GetProcessMemoryInfo`).
    Process,
}

impl RssScope {
    pub fn as_str(self) -> &'static str {
        match self {
            RssScope::File => "file",
            RssScope::Process => "process",
        }
    }
}

/// Resets the kernel's peak RSS counter where possible. Returns the scope later
/// [`peak_rss`] values will have.
pub fn reset_peak_rss() -> RssScope {
    #[cfg(target_os = "linux")]
    {
        // "5" resets VmHWM to the current RSS (Linux 4.0+); fails in some sandboxes
        if std::fs::write("/proc/self/clear_refs", "5").is_ok() {
            return RssScope::File;
        }
    }
    RssScope::Process
}

/// Peak resident set size in bytes, `None` if the platform does not report it.
pub fn peak_rss(scope: RssScope) -> Option<u64> {
    #[cfg(target_os = "linux")]
    if scope == RssScope::File
        && let Ok(status) = std::fs::read_to_string("/proc/self/status")
        && let Some(kb) = status
            .lines()
            .find_map(|l| l.strip_prefix("VmHWM:"))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
    {
        return Some(kb * 1024);
    }
    let _ = scope;
    process_peak_rss()
}

#[cfg(unix)]
fn process_peak_rss() -> Option<u64> {
    // SAFETY: getrusage writes into the zeroed struct we pass.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) } != 0 {
        return None;
    }
    let max = u64::try_from(ru.ru_maxrss).ok()?;
    // ru_maxrss is bytes on macOS and the BSDs' kilobytes elsewhere
    if cfg!(target_vendor = "apple") {
        Some(max)
    } else {
        Some(max * 1024)
    }
}

#[cfg(windows)]
fn process_peak_rss() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: the counters struct is plain data sized as the API expects.
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c, cb) == 0 {
            return None;
        }
        Some(c.PeakWorkingSetSize as u64)
    }
}

#[cfg(not(any(unix, windows)))]
fn process_peak_rss() -> Option<u64> {
    None
}

/// Size in bytes of a file, or the total of the regular files under a directory (vendor
/// `.d`/`.raw` folders). `None` if it cannot be read.
pub fn path_size(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.is_file() {
        return Some(meta.len());
    }
    if !meta.is_dir() {
        return None;
    }
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).ok()?.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                stack.push(entry.path());
            } else if let Ok(m) = entry.metadata() {
                total += m.len();
            }
        }
    }
    Some(total)
}

/// SHA-256 of a regular file as lowercase hex; `None` for directories or unreadable files.
pub fn sha256_file(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(
        h.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
    )
}

/// The current time as RFC 3339 UTC with milliseconds (`2026-12-17T09:30:00.123Z`).
pub fn now_rfc3339() -> String {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    rfc3339(d.as_secs() as i64, d.subsec_millis())
}

/// Formats seconds since the Unix epoch (UTC).
pub fn rfc3339(secs: i64, millis: u32) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's `civil_from_days`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_known_dates() {
        assert_eq!(rfc3339(0, 0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc3339(951_782_400, 5), "2000-02-29T00:00:00.005Z");
        assert_eq!(rfc3339(1_797_500_000, 999), "2026-12-17T09:33:20.999Z");
    }

    #[test]
    fn sha256_and_size() {
        let dir = std::env::temp_dir().join(format!("msc-report-sys-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let f = dir.join("a.txt");
        std::fs::write(&f, b"abc").unwrap();
        std::fs::write(dir.join("sub/b"), b"12345").unwrap();
        assert_eq!(
            sha256_file(&f).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(path_size(&f), Some(3));
        assert_eq!(path_size(&dir), Some(8));
        assert_eq!(sha256_file(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn peak_rss_is_plausible() {
        let scope = reset_peak_rss();
        if let Some(p) = peak_rss(scope) {
            assert!(p > 1024 * 1024, "peak RSS {p}");
        }
    }
}
