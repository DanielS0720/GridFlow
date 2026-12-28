//! Copies of the database: the automatic backup before pending migrations run (spec §12.1) and
//! the owner's backup download (spec §9), both made by [`vacuum_into`].
//!
//! Neither the log nor an error says in which folder a copy is, as that path often holds the name
//! of the person: the automatic backup is next to the database, and the log gives its file name.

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
        .ok_or_else(|| StoreError::Backend("the database path has no file name".to_owned()))?
        .to_os_string();
    file_name.push(format!(
        ".backup-v{current}-{}.db",
        Utc::now().format(STAMP_FORMAT)
    ));
    let target = path.with_file_name(&file_name);
    vacuum_into(pool, &target).await?;
    tracing::info!(
        backup = %file_name.display(),
        version = current,
        "backed up the database, in its own folder, before applying pending migrations"
    );
    Ok(Some(target))
}

/// Writes a complete copy of the database behind `pool` to `target` with `VACUUM INTO`.
///
/// The copy is one consistent snapshot: `VACUUM INTO` reads the source inside a single read
/// transaction, so writes committed by other connections while it runs are either wholly in the
/// copy or wholly absent. It works for in-memory databases too. A `target` that already exists is
/// refused and left untouched, and a partial copy left by a failure is removed.
pub async fn vacuum_into(pool: &SqlitePool, target: &Path) -> Result<(), StoreError> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let target_text = target.to_str().ok_or_else(|| {
        StoreError::Backend(format!("the path of backup {name:?} is not valid UTF-8"))
    })?;
    // `VACUUM INTO` refuses an existing non-empty file. Checking first keeps the cleanup below
    // from ever deleting a file this call did not create.
    if target.exists() {
        return Err(StoreError::Backend(format!(
            "backup file {name:?} already exists"
        )));
    }
    if let Err(error) = sqlx::query("VACUUM INTO ?")
        .bind(target_text)
        .execute(pool)
        .await
    {
        // A failure can leave a partial copy behind; it must not pass for a usable backup.
        let _ = std::fs::remove_file(target);
        // SQLite can name the file it could not open, with its folder.
        let detail = error.to_string().replace(target_text, &name);
        return Err(StoreError::Backend(detail));
    }
    Ok(())
}

/// The highest migration version recorded as applied (successfully or not), or `None` for a
/// database that was never migrated.
pub(crate) async fn highest_applied_version(pool: &SqlitePool) -> Result<Option<i64>, StoreError> {
    if !has_migrations_table(pool).await? {
        return Ok(None);
    }
    sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(pool)
        .await
        .map_err(backend)
}

async fn has_migrations_table(pool: &SqlitePool) -> Result<bool, StoreError> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await
    .map_err(backend)
}

/// The versions of the migrations that were applied successfully. Empty when the database has
/// never been migrated, in which case the bookkeeping table does not exist yet.
async fn applied_versions(pool: &SqlitePool) -> Result<Vec<i64>, StoreError> {
    if !has_migrations_table(pool).await? {
        return Ok(Vec::new());
    }
    sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success = 1")
        .fetch_all(pool)
        .await
        .map_err(backend)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use uuid::Uuid;

    use super::*;

    fn scratch_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gridflow-vacuum-into-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    async fn file_pool(path: &Path) -> SqlitePool {
        let options = SqliteConnectOptions::from_str("sqlite://")
            .unwrap()
            .filename(path)
            .create_if_missing(true);
        SqlitePoolOptions::new()
            .connect_with(options)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn vacuum_into_refuses_an_existing_target() {
        let dir = scratch_dir();
        let pool = file_pool(&dir.join("source.db")).await;
        let target = dir.join("existing.db");
        std::fs::write(&target, b"not a database").unwrap();
        let outcome = vacuum_into(&pool, &target).await;
        assert!(
            matches!(&outcome, Err(StoreError::Backend(message)) if message.contains("already exists")),
            "{outcome:?}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"not a database");
        pool.close().await;
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn a_failed_copy_does_not_say_its_folder() {
        let dir = scratch_dir();
        let pool = file_pool(&dir.join("source.db")).await;
        std::fs::write(dir.join("taken.db"), b"a file").unwrap();
        for target in ["taken.db", "missing-folder/copy.db"] {
            let error = vacuum_into(&pool, &dir.join(target)).await.unwrap_err();
            let message = error.to_string();
            let folder = dir.file_name().unwrap().to_str().unwrap();
            assert!(!message.contains(folder), "{message}");
        }
        pool.close().await;
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn vacuum_into_copies_a_file_database() {
        let dir = scratch_dir();
        let pool = file_pool(&dir.join("source.db")).await;
        sqlx::raw_sql(
            "CREATE TABLE notes (body TEXT NOT NULL); INSERT INTO notes VALUES ('kept');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let target = dir.join("copy.db");
        vacuum_into(&pool, &target).await.unwrap();
        pool.close().await;
        let copy = file_pool(&target).await;
        let body: String = sqlx::query_scalar("SELECT body FROM notes")
            .fetch_one(&copy)
            .await
            .unwrap();
        assert_eq!(body, "kept");
        copy.close().await;
        std::fs::remove_dir_all(&dir).ok();
    }
}
