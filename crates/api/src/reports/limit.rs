//! How many report pictures and PDFs may be rendered at once, and how many backups made.
//!
//! Rasterising a Sankey or laying out a PDF takes a full core and tens of MiB for a noticeable
//! time, so an unbounded number of them at once would exhaust the blocking thread pool and the
//! memory. A request that cannot get a permit within the wait answers `503 server_busy`.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::ApiError;

/// The most renders [`RenderLimiter::default`] allows at once.
const MAX_DEFAULT_PERMITS: usize = 4;
/// How long [`RenderLimiter::default`] waits for a permit.
const DEFAULT_WAIT: Duration = Duration::from_secs(10);

/// A shared limit on concurrent renders. Cheap to clone: clones share the same permits.
#[derive(Clone)]
pub struct RenderLimiter {
    permits: Arc<Semaphore>,
    wait: Duration,
}

impl RenderLimiter {
    /// A limiter of `permits` renders at once that waits at most `wait` for one.
    pub fn new(permits: usize, wait: Duration) -> RenderLimiter {
        RenderLimiter {
            permits: Arc::new(Semaphore::new(permits)),
            wait,
        }
    }

    /// Runs `work` on the blocking thread pool once a permit is free, waiting at most the
    /// limiter's wait for one ([`ApiError::Busy`] otherwise).
    ///
    /// The permit travels into the blocking task, so it is held for exactly as long as the
    /// render runs, even if the request that asked for it is dropped meanwhile.
    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ApiError> {
        let permit = self.acquire().await?;
        tokio::task::spawn_blocking(move || {
            let output = work();
            drop(permit);
            output
        })
        .await
        .map_err(|error| ApiError::Backend(format!("the render task failed: {error}")))
    }

    /// Waits for a permit for at most the limiter's wait.
    async fn acquire(&self) -> Result<OwnedSemaphorePermit, ApiError> {
        let permit = Arc::clone(&self.permits).acquire_owned();
        match tokio::time::timeout(self.wait, permit).await {
            Ok(permit) => permit
                .map_err(|error| ApiError::Backend(format!("the semaphore is closed: {error}"))),
            Err(_) => Err(ApiError::Busy),
        }
    }

    /// Takes a permit if one is free right now. For tests that need the limiter busy.
    pub fn try_hold(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.permits).try_acquire_owned().ok()
    }
}

/// The limit of one backup download at a time. Each one is a whole copy of the database on the
/// server's disk until the client has read it. Cheap to clone: clones share the same permit.
#[derive(Clone)]
pub struct BackupLimiter {
    turns: RenderLimiter,
    stall: Duration,
}

/// How long a backup download may go without the client taking any of it.
///
/// It is not a limit on the whole download: a slow client that keeps advancing finishes. The
/// server learns that a client took something only when the system's send buffer has room again,
/// and on Linux that can be after more than 1 MB: at 5 minutes, a client reading only 5 KB/s still
/// counts as reading (an estimate). It also outlasts a short loss of the network, while a client
/// that hung up without closing the connection holds the turn of the others for minutes and not for
/// hours.
const DEFAULT_STALL: Duration = Duration::from_secs(5 * 60);

impl BackupLimiter {
    /// A limiter that waits at most `wait` for the backup in progress to end.
    pub fn new(wait: Duration) -> BackupLimiter {
        BackupLimiter {
            turns: RenderLimiter::new(1, wait),
            stall: DEFAULT_STALL,
        }
    }

    /// The same limiter for downloads that end once the client takes nothing for `stall`.
    pub fn with_stall(self, stall: Duration) -> BackupLimiter {
        BackupLimiter { stall, ..self }
    }

    /// How long a download may go without the client taking any of it.
    pub fn stall(&self) -> Duration {
        self.stall
    }

    /// Waits for the turn of a backup, which lasts until the permit is dropped
    /// ([`ApiError::Busy`] when it does not come in time).
    pub async fn acquire(&self) -> Result<OwnedSemaphorePermit, ApiError> {
        self.turns.acquire().await
    }
}

impl Default for BackupLimiter {
    /// Waits at most 10 s, for downloads that may stall for 5 minutes.
    fn default() -> Self {
        BackupLimiter::new(DEFAULT_WAIT)
    }
}

/// Half the CPUs, at least 1 and at most 4.
fn default_permits() -> usize {
    let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    (cpus / 2).clamp(1, MAX_DEFAULT_PERMITS)
}

impl Default for RenderLimiter {
    /// Half the CPUs (1 to 4) at once, waiting at most 10 s for a permit.
    fn default() -> Self {
        RenderLimiter::new(default_permits(), DEFAULT_WAIT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn run_waits_then_reports_busy() {
        let limiter = RenderLimiter::new(1, Duration::from_millis(50));
        let held = limiter.try_hold().unwrap();
        assert!(matches!(limiter.run(|| 7).await, Err(ApiError::Busy)));
        drop(held);
        assert_eq!(limiter.run(|| 7).await.unwrap(), 7);
        assert!(limiter.try_hold().is_some(), "the permit is given back");
    }

    #[test]
    fn default_permits_are_between_1_and_4() {
        let permits = default_permits();
        assert!((1..=4).contains(&permits), "{permits}");
        let limiter = RenderLimiter::default();
        assert_eq!(limiter.permits.available_permits(), permits);
        assert_eq!(limiter.wait, Duration::from_secs(10));
        let backups = BackupLimiter::default().turns;
        assert_eq!(backups.permits.available_permits(), 1);
        assert_eq!(backups.wait, Duration::from_secs(10));
    }
}
