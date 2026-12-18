//! Automatic backup of a database file before pending migrations run (spec §12.1).

use std::path::{Path, PathBuf};

use chrono::Utc;
use gridflow_store::StoreError;
use sqlx::SqlitePool;

use crate::{MIGRATOR, backend};

const STAMP_FORMAT: &str = "%Y%m%dT%H%M%SZ";

/// Copies the database to `<file>.backup-v<current>-<YYYYMMDDTHHMMSSZ>.db` next to it when it
/// already has applied migrations and the embedded migrator knows versions it has not applied yet.
///
/// Returns the backup path, or `None` when nothing needed backing up: an in-memory database, a
/// file that is new (no migration applied yet) or a file that is already up to date. The caller
/// must run the migrations only after this returns, and not at all if it fails. A failed copy is
/// removed, and a backup file that already exists is never overwritten or removed.
pub async fn backup_before_migrating(
    pool: &SqlitePool,
    path: &Path,
) -> Result<Option<PathBuf>, StoreError> {
    if path == Path::new(":memory:") || !path.is_file() {
        return Ok(None);
    }
    let applied = applied_versions(pool).await?;
    let Some(current) = applied.iter().copied().max() else {
        return Ok(None);
    };
    let pending = MIGRATOR
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
        .any(|migration| !applied.contains(&migration.version));
    if !pending {
        return Ok(None);
    }

    let mut file_name = path
        .file_name()
        .ok_or_else(|| StoreError::Backend(format!("database path {path:?} has no file name")))?
        .to_os_string();
    file_name.push(format!(
        ".backup-v{current}-{}.db",
        Utc::now().format(STAMP_FORMAT)
    ));
    let target = path.with_file_name(file_name);
    let target_text = target
        .to_str()
        .ok_or_else(|| StoreError::Backend(format!("backup path {target:?} is not valid UTF-8")))?;
    // `VACUUM INTO` refuses an existing non-empty file. Checking first keeps the cleanup below
    // from ever deleting a file this call did not create.
    if target.exists() {
        return Err(StoreError::Backend(format!(
            "backup file {target:?} already exists"
        )));
    }
    if let Err(error) = sqlx::query("VACUUM INTO ?")
        .bind(target_text)
        .execute(pool)
        .await
    {
        // A failure can leave a partial copy behind; it must not pass for a usable backup.
        let _ = std::fs::remove_file(&target);
        return Err(backend(error));
    }
    tracing::info!(
        backup = %target.display(),
        version = current,
        "backed up the database before applying pending migrations"
    );
    Ok(Some(target))
}

/// The versions of the migrations that were applied successfully. Empty when the database has
/// never been migrated, in which case the bookkeeping table does not exist yet.
async fn applied_versions(pool: &SqlitePool) -> Result<Vec<i64>, StoreError> {
    let has_table: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await
    .map_err(backend)?;
    if !has_table {
        return Ok(Vec::new());
    }
    sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success = 1")
        .fetch_all(pool)
        .await
        .map_err(backend)
}
