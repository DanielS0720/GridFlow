//! `/api/v1/backup`: a full copy of a SQLite database, for owners only (spec §9).

use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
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
use tokio::time::Instant;
use tokio_util::io::ReaderStream;
use utoipa::IntoParams;

use crate::AppState;
use crate::auth::extract::OwnerOnly;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiQuery;
use crate::reports::i18n::Lang;
use crate::temp_area::TempArea;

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
/// and then gets `503 server_busy` with a `Retry-After` header. A download may take as long as it
/// needs while it keeps advancing, at about 5 KB per second or more. If the client takes nothing
/// for 5 minutes, the server gives it up and the next backup can start; the client gets less than
/// `Content-Length` and a closed connection when it reads again.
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
    let target = area.copy();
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
    let download = Download {
        stream: ReaderStream::new(file),
        _area: area,
        _permit: permit,
    };
    let body = BackupBody::new(download, state.backup.stall());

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

/// The copy on its way to the client. The file is closed before its directory is removed, and only
/// then may the next backup start (fields drop in declaration order).
struct Download {
    stream: ReaderStream<File>,
    _area: TempArea,
    _permit: OwnedSemaphorePermit,
}

struct Progress {
    /// `None` once the copy was read to its end, failed, or was given up.
    download: Option<Download>,
    given_up: bool,
    /// When the server last asked for a piece of the copy, which it does as the client takes the
    /// ones before.
    asked: Instant,
}

/// The response body: the copy, read in chunks and never whole into memory.
///
/// The server stops asking for pieces while the client takes none, so nothing here would run
/// again to notice it: [`give_up_when_stalled`] watches from a task of its own.
struct BackupBody {
    progress: Arc<Mutex<Progress>>,
}

impl BackupBody {
    /// Sends `download`, and gives it up once the client takes nothing for `stall`.
    fn new(download: Download, stall: Duration) -> BackupBody {
        let progress = Arc::new(Mutex::new(Progress {
            download: Some(download),
            given_up: false,
            asked: Instant::now(),
        }));
        tokio::spawn(give_up_when_stalled(Arc::downgrade(&progress), stall));
        BackupBody { progress }
    }
}

fn lock(progress: &Mutex<Progress>) -> MutexGuard<'_, Progress> {
    progress.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Drops the download, with its copy and its turn, when no piece was asked for during `stall`.
/// Ends when the body is dropped or the download ends.
async fn give_up_when_stalled(progress: Weak<Mutex<Progress>>, stall: Duration) {
    loop {
        let left = {
            let Some(progress) = progress.upgrade() else {
                return;
            };
            let mut now = lock(&progress);
            if now.download.is_none() {
                return;
            }
            let left = stall.saturating_sub(now.asked.elapsed());
            if left.is_zero() {
                now.given_up = true;
                now.download = None;
                tracing::warn!(
                    seconds = stall.as_secs(),
                    "a backup download was given up: the client stopped reading it"
                );
                return;
            }
            left
        };
        tokio::time::sleep(left).await;
    }
}

impl Stream for BackupBody {
    type Item = io::Result<Bytes>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut now = lock(&self.progress);
        now.asked = Instant::now();
        let Some(download) = now.download.as_mut() else {
            // An error, and not the end, so that the connection closes and the client can tell
            // that the file is not whole.
            return Poll::Ready(now.given_up.then(|| Err(io::ErrorKind::TimedOut.into())));
        };
        let next = Pin::new(&mut download.stream).poll_next(cx);
        if let Poll::Ready(None | Some(Err(_))) = next {
            now.download = None;
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use futures::StreamExt;

    use super::*;
    use crate::BackupLimiter;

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

    const STALL: Duration = Duration::from_secs(300);
    const PIECES: usize = 20;

    /// A download of `PIECES` pieces, the limiter whose only turn it has, and its directory.
    async fn download() -> (BackupBody, BackupLimiter, PathBuf) {
        let limiter = BackupLimiter::new(Duration::ZERO);
        let permit = limiter.acquire().await.unwrap();
        let area = TempArea::new().unwrap();
        let copy = area.copy();
        std::fs::write(&copy, vec![7; PIECES * 4096]).unwrap();
        let download = Download {
            stream: ReaderStream::with_capacity(File::open(&copy).await.unwrap(), 4096),
            _area: area,
            _permit: permit,
        };
        let dir = copy.parent().unwrap().to_owned();
        (BackupBody::new(download, STALL), limiter, dir)
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_but_steady_download_ends_whole() {
        let (mut body, limiter, dir) = download().await;
        let started = Instant::now();
        let mut bytes = 0;
        while let Some(piece) = body.next().await {
            bytes += piece.unwrap().len();
            assert!(bytes == PIECES * 4096 || limiter.acquire().await.is_err());
            tokio::time::sleep(STALL - Duration::from_secs(1)).await;
        }
        assert_eq!(bytes, PIECES * 4096);
        assert!(started.elapsed() > STALL * 10);
        assert!(limiter.acquire().await.is_ok());
        assert!(!dir.exists());
    }

    #[tokio::test(start_paused = true)]
    async fn a_download_nobody_reads_lets_the_next_backup_start() {
        let (mut body, limiter, dir) = download().await;
        body.next().await.unwrap().unwrap();
        tokio::time::sleep(STALL - Duration::from_secs(1)).await;
        assert!(limiter.acquire().await.is_err());
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(limiter.acquire().await.is_ok());
        assert!(!dir.exists());
        let error = body.next().await.unwrap().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}
