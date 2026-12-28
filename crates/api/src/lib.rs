#![doc = "GridFlow REST API: configuration, error mapping, routing and OpenAPI documentation."]

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use clock::Clock;
use fx::FxSource;
use gridflow_store::Store;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

pub mod auth;
pub mod cli;
pub mod client_ip;
pub mod clock;
pub mod config;
pub mod dto;
pub mod error;
pub mod extract;
pub mod fx;
pub mod logo;
pub mod migrate;
pub mod openapi;
pub mod ops;
pub mod reports;
pub mod routes;
pub mod setup_code;
mod temp_area;
pub(crate) mod validate;

pub use auth::limiter::LoginLimiter;
pub use client_ip::TrustedProxies;
pub use config::{Config, ConfigError, database_url_from_env, open_sqlite_file, open_store};
pub use error::ApiError;
pub use reports::limit::{BackupLimiter, RenderLimiter};
pub use routes::backup::backup_file_name;
pub use setup_code::{SetupCode, SetupGate};

/// What every handler can reach. Cheap to clone.
#[derive(Clone)]
pub struct AppState {
    pub store: Arc<dyn Store>,
    /// Where exchange-rate suggestions come from; `None` when no source is configured.
    pub fx: Option<Arc<dyn FxSource>>,
    /// Where "today" comes from for business dates (the period close, the reports).
    pub clock: Arc<dyn Clock>,
    /// The limit on concurrent PNG and PDF renders.
    pub render: RenderLimiter,
    /// The limit of one backup download at a time.
    pub backup: BackupLimiter,
    /// The count of failed sign-ins and wrong setup codes.
    pub login: LoginLimiter,
    /// The reverse proxies whose `X-Forwarded-For` is believed.
    pub trusted_proxies: TrustedProxies,
    /// What the first-run setup asks for before it creates the business.
    pub setup: SetupGate,
}

/// The path prefix of every API route.
pub const API_PREFIX: &str = "/api/v1";

/// The whole HTTP application: `/api/v1/*` (with a JSON 404 for unknown paths and a JSON 405 for
/// a known path with the wrong method), the OpenAPI document at `/api/v1/openapi.json` and the
/// documentation page at `/docs`.
pub fn build_router(state: AppState) -> Router {
    let v1 = routes::router().fallback(error::not_found);
    let (router, document) = OpenApiRouter::with_openapi(openapi::ApiDoc::openapi())
        .nest(API_PREFIX, v1)
        .split_for_parts();
    router
        .merge(openapi::docs_router(document))
        .method_not_allowed_fallback(error::method_not_allowed)
        .with_state(state)
}

/// Serves [`build_router`] on `listener` until `shutdown` completes, then stops accepting
/// connections and lets in-flight requests finish. Handlers learn each connection's peer address,
/// which [`client_ip::ClientIp`] needs.
///
/// The first call of a process also removes, in the background, the temporary backup copies that
/// servers no longer running left behind.
pub async fn serve(
    listener: TcpListener,
    state: AppState,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    temp_area::remove_abandoned_once();
    let app = build_router(state).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
}

/// [`serve`], but no request holds the stop for longer than `grace` after `shutdown` completes: a
/// slow download, or a request whose body never ends. What is still running then goes on in the
/// background until the runtime shuts down.
pub async fn serve_with_grace(
    listener: TcpListener,
    state: AppState,
    shutdown: impl Future<Output = ()> + Send + 'static,
    grace: Duration,
) -> std::io::Result<()> {
    let (asked, stopping) = oneshot::channel();
    let served = serve(listener, state, async move {
        shutdown.await;
        let _ = asked.send(());
    });
    let expired = async {
        if stopping.await.is_err() {
            // The server ended by itself, and `served` says how.
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(grace).await;
    };
    tokio::select! {
        ended = served => ended,
        () = expired => {
            tracing::warn!("some requests did not end in time; stopping without them");
            Ok(())
        }
    }
}
