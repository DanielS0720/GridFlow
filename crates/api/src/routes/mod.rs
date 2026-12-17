//! The HTTP routes, all mounted under `/api/v1`.

use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;

pub mod health;
pub mod setup;

/// The routes of the v1 API, with paths relative to `/api/v1`.
pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(health::health))
        .routes(routes!(setup::setup))
}
