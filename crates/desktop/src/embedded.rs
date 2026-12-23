//! The embedded API for local mode: the app runs `gridflow_api::serve` in-process over a SQLite
//! file, listening only on `127.0.0.1` on a port the OS picks, and stops it when the app closes.

use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gridflow_api::clock::SystemClock;
use gridflow_api::fx::{BanxicoFix, DEFAULT_BANXICO_URL, FxSource};
use gridflow_api::{
    AppState, BackupLimiter, LoginLimiter, RenderLimiter, SetupGate, TrustedProxies,
    open_sqlite_file, serve,
};
use gridflow_store::StoreError;
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use url::Url;

/// How long [`EmbeddedApi::stop`] waits for in-flight requests and the database to close.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// Where the embedded API gets exchange-rate suggestions from in local mode.
#[derive(Clone, PartialEq, Eq)]
pub struct BanxicoConfig {
    /// The access token of Banxico's SIE API.
    pub token: String,
    /// Where Banxico's SIE API lives.
    pub url: String,
}

impl BanxicoConfig {
    /// The token with Banxico's own URL ([`DEFAULT_BANXICO_URL`]).
    pub fn new(token: impl Into<String>) -> BanxicoConfig {
        BanxicoConfig {
            token: token.into(),
            url: DEFAULT_BANXICO_URL.to_owned(),
        }
    }
}

/// `Debug` hides the token, so a configuration can be logged safely.
impl fmt::Debug for BanxicoConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BanxicoConfig")
            .field("token", &"***")
            .field("url", &self.url)
            .finish()
    }
}

/// Why the embedded API could not start or stop.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EmbedError {
    /// The database file could not be opened, created or migrated.
    #[error("the database could not be opened: {0}")]
    Database(String),
    /// The database was written by a newer GridFlow; it was left untouched.
    #[error("the database was written by a newer version of GridFlow")]
    DatabaseTooNew,
    /// No loopback port could be bound.
    #[error("the local server could not listen on 127.0.0.1: {0}")]
    Bind(String),
    /// The server failed while running or did not stop in time.
    #[error("the local server did not stop cleanly: {0}")]
    Stopped(String),
}

/// The API running inside the app on `127.0.0.1:<port>`.
///
/// Dropping it without [`EmbeddedApi::stop`] still asks the server to stop, without waiting.
#[derive(Debug)]
pub struct EmbeddedApi {
    addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<io::Result<()>>,
}

impl EmbeddedApi {
    /// Opens (creating it if missing, migrating it if older) the SQLite file at `database` and
    /// serves the API on `127.0.0.1` at a port the OS picks. Never any other address: the local
    /// API is not reachable from the network. Must run inside a Tokio runtime, which then runs
    /// the server.
    ///
    /// `banxico` turns exchange-rate suggestions on; a token that cannot be sent as an HTTP
    /// header leaves them off, which the API reports as `fx_source_disabled`.
    pub async fn start(
        database: &Path,
        banxico: Option<BanxicoConfig>,
    ) -> Result<EmbeddedApi, EmbedError> {
        let store = open_sqlite_file(database)
            .await
            .map_err(|error| match error {
                StoreError::Conflict("database_too_new") => EmbedError::DatabaseTooNew,
                other => EmbedError::Database(other.to_string()),
            })?;
        let bound = async {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
            let addr = listener.local_addr()?;
            io::Result::Ok((listener, addr))
        }
        .await;
        let (listener, addr) = match bound {
            Ok(bound) => bound,
            Err(error) => {
                store.close().await;
                return Err(EmbedError::Bind(error.to_string()));
            }
        };
        let fx = banxico.and_then(|config| match BanxicoFix::new(config.url, &config.token) {
            Ok(source) => Some(Arc::new(source) as Arc<dyn FxSource>),
            Err(error) => {
                // The error names the problem, never the token.
                tracing::warn!(%error, "the Banxico token is unusable: exchange-rate suggestions are off");
                None
            }
        });
        let state = AppState {
            store: store.clone(),
            fx,
            clock: Arc::new(SystemClock),
            render: RenderLimiter::default(),
            backup: BackupLimiter::default(),
            login: LoginLimiter::default(),
            trusted_proxies: TrustedProxies::default(),
            setup: SetupGate::Open,
        };
        let (shutdown, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let served = serve(listener, state, async {
                // A dropped sender means the same as a sent signal: stop.
                let _ = stopped.await;
            })
            .await;
            store.close().await;
            served
        });
        Ok(EmbeddedApi {
            addr,
            shutdown: Some(shutdown),
            task,
        })
    }

    /// The loopback address the server listens on.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// `http://127.0.0.1:<port>/`, the base URL for `gridflow_client::ApiClient`.
    pub fn base_url(&self) -> Url {
        Url::parse(&format!("http://{}/", self.addr)).expect("a socket address forms a valid URL")
    }

    /// Stops accepting connections, lets in-flight requests finish and closes the database, so
    /// the port and the file are released. Waits at most 5 s; past that the server is aborted
    /// and the result is [`EmbedError::Stopped`]. After such a timeout the database was not
    /// closed cleanly: its connections close in the background, so the file may still be in use
    /// for a moment and renaming or deleting it can fail until they have.
    pub async fn stop(mut self) -> Result<(), EmbedError> {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        match tokio::time::timeout(STOP_TIMEOUT, &mut self.task).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(error))) => Err(EmbedError::Stopped(error.to_string())),
            Ok(Err(error)) => Err(EmbedError::Stopped(error.to_string())),
            Err(_) => {
                self.task.abort();
                Err(EmbedError::Stopped(format!(
                    "still running after {} s",
                    STOP_TIMEOUT.as_secs()
                )))
            }
        }
    }
}

impl Drop for EmbeddedApi {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banxico_config_defaults_to_banxico_and_hides_the_token() {
        let config = BanxicoConfig::new("s3cr3t");
        assert_eq!(config.url, DEFAULT_BANXICO_URL);
        let debug = format!("{config:?}");
        assert!(!debug.contains("s3cr3t"), "{debug}");
        assert!(debug.contains("***"), "{debug}");
    }
}
