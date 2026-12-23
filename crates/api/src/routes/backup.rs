//! `/api/v1/backup`: a full copy of a SQLite database, for owners only (spec §9).

use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::HeaderValue;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS,
};
use axum::response::{IntoResponse, Response};
use chrono::NaiveDate;
use futures::Stream;
use gridflow_store::StoreError;
use serde::{Deserialize, Serialize};
use tokio::fs::File;
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::io::ReaderStream;
use utoipa::IntoParams;

use crate::AppState;
use crate::auth::extract::OwnerOnly;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiQuery;
use crate::reports::i18n::Lang;

/// The prefix of the private temporary directory each download is written to.
pub const TEMP_DIR_PREFIX: &str = "gridflow-backup-";

/// How often, and how many times, a temporary directory that could not be removed at once (a
/// file in it still open, as on Windows) is tried again in the background.
const RETRY_EVERY: Duration = Duration::from_millis(200);
const RETRIES: u32 = 300;

/// The query of the backup download.
#[derive(Debug, Clone, Default, Serialize, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct BackupQuery {
    /// The language of the file name: `es` or `en`. Defaults to the settings'
    /// `report_language`.
    #[param(value_type = Option<String>, example = "es")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<Lang>,
}

/// The suggested name of a backup made on `date`: `gridflow-respaldo-YYYY-MM-DD.db` in Spanish,
/// `gridflow-backup-YYYY-MM-DD.db` in English.
pub fn backup_file_name(lang: Lang, date: NaiveDate) -> String {
    let stem = match lang {
        Lang::Es => "gridflow-respaldo",
        Lang::En => "gridflow-backup",
    };
    format!("{stem}-{}.db", date.format("%Y-%m-%d"))
}

/// Downloads a complete copy of the business's SQLite database, the file the server keeps its
/// data in. Owners only.
///
/// The copy is one consistent snapshot, taken with SQLite's `VACUUM INTO` while other requests
/// keep writing: an operation recorded meanwhile is either wholly in it or not at all. It opens
/// in GridFlow as it is. The file is written to a private temporary directory, streamed, and
/// deleted when the download ends or the client goes away. It is named
/// `gridflow-respaldo-YYYY-MM-DD.db` / `gridflow-backup-YYYY-MM-DD.db` (today's date, in the
/// language of `lang`, else of the settings' `report_language`) and never cached
/// (`Cache-Control: no-store`).
///
/// One backup is made at a time, download included: another request waits up to 10 s for its turn
/// and then gets `503 server_busy` with a `Retry-After` header.
///
/// A server that keeps its data in PostgreSQL answers `409 backup_not_supported`: back it up
/// with `pg_dump -Fc` instead (see the README).
#[utoipa::path(
    get,
    path = "/backup",
    tag = "backup",
    security(("bearer" = [])),
    params(BackupQuery),
    responses(
        (status = 200, description = "The SQLite database file", content(("application/octet-stream"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`), or the server keeps its data in PostgreSQL (`backup_not_supported`)", body = ErrorBody),
        (status = 422, description = "`lang` is not `es` or `en`, or a parameter is unknown (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed, or the copy could not be written", body = ErrorBody),
        (status = 503, description = "Another backup is in progress; try again after the seconds of `Retry-After` (`server_busy`)", body = ErrorBody),
    )
)]
pub async fn download_backup(
    State(state): State<AppState>,
    _owner: OwnerOnly,
    ApiQuery(query): ApiQuery<BackupQuery>,
) -> Result<Response, ApiError> {
    let lang = match query.lang {
        Some(lang) => lang,
        None => Lang::from_key(&state.store.settings().await?.report_language).unwrap_or(Lang::Es),
    };
    let file_name = backup_file_name(lang, state.clock.today());
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{file_name}\""))
        .map_err(|_| ApiError::Backend(format!("backup file name {file_name:?}")))?;

    if !state.store.supports_backup() {
        return Err(ApiError::BackupNotSupported);
    }
    let permit = state.backup.acquire().await?;
    let area = TempArea::new()?;
    let target = area.path().join("backup.db");
    // On a task of its own, which goes on if the client hangs up, as the copy itself does: the
    // permit and the directory must outlive the copy.
    let store = state.store.clone();
    let copy = tokio::spawn(async move {
        let written = store.backup_to(&target).await;
        (written, target, area, permit)
    });
    let (written, target, area, permit) = copy
        .await
        .map_err(|error| ApiError::Backend(format!("the backup task failed: {error}")))?;
    match written {
        Ok(()) => {}
        Err(StoreError::Unsupported("backup")) => return Err(ApiError::BackupNotSupported),
        Err(error) => return Err(error.into()),
    }
    let file = File::open(&target).await.map_err(io_error)?;
    let length = file.metadata().await.map_err(io_error)?.len();
    let body = BackupBody {
        stream: Some(ReaderStream::new(file)),
        _area: area,
        _permit: permit,
    };

    Ok((
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            ),
            (CONTENT_DISPOSITION, disposition),
            (CONTENT_LENGTH, HeaderValue::from(length)),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
        ],
        Body::from_stream(body),
    )
        .into_response())
}

fn io_error(error: io::Error) -> ApiError {
    ApiError::Backend(format!("backup file: {error}"))
}

/// A private temporary directory (owner-only permissions where the platform has them, outside
/// any served path) that is deleted, with everything in it, when this is dropped: when the
/// download ends, when the client goes away, or when the request fails or is cancelled first.
#[derive(Debug)]
struct TempArea {
    path: PathBuf,
}

impl TempArea {
    fn new() -> Result<TempArea, ApiError> {
        let dir = tempfile::Builder::new()
            .prefix(TEMP_DIR_PREFIX)
            .tempdir()
            .map_err(|error| ApiError::Backend(format!("backup temporary directory: {error}")))?;
        Ok(TempArea { path: dir.keep() })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempArea {
    fn drop(&mut self) {
        if remove(&self.path) {
            return;
        }
        // A file in it is still open: on Windows a copy that a cancelled request is still
        // writing, or a read in flight when the client went away. Try again in the background,
        // on a detached thread rather than Tokio's blocking pool: a runtime waits for its
        // blocking tasks when it shuts down, and this retry must not hold up the embedded API's
        // stop or the app's exit.
        let path = std::mem::take(&mut self.path);
        drop(std::thread::spawn(move || {
            for _ in 0..RETRIES {
                std::thread::sleep(RETRY_EVERY);
                if remove(&path) {
                    return;
                }
            }
            tracing::warn!(path = %path.display(), "could not remove a backup temporary directory");
        }));
    }
}

/// Whether `path` is gone, removing it if it is there.
fn remove(path: &Path) -> bool {
    match std::fs::remove_dir_all(path) {
        Ok(()) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

/// The response body: the copy, read in chunks and never whole into memory. The file is closed
/// before its directory is removed, and only then may the next backup start (fields drop in
/// declaration order, `stream` first).
struct BackupBody {
    stream: Option<ReaderStream<File>>,
    _area: TempArea,
    _permit: OwnedSemaphorePermit,
}

impl Stream for BackupBody {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(stream) = self.stream.as_mut() else {
            return Poll::Ready(None);
        };
        let next = Pin::new(stream).poll_next(cx);
        if let Poll::Ready(None) = next {
            // Close the file as soon as it has been read.
            self.stream = None;
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_follow_the_language() {
        let date = NaiveDate::from_ymd_opt(2027, 3, 5).unwrap();
        assert_eq!(
            backup_file_name(Lang::Es, date),
            "gridflow-respaldo-2027-03-05.db"
        );
        assert_eq!(
            backup_file_name(Lang::En, date),
            "gridflow-backup-2027-03-05.db"
        );
    }

    #[test]
    fn temp_area_is_removed_on_drop() {
        let area = TempArea::new().unwrap();
        let path = area.path().to_path_buf();
        std::fs::write(path.join("backup.db"), b"copy").unwrap();
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(TEMP_DIR_PREFIX)
        );
        drop(area);
        assert!(!path.exists());
    }
}
