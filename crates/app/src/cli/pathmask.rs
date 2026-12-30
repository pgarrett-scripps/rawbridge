// Ported from ProteoWizard pwiz/utility/misc/Filesystem.cpp (expand_pathmask, non-WIN32 branch)
// at ed8dc8a (Apache-2.0). See NOTICE. The glob(3) matching rules are reimplemented from POSIX;
// on Windows the WIN32 branch (FindFirstFileExW) rules are followed instead.
//! `expand_pathmask`: POSIX `glob(pattern, 0)` keeping matches that are directories or regular
//! files.
//!
//! The reference build is the Windows one (FindFirstFileExW under Wine): it matches
//! case-insensitively, joins results with `\` and supports only `*` and `?`. This port follows
//! the pwiz POSIX code path instead: case-sensitive, `*`, `?`, `[...]` and `\` escapes, a
//! wildcard never matches a leading `.`, and results are sorted bytewise.

use std::path::Path;

fn has_magic(s: &str) -> bool {
    let mut escaped = false;
    for c in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '*' | '?' | '[' => return true,
            _ => {}
        }
    }
    false
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            } else {
                out.push('\\');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Matches a bracket expression starting after `[`; returns (matched, chars consumed incl. `]`)
/// or `None` if the bracket is not closed (then `[` is literal).
fn match_bracket(p: &[char], c: char) -> Option<(bool, usize)> {
    let mut i = 0;
    let negate = matches!(p.first(), Some('!') | Some('^'));
    if negate {
        i += 1;
    }
    let mut matched = false;
    let mut first = true;
    while i < p.len() {
        let mut lo = p[i];
        if lo == ']' && !first {
            return Some((matched != negate, i + 1));
        }
        first = false;
        if lo == '\\' && i + 1 < p.len() {
            i += 1;
            lo = p[i];
        }
        i += 1;
        if i + 1 < p.len() && p[i] == '-' && p[i + 1] != ']' {
            let mut hi = p[i + 1];
            i += 2;
            if hi == '\\' && i < p.len() {
                hi = p[i];
                i += 1;
            }
            if lo <= c && c <= hi {
                matched = true;
            }
        } else if lo == c {
            matched = true;
        }
    }
    None
}

/// fnmatch(3) for one path component, without FNM_PERIOD handling (done by the caller).
fn fnmatch(p: &[char], s: &[char]) -> bool {
    if p.is_empty() {
        return s.is_empty();
    }
    match p[0] {
        '*' => (0..=s.len()).any(|k| fnmatch(&p[1..], &s[k..])),
        '?' => !s.is_empty() && fnmatch(&p[1..], &s[1..]),
        '[' => {
            if s.is_empty() {
                return false;
            }
            match match_bracket(&p[1..], s[0]) {
                Some((true, n)) => fnmatch(&p[1 + n..], &s[1..]),
                Some((false, _)) => false,
                None => s[0] == '[' && fnmatch(&p[1..], &s[1..]),
            }
        }
        '\\' if p.len() > 1 => !s.is_empty() && s[0] == p[1] && fnmatch(&p[2..], &s[1..]),
        c => !s.is_empty() && s[0] == c && fnmatch(&p[1..], &s[1..]),
    }
}

fn component_matches(pattern: &str, name: &str) -> bool {
    if name.starts_with('.') && !pattern.starts_with('.') {
        return false;
    }
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = name.chars().collect();
    fnmatch(&p, &s)
}

/// Lists a directory's entry names, sorted. A name that is not UTF-8 is an error.
fn list_dir(base: &Path, dir: &str) -> Result<Vec<String>, String> {
    let path = base.join(if dir.is_empty() { "." } else { dir });
    let Ok(rd) = std::fs::read_dir(&path) else {
        return Ok(Vec::new());
    };
    let mut names = Vec::new();
    for e in rd.filter_map(|e| e.ok()) {
        match e.file_name().into_string() {
            Ok(n) => names.push(n),
            Err(n) => {
                let shown = if dir.is_empty() { "." } else { dir };
                return Err(format!(
                    "[msconvert] directory entry in \"{shown}\" is not valid UTF-8: {}",
                    n.to_string_lossy()
                ));
            }
        }
    }
    names.sort();
    Ok(names)
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else if prefix.ends_with('/') {
        format!("{prefix}{name}")
    } else {
        format!("{prefix}/{name}")
    }
}

/// glob(3) with flags 0, relative patterns resolved against `base`.
fn glob(pattern: &str, base: &Path) -> Result<Vec<String>, String> {
    if !has_magic(pattern) {
        let literal = unescape(pattern);
        return Ok(if std::fs::symlink_metadata(base.join(&literal)).is_ok() {
            vec![literal]
        } else {
            Vec::new()
        });
    }
    let absolute = pattern.starts_with('/');
    let components: Vec<&str> = pattern.split('/').filter(|c| !c.is_empty()).collect();
    let mut prefixes: Vec<String> = vec![if absolute { "/".into() } else { String::new() }];
    for (k, comp) in components.iter().enumerate() {
        let last = k + 1 == components.len();
        let mut next = Vec::new();
        for prefix in &prefixes {
            if has_magic(comp) {
                for name in list_dir(base, prefix)? {
                    if component_matches(comp, &name) {
                        let candidate = join(prefix, &name);
                        if last || base.join(&candidate).is_dir() {
                            next.push(candidate);
                        }
                    }
                }
            } else {
                let candidate = join(prefix, &unescape(comp));
                let exists = if last {
                    std::fs::symlink_metadata(base.join(&candidate)).is_ok()
                } else {
                    base.join(&candidate).is_dir()
                };
                if exists {
                    next.push(candidate);
                }
            }
        }
        prefixes = next;
    }
    if pattern.ends_with('/') {
        prefixes.retain(|p| base.join(p).is_dir());
        for p in &mut prefixes {
            p.push('/');
        }
    }
    prefixes.sort();
    Ok(prefixes)
}

/// pwiz's WIN32 branch (`FindFirstFileExW`): `\` and `/` both separate components and nothing
/// is an escape, so `C:\data\x.raw` is a plain path; only `*` and `?` in the last component
/// are wildcards, matched case-insensitively; results keep the directory part as written.
fn glob_win32(pattern: &str, base: &Path) -> Result<Vec<String>, String> {
    let split = pattern.rfind(['\\', '/']).map_or(0, |i| i + 1);
    let (dir, name) = pattern.split_at(split);
    if !name.contains(['*', '?']) {
        return Ok(if std::fs::symlink_metadata(base.join(pattern)).is_ok() {
            vec![pattern.to_string()]
        } else {
            Vec::new()
        });
    }
    let p: Vec<char> = name.to_lowercase().chars().collect();
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(base.join(if dir.is_empty() { "." } else { dir })) else {
        return Ok(out);
    };
    for e in rd.filter_map(|e| e.ok()) {
        let entry = e.file_name();
        let Some(entry) = entry.to_str() else {
            return Err(format!(
                "[msconvert] directory entry in \"{dir}\" is not valid UTF-8: {}",
                entry.to_string_lossy()
            ));
        };
        let s: Vec<char> = entry.to_lowercase().chars().collect();
        if wildcard_matches(&p, &s) {
            out.push(format!("{dir}{entry}"));
        }
    }
    out.sort_by_key(|a| a.to_lowercase());
    Ok(out)
}

/// `*` and `?` only; every other character, `[` and `\` included, is literal.
fn wildcard_matches(p: &[char], s: &[char]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some('*') => (0..=s.len()).any(|k| wildcard_matches(&p[1..], &s[k..])),
        Some('?') => !s.is_empty() && wildcard_matches(&p[1..], &s[1..]),
        Some(c) => s.first() == Some(c) && wildcard_matches(&p[1..], &s[1..]),
    }
}

/// `expand_pathmask(pathmask, matchingPaths)`: the matching paths, in glob order, that `stat`
/// as a directory or regular file. Relative masks are resolved against `base` (empty = the
/// current directory); results are returned as written in the mask. Errors are user errors
/// (a directory entry that is not UTF-8).
///
/// Not in pwiz: a file or directory of exactly that name comes before any pattern, so
/// `1[Pool1]n.raw` is that file and not `1Pn.raw`.
pub fn expand_pathmask(pathmask: &str, base: &Path) -> Result<Vec<String>, String> {
    let is_input =
        |p: &str| std::fs::metadata(base.join(p)).is_ok_and(|m| m.is_dir() || m.is_file());
    if !pathmask.is_empty() && is_input(pathmask) {
        return Ok(vec![pathmask.to_string()]);
    }
    let matches = if cfg!(windows) {
        glob_win32(pathmask, base)?
    } else {
        glob(pathmask, base)?
    };
    Ok(matches.into_iter().filter(|p| is_input(p)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnmatch_rules() {
        let m = |p: &str, s: &str| component_matches(p, s);
        assert!(m("*.txt", "a.txt"));
        assert!(!m("*.txt", ".hidden.txt"));
        assert!(m(".*", ".hidden"));
        assert!(m("a.tx?", "a.txt"));
        assert!(m("[ab].txt", "b.txt"));
        assert!(!m("[!ab].txt", "b.txt"));
        assert!(m("[a-c]x", "bx"));
        assert!(m("\\*", "*"));
        assert!(!m("\\*", "a"));
        assert!(m("[", "["));
    }

    #[test]
    fn win32_masks_have_no_escapes_and_ignore_case() {
        let dir = std::env::temp_dir().join(format!("msc-cli-win32-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["B.mzML", "a.mzml", "c.raw", "[x].raw"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let d = dir.to_str().unwrap();
        let cwd = Path::new("");
        let sep = std::path::MAIN_SEPARATOR;
        let ex = |m: String| glob_win32(&m, cwd).unwrap();
        // An absolute path without wildcards is itself, whatever its separators.
        assert_eq!(ex(format!("{d}{sep}c.raw")), vec![format!("{d}{sep}c.raw")]);
        assert_eq!(
            ex(format!("{d}{sep}[x].raw")),
            vec![format!("{d}{sep}[x].raw")]
        );
        assert!(ex(format!("{d}{sep}missing.raw")).is_empty());
        // `*` and `?` match case-insensitively; results keep the directory as written.
        assert_eq!(
            ex(format!("{d}/*.MZML")),
            vec![format!("{d}/a.mzml"), format!("{d}/B.mzML")]
        );
        assert_eq!(ex(format!("{d}/?.raw")), vec![format!("{d}/c.raw")]);
        assert_eq!(glob_win32("*.RAW", &dir).unwrap(), vec!["[x].raw", "c.raw"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn expands_in_a_directory() {
        let dir = std::env::temp_dir().join(format!("msc-cli-glob-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub.d")).unwrap();
        for f in ["b.txt", "a.txt", "list.txt", "c.raw"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        // Absolute masks: POSIX glob on Unix; on Windows the drive path with `\` separators is
        // read as a path (pwiz's WIN32 branch), not as escapes.
        let d = dir.to_str().unwrap();
        let cwd = Path::new("");
        let ex = |m: String| expand_pathmask(&m, cwd).unwrap();
        assert_eq!(
            ex(format!("{d}/*.txt")),
            vec![
                format!("{d}/a.txt"),
                format!("{d}/b.txt"),
                format!("{d}/list.txt")
            ]
        );
        assert_eq!(ex(format!("{d}/sub.?")), vec![format!("{d}/sub.d")]);
        assert_eq!(ex(format!("{d}/c.raw")), vec![format!("{d}/c.raw")]);
        assert!(ex(format!("{d}/*.nothing")).is_empty());
        assert!(ex(format!("{d}/missing.raw")).is_empty());
        // relative masks against an explicit base directory
        assert_eq!(
            expand_pathmask("*.raw", &dir).unwrap(),
            vec!["c.raw".to_string()]
        );
        assert_eq!(
            expand_pathmask("sub.d", &dir).unwrap(),
            vec!["sub.d".to_string()]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // macOS (APFS) rejects non-UTF-8 file names with EILSEQ, so such an entry cannot exist there.
    #[cfg(all(unix, not(target_vendor = "apple")))]
    #[test]
    fn non_utf8_entry_fails_closed() {
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!("msc-cli-glob8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(std::ffi::OsStr::from_bytes(b"bad\xff.raw")), "x").unwrap();
        let e = expand_pathmask("*.raw", &dir).unwrap_err();
        assert!(e.contains("is not valid UTF-8"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
