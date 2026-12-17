//! The OpenAPI document and the interactive documentation page.

use axum::Json;
use axum::Router;
use axum::routing::get;
use utoipa::OpenApi;
use utoipa::openapi::OpenApi as OpenApiDocument;
use utoipa_scalar::{Scalar, Servable};

use crate::AppState;

/// The static part of the OpenAPI document; routes add their own paths and schemas.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "GridFlow API",
        description = "REST API of GridFlow, an open-source accounting tool for small businesses."
    ),
    tags(
        (name = "health", description = "Server liveness and compatibility"),
        (name = "setup", description = "First-run setup of the business and its owner"),
    )
)]
pub struct ApiDoc;

/// Where the OpenAPI document is served.
pub const OPENAPI_PATH: &str = "/api/v1/openapi.json";
/// Where the interactive documentation page is served.
pub const DOCS_PATH: &str = "/docs";

/// Serves `document` as JSON at [`OPENAPI_PATH`] and as a Scalar page at [`DOCS_PATH`].
pub fn docs_router(document: OpenApiDocument) -> Router<AppState> {
    let json = document.clone();
    Router::new()
        .route(OPENAPI_PATH, get(move || async move { Json(json) }))
        .merge(Scalar::with_url(DOCS_PATH, document))
}
