//! `GET /api/v1/health`.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::SetupGate;
use crate::error::{ApiError, ErrorBody};

/// The server's liveness and compatibility information.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    /// Always `ok` when the server answers.
    #[schema(example = "ok")]
    pub status: String,
    /// Whether the first-run setup has been completed.
    pub initialized: bool,
    /// The server's version.
    pub version: String,
    /// The highest applied database migration number, for app/server compatibility checks.
    #[schema(example = 1)]
    pub schema_version: i64,
    /// The optional features this server offers: `backup` when `GET /backup` works (SQLite only),
    /// and `setup_code` while `POST /setup` needs the code from the server's log. Always sent.
    // A server below schema 12 does not send it. A client must still read that answer to tell it
    // to update, so the field defaults to empty, while the published schema keeps it required.
    #[serde(default)]
    #[schema(required = true, example = json!(["backup"]))]
    pub capabilities: Vec<String>,
}

/// The [`HealthResponse::capabilities`] entry of a server that can save a backup.
pub const BACKUP_CAPABILITY: &str = "backup";

/// The [`HealthResponse::capabilities`] entry of a server that has no business yet and asks for
/// its setup code to create one.
pub const SETUP_CODE_CAPABILITY: &str = "setup_code";

/// Reports that the server is up, whether it has been set up, and its version.
#[utoipa::path(
    get,
    path = "/health",
    tag = "health",
    responses(
        (status = 200, description = "The server is up", body = HealthResponse),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn health(State(state): State<AppState>) -> Result<Json<HealthResponse>, ApiError> {
    let initialized = state.store.is_initialized().await?;
    let schema_version = state.store.schema_version().await?;
    let mut capabilities = Vec::new();
    if state.store.supports_backup() {
        capabilities.push(BACKUP_CAPABILITY.to_owned());
    }
    if !initialized && state.setup != SetupGate::Open {
        capabilities.push(SETUP_CODE_CAPABILITY.to_owned());
    }
    Ok(Json(HealthResponse {
        status: "ok".into(),
        initialized,
        version: env!("CARGO_PKG_VERSION").into(),
        schema_version,
        capabilities,
    }))
}
