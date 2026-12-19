#![doc = "GridFlow REST API: configuration, error mapping, routing and OpenAPI documentation."]

use std::future::Future;
use std::sync::Arc;

use axum::Router;
use clock::Clock;
use fx::FxSource;
use gridflow_store::Store;
use tokio::net::TcpListener;
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

pub mod auth;
pub mod cli;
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
pub(crate) mod validate;

pub use config::{Config, ConfigError, database_url_from_env, open_sqlite_file, open_store};
pub use error::ApiError;
pub use reports::limit::RenderLimiter;
pub use routes::backup::backup_file_name;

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
/// connections and lets in-flight requests finish.
pub async fn serve(
    listener: TcpListener,
    state: AppState,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(listener, build_router(state))
        .with_graceful_shutdown(shutdown)
        .await
}
