//! Read-only reader for SQLite database files, written from the published file
//! format (<https://www.sqlite.org/fileformat2.html>). No SQL engine: it walks
//! table b-trees (rowid order) and `WITHOUT ROWID` index b-trees (key order),
//! follows overflow chains and decodes records. `sql_ddl.rs` reads column lists
//! from the `CREATE TABLE` text in `sqlite_master`.
//!
//! Every structure comes from an untrusted file, so nothing here panics on
//! malformed input or allocates more than the file could hold: page numbers are
//! range-checked, each scan reads a page at most once (which also stops cycles),
//! b-trees deeper than [`MAX_DEPTH`] are rejected, and a payload must fit in the
//! file's pages before its buffer is allocated.
//!
//! [`validate`] walks every b-tree once at open, so a damaged file is refused
//! before any query, with the same errors the reader would give later.

use crate::tdf::{Error, Result, invalid};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::{Duration, Instant},
};

const MAGIC: &[u8; 16] = b"SQLite format 3\0";
/// B-trees deeper than this are rejected. A 64-level b-tree with the smallest
/// page size and two children per page already exceeds any real file.
pub(crate) const MAX_DEPTH: usize = 64;
/// Record headers longer than this are rejected; SQLite's own column limit keeps
/// real headers far below it.
pub(crate) const MAX_RECORD_HEADER: usize = 64 * 1024;

pub(crate) fn corrupt(what: impl std::fmt::Display) -> Error {
    invalid(format!("corrupt SQLite metadata database: {what}"))
}

/// Which kind of b-tree a root page starts: a rowid table, or an index (which
/// is also how `WITHOUT ROWID` tables are stored).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Table,
    Index,
}

/// Page-level access to one database file.
pub(crate) struct Pager {
    file: File,
    page_size: usize,
    usable: usize,
    page_count: u32,
}

impl Pager {
    /// Open `path` and check its 100-byte header.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).map_err(Error::from)?;
        let len = file.metadata().map_err(Error::from)?.len();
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
        let encoding = be_u32(&header[56..60]);
        if !matches!(encoding, 0 | 1) {
            return Err(corrupt(format!("text encoding {encoding} is not UTF-8")));
        }
        let file_pages = len / page_size as u64;
        let declared = be_u32(&header[28..32]);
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
        })
    }

    pub(crate) fn page_count(&self) -> u32 {
        self.page_count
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

    fn read_page(&mut self, page: u32) -> Result<Vec<u8>> {
        let page = self.page_in_range(u64::from(page), "b-tree")?;
        let mut buf = vec![0u8; self.page_size];
        self.file
            .seek(SeekFrom::Start(u64::from(page - 1) * self.page_size as u64))
            .map_err(Error::from)?;
        self.file.read_exact(&mut buf).map_err(Error::from)?;
        Ok(buf)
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

    /// Read and check one b-tree page header.
    fn node(
        &mut self,
        page: u32,
        kind: Kind,
        seen: &mut Seen,
        budget: &mut Budget,
    ) -> Result<Node> {
        seen.visit(page)?;
        budget.charge()?;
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
        let right = if interior {
            Some(self.page_in_range(u64::from(be_u32(&data[hdr + 8..hdr + 12])), "right child")?)
        } else {
            None
        };
        Ok(Node {
            page,
            data,
            pointers: hdr + header_len,
            pointers_end,
            cells,
            right,
            next: 0,
            pending: None,
        })
    }

    /// The bytes of cell `i` from its start to the end of the usable area.
    fn cell<'a>(&self, node: &'a Node, i: usize) -> Result<&'a [u8]> {
        let at = node.pointers + 2 * i;
        let cell = u16::from_be_bytes([node.data[at], node.data[at + 1]]) as usize;
        if !(node.pointers_end..self.usable).contains(&cell) {
            return Err(corrupt(format!(
                "page {} cell {i} pointer {cell} out of range",
                node.page
            )));
        }
        Ok(&node.data[cell..self.usable])
    }

    fn child(&self, node: &Node, i: usize) -> Result<u32> {
        if i == node.cells {
            return node
                .right
                .ok_or_else(|| corrupt(format!("page {} has no right child", node.page)));
        }
        let bytes = self.cell(node, i)?;
        let child = bytes
            .get(..4)
            .map(be_u32)
            .ok_or_else(|| corrupt(format!("page {} cell {i} truncated", node.page)))?;
        self.page_in_range(u64::from(child), "child")
    }

    /// The rowid (table leaves) and full payload of cell `i`, following its
    /// overflow chain.
    fn payload(
        &mut self,
        node: &Node,
        i: usize,
        kind: Kind,
        seen: &mut Seen,
        budget: &mut Budget,
    ) -> Result<(i64, Vec<u8>)> {
        let page = node.page;
        let truncated = || corrupt(format!("page {page} cell {i} truncated"));
        let bytes = self.cell(node, i)?;
        let mut pos = if node.right.is_some() { 4 } else { 0 };
        let payload = varint(bytes, &mut pos).ok_or_else(truncated)?;
        let rowid = if kind == Kind::Table {
            varint(bytes, &mut pos).ok_or_else(truncated)? as i64
        } else {
            0
        };
        budget.check_payload(payload)?;
        let local = self.local_payload(payload, kind);
        let overflow = (local as u64) < payload;
        let per_page = (self.usable - 4) as u64;
        let mut remaining = payload - local as u64;
        if remaining.div_ceil(per_page) > u64::from(self.page_count) {
            return Err(corrupt(format!(
                "payload of {payload} bytes exceeds the file"
            )));
        }
        let end = pos + local + if overflow { 4 } else { 0 };
        if end > bytes.len() {
            return Err(corrupt(format!(
                "page {page} cell {i} extends past the page"
            )));
        }
        // Bounded by the file size (checked above) and by the budget.
        let mut record = Vec::with_capacity(payload as usize);
        record.extend_from_slice(&bytes[pos..pos + local]);
        let mut next = if overflow {
            u64::from(be_u32(&bytes[pos + local..end]))
        } else {
            0
        };
        while remaining > 0 {
            let page = self.page_in_range(next, "overflow")?;
            seen.visit(page)?;
            budget.charge()?;
            let data = self.read_page(page)?;
            next = u64::from(be_u32(&data[..4]));
            let take = remaining.min(per_page) as usize;
            record.extend_from_slice(&data[4..4 + take]);
            remaining -= take as u64;
        }
        Ok((rowid, record))
    }

    /// Visit every row of the b-tree at `root` in key order: rowid order for a
    /// table, key order for an index (`WITHOUT ROWID` tables). Index interior
    /// cells hold rows too and are visited between their children.
    pub(crate) fn scan(
        &mut self,
        root: u32,
        kind: Kind,
        budget: &mut Budget,
        on_row: &mut dyn FnMut(i64, Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        let mut seen = Seen::new(self.page_count);
        let root = self.page_in_range(u64::from(root), "root")?;
        let mut stack = vec![self.node(root, kind, &mut seen, budget)?];
        while let Some(node) = stack.last_mut() {
            if node.right.is_none() {
                let node = stack.pop().unwrap_or_else(|| unreachable!());
                for i in 0..node.cells {
                    let (rowid, record) = self.payload(&node, i, kind, &mut seen, budget)?;
                    on_row(rowid, record)?;
                }
                continue;
            }
            // Interior page: child 0, [cell 0], child 1, [cell 1], ..., right child.
            if let Some(i) = node.pending.take()
                && kind == Kind::Index
                && i < node.cells
            {
                let node = stack.last().unwrap_or_else(|| unreachable!());
                let (rowid, record) = self.payload(node, i, kind, &mut seen, budget)?;
                on_row(rowid, record)?;
                continue;
            }
            let node = stack.last_mut().unwrap_or_else(|| unreachable!());
            if node.next > node.cells {
                stack.pop();
                continue;
            }
            let i = node.next;
            node.next += 1;
            node.pending = Some(i);
            let node = stack.last().unwrap_or_else(|| unreachable!());
            let child = self.child(node, i)?;
            if stack.len() >= MAX_DEPTH {
                return Err(corrupt("b-tree too deep"));
            }
            let child = self.node(child, kind, &mut seen, budget)?;
            stack.push(child);
        }
        Ok(())
    }

    /// The record of one row of the rowid table at `root`, or `None` when no
    /// row has this rowid.
    pub(crate) fn find(
        &mut self,
        root: u32,
        rowid: i64,
        budget: &mut Budget,
    ) -> Result<Option<Vec<u8>>> {
        // The depth bound stops a cycle of interior pages, and the payload
        // length one of overflow pages.
        let mut seen = Seen::untracked();
        let mut page = self.page_in_range(u64::from(root), "root")?;
        for _ in 0..MAX_DEPTH {
            let node = self.node(page, Kind::Table, &mut seen, budget)?;
            // First cell whose key is not below `rowid`.
            let (mut low, mut high) = (0, node.cells);
            while low < high {
                let middle = low + (high - low) / 2;
                if self.key(&node, middle)? < rowid {
                    low = middle + 1;
                } else {
                    high = middle;
                }
            }
            if node.right.is_some() {
                page = self.child(&node, low)?;
                continue;
            }
            if low == node.cells || self.key(&node, low)? != rowid {
                return Ok(None);
            }
            let (_, record) = self.payload(&node, low, Kind::Table, &mut seen, budget)?;
            return Ok(Some(record));
        }
        Err(corrupt("b-tree too deep"))
    }

    /// The rowid key of cell `i` of a table page.
    fn key(&self, node: &Node, i: usize) -> Result<i64> {
        let bytes = self.cell(node, i)?;
        let truncated = || corrupt(format!("page {} cell {i} truncated", node.page));
        let mut pos = if node.right.is_some() {
            4
        } else {
            let mut pos = 0;
            varint(bytes, &mut pos).ok_or_else(truncated)?;
            pos
        };
        Ok(varint(bytes, &mut pos).ok_or_else(truncated)? as i64)
    }
}

struct Node {
    page: u32,
    data: Vec<u8>,
    /// Offset of the cell pointer array.
    pointers: usize,
    pointers_end: usize,
    cells: usize,
    /// Right-most child; `Some` exactly for interior pages.
    right: Option<u32>,
    /// Next child to descend into (`cells` means the right child).
    next: usize,
    /// Child just descended into, whose cell (index b-trees) comes next.
    pending: Option<usize>,
}

/// Pages already read by one scan. A page reached twice means a cycle or a
/// shared subtree, both corrupt.
struct Seen(Option<Vec<u64>>);
impl Seen {
    fn new(page_count: u32) -> Self {
        Self(Some(vec![0; page_count as usize / 64 + 1]))
    }
    /// No tracking, for a single lookup: its bitmap would cost more than the read.
    fn untracked() -> Self {
        Self(None)
    }
    fn visit(&mut self, page: u32) -> Result<()> {
        let Some(bits) = &mut self.0 else {
            return Ok(());
        };
        let (word, bit) = (page as usize / 64, page % 64);
        let slot = bits
            .get_mut(word)
            .ok_or_else(|| corrupt(format!("page {page} out of range")))?;
        if *slot & (1 << bit) != 0 {
            return Err(corrupt(format!("page {page} is referenced twice")));
        }
        *slot |= 1 << bit;
        Ok(())
    }
}

/// Work bounds for one scan: pages read, wall time, and the largest record
/// payload that may be assembled.
pub(crate) struct Budget {
    max_pages: u64,
    pages: u64,
    started: Instant,
    timeout: Duration,
    max_payload: u64,
}
impl Budget {
    pub(crate) fn new(max_pages: u64, timeout: Duration, max_payload: u64) -> Self {
        Self {
            max_pages,
            pages: 0,
            started: Instant::now(),
            timeout,
            max_payload,
        }
    }
    /// No bound except the file itself, for the structural check at open.
    fn unbounded() -> Self {
        Self::new(u64::MAX, Duration::MAX, u64::MAX)
    }
    fn charge(&mut self) -> Result<()> {
        self.pages += 1;
        if self.pages > self.max_pages {
            return Err(Error::ResourceLimit {
                resource: "pages_read",
                maximum: self.max_pages,
                observed: self.pages,
                source: None,
            });
        }
        let elapsed = self.started.elapsed();
        if elapsed >= self.timeout {
            return Err(Error::ResourceLimit {
                resource: "query_timeout_ms",
                maximum: self.timeout.as_millis().min(u128::from(u64::MAX)) as u64,
                observed: elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
                source: None,
            });
        }
        Ok(())
    }
    /// A record's raw size bounds what it materializes (values are never
    /// smaller decoded than stored, beyond the header), so a payload larger
    /// than the materialization ceiling plus a header is refused unread.
    fn check_payload(&self, payload: u64) -> Result<()> {
        if payload > self.max_payload.saturating_add(MAX_RECORD_HEADER as u64) {
            return Err(Error::ResourceLimit {
                resource: "metadata_materialized_bytes",
                maximum: self.max_payload,
                observed: payload,
                source: None,
            });
        }
        Ok(())
    }
}

fn be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().unwrap_or_default())
}

pub(crate) fn varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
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

/// One stored value, borrowing text and blob bytes from the record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Field<'a> {
    Null,
    Int(i64),
    Real(f64),
    Text(&'a [u8]),
    Blob(&'a [u8]),
}

/// Decode every value of a record. The field count is bounded by the header
/// length, itself at most [`MAX_RECORD_HEADER`].
pub(crate) fn decode_record(record: &[u8]) -> Result<Vec<Field<'_>>> {
    let mut pos = 0;
    let header = varint(record, &mut pos).ok_or_else(|| corrupt("truncated record header"))?;
    if header < pos as u64 || header > record.len() as u64 || header > MAX_RECORD_HEADER as u64 {
        return Err(corrupt(format!("record header size {header} invalid")));
    }
    let header = header as usize;
    let mut body = header;
    let mut fields = Vec::new();
    while pos < header {
        let serial =
            varint(&record[..header], &mut pos).ok_or_else(|| corrupt("truncated serial type"))?;
        let size =
            serial_size(serial).ok_or_else(|| corrupt(format!("reserved serial type {serial}")))?;
        let bytes = usize::try_from(size)
            .ok()
            .and_then(|size| record.get(body..body.checked_add(size)?))
            .ok_or_else(|| corrupt("record content exceeds its payload"))?;
        body += bytes.len();
        fields.push(match serial {
            0 => Field::Null,
            1..=6 => {
                let mut v = if bytes[0] & 0x80 != 0 { -1i64 } else { 0 };
                for &b in bytes {
                    v = (v << 8) | i64::from(b);
                }
                Field::Int(v)
            }
            7 => Field::Real(f64::from_be_bytes(bytes.try_into().unwrap_or_default())),
            8 => Field::Int(0),
            9 => Field::Int(1),
            n if n % 2 == 0 => Field::Blob(bytes),
            _ => Field::Text(bytes),
        });
    }
    Ok(fields)
}

/// One `sqlite_master` row.
#[derive(Clone, Debug)]
pub(crate) struct SchemaEntry {
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) root: i64,
    pub(crate) sql: Option<String>,
}

pub(crate) fn schema_entry(record: &[u8]) -> Result<SchemaEntry> {
    let fields = decode_record(record)?;
    let [kind, name, table, root, sql] = fields.as_slice() else {
        return Err(corrupt(format!(
            "sqlite_master row has {} columns, not 5",
            fields.len()
        )));
    };
    let kind = text(kind, "type")?;
    let name = text(name, "name")?;
    text(table, "tbl_name")?;
    let sql = match sql {
        Field::Null => None,
        other => Some(text(other, "sql")?),
    };
    if name.is_empty() || name.len() > 4096 {
        return Err(corrupt("schema object name is empty or too long"));
    }
    let Field::Int(root) = *root else {
        return Err(corrupt(format!(
            "schema entry {name} has a non-integer root page"
        )));
    };
    Ok(SchemaEntry {
        kind: kind.to_owned(),
        name: name.to_owned(),
        root,
        sql: sql.map(str::to_owned),
    })
}

fn text<'a>(field: &Field<'a>, column: &str) -> Result<&'a str> {
    match field {
        Field::Text(bytes) => std::str::from_utf8(bytes)
            .map_err(|_| corrupt(format!("sqlite_master {column} is not UTF-8"))),
        _ => Err(corrupt(format!("sqlite_master {column} is not text"))),
    }
}

/// Which b-tree a schema entry's root page starts, or `None` for objects
/// without one (views, triggers, virtual tables).
pub(crate) fn tree_kind(entry: &SchemaEntry, page_count: u32) -> Result<Option<(u32, Kind)>> {
    let SchemaEntry {
        kind, name, root, ..
    } = entry;
    let sql = entry.sql.as_deref().unwrap_or("");
    let upper = sql.to_ascii_uppercase();
    let expected = match kind.as_str() {
        "view" | "trigger" => {
            if *root != 0 {
                return Err(corrupt(format!(
                    "{kind} {name} has root page {root}, expected 0"
                )));
            }
            return Ok(None);
        }
        "table" if *root == 0 && upper.starts_with("CREATE VIRTUAL") => return Ok(None),
        "table" if crate::tdf::sql_ddl::without_rowid(sql) => Kind::Index,
        "table" => Kind::Table,
        "index" => Kind::Index,
        other => {
            return Err(corrupt(format!(
                "schema entry {name} has unknown type {other:?}"
            )));
        }
    };
    if !(2..=i64::from(page_count)).contains(root) {
        return Err(corrupt(format!(
            "schema entry {name} has root page {root} outside 2..={page_count}"
        )));
    }
    Ok(Some((*root as u32, expected)))
}

/// Check `path` and return its page count: the header, every b-tree reachable
/// from `sqlite_master` (page types, cell pointer arrays, cell extents, child
/// and overflow page numbers, cycles) and every record. Each scan reads a
/// page at most once.
pub(crate) fn validate(path: &Path) -> Result<u32> {
    let mut pager = Pager::open(path)?;
    let mut budget = Budget::unbounded();
    let mut schema = Vec::new();
    pager.scan(1, Kind::Table, &mut budget, &mut |_, record| {
        schema.push(schema_entry(&record)?);
        Ok(())
    })?;
    let mut roots = Vec::new();
    for entry in &schema {
        if let Some(root) = tree_kind(entry, pager.page_count)? {
            roots.push(root);
        }
    }
    for (root, kind) in roots {
        pager.scan(root, kind, &mut budget, &mut |_, record| {
            decode_record(&record).map(drop)
        })?;
    }
    Ok(pager.page_count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tdf")
    }

    #[test]
    fn every_fixture_database_passes() {
        for dir in [
            "duplicate-calibration.d",
            "limits.d",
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

    fn write(bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("analysis.tdf");
        std::fs::write(&path, bytes).unwrap();
        (dir, path)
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
        let (_dir, path) = write(&bytes);
        let error = validate(&path).unwrap_err().to_string();
        assert!(error.contains("Frames has root page -32"), "{error}");
    }

    #[test]
    fn bad_headers_and_pages_are_rejected() {
        let good = std::fs::read(fixtures().join("tables.d/analysis.tdf")).unwrap();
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
            let (_dir, path) = write(&bytes);
            assert!(validate(&path).is_err(), "offset {at}");
        }
        let (_dir, path) = write(&good[..good.len() - 4096]);
        assert!(validate(&path).is_err(), "truncated");
    }

    // Hand-built databases: 512-byte pages, so a 600-byte payload overflows.
    const PAGE: usize = 512;

    fn header(pages: u32) -> Vec<u8> {
        let mut page = vec![0u8; PAGE];
        page[..16].copy_from_slice(MAGIC);
        page[16..18].copy_from_slice(&512u16.to_be_bytes());
        page[18] = 1;
        page[19] = 1;
        page[21..24].copy_from_slice(&[64, 32, 32]);
        page[24..28].copy_from_slice(&1u32.to_be_bytes());
        page[28..32].copy_from_slice(&pages.to_be_bytes());
        page[56..60].copy_from_slice(&1u32.to_be_bytes());
        page[92..96].copy_from_slice(&1u32.to_be_bytes());
        page
    }

    fn put_varint(out: &mut Vec<u8>, v: u64) {
        assert!(v < 1 << 14);
        if v < 0x80 {
            out.push(v as u8);
        } else {
            out.push(0x80 | (v >> 7) as u8);
            out.push((v & 0x7f) as u8);
        }
    }

    fn record(values: &[(u64, &[u8])]) -> Vec<u8> {
        let mut types = Vec::new();
        for (serial, _) in values {
            put_varint(&mut types, *serial);
        }
        let mut out = vec![(types.len() + 1) as u8];
        out.extend(types);
        for (_, bytes) in values {
            out.extend_from_slice(bytes);
        }
        out
    }

    /// Write leaf table page `page` (data `buf`, header at `hdr`) holding `cells`.
    fn leaf(buf: &mut [u8], hdr: usize, cells: &[Vec<u8>]) {
        buf[hdr] = 13;
        buf[hdr + 3..hdr + 5].copy_from_slice(&(cells.len() as u16).to_be_bytes());
        let mut end = PAGE;
        for (i, cell) in cells.iter().enumerate() {
            end -= cell.len();
            buf[end..end + cell.len()].copy_from_slice(cell);
            let at = hdr + 8 + 2 * i;
            buf[at..at + 2].copy_from_slice(&(end as u16).to_be_bytes());
        }
        buf[hdr + 5..hdr + 7].copy_from_slice(&(end as u16).to_be_bytes());
    }

    /// A three-page database: sqlite_master on page 1 naming table `t` at
    /// page 2, whose one row has a 600-byte blob overflowing to page 3.
    fn overflow_db() -> Vec<u8> {
        let sql = b"CREATE TABLE t(b)";
        let schema = record(&[
            (23, b"table"),
            (15, b"t"),
            (15, b"t"),
            (1, &[2]),
            (13 + 2 * sql.len() as u64, sql),
        ]);
        let mut cell = Vec::new();
        put_varint(&mut cell, schema.len() as u64);
        put_varint(&mut cell, 1);
        cell.extend(&schema);
        let mut db = header(3);
        leaf(&mut db, 100, &[cell]);

        let blob = vec![0xAB; 600];
        let payload = record(&[(12 + 2 * 600, &blob)]);
        let pager_local = {
            // usable 512: max local 477, min local 39 (see local_payload).
            let (min, max, u) = (39u64, 477u64, 512u64);
            let k = min + (payload.len() as u64 - min) % (u - 4);
            if k <= max { k } else { min }
        } as usize;
        let mut cell = Vec::new();
        put_varint(&mut cell, payload.len() as u64);
        put_varint(&mut cell, 1);
        cell.extend(&payload[..pager_local]);
        cell.extend(3u32.to_be_bytes());
        let mut page2 = vec![0u8; PAGE];
        leaf(&mut page2, 0, &[cell]);
        let mut page3 = vec![0u8; PAGE];
        let rest = &payload[pager_local..];
        assert!(rest.len() <= PAGE - 4);
        page3[4..4 + rest.len()].copy_from_slice(rest);
        db.extend(page2);
        db.extend(page3);
        db
    }

    fn rows(path: &Path) -> Result<Vec<Vec<u8>>> {
        let mut pager = Pager::open(path)?;
        let mut out = Vec::new();
        pager.scan(2, Kind::Table, &mut Budget::unbounded(), &mut |_, r| {
            out.push(r);
            Ok(())
        })?;
        Ok(out)
    }

    #[test]
    fn overflow_chain_is_followed() {
        let (_dir, path) = write(&overflow_db());
        validate(&path).unwrap();
        let rows = rows(&path).unwrap();
        let fields = decode_record(&rows[0]).unwrap();
        assert_eq!(fields, vec![Field::Blob(&[0xAB; 600])]);
    }

    fn overflow_pointer_offset(db: &[u8]) -> usize {
        // The page 2 cell ends with the 4-byte overflow page number.
        let cell = u16::from_be_bytes([db[PAGE + 8], db[PAGE + 9]]) as usize;
        let mut pos = 0;
        let payload = varint(&db[PAGE + cell..], &mut pos).unwrap();
        varint(&db[PAGE + cell..], &mut pos).unwrap();
        let k = 39 + (payload - 39) % 508;
        let local = if k <= 477 { k } else { 39 } as usize;
        PAGE + cell + pos + local
    }

    #[test]
    fn overflow_chain_cycle_is_an_error() {
        let mut db = overflow_db();
        // Page 3 needs no successor; make the chain claim more and loop to itself
        // by pointing the cell at page 2 (its own leaf) instead.
        let at = overflow_pointer_offset(&db);
        db[at..at + 4].copy_from_slice(&2u32.to_be_bytes());
        let (_dir, path) = write(&db);
        let error = rows(&path).unwrap_err().to_string();
        assert!(error.contains("referenced twice"), "{error}");
        assert!(validate(&path).is_err());
    }

    #[test]
    fn overflow_page_out_of_range_is_an_error() {
        let mut db = overflow_db();
        let at = overflow_pointer_offset(&db);
        db[at..at + 4].copy_from_slice(&9u32.to_be_bytes());
        let (_dir, path) = write(&db);
        let error = rows(&path).unwrap_err().to_string();
        assert!(error.contains("overflow page 9 outside"), "{error}");
        assert!(validate(&path).is_err());
    }

    #[test]
    fn truncated_overflow_page_is_an_error() {
        let db = overflow_db();
        let (_dir, path) = write(&db[..2 * PAGE]);
        // The header still claims three pages, more than the file holds.
        assert!(Pager::open(&path).is_err());
        let mut db = db[..2 * PAGE].to_vec();
        db[28..32].copy_from_slice(&2u32.to_be_bytes());
        let (_dir, path) = write(&db);
        let error = rows(&path).unwrap_err().to_string();
        assert!(error.contains("overflow page 3 outside"), "{error}");
    }

    #[test]
    fn payload_larger_than_the_file_is_refused_before_allocating() {
        let mut db = overflow_db();
        let cell = u16::from_be_bytes([db[PAGE + 8], db[PAGE + 9]]) as usize;
        // Two-byte payload varint -> 0xFF 0xFF ... is too long; use a nine-byte
        // varint is not possible in place, so claim 16383 bytes (> 3 pages).
        db[PAGE + cell] = 0xFF;
        db[PAGE + cell + 1] = 0x7F;
        let (_dir, path) = write(&db);
        let error = rows(&path).unwrap_err().to_string();
        assert!(error.contains("exceeds the file"), "{error}");
    }

    #[test]
    fn corrupt_page_type_and_cell_pointer_are_errors() {
        let mut db = overflow_db();
        db[PAGE] = 2; // index interior page in a table b-tree
        let (_dir, path) = write(&db);
        assert!(rows(&path).unwrap_err().to_string().contains("b-tree"));
        let mut db = overflow_db();
        db[PAGE + 8..PAGE + 10].copy_from_slice(&600u16.to_be_bytes());
        let (_dir, path) = write(&db);
        let error = rows(&path).unwrap_err().to_string();
        assert!(error.contains("pointer 600 out of range"), "{error}");
    }

    #[test]
    fn interior_cycle_is_an_error() {
        let mut db = overflow_db();
        // Turn page 2 into an interior table page whose right child is itself.
        let mut page = vec![0u8; PAGE];
        page[0] = 5;
        page[5..7].copy_from_slice(&(PAGE as u16).to_be_bytes());
        page[8..12].copy_from_slice(&2u32.to_be_bytes());
        db[PAGE..2 * PAGE].copy_from_slice(&page);
        let (_dir, path) = write(&db);
        let error = rows(&path).unwrap_err().to_string();
        assert!(error.contains("referenced twice"), "{error}");
    }

    #[test]
    fn page_budget_is_enforced() {
        let (_dir, path) = write(&overflow_db());
        let mut pager = Pager::open(&path).unwrap();
        let mut budget = Budget::new(1, Duration::MAX, u64::MAX);
        let error = pager
            .scan(2, Kind::Table, &mut budget, &mut |_, _| Ok(()))
            .unwrap_err();
        assert!(
            matches!(
                error,
                Error::ResourceLimit {
                    resource: "pages_read",
                    ..
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn records_decode_every_serial_type() {
        let rec = record(&[
            (0, b""),
            (1, &[0xFF]),
            (2, &[0x01, 0x00]),
            (3, &[0x80, 0, 0]),
            (4, &[0, 0, 1, 0]),
            (5, &[0, 0, 0, 0, 0, 7]),
            (6, &(-5i64).to_be_bytes()),
            (7, &1.5f64.to_be_bytes()),
            (8, b""),
            (9, b""),
            (14, b"x"),
            (17, b"ab"),
        ]);
        assert_eq!(
            decode_record(&rec).unwrap(),
            vec![
                Field::Null,
                Field::Int(-1),
                Field::Int(256),
                Field::Int(-8_388_608),
                Field::Int(256),
                Field::Int(7),
                Field::Int(-5),
                Field::Real(1.5),
                Field::Int(0),
                Field::Int(1),
                Field::Blob(b"x"),
                Field::Text(b"ab"),
            ]
        );
        assert!(decode_record(&record(&[(10, b"")])).is_err());
        assert!(decode_record(&record(&[(4, &[0, 0])])).is_err());
        assert!(decode_record(&[0x05, 1]).is_err());
    }
}
