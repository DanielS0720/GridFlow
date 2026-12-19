//! `/api/v1/sessions`: every user's active sessions, for owners only.
//!
//! Every other user sees and closes only their own sessions, through `/auth/sessions`.

use axum::Json;
use axum::extract::State;
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderValue, StatusCode};
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use gridflow_store::{Role, Session, User};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::OwnerOnly;
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiPath;

/// One active login session of any user.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UserSessionDto {
    pub id: Uuid,
    /// The user the session belongs to.
    pub user_id: Uuid,
    /// The user's lower-case login name.
    #[schema(example = "maria")]
    pub username: String,
    #[schema(example = "Maria Lopez")]
    pub display_name: String,
    /// One of `owner`, `bookkeeper` or `viewer`.
    #[schema(value_type = String, example = "bookkeeper")]
    pub role: Role,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    /// When the session was last used to make a request.
    pub last_seen_at: DateTime<Utc>,
    /// The `User-Agent` the session was created with, cut to 512 characters, if it sent one.
    pub user_agent: Option<String>,
    /// Whether this is the session that made the request.
    pub current: bool,
}

/// Every user's active sessions, the most recently used first.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct AllSessionsResponse {
    pub sessions: Vec<UserSessionDto>,
}

fn user_session_dto(session: Session, user: User, current_session: Uuid) -> UserSessionDto {
    UserSessionDto {
        current: session.id == current_session,
        id: session.id,
        user_id: user.id,
        username: user.username,
        display_name: user.display_name,
        role: user.role,
        created_at: session.created_at,
        expires_at: session.expires_at,
        last_seen_at: session.last_seen_at,
        user_agent: session.user_agent,
    }
}

/// Every user's sessions that have not been revoked or expired, the most recently used first,
/// the one that made the request flagged `current`. Never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/sessions",
    tag = "sessions",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every user's active sessions", body = AllSessionsResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_all_sessions(
    State(state): State<AppState>,
    OwnerOnly(auth): OwnerOnly,
) -> Result<impl IntoResponse, ApiError> {
    let sessions = state.store.list_all_sessions(Utc::now()).await?;
    let body = AllSessionsResponse {
        sessions: sessions
            .into_iter()
            .map(|(session, user)| user_session_dto(session, user, auth.session_id))
            .collect(),
    };
    Ok((
        [(CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(body),
    ))
}

/// Revokes any user's session. Revoking a session that is already revoked succeeds. An owner may
/// revoke their own current session this way; its token stops working at once.
#[utoipa::path(
    delete,
    path = "/sessions/{id}",
    tag = "sessions",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the session to revoke")),
    responses(
        (status = 204, description = "The session was revoked"),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 404, description = "There is no such session (`not_found`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn revoke_any_session(
    State(state): State<AppState>,
    _owner: OwnerOnly,
    ApiPath(session_id): ApiPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.store.revoke_any_session(session_id).await?;
    Ok(StatusCode::NO_CONTENT)
}
