//! TEMPORARY differential check: the turso_core engine from origin/main against
//! the new reader. Deleted together with turso_core.
#![allow(dead_code, clippy::all)]
use crate::{
    Error, ErrorContext, MetadataDatabase, MetadataLimits, MetadataRow, Result, SqlValue, invalid,
    limit,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};
use turso_core::{
    Database, IO, Numeric, OpenFlags, OpenOptions, PlatformIO, SqliteDialect, StepResult, Value,
};
fn check_columns(_: &[String]) -> Result<()> {
    Ok(())
}

pub struct TursoDatabase {
    connection: Arc<turso_core::Connection>,
    io: Arc<dyn IO>,
    limits: MetadataLimits,
    query_lock: Mutex<()>,
    path: PathBuf,
    /// Schema objects of a completed acquisition opened read-only, so the list
    /// cannot change while this database is open. Queried at most once.
    table_cache: OnceLock<Vec<String>>,
    /// Number of `sqlite_master` queries actually issued; asserted by tests.
    schema_queries: AtomicU64,
}
fn db_error(error: turso_core::LimboError) -> Error {
    Error::DatabaseSource(Box::new(error))
}

impl TursoDatabase {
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
        // Completed acquisitions only. Reading a live WAL can yield inconsistent frame metadata.
        for suffix in ["-wal", "-journal"] {
            let mut sidecar = path.as_os_str().to_os_string();
            sidecar.push(suffix);
            if std::fs::metadata(&sidecar).is_ok_and(|m| m.len() > 0) {
                return Err(Error::Unsupported(
                    "acquisition has an active SQLite journal".into(),
                ));
            }
        }
        // turso_core panics on some corrupt structures instead of returning an
        // error, and binaries built with `panic = "abort"` cannot recover from
        // that, so check everything the engine trusts before it sees the file.
        crate::sqlite::validate(path)?;
        let io: Arc<dyn IO> = Arc::new(PlatformIO::new().map_err(db_error)?);
        let db = Database::open(
            io.clone(),
            path.to_str()
                .ok_or_else(|| invalid("non-UTF8 database path"))?,
            OpenOptions::new(Arc::new(SqliteDialect)).flags(OpenFlags::ReadOnly),
        )
        .map_err(db_error)?;
        Ok(Self {
            connection: db.connect().map_err(db_error)?,
            io,
            limits,
            query_lock: Mutex::new(()),
            path: path.to_path_buf(),
            table_cache: OnceLock::new(),
            schema_queries: AtomicU64::new(0),
        })
    }

    pub fn tables(&self) -> Result<Vec<String>> {
        self.table_names().map(<[String]>::to_vec)
    }

    /// The cached schema object list, queried on first use. A failed query is
    /// not cached, so a later call retries it.
    fn table_names(&self) -> Result<&[String]> {
        if let Some(names) = self.table_cache.get() {
            return Ok(names);
        }
        self.schema_queries.fetch_add(1, Ordering::Relaxed);
        let names = self
            .query("SELECT name FROM sqlite_master WHERE type IN ('table', 'view') ORDER BY name")?
            .into_iter()
            .map(|r| {
                r.get("name")
                    .and_then(SqlValue::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("invalid schema object name"))
            })
            .collect::<Result<Vec<String>>>()?;
        Ok(self.table_cache.get_or_init(|| names))
    }

    /// Whether a table or view of this name exists, ignoring ASCII case.
    pub fn has_table(&self, name: &str) -> Result<bool> {
        Ok(self
            .table_names()?
            .iter()
            .any(|s| s.eq_ignore_ascii_case(name)))
    }

    /// Preserve all source columns, including vendor extensions and metadata views.
    pub fn table(&self, name: &str) -> Result<Vec<MetadataRow>> {
        self.table_inner(name).map_err(|error| {
            error.with_context(ErrorContext {
                table: Some(name.into()),
                path: Some(self.path.clone()),
                ..Default::default()
            })
        })
    }

    fn table_inner(&self, name: &str) -> Result<Vec<MetadataRow>> {
        let actual = self
            .table_names()?
            .iter()
            .find(|s| s.eq_ignore_ascii_case(name))
            .ok_or_else(|| invalid(format!("missing metadata table or view {name}")))?;
        self.query(&format!(
            "SELECT * FROM \"{}\"",
            actual.replace('"', "\"\"")
        ))
    }

    fn query(&self, sql: &str) -> Result<Vec<MetadataRow>> {
        // Second layer only: `open` validates the file first (sqlite_guard), which
        // is what protects `panic = "abort"` builds. This catches anything the
        // check misses when unwinding is available.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.query_inner(sql)))
            .unwrap_or_else(|_| {
                Err(invalid(
                    "the SQLite engine rejected a corrupt metadata database",
                ))
            })
            .map_err(|error| {
                error.with_context(ErrorContext {
                    path: Some(self.path.clone()),
                    ..Default::default()
                })
            })
    }

    fn query_inner(&self, sql: &str) -> Result<Vec<MetadataRow>> {
        // The progress handler belongs to the connection, so query budgets must not overlap.
        let _guard = self
            .query_lock
            .lock()
            .map_err(|_| invalid("metadata query lock poisoned"))?;
        let started = Instant::now();
        let limits = self.limits;
        let operations = Arc::new(AtomicU64::new(0));
        let callback_operations = operations.clone();
        self.connection.set_progress_handler(
            1_000,
            Some(Box::new(move || {
                callback_operations.fetch_add(1_000, Ordering::Relaxed) >= 100_000_000u64
                    || started.elapsed() >= limits.query_timeout
            })),
        );
        let budget_error = || {
            if started.elapsed() >= limits.query_timeout {
                return Some(Error::ResourceLimit {
                    resource: "query_timeout_ms",
                    maximum: limits.query_timeout.as_millis().min(u64::MAX as u128) as u64,
                    observed: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    source: None,
                });
            }
            let observed = operations.load(Ordering::Relaxed);
            if observed > 100_000_000u64 {
                return Some(Error::ResourceLimit {
                    resource: "vm_operations",
                    maximum: 100_000_000,
                    observed,
                    source: None,
                });
            }
            None
        };
        let mut statement = self.connection.prepare(sql).map_err(db_error)?;
        if statement.num_columns() > limits.max_columns {
            return Err(limit(
                "metadata_columns",
                limits.max_columns,
                statement.num_columns(),
            ));
        }
        let columns: Vec<_> = (0..statement.num_columns())
            .map(|i| statement.get_column_name(i).into_owned())
            .collect();
        check_columns(&columns)?;
        let columns: Arc<[String]> = columns.into();
        let mut rows = Vec::new();
        let mut materialized = 0usize;
        loop {
            if let Some(error) = budget_error() {
                return Err(error);
            }
            let step = statement.step().map_err(|source| {
                if matches!(source, turso_core::LimboError::Interrupt)
                    && let Some(Error::ResourceLimit {
                        resource,
                        maximum,
                        observed,
                        ..
                    }) = budget_error()
                {
                    return Error::ResourceLimit {
                        resource,
                        maximum,
                        observed,
                        source: Some(Box::new(source)),
                    };
                }
                db_error(source)
            })?;
            match step {
                StepResult::Done => return Ok(rows),
                StepResult::IO | StepResult::Yield => self.io.step().map_err(db_error)?,
                StepResult::Row => {
                    if rows.len() >= limits.max_rows {
                        return Err(limit(
                            "metadata_rows",
                            limits.max_rows,
                            rows.len().saturating_add(1),
                        ));
                    }
                    let row = statement
                        .row()
                        .ok_or_else(|| invalid("missing SQLite row"))?;
                    let mut values = Vec::with_capacity(columns.len());
                    for (i, name) in columns.iter().enumerate() {
                        let source = row.get_value(i);
                        let bytes = match source {
                            Value::Text(s) => s.as_str().len(),
                            Value::Blob(b) => b.len(),
                            _ => 8,
                        };
                        materialized = materialized.saturating_add(bytes).saturating_add(32);
                        if bytes > limits.max_value_bytes {
                            return Err(limit(
                                "metadata_value_bytes",
                                limits.max_value_bytes,
                                bytes,
                            )
                            .with_context(ErrorContext {
                                field: Some(name.clone()),
                                ..Default::default()
                            }));
                        }
                        if materialized > limits.max_materialized_bytes {
                            return Err(limit(
                                "metadata_materialized_bytes",
                                limits.max_materialized_bytes,
                                materialized,
                            )
                            .with_context(ErrorContext {
                                field: Some(name.clone()),
                                ..Default::default()
                            }));
                        }
                        values.push(match source {
                            Value::Null => SqlValue::Null,
                            Value::Numeric(Numeric::Integer(n)) => SqlValue::Integer(*n),
                            Value::Numeric(Numeric::Float(n)) => SqlValue::Real(f64::from(*n)),
                            Value::Text(s) => SqlValue::Text(s.as_str().to_owned()),
                            Value::Blob(b) => SqlValue::Blob(b.to_vec()),
                        });
                    }
                    rows.push(MetadataRow::new(columns.to_vec(), values)?);
                }
                StepResult::Busy | StepResult::Sleep { .. } => {
                    return Err(Error::Database("database is busy".into()));
                }
                StepResult::Interrupt => {
                    return Err(budget_error()
                        .unwrap_or_else(|| Error::Database("query interrupted".into())));
                }
            }
        }
    }
}

#[cfg(test)]
mod diff {
    use super::*;

    fn same(a: &SqlValue, b: &SqlValue) -> bool {
        match (a, b) {
            (SqlValue::Real(x), SqlValue::Real(y)) => x.to_bits() == y.to_bits(),
            _ => a == b,
        }
    }

    /// Compare every table and view of `path`; returns (objects compared, rows, skipped views).
    fn compare(path: &Path) -> (usize, usize, Vec<String>) {
        let old = TursoDatabase::open(path).unwrap();
        let new = MetadataDatabase::open(path).unwrap();
        let names = old.tables().unwrap();
        assert_eq!(names, new.tables().unwrap(), "{}", path.display());
        let (mut objects, mut rows, mut skipped) = (0, 0, Vec::new());
        for name in &names {
            let expected = match old.table(name) {
                Ok(rows) => rows,
                Err(error) => {
                    let got = new.table(name);
                    eprintln!(
                        "  turso fails on {name}: {error}; new: {:?}",
                        got.as_ref().map(Vec::len).map_err(ToString::to_string)
                    );
                    skipped.push(format!("{name} (turso error)"));
                    continue;
                }
            };
            let actual = match new.table(name) {
                Ok(rows) => rows,
                Err(error) if error.kind() == crate::ErrorKind::Unsupported => {
                    eprintln!("  skipped {name}: {error}");
                    skipped.push(name.clone());
                    continue;
                }
                Err(error) => panic!("{}: {name}: {error}", path.display()),
            };
            assert_eq!(
                expected.len(),
                actual.len(),
                "{}: {name} row count",
                path.display()
            );
            for (i, (e, a)) in expected.iter().zip(&actual).enumerate() {
                assert_eq!(
                    e.columns(),
                    a.columns(),
                    "{}: {name} columns",
                    path.display()
                );
                let ok = e.values().len() == a.values().len()
                    && e.values().iter().zip(a.values()).all(|(x, y)| same(x, y));
                assert!(
                    ok,
                    "{}: {name} row {i}:\n turso {:?}\n new   {:?}",
                    path.display(),
                    e.values(),
                    a.values()
                );
            }
            objects += 1;
            rows += actual.len();
        }
        (objects, rows, skipped)
    }

    #[test]
    fn new_reader_matches_turso_on_fixtures_and_env_files() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut files: Vec<PathBuf> = [
        "tests/fixtures/duplicate-calibration.d/analysis.tdf",
        "tests/fixtures/lzf.d/analysis.tdf",
        "tests/fixtures/metadata.d/analysis.tdf",
        "tests/fixtures/synthetic.d/analysis.tdf",
        "tests/fixtures/tables.d/analysis.tdf",
        "tests/fixtures/tsf.d/analysis.tsf",
        "../reader-bruker/tests/fixtures/PXD036134_EV1106_frames_327-343.d/analysis.tdf",
        "../reader-bruker/tests/fixtures/PXD070049_Ultra_ddaPASEF_frames_7521-7536.d/analysis.tdf",
        "../reader-bruker/tests/fixtures/PXD039066_SCP_ddaPASEF_frames_12033-12049.d/analysis.tdf",
    ]
    .iter()
    .map(|f| root.join(f))
    .collect();
        if let Some(extra) = std::env::var_os("RAWBRIDGE_TDF_DIFF_FILES") {
            files.extend(std::env::split_paths(&extra));
        }
        let (mut total_objects, mut total_rows) = (0, 0);
        for file in &files {
            let started = Instant::now();
            let (objects, rows, skipped) = compare(file);
            eprintln!(
                "DIFF {}: {objects} objects, {rows} rows identical, skipped {skipped:?} ({:.1?})",
                file.display(),
                started.elapsed()
            );
            total_objects += objects;
            total_rows += rows;
        }
        eprintln!(
            "DIFF TOTAL: {} files, {total_objects} objects, {total_rows} rows identical",
            files.len()
        );
    }
}
