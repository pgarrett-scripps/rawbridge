use crate::tdf::sql_ddl::{self, Default as ColumnDefault, TableDef};
use crate::tdf::sqlite::{self, Budget, Field, Kind, Pager, SchemaEntry};
use crate::tdf::{Error, ErrorContext, Result, invalid, limit};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

/// Bounds for reading one metadata table. A record is never assembled larger
/// than `max_materialized_bytes` plus a header, and never larger than the file.
///
/// `max_rows`, `max_materialized_bytes` and `query_timeout` grow with the size of the file where they
/// have their default value: in an imaging run every pixel is a frame. Any other value holds as it is.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct MetadataLimits {
    pub max_rows: usize,
    pub max_columns: usize,
    pub max_value_bytes: usize,
    pub max_materialized_bytes: usize,
    /// Ignored: it bounded steps of the SQLite engine this crate no longer
    /// uses. [`MetadataLimits::max_pages_read`] bounds the work of a read.
    #[deprecated(note = "ignored since the SQLite engine was removed; use max_pages_read")]
    pub max_vm_operations: u64,
    /// Database pages (b-tree and overflow) one table read may load.
    pub max_pages_read: u64,
    pub query_timeout: Duration,
}
impl Default for MetadataLimits {
    #[allow(deprecated)]
    fn default() -> Self {
        Self {
            max_rows: 2_000_000,
            max_columns: 256,
            max_value_bytes: 16 * 1024 * 1024,
            max_materialized_bytes: 512 * 1024 * 1024,
            max_vm_operations: 100_000_000,
            max_pages_read: 16 * 1024 * 1024,
            query_timeout: Duration::from_secs(30),
        }
    }
}

impl MetadataLimits {
    /// The limits for a file of `length` bytes. A row of `Frames` takes 70 to 100 bytes in the file
    /// and 7 to 8 times that here.
    fn for_file(mut self, length: u64) -> Self {
        let default = Self::default();
        let times = |n: u64| usize::try_from(length.saturating_mul(n)).unwrap_or(usize::MAX);
        if self.max_rows == default.max_rows {
            self.max_rows = self.max_rows.max(times(1) / 16);
        }
        if self.max_materialized_bytes == default.max_materialized_bytes {
            self.max_materialized_bytes = self.max_materialized_bytes.max(times(16));
        }
        if self.query_timeout == default.query_timeout {
            // 5 MB/s, for a file on a slow network drive
            let slowest = Duration::from_secs(length / 5_000_000);
            self.query_timeout = self.query_timeout.max(slowest);
        }
        self
    }
}

/// One SQLite value, kept in its stored type. Blobs stay bytes and REAL values
/// keep infinities and NaN; typed readers decide what a column may hold.
#[derive(Clone, Debug, PartialEq)]
pub enum SqlValue {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}
impl SqlValue {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
    /// Integers only. REAL values are never truncated.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Integer(n) => Some(*n),
            _ => None,
        }
    }
    /// REAL or INTEGER values. SQLite stores integral REAL values as integers in
    /// untyped columns, so both are numbers here.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Integer(n) => Some(*n as f64),
            Self::Real(x) => Some(*x),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_blob(&self) -> Option<&[u8]> {
        match self {
            Self::Blob(b) => Some(b),
            _ => None,
        }
    }
}

/// One result row with the source column spelling. Lookups by name ignore
/// ASCII case, as SQLite identifiers do.
#[derive(Clone, Debug, PartialEq)]
pub struct MetadataRow {
    columns: Arc<[String]>,
    values: Vec<SqlValue>,
}
impl MetadataRow {
    /// Column names must be distinct ignoring ASCII case and match the values.
    pub fn new(columns: Vec<String>, values: Vec<SqlValue>) -> Result<Self> {
        check_columns(&columns)?;
        if columns.len() != values.len() {
            return Err(invalid(
                "metadata row has a different number of values and columns",
            ));
        }
        Ok(Self {
            columns: columns.into(),
            values,
        })
    }
    pub fn columns(&self) -> &[String] {
        &self.columns
    }
    pub fn values(&self) -> &[SqlValue] {
        &self.values
    }
    pub fn get(&self, name: &str) -> Option<&SqlValue> {
        self.columns
            .iter()
            .position(|column| column.eq_ignore_ascii_case(name))
            .map(|i| &self.values[i])
    }
    pub fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &SqlValue)> {
        self.columns.iter().map(String::as_str).zip(&self.values)
    }
}

fn check_columns(columns: &[String]) -> Result<()> {
    for (i, name) in columns.iter().enumerate() {
        if columns[..i].iter().any(|c| c.eq_ignore_ascii_case(name)) {
            return Err(
                invalid("ambiguous metadata column spelling").with_context(ErrorContext {
                    field: Some(name.clone()),
                    ..Default::default()
                }),
            );
        }
    }
    Ok(())
}

/// A completed acquisition's SQLite file, read without an SQL engine: every
/// table (and `SELECT * FROM table` view) is read whole, as `SELECT *` would
/// return it. See `sqlite.rs` for the file format and `sql_ddl.rs` for what is
/// taken from the schema.
pub struct MetadataDatabase {
    /// One reader at a time; each read has its own [`MetadataLimits`] budget.
    pager: Mutex<Pager>,
    limits: MetadataLimits,
    path: PathBuf,
    /// `sqlite_master` of a completed acquisition opened read-only, so it
    /// cannot change while this database is open. Read at most once.
    schema: OnceLock<Schema>,
    /// Number of `sqlite_master` reads actually issued; asserted by tests.
    schema_queries: AtomicU64,
}

struct Schema {
    entries: Vec<SchemaEntry>,
    /// Table and view names, sorted.
    names: Vec<String>,
}

/// One table's b-tree and columns.
struct Storage {
    root: u32,
    kind: Kind,
    def: TableDef,
    columns: Arc<[String]>,
}
impl Storage {
    fn row(&self, rowid: i64, record: &[u8], limits: &MetadataLimits) -> Result<MetadataRow> {
        Ok(MetadataRow {
            columns: self.columns.clone(),
            values: row_values(&self.def, &self.columns, rowid, record, limits, &mut 0)?,
        })
    }
}

/// Views may name views; deeper chains than this are refused.
const MAX_VIEW_DEPTH: usize = 8;

impl MetadataDatabase {
    /// Open an existing SQLite file read-only. This never creates a missing acquisition.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::with_limits(path, MetadataLimits::default())
    }

    pub fn with_limits(path: impl AsRef<Path>, limits: MetadataLimits) -> Result<Self> {
        let path = path.as_ref();
        Self::open_inner(path, limits).map_err(|error| {
            error.with_context(ErrorContext {
                path: Some(path.to_path_buf()),
                ..Default::default()
            })
        })
    }

    fn open_inner(path: &Path, limits: MetadataLimits) -> Result<Self> {
        if !path.is_file() {
            return Err(invalid("metadata database is not a regular file"));
        }
        // Completed acquisitions only. A live WAL or rollback journal holds pages
        // the main file does not, and replaying them is not supported.
        for suffix in ["-wal", "-journal"] {
            let mut sidecar = path.as_os_str().to_os_string();
            sidecar.push(suffix);
            if std::fs::metadata(&sidecar).is_ok_and(|m| m.len() > 0) {
                return Err(Error::Unsupported(
                    "acquisition has an active SQLite journal".into(),
                ));
            }
        }
        // Walk every b-tree once, so a damaged file fails here rather than on
        // a later read.
        sqlite::validate(path)?;
        let limits = limits.for_file(std::fs::metadata(path)?.len());
        Ok(Self {
            pager: Mutex::new(Pager::open(path)?),
            limits,
            path: path.to_path_buf(),
            schema: OnceLock::new(),
            schema_queries: AtomicU64::new(0),
        })
    }

    pub fn tables(&self) -> Result<Vec<String>> {
        Ok(self.schema()?.names.clone())
    }

    /// The cached schema, read on first use. A failed read is not cached, so a
    /// later call retries it.
    fn schema(&self) -> Result<&Schema> {
        if let Some(schema) = self.schema.get() {
            return Ok(schema);
        }
        self.schema_queries.fetch_add(1, Ordering::Relaxed);
        let mut entries = Vec::new();
        self.scan(1, Kind::Table, &mut |_, record| {
            if entries.len() >= self.limits.max_rows {
                return Err(limit(
                    "metadata_rows",
                    self.limits.max_rows,
                    entries.len().saturating_add(1),
                ));
            }
            entries.push(sqlite::schema_entry(&record)?);
            Ok(())
        })
        .map_err(|error| self.with_path(error))?;
        let mut names: Vec<String> = entries
            .iter()
            .filter(|e| e.kind == "table" || e.kind == "view")
            .map(|e| e.name.clone())
            .collect();
        names.sort();
        Ok(self.schema.get_or_init(|| Schema { entries, names }))
    }

    /// Whether a table or view of this name exists, ignoring ASCII case.
    pub fn has_table(&self, name: &str) -> Result<bool> {
        Ok(self
            .schema()?
            .names
            .iter()
            .any(|s| s.eq_ignore_ascii_case(name)))
    }

    /// Preserve all source columns, including vendor extensions. Tables,
    /// views of the form `SELECT * FROM table` and Bruker's `Properties` view
    /// are read; any other view needs an SQL engine and returns
    /// [`crate::tdf::ErrorKind::Unsupported`].
    pub fn table(&self, name: &str) -> Result<Vec<MetadataRow>> {
        self.table_inner(name)
            .map_err(|error| self.with_table(name, error))
    }

    fn with_path(&self, error: Error) -> Error {
        error.with_context(ErrorContext {
            path: Some(self.path.clone()),
            ..Default::default()
        })
    }

    fn table_inner(&self, name: &str) -> Result<Vec<MetadataRow>> {
        let schema = self.schema()?;
        let find = |name: &str| {
            schema.entries.iter().find(|e| {
                (e.kind == "table" || e.kind == "view") && e.name.eq_ignore_ascii_case(name)
            })
        };
        let mut entry =
            find(name).ok_or_else(|| invalid(format!("missing metadata table or view {name}")))?;
        let mut depth = 0;
        while entry.kind == "view" {
            depth += 1;
            if depth > MAX_VIEW_DEPTH {
                return Err(Error::Unsupported(format!(
                    "view {name} nests more than {MAX_VIEW_DEPTH} views"
                )));
            }
            let sql = entry.sql.as_deref().unwrap_or("");
            if sql_ddl::is_bruker_properties_view(sql) {
                return self.bruker_properties(schema);
            }
            let source = sql_ddl::view_source(sql)?;
            entry = find(&source).ok_or_else(|| {
                invalid(format!("view {} reads missing table {source}", entry.name))
            })?;
        }
        let Storage {
            root,
            kind,
            def,
            columns,
        } = self.storage(entry)?;
        let limits = self.limits;
        let mut rows = Vec::new();
        let mut materialized = 0usize;
        self.scan(root, kind, &mut |rowid, record| {
            if rows.len() >= limits.max_rows {
                return Err(limit(
                    "metadata_rows",
                    limits.max_rows,
                    rows.len().saturating_add(1),
                ));
            }
            let values = row_values(&def, &columns, rowid, &record, &limits, &mut materialized)?;
            rows.push(MetadataRow {
                columns: columns.clone(),
                values,
            });
            Ok(())
        })?;
        Ok(rows)
    }

    /// Where a table's rows are stored and how to read them.
    fn storage(&self, entry: &SchemaEntry) -> Result<Storage> {
        let page_count = self
            .pager
            .lock()
            .map_err(|_| invalid("metadata read lock poisoned"))?
            .page_count();
        let Some((root, kind)) = sqlite::tree_kind(entry, page_count)? else {
            return Err(Error::Unsupported(format!(
                "table {} has no storage (virtual table)",
                entry.name
            )));
        };
        let def = sql_ddl::parse_table(entry.sql.as_deref().unwrap_or(""))?;
        if def.columns.len() > self.limits.max_columns {
            return Err(limit(
                "metadata_columns",
                self.limits.max_columns,
                def.columns.len(),
            ));
        }
        let columns: Vec<String> = def.columns.iter().map(|c| c.name.clone()).collect();
        check_columns(&columns)?;
        Ok(Storage {
            root,
            kind,
            def,
            columns: columns.into(),
        })
    }

    /// The storage of the table `name` (not a view), with its name as error context.
    fn plain_table(&self, name: &str) -> Result<Storage> {
        let entry = self
            .schema()?
            .entries
            .iter()
            .find(|e| e.kind == "table" && e.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| invalid(format!("missing metadata table {name}")))?;
        self.storage(entry)
    }

    /// Visit the rows of the table `name` with their rowids, holding one row in
    /// memory at a time: `max_materialized_bytes` bounds one row, and `max_rows`
    /// the table. `on_row` must not read this database. For the readers of the
    /// rawbridge crates.
    #[doc(hidden)]
    pub fn for_each_row(
        &self,
        name: &str,
        on_row: &mut dyn FnMut(i64, MetadataRow) -> Result<()>,
    ) -> Result<()> {
        let limits = self.limits;
        let mut visit = || {
            let table = self.plain_table(name)?;
            let mut rows = 0usize;
            self.scan(table.root, table.kind, &mut |rowid, record| {
                if rows >= limits.max_rows {
                    return Err(limit(
                        "metadata_rows",
                        limits.max_rows,
                        rows.saturating_add(1),
                    ));
                }
                rows += 1;
                on_row(rowid, table.row(rowid, &record, &limits)?)
            })
        };
        visit().map_err(|error| self.with_table(name, error))
    }

    /// The row `rowid` of the table `name`, read alone. For the readers of the
    /// rawbridge crates.
    #[doc(hidden)]
    pub fn row(&self, name: &str, rowid: i64) -> Result<Option<MetadataRow>> {
        let read = || {
            let table = self.plain_table(name)?;
            if table.kind != Kind::Table {
                return Err(Error::Unsupported("a WITHOUT ROWID table".into()));
            }
            let record = self
                .pager
                .lock()
                .map_err(|_| invalid("metadata read lock poisoned"))?
                .find(table.root, rowid, &mut self.budget())?;
            record
                .map(|record| table.row(rowid, &record, &self.limits))
                .transpose()
        };
        read().map_err(|error| self.with_table(name, error))
    }

    fn with_table(&self, name: &str, error: Error) -> Error {
        error.with_context(ErrorContext {
            table: Some(name.into()),
            path: Some(self.path.clone()),
            ..Default::default()
        })
    }

    /// The limits of one read.
    fn budget(&self) -> Budget {
        Budget::new(
            self.limits.max_pages_read,
            self.limits.query_timeout,
            self.limits.max_materialized_bytes as u64,
        )
    }

    /// Bruker's `Properties` view, computed as SQLite runs it: frames in
    /// `Frames` order, and for each frame every `PropertyDefinitions` row, in
    /// `PermanentName` order when that column has a plain index (SQLite 3.45
    /// then scans the covering index) or else in `Id` order. `Value` is the
    /// frame's own `FrameProperties` value, or else its property group's
    /// `GroupProperties` value, or NULL.
    fn bruker_properties(&self, schema: &Schema) -> Result<Vec<MetadataRow>> {
        let limits = self.limits;
        let read = |table: &str| {
            self.table_inner(table).map_err(|error| {
                error.with_context(ErrorContext {
                    table: Some(table.into()),
                    ..Default::default()
                })
            })
        };
        let at = |rows: &[MetadataRow], table: &str, column: &str| -> Result<usize> {
            match rows.first() {
                None => Ok(0),
                Some(row) => row
                    .columns
                    .iter()
                    .position(|c| c.eq_ignore_ascii_case(column))
                    .ok_or_else(|| {
                        crate::tdf::field(
                            invalid("column missing for view Properties"),
                            table,
                            column,
                        )
                    }),
            }
        };
        let frames = read("Frames")?;
        let (frame_id, frame_group) = (
            at(&frames, "Frames", "Id")?,
            at(&frames, "Frames", "PropertyGroup")?,
        );
        let mut definitions = read("PropertyDefinitions")?;
        let definition_id = at(&definitions, "PropertyDefinitions", "Id")?;
        let by_name = schema.entries.iter().any(|e| {
            e.kind == "index"
                && sql_ddl::is_plain_index_on(
                    e.sql.as_deref().unwrap_or(""),
                    "PropertyDefinitions",
                    "PermanentName",
                )
        });
        if by_name {
            let name = at(&definitions, "PropertyDefinitions", "PermanentName")?;
            // Stable, so equal names keep rowid order, as the index does.
            definitions.sort_by(|a, b| sql_order(&a.values[name], &b.values[name]));
        }
        let lookup = |table: &str, outer: &str| -> Result<HashMap<(Key, Key), Vec<SqlValue>>> {
            let rows = read(table)?;
            let (o, p, v) = (
                at(&rows, table, outer)?,
                at(&rows, table, "Property")?,
                at(&rows, table, "Value")?,
            );
            let mut map: HashMap<(Key, Key), Vec<SqlValue>> = HashMap::new();
            for mut row in rows {
                if let (Some(a), Some(b)) = (Key::of(&row.values[o]), Key::of(&row.values[p])) {
                    map.entry((a, b))
                        .or_default()
                        .push(std::mem::replace(&mut row.values[v], SqlValue::Null));
                }
            }
            Ok(map)
        };
        let groups = lookup("GroupProperties", "PropertyGroup")?;
        let own = lookup("FrameProperties", "Frame")?;
        let columns: Arc<[String]> = ["Frame", "Property", "Value"]
            .map(str::to_owned)
            .to_vec()
            .into();
        let unmatched = [SqlValue::Null];
        let mut rows = Vec::new();
        let mut materialized = 0usize;
        for frame in &frames {
            let id = &frame.values[frame_id];
            let group = Key::of(&frame.values[frame_group]);
            let id_key = Key::of(id);
            for definition in &definitions {
                let property = &definition.values[definition_id];
                let property_key = Key::of(property);
                let gps = matches(&groups, &group, &property_key).unwrap_or(&unmatched);
                let fps = matches(&own, &id_key, &property_key).unwrap_or(&unmatched);
                for gp in gps {
                    for fp in fps {
                        if rows.len() >= limits.max_rows {
                            return Err(limit(
                                "metadata_rows",
                                limits.max_rows,
                                rows.len().saturating_add(1),
                            ));
                        }
                        let value = if fp.is_null() { gp } else { fp };
                        let values = vec![id.clone(), property.clone(), value.clone()];
                        for (value, name) in values.iter().zip(columns.iter()) {
                            let bytes = match value {
                                SqlValue::Text(t) => t.len(),
                                SqlValue::Blob(b) => b.len(),
                                _ => 8,
                            };
                            materialized = materialized.saturating_add(bytes).saturating_add(32);
                            let at_field = |error: Error| {
                                error.with_context(ErrorContext {
                                    field: Some(name.clone()),
                                    ..Default::default()
                                })
                            };
                            if bytes > limits.max_value_bytes {
                                return Err(at_field(limit(
                                    "metadata_value_bytes",
                                    limits.max_value_bytes,
                                    bytes,
                                )));
                            }
                            if materialized > limits.max_materialized_bytes {
                                return Err(at_field(limit(
                                    "metadata_materialized_bytes",
                                    limits.max_materialized_bytes,
                                    materialized,
                                )));
                            }
                        }
                        rows.push(MetadataRow {
                            columns: columns.clone(),
                            values,
                        });
                    }
                }
            }
        }
        Ok(rows)
    }

    /// Scan one b-tree under this database's limits.
    fn scan(
        &self,
        root: u32,
        kind: Kind,
        on_row: &mut dyn FnMut(i64, Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        let mut pager = self
            .pager
            .lock()
            .map_err(|_| invalid("metadata read lock poisoned"))?;
        pager.scan(root, kind, &mut self.budget(), on_row)
    }
}

/// A join key compared as SQLite compares values of INTEGER-affinity columns:
/// numbers by value (an integral REAL equals the INTEGER), text and blobs by
/// bytes, NULL never.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum Key {
    Int(i64),
    Real(u64),
    Text(String),
    Blob(Vec<u8>),
}
impl Key {
    fn of(value: &SqlValue) -> Option<Self> {
        Some(match value {
            SqlValue::Null => return None,
            SqlValue::Integer(n) => Key::Int(*n),
            SqlValue::Real(x)
                if x.fract() == 0.0
                    && (-9.223_372_036_854_775e18..9.223_372_036_854_775e18).contains(x) =>
            {
                Key::Int(*x as i64)
            }
            SqlValue::Real(x) => Key::Real(x.to_bits()),
            SqlValue::Text(t) => Key::Text(t.clone()),
            SqlValue::Blob(b) => Key::Blob(b.clone()),
        })
    }
}

/// The values joined to `(outer, property)`; NULL keys match nothing.
fn matches<'a>(
    map: &'a HashMap<(Key, Key), Vec<SqlValue>>,
    outer: &Option<Key>,
    property: &Option<Key>,
) -> Option<&'a [SqlValue]> {
    match (outer, property) {
        (Some(o), Some(p)) => map.get(&(o.clone(), p.clone())).map(Vec::as_slice),
        _ => None,
    }
}

/// SQLite's sort order under the BINARY collation: NULL, then numbers by
/// value, then text by bytes, then blobs by bytes.
fn sql_order(a: &SqlValue, b: &SqlValue) -> std::cmp::Ordering {
    let rank = |v: &SqlValue| match v {
        SqlValue::Null => 0,
        SqlValue::Integer(_) | SqlValue::Real(_) => 1,
        SqlValue::Text(_) => 2,
        SqlValue::Blob(_) => 3,
    };
    match (a, b) {
        (SqlValue::Integer(x), SqlValue::Integer(y)) => x.cmp(y),
        (SqlValue::Text(x), SqlValue::Text(y)) => x.as_bytes().cmp(y.as_bytes()),
        (SqlValue::Blob(x), SqlValue::Blob(y)) => x.cmp(y),
        _ if rank(a) == 1 && rank(b) == 1 => {
            let (x, y) = (a.as_f64().unwrap_or(0.0), b.as_f64().unwrap_or(0.0));
            x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal)
        }
        _ => rank(a).cmp(&rank(b)),
    }
}

/// One stored record as the row `SELECT *` returns, checked against the value
/// and materialization limits before each value is copied.
fn row_values(
    def: &TableDef,
    columns: &[String],
    rowid: i64,
    record: &[u8],
    limits: &MetadataLimits,
    materialized: &mut usize,
) -> Result<Vec<SqlValue>> {
    let fields = sqlite::decode_record(record)?;
    if fields.len() > def.record_order.len() {
        return Err(sqlite::corrupt(format!(
            "row {rowid} has {} values for {} columns",
            fields.len(),
            def.record_order.len()
        )));
    }
    let mut stored: Vec<Option<Field<'_>>> = vec![None; def.columns.len()];
    for (field, &column) in fields.into_iter().zip(&def.record_order) {
        stored[column] = Some(field);
    }
    let mut values = Vec::with_capacity(def.columns.len());
    for (i, (column, field)) in def.columns.iter().zip(stored).enumerate() {
        let name = &columns[i];
        let bytes = match field {
            Some(Field::Text(b) | Field::Blob(b)) => b.len(),
            _ => 8,
        };
        *materialized = materialized.saturating_add(bytes).saturating_add(32);
        let at_field = |error: Error| {
            error.with_context(ErrorContext {
                field: Some(name.clone()),
                ..Default::default()
            })
        };
        if bytes > limits.max_value_bytes {
            return Err(at_field(limit(
                "metadata_value_bytes",
                limits.max_value_bytes,
                bytes,
            )));
        }
        if *materialized > limits.max_materialized_bytes {
            return Err(at_field(limit(
                "metadata_materialized_bytes",
                limits.max_materialized_bytes,
                *materialized,
            )));
        }
        let value = if def.rowid_alias == Some(i) {
            SqlValue::Integer(rowid)
        } else {
            match field {
                Some(Field::Null) => SqlValue::Null,
                Some(Field::Int(n)) => SqlValue::Integer(n),
                Some(Field::Real(x)) => SqlValue::Real(x),
                // An operator or sample name in another encoding must not refuse the run.
                Some(Field::Text(b)) => SqlValue::Text(String::from_utf8_lossy(b).into_owned()),
                Some(Field::Blob(b)) => SqlValue::Blob(b.to_vec()),
                // Written before ALTER TABLE ADD COLUMN: the column default.
                None => match &column.default {
                    ColumnDefault::Value(value) => value.clone(),
                    ColumnDefault::Unsupported(expr) => {
                        return Err(at_field(Error::Unsupported(format!(
                            "column default {expr} needs SQL evaluation"
                        ))));
                    }
                },
            }
        };
        values.push(column.read(value));
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_root_page_is_an_error_not_a_panic() {
        // A one-byte overwrite in a timsTOF analysis.tdf set a table's sqlite_master root
        // page to a negative integer.
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/tdf/tables.d/analysis.tdf");
        let mut bytes = std::fs::read(fixture).unwrap();
        let record = b"tableFramesFrames\x04CREATE";
        let at = bytes
            .windows(record.len())
            .position(|w| w == record)
            .expect("the Frames schema record")
            + b"tableFramesFrames".len();
        bytes[at] = 0xE0; // root page 4 -> -32 (serial type 1, a signed byte)
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("analysis.tdf");
        std::fs::write(&path, bytes).unwrap();
        // Rejected at open by the structural check.
        let error = MetadataDatabase::open(&path).err().unwrap().to_string();
        assert!(error.contains("root page -32"), "{error}");
    }

    #[test]
    fn reading_every_table_issues_one_schema_query() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/tdf/tables.d/analysis.tdf");
        let database = MetadataDatabase::open(path).unwrap();
        let names = database.tables().unwrap();
        assert!(names.len() > 1, "fixture holds several schema objects");
        for name in &names {
            assert!(database.has_table(name).unwrap());
            assert!(database.has_table(&name.to_ascii_uppercase()).unwrap());
            database.table(name).unwrap();
        }
        assert_eq!(names, database.tables().unwrap());
        assert_eq!(database.schema_queries.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn rows_read_one_at_a_time_equal_the_table() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/tdf/tables.d/analysis.tdf");
        let database = MetadataDatabase::open(path).unwrap();
        let table = database.table("Frames").unwrap();
        assert!(!table.is_empty());
        let mut streamed = Vec::new();
        database
            .for_each_row("frames", &mut |rowid, row| {
                streamed.push((rowid, row));
                Ok(())
            })
            .unwrap();
        assert_eq!(streamed.len(), table.len());
        for ((rowid, row), expected) in streamed.iter().zip(&table) {
            assert_eq!(row, expected);
            assert_eq!(
                database.row("Frames", *rowid).unwrap().as_ref(),
                Some(expected)
            );
        }
        let last = streamed.last().unwrap().0;
        assert_eq!(database.row("Frames", last + 1).unwrap(), None);
        assert_eq!(database.row("Frames", i64::MIN).unwrap(), None);
        assert!(database.row("NoSuchTable", 1).is_err());
    }

    #[test]
    fn views_other_than_select_star_are_unsupported_and_defaults_fill_short_rows() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/tdf/metadata.d/analysis.tdf");
        let database = MetadataDatabase::open(path).unwrap();
        for view in ["Oversized", "Expensive", "ManyRows"] {
            assert!(database.has_table(view).unwrap());
            let error = database.table(view).unwrap_err();
            assert_eq!(error.kind(), crate::tdf::ErrorKind::Unsupported, "{error}");
        }
        // Frames is `SELECT * FROM FrameSource`; its rows predate two ADD COLUMNs.
        let frames = database.table("frames").unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].get("Id"), Some(&SqlValue::Integer(10)));
        assert_eq!(frames[0].get("MzCalibration"), Some(&SqlValue::Integer(1)));
        assert_eq!(
            frames[0].get("T1"),
            Some(&SqlValue::Real(25.548975152547968))
        );
        assert_eq!(frames[0].get("Time"), Some(&SqlValue::Real(1.2)));
    }

    #[test]
    fn invalid_utf8_text_is_read_lossily() {
        let def = sql_ddl::parse_table("CREATE TABLE t(a TEXT)").unwrap();
        // Header 2 bytes, serial 15 (one byte of text), the byte 0xFF.
        let record = [2u8, 15, 0xFF];
        let values = row_values(
            &def,
            &["a".to_owned()],
            1,
            &record,
            &MetadataLimits::default(),
            &mut 0,
        )
        .unwrap();
        assert_eq!(values, [SqlValue::Text("\u{fffd}".into())]);
    }

    #[test]
    fn bruker_properties_view_matches_sqlite() {
        // Expected rows from python3's sqlite3 (SQLite 3.45.1) on this fixture.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
            "../rawbridge/tests/bruker_fixtures/PXD036134_EV1106_frames_327-343.d/analysis.tdf",
        );
        let database = MetadataDatabase::open(path).unwrap();
        let rows = database.table("Properties").unwrap();
        assert_eq!(rows.len(), 6154);
        assert_eq!(rows[0].columns(), ["Frame", "Property", "Value"]);
        let ones: Vec<u8> = std::iter::repeat_n(1.0f64.to_le_bytes(), 4)
            .flatten()
            .collect();
        assert_eq!(
            rows[0].values(),
            [
                SqlValue::Integer(1),
                SqlValue::Integer(25),
                SqlValue::Integer(0)
            ]
        );
        assert_eq!(
            rows[1].values(),
            [
                SqlValue::Integer(1),
                SqlValue::Integer(82),
                SqlValue::Blob(ones)
            ]
        );
        assert_eq!(
            rows[6153].values(),
            [
                SqlValue::Integer(17),
                SqlValue::Integer(288),
                SqlValue::Real(2.068e-07)
            ]
        );
        let limited = MetadataDatabase::with_limits(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
                "../rawbridge/tests/bruker_fixtures/PXD036134_EV1106_frames_327-343.d/analysis.tdf",
            ),
            MetadataLimits {
                max_rows: 6153,
                ..MetadataLimits::default()
            },
        )
        .unwrap();
        let error = limited.table("Properties").unwrap_err();
        assert_eq!(
            error.kind(),
            crate::tdf::ErrorKind::ResourceLimit,
            "{error}"
        );
    }

    /// `RAWBRIDGE_TDF_DUMP_FILES=a.tdf:b.tdf RAWBRIDGE_TDF_DUMP_DIR=dir` writes
    /// every table and view of each file to `dir/<n>/<name>.txt`, one row per
    /// line, for `scripts/compare_with_sqlite3.py` to check against SQLite.
    #[test]
    fn dump_tables_from_env() {
        use std::io::Write;
        let (Some(files), Some(dir)) = (
            std::env::var_os("RAWBRIDGE_TDF_DUMP_FILES"),
            std::env::var_os("RAWBRIDGE_TDF_DUMP_DIR"),
        ) else {
            return;
        };
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        for (n, file) in std::env::split_paths(&files).enumerate() {
            let out = PathBuf::from(&dir).join(n.to_string());
            std::fs::create_dir_all(&out).unwrap();
            let database = MetadataDatabase::with_limits(
                &file,
                MetadataLimits {
                    max_rows: usize::MAX,
                    max_materialized_bytes: usize::MAX,
                    ..MetadataLimits::default()
                },
            )
            .unwrap();
            for name in database.tables().unwrap() {
                let mut w = std::io::BufWriter::new(
                    std::fs::File::create(out.join(format!("{}.txt", hex(name.as_bytes()))))
                        .unwrap(),
                );
                match database.table(&name) {
                    Err(error) => writeln!(w, "ERROR {:?} {error}", error.kind()).unwrap(),
                    Ok(rows) => {
                        if let Some(row) = rows.first() {
                            writeln!(w, "COLUMNS {}", row.columns().join("\t")).unwrap();
                        }
                        for row in &rows {
                            let line: Vec<String> = row
                                .values()
                                .iter()
                                .map(|v| match v {
                                    SqlValue::Null => "N".into(),
                                    SqlValue::Integer(i) => format!("I{i}"),
                                    SqlValue::Real(x) => format!("R{:016x}", x.to_bits()),
                                    SqlValue::Text(t) => format!("T{}", hex(t.as_bytes())),
                                    SqlValue::Blob(b) => format!("B{}", hex(b)),
                                })
                                .collect();
                            writeln!(w, "{}", line.join("\t")).unwrap();
                        }
                    }
                }
                eprintln!("DUMP {} {name}", file.display());
            }
        }
    }

    #[test]
    fn default_limits_grow_with_the_file() {
        const MB: u64 = 1 << 20;
        let default = MetadataLimits::default();
        let small = default.for_file(10 * MB);
        assert_eq!(small.max_rows, default.max_rows);
        assert_eq!(small.max_materialized_bytes, default.max_materialized_bytes);
        assert_eq!(small.query_timeout, default.query_timeout);
        // a TSF of four million frames has 276 MB, 513 bytes a row here; a TDF 92 MB a million, 753
        let tsf = default.for_file(276 * MB);
        assert!(tsf.max_rows > 4_000_000 && tsf.max_materialized_bytes > 4_000_000 * 513);
        let tdf = default.for_file(4 * 92 * MB);
        assert!(tdf.max_rows > 4_000_000 && tdf.max_materialized_bytes > 4_000_000 * 753);
        assert!(tdf.query_timeout > default.query_timeout);
        // a limit that was set stays
        let set = MetadataLimits {
            max_rows: 20,
            max_materialized_bytes: 1024,
            query_timeout: Duration::from_secs(1),
            ..default
        };
        let set = set.for_file(u64::MAX);
        assert_eq!((set.max_rows, set.max_materialized_bytes), (20, 1024));
        assert_eq!(set.query_timeout, Duration::from_secs(1));
    }
}
