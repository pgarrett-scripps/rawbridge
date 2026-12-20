//! Structural check of a SQLite file before `turso_core` opens it.
//!
//! `turso_core` asserts (panics) on some corrupt inputs instead of returning an
//! error, for example a negative `sqlite_master` root page. A panic cannot be
//! caught in binaries built with `panic = "abort"`, so every structure the engine
//! trusts on the read path is checked here first, without unwinding: the header,
//! every b-tree reachable from `sqlite_master` (page types, cell pointer arrays,
//! cell extents, child and overflow page numbers, cycles) and every record header.
//! The walk reads each reachable page once.

use crate::{Error, Result, invalid};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const MAGIC: &[u8; 16] = b"SQLite format 3\0";
const MAX_DEPTH: usize = 64;
/// Record headers longer than this are rejected; SQLite's own column limit keeps
/// real headers far below it.
const MAX_RECORD_HEADER: usize = 64 * 1024;

fn corrupt(what: impl std::fmt::Display) -> Error {
    invalid(format!("corrupt SQLite metadata database: {what}"))
}

/// Check `path` and return its page count.
pub(crate) fn validate(path: &Path) -> Result<u32> {
    let file = File::open(path).map_err(Error::from)?;
    let len = file.metadata().map_err(Error::from)?.len();
    let mut guard = Guard::new(file, len)?;
    guard.check_all()?;
    Ok(guard.page_count)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Table,
    Index,
}

struct Guard {
    file: File,
    page_size: usize,
    usable: usize,
    page_count: u32,
    visited: Vec<bool>,
}

impl Guard {
    fn new(mut file: File, len: u64) -> Result<Self> {
        let mut header = [0u8; 100];
        if len < 100 {
            return Err(corrupt("file shorter than the 100-byte header"));
        }
        file.read_exact(&mut header).map_err(Error::from)?;
        if &header[..16] != MAGIC {
            return Err(corrupt("missing SQLite header magic"));
        }
        let page_size = match u16::from_be_bytes([header[16], header[17]]) {
            1 => 65_536usize,
            n if (512..=32_768).contains(&n) && n.is_power_of_two() => n as usize,
            n => return Err(corrupt(format!("invalid page size {n}"))),
        };
        if !matches!(header[18], 1 | 2) || !matches!(header[19], 1 | 2) {
            return Err(corrupt("invalid file format version"));
        }
        let usable = page_size - header[20] as usize;
        if usable < 480 {
            return Err(corrupt(format!("reserved space {} too large", header[20])));
        }
        if header[21..24] != [64, 32, 32] {
            return Err(corrupt("invalid payload fractions"));
        }
        let encoding = u32::from_be_bytes(header[56..60].try_into().unwrap_or_default());
        if !matches!(encoding, 0 | 1) {
            return Err(corrupt(format!("text encoding {encoding} is not UTF-8")));
        }
        let file_pages = len / page_size as u64;
        let declared = u32::from_be_bytes(header[28..32].try_into().unwrap_or_default());
        let declared_valid = declared != 0 && header[24..28] == header[92..96];
        let page_count = if declared_valid {
            if u64::from(declared) > file_pages {
                return Err(corrupt(format!(
                    "header page count {declared} exceeds the {file_pages} pages in the file"
                )));
            }
            declared
        } else {
            u32::try_from(file_pages).map_err(|_| corrupt("file has too many pages"))?
        };
        if page_count == 0 {
            return Err(corrupt("no pages"));
        }
        Ok(Self {
            file,
            page_size,
            usable,
            page_count,
            visited: vec![false; page_count as usize + 1],
        })
    }

    fn read_page(&mut self, page: u32) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; self.page_size];
        self.file
            .seek(SeekFrom::Start(u64::from(page - 1) * self.page_size as u64))
            .map_err(Error::from)?;
        self.file.read_exact(&mut buf).map_err(Error::from)?;
        Ok(buf)
    }

    fn page_in_range(&self, page: u64, what: &str) -> Result<u32> {
        if !(1..=u64::from(self.page_count)).contains(&page) {
            return Err(corrupt(format!(
                "{what} page {page} outside 1..={}",
                self.page_count
            )));
        }
        Ok(page as u32)
    }

    fn visit(&mut self, page: u32) -> Result<()> {
        let seen = &mut self.visited[page as usize];
        if *seen {
            return Err(corrupt(format!("page {page} is referenced twice")));
        }
        *seen = true;
        Ok(())
    }

    fn check_all(&mut self) -> Result<()> {
        let mut schema = Vec::new();
        self.walk(1, Kind::Table, &mut |payload| {
            schema.push(payload);
        })?;
        let mut roots = Vec::new();
        for payload in &schema {
            let values = decode_record(payload)?;
            let [kind, name, table, root, sql] = values.as_slice() else {
                return Err(corrupt(format!(
                    "sqlite_master row has {} columns, not 5",
                    values.len()
                )));
            };
            let kind = text(kind, "type")?;
            let name = text(name, "name")?;
            text(table, "tbl_name")?;
            let sql = match sql {
                Field::Null => "",
                other => text(other, "sql")?,
            };
            if name.is_empty() || name.len() > 4096 {
                return Err(corrupt("schema object name is empty or too long"));
            }
            let Field::Int(root) = *root else {
                return Err(corrupt(format!(
                    "schema entry {name} has a non-integer root page"
                )));
            };
            let upper = sql.to_ascii_uppercase();
            let expected = match kind {
                "view" | "trigger" => {
                    if root != 0 {
                        return Err(corrupt(format!(
                            "{kind} {name} has root page {root}, expected 0"
                        )));
                    }
                    continue;
                }
                "table" if root == 0 && upper.starts_with("CREATE VIRTUAL") => continue,
                "table" if upper.contains("WITHOUT ROWID") => Kind::Index,
                "table" => Kind::Table,
                "index" => Kind::Index,
                other => {
                    return Err(corrupt(format!(
                        "schema entry {name} has unknown type {other:?}"
                    )));
                }
            };
            if !(2..=i64::from(self.page_count)).contains(&root) {
                return Err(corrupt(format!(
                    "schema entry {name} has root page {root} outside 2..={}",
                    self.page_count
                )));
            }
            roots.push((root as u32, expected));
        }
        for (root, kind) in roots {
            self.walk(root, kind, &mut |_| {})?;
        }
        Ok(())
    }

    /// Walk one b-tree, checking every page and record. `on_record` receives each
    /// record payload (only sqlite_master uses it).
    fn walk(&mut self, root: u32, kind: Kind, on_record: &mut dyn FnMut(Vec<u8>)) -> Result<()> {
        let mut stack = vec![(root, 0usize)];
        while let Some((page, depth)) = stack.pop() {
            if depth > MAX_DEPTH {
                return Err(corrupt("b-tree too deep"));
            }
            self.visit(page)?;
            let data = self.read_page(page)?;
            let hdr = if page == 1 { 100 } else { 0 };
            let (interior, page_kind) = match data[hdr] {
                2 => (true, Kind::Index),
                5 => (true, Kind::Table),
                10 => (false, Kind::Index),
                13 => (false, Kind::Table),
                t => return Err(corrupt(format!("page {page} has invalid type {t}"))),
            };
            if page_kind != kind {
                return Err(corrupt(format!(
                    "page {page} is a {page_kind:?} page in a {kind:?} b-tree"
                )));
            }
            let header_len = if interior { 12 } else { 8 };
            let cells = u16::from_be_bytes([data[hdr + 3], data[hdr + 4]]) as usize;
            let pointers_end = hdr + header_len + 2 * cells;
            if pointers_end > self.usable {
                return Err(corrupt(format!(
                    "page {page} cell count {cells} overflows the page"
                )));
            }
            let content = match u16::from_be_bytes([data[hdr + 5], data[hdr + 6]]) {
                0 => 65_536,
                n => n as usize,
            };
            if cells > 0 && (content < pointers_end || content > self.usable) {
                return Err(corrupt(format!(
                    "page {page} cell content offset {content} out of range"
                )));
            }
            if interior {
                let right =
                    u32::from_be_bytes(data[hdr + 8..hdr + 12].try_into().unwrap_or_default());
                let right = self.page_in_range(u64::from(right), "right child")?;
                stack.push((right, depth + 1));
            }
            for i in 0..cells {
                let at = hdr + header_len + 2 * i;
                let cell = u16::from_be_bytes([data[at], data[at + 1]]) as usize;
                if !(pointers_end..self.usable).contains(&cell) {
                    return Err(corrupt(format!(
                        "page {page} cell {i} pointer {cell} out of range"
                    )));
                }
                let bytes = &data[cell..self.usable];
                let mut pos = 0;
                if interior {
                    let child = u32::from_be_bytes(
                        bytes
                            .get(..4)
                            .and_then(|b| b.try_into().ok())
                            .ok_or_else(|| corrupt(format!("page {page} cell {i} truncated")))?,
                    );
                    let child = self.page_in_range(u64::from(child), "child")?;
                    stack.push((child, depth + 1));
                    pos = 4;
                    if kind == Kind::Table {
                        varint(bytes, &mut pos)
                            .ok_or_else(|| corrupt(format!("page {page} cell {i} truncated")))?;
                        continue;
                    }
                }
                let payload = varint(bytes, &mut pos)
                    .ok_or_else(|| corrupt(format!("page {page} cell {i} truncated")))?;
                if kind == Kind::Table {
                    varint(bytes, &mut pos)
                        .ok_or_else(|| corrupt(format!("page {page} cell {i} truncated")))?;
                }
                let local = self.local_payload(payload, kind);
                let overflow = (local as u64) < payload;
                let end = pos + local + if overflow { 4 } else { 0 };
                if end > bytes.len() {
                    return Err(corrupt(format!(
                        "page {page} cell {i} extends past the page"
                    )));
                }
                let mut record = bytes[pos..pos + local].to_vec();
                if overflow {
                    let first =
                        u32::from_be_bytes(bytes[pos + local..end].try_into().unwrap_or_default());
                    let wanted = if root == 1 {
                        usize::MAX
                    } else {
                        MAX_RECORD_HEADER + 9
                    };
                    self.overflow(first, payload - local as u64, wanted, &mut record)?;
                }
                check_record(&record, payload)
                    .map_err(|e| corrupt(format!("page {page} cell {i}: {e}")))?;
                if root == 1 {
                    on_record(record);
                }
            }
        }
        Ok(())
    }

    /// SQLite's local payload size for a cell with `payload` bytes.
    fn local_payload(&self, payload: u64, kind: Kind) -> usize {
        let u = self.usable as u64;
        let max = match kind {
            Kind::Table => u - 35,
            Kind::Index => (u - 12) * 64 / 255 - 23,
        };
        if payload <= max {
            return payload as usize;
        }
        let min = (u - 12) * 32 / 255 - 23;
        let k = min + (payload - min) % (u - 4);
        (if k <= max { k } else { min }) as usize
    }

    /// Follow an overflow chain holding `remaining` bytes, appending up to
    /// `wanted` total bytes to `record`.
    fn overflow(
        &mut self,
        first: u32,
        mut remaining: u64,
        wanted: usize,
        record: &mut Vec<u8>,
    ) -> Result<()> {
        let per_page = (self.usable - 4) as u64;
        if remaining.div_ceil(per_page) > u64::from(self.page_count) {
            return Err(corrupt(format!(
                "payload of {remaining} bytes exceeds the file"
            )));
        }
        let mut next = u64::from(first);
        while remaining > 0 {
            let page = self.page_in_range(next, "overflow")?;
            self.visit(page)?;
            let data = self.read_page(page)?;
            next = u64::from(u32::from_be_bytes(data[..4].try_into().unwrap_or_default()));
            let take = remaining.min(per_page) as usize;
            if record.len() < wanted {
                let room = (wanted - record.len()).min(take);
                record.extend_from_slice(&data[4..4 + room]);
            }
            remaining -= take as u64;
        }
        Ok(())
    }
}

fn varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for i in 0..9 {
        let byte = *buf.get(*pos + i)?;
        if i == 8 {
            *pos += 9;
            return Some((value << 8) | u64::from(byte));
        }
        value = (value << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            *pos += i + 1;
            return Some(value);
        }
    }
    None
}

/// Content size of a serial type, or `None` for the reserved types 10 and 11.
fn serial_size(serial: u64) -> Option<u64> {
    Some(match serial {
        0 | 8 | 9 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 6,
        6 | 7 => 8,
        10 | 11 => return None,
        n => (n - 12) / 2,
    })
}

/// Check a record header against its payload size. `record` holds at least the header.
fn check_record(record: &[u8], payload: u64) -> std::result::Result<(), String> {
    let mut pos = 0;
    let header = varint(record, &mut pos).ok_or("truncated record header")?;
    if header < pos as u64 || header > payload || header > MAX_RECORD_HEADER as u64 {
        return Err(format!("record header size {header} invalid"));
    }
    let header = header as usize;
    if header > record.len() {
        return Err("record header extends past the payload".into());
    }
    let mut body = 0u64;
    while pos < header {
        let serial = varint(&record[..header], &mut pos).ok_or("truncated serial type")?;
        let size = serial_size(serial).ok_or_else(|| format!("reserved serial type {serial}"))?;
        body = body.saturating_add(size);
    }
    if body.saturating_add(header as u64) > payload {
        return Err(format!(
            "record content ({body} bytes) exceeds its payload ({payload} bytes)"
        ));
    }
    Ok(())
}

enum Field<'a> {
    Null,
    Int(i64),
    Text(&'a [u8]),
    Other,
}

fn decode_record(record: &[u8]) -> Result<Vec<Field<'_>>> {
    let mut pos = 0;
    let header = varint(record, &mut pos).ok_or_else(|| corrupt("schema record"))? as usize;
    let mut body = header;
    let mut fields = Vec::new();
    while pos < header {
        let serial = varint(&record[..header], &mut pos).ok_or_else(|| corrupt("schema record"))?;
        let size = serial_size(serial).ok_or_else(|| corrupt("schema record"))? as usize;
        let bytes = record
            .get(body..body + size)
            .ok_or_else(|| corrupt("schema record truncated"))?;
        body += size;
        fields.push(match serial {
            0 => Field::Null,
            1..=6 => {
                let mut v = if bytes[0] & 0x80 != 0 { -1i64 } else { 0 };
                for &b in bytes {
                    v = (v << 8) | i64::from(b);
                }
                Field::Int(v)
            }
            8 => Field::Int(0),
            9 => Field::Int(1),
            n if n >= 13 && n % 2 == 1 => Field::Text(bytes),
            _ => Field::Other,
        });
    }
    Ok(fields)
}

fn text<'a>(field: &Field<'a>, column: &str) -> Result<&'a str> {
    match field {
        Field::Text(bytes) => std::str::from_utf8(bytes)
            .map_err(|_| corrupt(format!("sqlite_master {column} is not UTF-8"))),
        _ => Err(corrupt(format!("sqlite_master {column} is not text"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
    }

    #[test]
    fn every_fixture_database_passes() {
        for dir in [
            "duplicate-calibration.d",
            "lzf.d",
            "metadata.d",
            "synthetic.d",
            "tables.d",
        ] {
            validate(&fixtures().join(dir).join("analysis.tdf")).unwrap();
        }
        validate(&fixtures().join("tsf.d/analysis.tsf")).unwrap();
    }

    /// `RAWBRIDGE_TDF_GUARD_FILES=a.tdf:b.tdf` checks real acquisitions and prints the time.
    #[test]
    fn real_files_from_env_pass() {
        let Some(files) = std::env::var_os("RAWBRIDGE_TDF_GUARD_FILES") else {
            return;
        };
        for file in std::env::split_paths(&files) {
            let started = std::time::Instant::now();
            let pages = validate(&file).unwrap();
            eprintln!(
                "{}: {pages} pages in {:.1?}",
                file.display(),
                started.elapsed()
            );
        }
    }

    #[test]
    fn negative_root_page_is_named() {
        let mut bytes = std::fs::read(fixtures().join("tables.d/analysis.tdf")).unwrap();
        let record = b"tableFramesFrames\x04CREATE";
        let at = bytes
            .windows(record.len())
            .position(|w| w == record)
            .unwrap()
            + b"tableFramesFrames".len();
        bytes[at] = 0xE0;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("analysis.tdf");
        std::fs::write(&path, bytes).unwrap();
        let error = validate(&path).unwrap_err().to_string();
        assert!(error.contains("Frames has root page -32"), "{error}");
    }

    #[test]
    fn bad_headers_and_pages_are_rejected() {
        let good = std::fs::read(fixtures().join("tables.d/analysis.tdf")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("analysis.tdf");
        let cases: [(usize, u8); 5] = [
            (16, 0x03),  // page size 0x03xx
            (21, 0x10),  // payload fraction
            (59, 2),     // UTF-16le
            (100, 7),    // page 1 type
            (103, 0xFF), // page 1 cell count high byte
        ];
        for (at, value) in cases {
            let mut bytes = good.clone();
            bytes[at] = value;
            std::fs::write(&path, &bytes).unwrap();
            assert!(validate(&path).is_err(), "offset {at}");
        }
        std::fs::write(&path, &good[..good.len() - 4096]).unwrap();
        assert!(validate(&path).is_err(), "truncated");
    }
}
