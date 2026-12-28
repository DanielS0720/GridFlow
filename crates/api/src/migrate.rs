//! Moving a business from a local SQLite file to a PostgreSQL server (spec §9): a backup of the
//! file, an exact copy of every row in one transaction, and a check that the copy reads back
//! identical and gives identical reports. The SQLite file is only ever read.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::{Datelike, NaiveDate, Utc};
use gridflow_store::transfer::{
    Cell, DATE_TEXT_FORMAT, SESSIONS_TABLE, TABLES, TableRows, row_cmp,
};
use gridflow_store::{Store, StoreError};
use gridflow_store_postgres::PgStore;
use gridflow_store_postgres::transfer::{self as pg_transfer, TargetState};
use gridflow_store_sqlite::transfer as sqlite_transfer;
use gridflow_store_sqlite::{LATEST_SCHEMA_VERSION, SqliteStore};
use thiserror::Error;

use crate::clock::{Clock, FixedClock, SystemClock};
use crate::config::redact_url_password;
use crate::error::ApiError;
use crate::reports::i18n::Lang;
use crate::reports::query::{Compare, PeriodKind, ReportQuery};
use crate::routes::reports::bundle::json_reports;
use crate::{AppState, BackupLimiter, LoginLimiter, RenderLimiter, SetupGate, TrustedProxies};

/// The infix of the backup the migration makes of the SQLite file before it copies anything:
/// `<file>.backup-before-postgres-<YYYYMMDDTHHMMSSZ>.db`, next to the file.
pub const BACKUP_INFIX: &str = ".backup-before-postgres-";

const STAMP_FORMAT: &str = "%Y%m%dT%H%M%SZ";

/// What a migration did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationSummary {
    /// The SQLite file that was copied.
    pub source: PathBuf,
    /// The backup made of it before the copy.
    pub source_backup: PathBuf,
    /// The PostgreSQL URL, with its password hidden.
    pub target: String,
    /// The schema version of both databases.
    pub schema_version: i64,
    /// Every copied table with its row count, in copy order.
    pub tables: Vec<(String, u64)>,
    /// The sessions of the SQLite file, which are never copied.
    pub sessions_skipped: u64,
    /// The fiscal years whose reports were compared.
    pub years_checked: Vec<i32>,
}

impl fmt::Display for MigrationSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Migrated {}", self.source.display())?;
        writeln!(f, "     to {}", self.target)?;
        writeln!(f, "Schema version: {}", self.schema_version)?;
        writeln!(
            f,
            "Backup of the SQLite file: {}",
            self.source_backup.display()
        )?;
        writeln!(f, "Rows copied:")?;
        let width = self
            .tables
            .iter()
            .map(|(table, _)| table.len())
            .max()
            .unwrap_or(0);
        for (table, rows) in &self.tables {
            writeln!(f, "  {table:<width$}  {rows}")?;
        }
        writeln!(
            f,
            "Sessions not copied: {} (every user signs in again with the same password)",
            self.sessions_skipped
        )?;
        if self.years_checked.is_empty() {
            write!(
                f,
                "Every row reads back identical; there are no journal entries to compare reports for"
            )
        } else {
            let years = self
                .years_checked
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            write!(
                f,
                "Every row reads back identical, and the nine reports are identical for the fiscal years {years}"
            )
        }
    }
}

/// Where a migration is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrateProgress {
    /// Checking the PostgreSQL database and creating its schema.
    PreparingTarget,
    /// Backing up the SQLite file.
    BackingUp,
    /// One table was copied (not committed yet).
    Copying {
        table: &'static str,
        rows: usize,
        done_tables: usize,
        total_tables: usize,
    },
    /// Reading the copy back and comparing reports.
    Verifying,
    Done,
}

impl fmt::Display for MigrateProgress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MigrateProgress::PreparingTarget => write!(f, "Preparing the PostgreSQL database..."),
            MigrateProgress::BackingUp => write!(f, "Backing up the SQLite file..."),
            MigrateProgress::Copying {
                table,
                rows,
                done_tables,
                total_tables,
            } => write!(
                f,
                "Copied {table} ({rows} rows) [{done_tables}/{total_tables}]"
            ),
            MigrateProgress::Verifying => write!(f, "Verifying the copy..."),
            MigrateProgress::Done => write!(f, "Done."),
        }
    }
}

/// Why a migration failed. No message ever contains the PostgreSQL password.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MigrateError {
    #[error("the SQLite database file does not exist")]
    SourceMissing,
    #[error(
        "the SQLite file is not a GridFlow database that has been set up: open it with GridFlow \
         and complete the first-run setup first"
    )]
    SourceNotInitialized,
    #[error("{}", source_schema_message(*found, *expected))]
    SourceSchema { found: i64, expected: i64 },
    #[error("the target must be a PostgreSQL URL (postgres://user:password@host/database)")]
    NotPostgres,
    #[error(
        "the PostgreSQL database is not empty; nothing was written to it: migrate into a new \
         database or an empty GridFlow one"
    )]
    TargetNotEmpty,
    #[error(
        "another program is using the PostgreSQL database, so nothing was copied: close it and \
         try again"
    )]
    TargetInUse,
    #[error("the data cannot be copied exactly, so nothing was copied: {0}")]
    Inexact(String),
    #[error(
        "the copy in PostgreSQL does not match the SQLite database ({0}). The rows were \
         committed to PostgreSQL: empty that database before trying again. The SQLite file is \
         unchanged and is still the one to use"
    )]
    Mismatch(String),
    #[error("cannot read the SQLite database: {0}")]
    Source(String),
    #[error("PostgreSQL failed: {0}")]
    Target(String),
    #[error("cannot back up the SQLite file, so nothing was copied: {0}")]
    Backup(String),
}

fn source_schema_message(found: i64, expected: i64) -> String {
    if found > expected {
        format!(
            "the SQLite database is at schema version {found}, newer than this GridFlow's \
             {expected}: run the migration with the version of GridFlow that wrote it"
        )
    } else {
        format!(
            "the SQLite database is at schema version {found} and this GridFlow needs {expected}: \
             open this database once with this version of GridFlow (the app or gridflow-api), \
             which upgrades it after a backup, then run the migration again"
        )
    }
}

impl MigrateError {
    /// A stable machine-readable code.
    pub fn code(&self) -> &'static str {
        match self {
            MigrateError::SourceMissing => "source_missing",
            MigrateError::SourceNotInitialized => "source_not_initialized",
            MigrateError::SourceSchema { .. } => "source_schema",
            MigrateError::NotPostgres => "not_postgres",
            MigrateError::TargetNotEmpty => "target_not_empty",
            MigrateError::TargetInUse => "target_in_use",
            MigrateError::Inexact(_) => "inexact",
            MigrateError::Mismatch(_) => "mismatch",
            MigrateError::Source(_) => "source",
            MigrateError::Target(_) => "target",
            MigrateError::Backup(_) => "backup",
        }
    }
}

/// The parts of a PostgreSQL URL that are secret: the password of the userinfo, raw and
/// percent-decoded, and the value of any `password` query parameter. Messages from the database
/// driver go through [`Secrets::hide`] before they reach a [`MigrateError`].
struct Secrets(Vec<String>);

impl Secrets {
    fn of(url: &str) -> Secrets {
        let mut secrets = Vec::new();
        if let Some((_, rest)) = url.split_once("://") {
            // The userinfo ends at the last `@` of the authority, which ends at the first `/`,
            // `?` or `#`. A password with an unencoded `/`, `?` or `#` cuts the authority short,
            // so the last `@` before any `?` is taken as a second guess: hiding too much is
            // harmless, hiding too little is not.
            let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
            let before_query = &rest[..rest.find('?').unwrap_or(rest.len())];
            for part in [authority, before_query] {
                if let Some(at) = part.rfind('@')
                    && let Some((_, password)) = part[..at].split_once(':')
                {
                    secrets.push(password.to_owned());
                    secrets.push(percent_decode(password));
                }
            }
        }
        if let Some((_, query)) = url.split_once('?') {
            for pair in query.split('&') {
                if let Some((key, value)) = pair.split_once('=')
                    && key.eq_ignore_ascii_case("password")
                {
                    secrets.push(value.to_owned());
                    secrets.push(percent_decode(value));
                }
            }
        }
        secrets.retain(|secret| !secret.is_empty());
        // Longest first, so a secret that contains another is hidden whole.
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        secrets.dedup();
        Secrets(secrets)
    }

    fn hide(&self, message: impl fmt::Display) -> String {
        let mut message = message.to_string();
        for secret in &self.0 {
            message = message.replace(secret.as_str(), "***");
        }
        message
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[index], hex) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                index += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn is_postgres_url(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("postgres:") || lower.starts_with("postgresql:")
}

/// The detail of a report error: unlike an HTTP answer, it may carry a backend's message, since
/// it only reaches the person who runs the migration.
fn api_detail(error: ApiError) -> String {
    match error {
        ApiError::Backend(detail) => detail,
        other => other.to_string(),
    }
}

/// Copies the GridFlow business in the SQLite file `sqlite_path` into the PostgreSQL database
/// `pg_url`, which must be new or an empty GridFlow database.
///
/// In order: the URL must be a PostgreSQL one; the SQLite file is opened read-only and must be a
/// set-up business at this build's schema version (it is never upgraded here); the target is
/// checked to be empty and given the GridFlow schema, which must have the same tables and
/// columns; the SQLite file is backed up next to itself; every table but the sessions is copied
/// in one PostgreSQL transaction, with no value changed on the way; then the copy is read back
/// and compared row by row, and the nine JSON reports of every fiscal year with journal entries
/// are compared between the two databases. A refusal before the copy writes nothing anywhere
/// (and makes no backup); a failure during the copy commits nothing.
pub async fn sqlite_to_postgres(
    sqlite_path: &Path,
    pg_url: &str,
    progress: &(dyn Fn(MigrateProgress) + Send + Sync),
) -> Result<MigrationSummary, MigrateError> {
    let secrets = Secrets::of(pg_url);
    let target_err = |error: StoreError| target_error(error, &secrets);
    let source_err = |error: StoreError| MigrateError::Source(secrets.hide(error));

    if !is_postgres_url(pg_url) {
        return Err(MigrateError::NotPostgres);
    }

    let source = match SqliteStore::open_read_only(sqlite_path).await {
        Ok(store) => store,
        Err(StoreError::NotFound) => return Err(MigrateError::SourceMissing),
        Err(error) => return Err(source_err(error)),
    };
    let schema_version = match sqlite_transfer::schema_version(&source)
        .await
        .map_err(source_err)?
    {
        None => return Err(MigrateError::SourceNotInitialized),
        Some(version) if version != LATEST_SCHEMA_VERSION => {
            return Err(MigrateError::SourceSchema {
                found: version,
                expected: LATEST_SCHEMA_VERSION,
            });
        }
        Some(version) => version,
    };
    if !source.is_initialized().await.map_err(source_err)? {
        return Err(MigrateError::SourceNotInitialized);
    }

    progress(MigrateProgress::PreparingTarget);
    if pg_transfer::probe(pg_url).await.map_err(target_err)? == TargetState::NotEmpty {
        return Err(MigrateError::TargetNotEmpty);
    }
    let target = pg_transfer::connect(pg_url).await.map_err(target_err)?;
    same_tables(&source, &target, &secrets).await?;

    progress(MigrateProgress::BackingUp);
    let source_backup = backup_path(sqlite_path)?;
    source
        .backup_to(&source_backup)
        .await
        .map_err(|error| MigrateError::Backup(secrets.hide(error)))?;

    let rows = sqlite_transfer::read_all(&source)
        .await
        .map_err(source_err)?;
    let sessions_skipped = sqlite_transfer::count_sessions(&source)
        .await
        .map_err(source_err)?;
    let done = AtomicUsize::new(0);
    let total_tables = rows.len();
    let on_table = |table: &'static str, count: usize| {
        let done_tables = done.fetch_add(1, Ordering::SeqCst) + 1;
        progress(MigrateProgress::Copying {
            table,
            rows: count,
            done_tables,
            total_tables,
        });
    };
    pg_transfer::copy_all(&target, &rows, &on_table)
        .await
        .map_err(|error| match error {
            StoreError::Invalid(message) => MigrateError::Inexact(secrets.hide(message)),
            StoreError::Conflict(pg_transfer::TARGET_NOT_EMPTY) => MigrateError::TargetNotEmpty,
            other => target_err(other),
        })?;

    progress(MigrateProgress::Verifying);
    let years = verify(&source, target, &rows, &secrets)
        .await
        .map_err(after_commit)?;
    progress(MigrateProgress::Done);

    Ok(MigrationSummary {
        source: sqlite_path.to_path_buf(),
        source_backup,
        target: redact_url_password(pg_url),
        schema_version,
        tables: rows
            .iter()
            .map(|table| (table.table.to_owned(), table.rows.len() as u64))
            .collect(),
        sessions_skipped,
        years_checked: years,
    })
}

/// Reads the committed copy back and compares it, rows and reports, with the source. Returns
/// the fiscal years whose reports were compared.
async fn verify(
    source: &SqliteStore,
    target: PgStore,
    rows: &[TableRows],
    secrets: &Secrets,
) -> Result<Vec<i32>, MigrateError> {
    let copied = pg_transfer::read_all(&target)
        .await
        .map_err(|error| target_error(error, secrets))?;
    compare_rows(rows, &copied)?;
    let years = fiscal_years(source, rows)
        .await
        .map_err(|error| MigrateError::Source(secrets.hide(error)))?;
    compare_reports(source.clone(), target, &years, secrets).await?;
    Ok(years)
}

/// What to add to an error raised once the rows are committed to PostgreSQL.
const AFTER_COMMIT: &str = "; the rows were already committed to PostgreSQL: empty that \
                            database before trying again. The SQLite file is unchanged and is \
                            still the one to use";

/// A failure after the commit leaves the rows in PostgreSQL, and its message must say so.
/// [`MigrateError::Mismatch`] already does.
fn after_commit(error: MigrateError) -> MigrateError {
    match error {
        MigrateError::Source(message) => MigrateError::Source(format!("{message}{AFTER_COMMIT}")),
        MigrateError::Target(message) => MigrateError::Target(format!("{message}{AFTER_COMMIT}")),
        MigrateError::TargetInUse => MigrateError::Target(format!(
            "another program is using the database{AFTER_COMMIT}"
        )),
        other => other,
    }
}

/// A failure of the target. A lock that was waited for too long has its own message.
fn target_error(error: StoreError, secrets: &Secrets) -> MigrateError {
    match error {
        StoreError::Conflict(pg_transfer::TARGET_IN_USE) => MigrateError::TargetInUse,
        other => MigrateError::Target(secrets.hide(other)),
    }
}

/// [`target_error`] for a report read from the target. It is computed as a server does, so a lock
/// that was waited for too long comes as the text of an internal error.
fn report_error(error: ApiError, secrets: &Secrets) -> MigrateError {
    let detail = api_detail(error);
    if detail.starts_with(gridflow_store_postgres::LOCK_TIMED_OUT) {
        return MigrateError::TargetInUse;
    }
    MigrateError::Target(secrets.hide(detail))
}

fn backup_path(path: &Path) -> Result<PathBuf, MigrateError> {
    let mut name = path
        .file_name()
        .ok_or_else(|| MigrateError::Backup("the SQLite path has no file name".to_owned()))?
        .to_os_string();
    name.push(format!(
        "{BACKUP_INFIX}{}.db",
        Utc::now().format(STAMP_FORMAT)
    ));
    Ok(path.with_file_name(name))
}

/// Both engines must have exactly the copied tables plus the sessions, with the same column
/// names, or some data would be left behind or have nowhere to go.
async fn same_tables(
    source: &SqliteStore,
    target: &PgStore,
    secrets: &Secrets,
) -> Result<(), MigrateError> {
    let mut expected: Vec<String> = TABLES.iter().map(|table| (*table).to_owned()).collect();
    expected.push(SESSIONS_TABLE.to_owned());
    expected.sort();
    let in_sqlite = sqlite_transfer::table_names(source)
        .await
        .map_err(|error| MigrateError::Source(secrets.hide(error)))?;
    if in_sqlite != expected {
        return Err(MigrateError::Inexact(format!(
            "the SQLite tables are not GridFlow's: {}",
            difference(&in_sqlite, &expected)
        )));
    }
    let in_postgres = pg_transfer::table_names(target)
        .await
        .map_err(|error| target_error(error, secrets))?;
    if in_postgres != expected {
        return Err(MigrateError::Inexact(format!(
            "the PostgreSQL tables are not GridFlow's: {}",
            difference(&in_postgres, &expected)
        )));
    }
    for table in TABLES {
        let sqlite_columns = sqlite_transfer::column_names(source, table)
            .await
            .map_err(|error| MigrateError::Source(secrets.hide(error)))?;
        let pg_columns: Vec<String> = pg_transfer::column_types(target, table)
            .await
            .map_err(|error| MigrateError::Target(secrets.hide(error)))?
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let mut sqlite_sorted = sqlite_columns.clone();
        sqlite_sorted.sort();
        let mut pg_sorted = pg_columns;
        pg_sorted.sort();
        if sqlite_sorted != pg_sorted {
            return Err(MigrateError::Inexact(format!(
                "the columns of {table} differ between SQLite and PostgreSQL: {}",
                difference(&sqlite_sorted, &pg_sorted)
            )));
        }
    }
    Ok(())
}

/// What is in one list and not the other, for an error message.
fn difference(found: &[String], expected: &[String]) -> String {
    let found: BTreeSet<&String> = found.iter().collect();
    let expected: BTreeSet<&String> = expected.iter().collect();
    let extra: Vec<&str> = found
        .difference(&expected)
        .map(|name| name.as_str())
        .collect();
    let missing: Vec<&str> = expected
        .difference(&found)
        .map(|name| name.as_str())
        .collect();
    format!(
        "unexpected [{}], missing [{}]",
        extra.join(", "),
        missing.join(", ")
    )
}

/// The copy must hold exactly the source's rows, table by table, whatever their order.
fn compare_rows(source: &[TableRows], copied: &[TableRows]) -> Result<(), MigrateError> {
    for table in source {
        let copy = copied
            .iter()
            .find(|copy| copy.table == table.table)
            .ok_or_else(|| MigrateError::Mismatch(format!("{} was not read back", table.table)))?;
        if copy.rows.len() != table.rows.len() {
            return Err(MigrateError::Mismatch(format!(
                "{} has {} rows in SQLite and {} in PostgreSQL",
                table.table,
                table.rows.len(),
                copy.rows.len()
            )));
        }
        let mut positions = Vec::with_capacity(table.columns.len());
        for column in &table.columns {
            let position = copy
                .columns
                .iter()
                .position(|name| name == column)
                .ok_or_else(|| {
                    MigrateError::Mismatch(format!("{}.{column} was not read back", table.table))
                })?;
            positions.push(position);
        }
        let mut expected: Vec<&Vec<Cell>> = table.rows.iter().collect();
        expected.sort_by(|a, b| row_cmp(a, b));
        let mut actual: Vec<Vec<Cell>> = copy
            .rows
            .iter()
            .map(|row| positions.iter().map(|&index| row[index].clone()).collect())
            .collect();
        actual.sort_by(|a, b| row_cmp(a, b));
        if let Some(index) = (0..expected.len()).find(|&index| *expected[index] != actual[index]) {
            let column = table
                .columns
                .iter()
                .zip(expected[index].iter().zip(&actual[index]))
                .find(|(_, (a, b))| a != b)
                .map_or("?", |(name, _)| name.as_str());
            return Err(MigrateError::Mismatch(format!(
                "a row of {} differs in {column}",
                table.table
            )));
        }
    }
    Ok(())
}

/// Every fiscal year from the one of the first journal entry to the one of the last.
async fn fiscal_years(source: &SqliteStore, rows: &[TableRows]) -> Result<Vec<i32>, StoreError> {
    let Some(entries) = rows.iter().find(|table| table.table == "journal_entries") else {
        return Ok(Vec::new());
    };
    let Some(column) = entries.columns.iter().position(|name| name == "entry_date") else {
        return Ok(Vec::new());
    };
    let mut dates = Vec::with_capacity(entries.rows.len());
    for row in &entries.rows {
        if let Cell::Text(text) = &row[column] {
            let date = NaiveDate::parse_from_str(text, DATE_TEXT_FORMAT).map_err(|error| {
                StoreError::Backend(format!("stored date {text:?} is invalid: {error}"))
            })?;
            dates.push(date);
        }
    }
    let (Some(first), Some(last)) = (dates.iter().min(), dates.iter().max()) else {
        return Ok(Vec::new());
    };
    let start_month = source.settings().await?.fiscal_year_start_month;
    let fiscal_year = |date: &NaiveDate| {
        if date.month() >= start_month {
            date.year()
        } else {
            date.year() - 1
        }
    };
    Ok((fiscal_year(first)..=fiscal_year(last)).collect())
}

/// The nine JSON reports of every year in `years`, read from each database with the same
/// "today", must be equal value for value.
async fn compare_reports(
    source: SqliteStore,
    target: PgStore,
    years: &[i32],
    secrets: &Secrets,
) -> Result<(), MigrateError> {
    let clock: Arc<dyn Clock> = Arc::new(FixedClock(SystemClock.today()));
    let state = |store: Arc<dyn Store>| AppState {
        store,
        fx: None,
        clock: Arc::clone(&clock),
        render: RenderLimiter::default(),
        backup: BackupLimiter::default(),
        login: LoginLimiter::default(),
        trusted_proxies: TrustedProxies::default(),
        setup: SetupGate::Open,
    };
    let sqlite_state = state(Arc::new(source));
    let pg_state = state(Arc::new(target));
    for &year in years {
        let query = ReportQuery {
            period: Some(PeriodKind::Year),
            year: Some(year),
            compare: Some(Compare::None),
            lang: Some(Lang::Es),
            ..ReportQuery::default()
        };
        let expected = json_reports(&sqlite_state, query.clone())
            .await
            .map_err(|error| MigrateError::Source(secrets.hide(api_detail(error))))?;
        let actual = json_reports(&pg_state, query)
            .await
            .map_err(|error| report_error(error, secrets))?;
        for (name, report) in &expected {
            if actual.get(name) != Some(report) {
                return Err(MigrateError::Mismatch(format!("{name} {year}")));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_hidden_raw_and_decoded() {
        let secrets = Secrets::of("postgres://user:p%40ss@host:5432/db?password=other");
        assert_eq!(
            secrets.hide("bad p%40ss, p@ss and other here"),
            "bad ***, *** and *** here"
        );
        let secrets = Secrets::of("postgres://user@host/db");
        assert_eq!(secrets.hide("user@host"), "user@host");
        let secrets = Secrets::of("postgres://user:pa%40ss@host/db?application_name=a@b");
        assert_eq!(secrets.hide("pa%40ss and pa@ss"), "*** and ***");
        let secrets = Secrets::of("postgres://user:pa%2Fs@host/db?options=x@y&sslmode=disable");
        assert_eq!(secrets.hide("pa%2Fs pa/s"), "*** ***");
        let secrets = Secrets::of("postgres://user:pa/ss@host/db?x=@");
        assert_eq!(secrets.hide("pa/ss"), "***");
    }

    #[test]
    fn errors_after_the_commit_say_the_rows_stay() {
        let secrets = Secrets::of("postgres://user@host/db");
        let backend = |detail: String| report_error(ApiError::Backend(detail), &secrets);
        let waited = backend(format!("{}55P03", gridflow_store_postgres::LOCK_TIMED_OUT));
        assert_eq!(waited, MigrateError::TargetInUse);
        let in_use = after_commit(waited).to_string();
        assert!(in_use.contains("another program is using"), "{in_use}");
        assert!(!in_use.contains("nothing was copied"), "{in_use}");
        for error in [
            after_commit(MigrateError::Source("disk".to_owned())),
            after_commit(backend("gone".to_owned())),
            after_commit(MigrateError::TargetInUse),
            MigrateError::Mismatch("vat 2027".to_owned()),
        ] {
            let message = error.to_string();
            assert!(message.contains("committed to PostgreSQL"), "{message}");
            assert!(message.contains("empty that database"), "{message}");
            assert!(message.contains("still the one to use"), "{message}");
        }
        assert_eq!(
            after_commit(MigrateError::TargetNotEmpty),
            MigrateError::TargetNotEmpty
        );
    }

    #[test]
    fn only_postgres_urls_are_targets() {
        for url in ["postgres://u@h/d", "postgresql://u@h/d", "POSTGRES://u@h/d"] {
            assert!(is_postgres_url(url), "{url}");
        }
        for url in ["sqlite://gridflow.db", "mysql://u@h/d", "", "gridflow.db"] {
            assert!(!is_postgres_url(url), "{url}");
        }
    }

    #[test]
    fn rows_compare_in_any_order_and_column_order() {
        let source = vec![TableRows {
            table: "settings",
            columns: vec!["a".to_owned(), "b".to_owned()],
            rows: vec![
                vec![Cell::Integer(2), Cell::Text("y".to_owned())],
                vec![Cell::Integer(1), Cell::Text("x".to_owned())],
            ],
        }];
        let mut copied = vec![TableRows {
            table: "settings",
            columns: vec!["b".to_owned(), "a".to_owned()],
            rows: vec![
                vec![Cell::Text("x".to_owned()), Cell::Integer(1)],
                vec![Cell::Text("y".to_owned()), Cell::Integer(2)],
            ],
        }];
        assert_eq!(compare_rows(&source, &copied), Ok(()));
        copied[0].rows[1][1] = Cell::Integer(3);
        assert_eq!(
            compare_rows(&source, &copied),
            Err(MigrateError::Mismatch(
                "a row of settings differs in a".to_owned()
            ))
        );
        copied[0].rows.pop();
        assert!(matches!(
            compare_rows(&source, &copied),
            Err(MigrateError::Mismatch(message)) if message.contains("2 rows in SQLite and 1")
        ));
    }

    #[test]
    fn an_outdated_source_is_told_how_to_upgrade() {
        let message = MigrateError::SourceSchema {
            found: 11,
            expected: 12,
        }
        .to_string();
        assert!(
            message.contains(
                "open this database once with this version of GridFlow (the app or \
                 gridflow-api), which upgrades it after a backup, then run the migration again"
            ),
            "{message}"
        );
    }
}
