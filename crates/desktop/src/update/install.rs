//! The last steps of an update, for the app and for the self-check of a test build.

use std::sync::Arc;

use super::{Downloaded, UpdateError, UpdateService};
use crate::embedded::EmbeddedApi;

/// Why an installation did not start.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    /// The local server did not stop in time.
    #[error("the local server did not stop")]
    Stop,
    #[error(transparent)]
    Update(#[from] UpdateError),
}

/// The steps that need GridFlow out of the way, in order: stops the local server, lets the data
/// folder go with `release_lock` and starts the updater, which waits for this program to end.
///
/// After [`InstallError::Stop`] the folder is still locked and nothing was started. After any other
/// error nothing was started either, but the folder is free: take its lock again before using it.
pub async fn install(
    api: Option<EmbeddedApi>,
    release_lock: impl FnOnce(),
    service: Arc<dyn UpdateService>,
    downloaded: Arc<Downloaded>,
) -> Result<(), InstallError> {
    if let Some(api) = api
        && let Err(error) = api.stop().await
    {
        tracing::warn!(%error, "the update waits: the local server did not stop");
        return Err(InstallError::Stop);
    }
    release_lock();
    let applied = tokio::task::spawn_blocking(move || service.apply(&downloaded)).await;
    let error = match applied {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(error)) => error,
        Err(_) => UpdateError::Updater("it ended abnormally".to_owned()),
    };
    tracing::warn!(%error, "the update could not be installed");
    Err(error.into())
}
