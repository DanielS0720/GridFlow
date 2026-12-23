//! `/api/v1/auth/*`: login, logout, the current user and the user's sessions.

use std::fmt;

use axum::Json;
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, USER_AGENT};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use gridflow_store::{Session, User, normalize_username};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::SESSION_TTL;
use crate::auth::extract::AuthUser;
use crate::auth::password::{MAX_PASSWORD_CHARS, dummy_verify_blocking, verify_password_blocking};
use crate::auth::token::new_token;
use crate::client_ip::ClientIp;
use crate::dto::{REDACTED, UserDto};
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiJson, ApiPath};
use crate::validate::MAX_USERNAME_CHARS;

/// The longest `User-Agent` kept with a session, in characters.
const MAX_USER_AGENT_CHARS: usize = 512;

/// Login credentials.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct LoginRequest {
    /// The login name, compared without regard to case or surrounding spaces.
    #[schema(example = "daniel")]
    pub username: String,
    #[schema(format = Password, write_only, example = "correct horse battery")]
    pub password: String,
}

/// Shows the password as `<redacted>`, so a request can be logged safely.
impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("username", &self.username)
            .field("password", &REDACTED)
            .finish()
    }
}

/// A new session.
#[derive(Serialize, Deserialize, ToSchema)]
pub struct LoginResponse {
    /// The bearer token to send as `Authorization: Bearer <token>`. It is shown only here and
    /// cannot be recovered afterwards.
    pub token: String,
    /// When the session ends. Using it does not extend it.
    pub expires_at: DateTime<Utc>,
    pub user: UserDto,
}

/// Shows the token as `<redacted>`, so a response can be logged safely.
impl fmt::Debug for LoginResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginResponse")
            .field("token", &REDACTED)
            .field("expires_at", &self.expires_at)
            .field("user", &self.user)
            .finish()
    }
}

/// The user a token belongs to.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MeResponse {
    pub user: UserDto,
}

/// One login session of the caller.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SessionDto {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    /// When the session was last used to make a request.
    pub last_seen_at: DateTime<Utc>,
    /// The `User-Agent` the session was created with, cut to 512 characters, if it sent one.
    pub user_agent: Option<String>,
    /// Whether this is the session that made the request.
    pub current: bool,
}

/// The caller's active sessions.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SessionsResponse {
    pub sessions: Vec<SessionDto>,
}

fn session_dto(session: Session, current_session: Uuid) -> SessionDto {
    SessionDto {
        current: session.id == current_session,
        id: session.id,
        created_at: session.created_at,
        expires_at: session.expires_at,
        last_seen_at: session.last_seen_at,
        user_agent: session.user_agent,
    }
}

fn user_agent(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(USER_AGENT)?;
    let text = String::from_utf8_lossy(value.as_bytes());
    let text: String = text.chars().take(MAX_USER_AGENT_CHARS).collect();
    (!text.is_empty()).then_some(text)
}

/// Whether the credentials could belong to any account. Names and passwords longer than setup
/// allows, and empty ones, cannot, nor can names with control characters (PostgreSQL text cannot
/// even be queried with NUL), so they are never looked up or hashed as given.
fn plausible(username: &str, password: &str) -> bool {
    let name_chars = username.chars().count();
    let password_chars = password.chars().count();
    (1..=MAX_USERNAME_CHARS).contains(&name_chars)
        && (1..=MAX_PASSWORD_CHARS).contains(&password_chars)
        && !username.chars().any(char::is_control)
}

/// The active user with these credentials; `username` is already normalised. Every refusal is the
/// same [`ApiError::InvalidCredentials`] and spends the time of one password check.
async fn authenticate(
    state: &AppState,
    username: &str,
    password: String,
) -> Result<User, ApiError> {
    if !plausible(username, &password) {
        dummy_verify_blocking(String::new()).await?;
        return Err(ApiError::InvalidCredentials);
    }
    let Some((user, password_hash)) = state.store.credentials_by_username(username).await? else {
        dummy_verify_blocking(password).await?;
        return Err(ApiError::InvalidCredentials);
    };
    let password_matches = verify_password_blocking(password, password_hash).await?;
    if !password_matches || !user.active {
        return Err(ApiError::InvalidCredentials);
    }
    Ok(user)
}

/// Logs in with a username and password and starts a session that lasts 30 days.
///
/// A wrong password, an unknown user, an inactive user and implausible credentials all give the
/// same `401 invalid_credentials` response, and all spend the time of one password check. After 5
/// of them in 15 minutes for one username from one address, 20 from one address or 50 for one
/// username, further attempts are refused for 15 minutes without checking the password.
#[utoipa::path(
    post,
    path = "/auth/login",
    tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "The session was created", body = LoginResponse),
        (status = 401, description = "The username or password is wrong, or the user is inactive (`invalid_credentials`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 429, description = "Too many attempts failed (`too_many_attempts`); `Retry-After` says how many seconds to wait", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    ApiJson(request): ApiJson<LoginRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if !state.store.is_initialized().await? {
        return Err(ApiError::NotInitialized);
    }
    let LoginRequest { username, password } = request;
    let username = normalize_username(&username);
    let attempt = state
        .login
        .begin(ip, &username, state.login.now())
        .map_err(|retry_after| ApiError::TooManyAttempts { retry_after })?;
    let user = match authenticate(&state, &username, password).await {
        Ok(user) => {
            attempt.succeeded();
            user
        }
        Err(ApiError::InvalidCredentials) => {
            attempt.failed(state.login.now());
            return Err(ApiError::InvalidCredentials);
        }
        Err(error) => {
            attempt.abandoned();
            return Err(error);
        }
    };
    let (token, token_hash) = new_token();
    let session = state
        .store
        .create_session(
            user.id,
            token_hash,
            Utc::now() + SESSION_TTL,
            user_agent(&headers),
        )
        .await?;
    Ok((
        [(CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(LoginResponse {
            token,
            expires_at: session.expires_at,
            user: user.into(),
        }),
    ))
}

/// Ends the session that made the request.
#[utoipa::path(
    post,
    path = "/auth/logout",
    tag = "auth",
    security(("bearer" = [])),
    responses(
        (status = 204, description = "The session was revoked"),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn logout(State(state): State<AppState>, auth: AuthUser) -> Result<StatusCode, ApiError> {
    state
        .store
        .revoke_session(auth.user.id, auth.session_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The user the token belongs to.
#[utoipa::path(
    get,
    path = "/auth/me",
    tag = "auth",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The authenticated user", body = MeResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn me(auth: AuthUser) -> Json<MeResponse> {
    Json(MeResponse {
        user: auth.user.into(),
    })
}

/// The caller's sessions that have not been revoked or expired, the one that made the request
/// flagged `current`.
#[utoipa::path(
    get,
    path = "/auth/sessions",
    tag = "auth",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The caller's active sessions", body = SessionsResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_sessions(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<SessionsResponse>, ApiError> {
    let sessions = state.store.list_sessions(auth.user.id, Utc::now()).await?;
    Ok(Json(SessionsResponse {
        sessions: sessions
            .into_iter()
            .map(|session| session_dto(session, auth.session_id))
            .collect(),
    }))
}

/// Revokes one of the caller's sessions. Revoking a session that is already revoked succeeds; a
/// session of another user, like an unknown one, is not found.
#[utoipa::path(
    delete,
    path = "/auth/sessions/{id}",
    tag = "auth",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the session to revoke")),
    responses(
        (status = 204, description = "The session was revoked"),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 404, description = "The caller has no such session (`not_found`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn revoke_session(
    State(state): State<AppState>,
    auth: AuthUser,
    ApiPath(session_id): ApiPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.store.revoke_session(auth.user.id, session_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(user_agent: Option<&[u8]>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(value) = user_agent {
            headers.insert(USER_AGENT, HeaderValue::from_bytes(value).unwrap());
        }
        headers
    }

    #[test]
    fn debug_hides_the_password_and_the_token() {
        let request = LoginRequest {
            username: "daniel".into(),
            password: "correct horse battery".into(),
        };
        let shown = format!("{request:?}");
        assert!(!shown.contains("correct horse battery"), "{shown}");
        assert!(
            shown.contains("daniel") && shown.contains(REDACTED),
            "{shown}"
        );
        let response = LoginResponse {
            token: "secret-bearer-token".into(),
            expires_at: DateTime::<Utc>::MIN_UTC,
            user: UserDto {
                id: Uuid::nil(),
                username: "daniel".into(),
                display_name: "Daniel Suarez".into(),
                role: gridflow_store::Role::Owner,
                active: true,
                created_at: DateTime::<Utc>::MIN_UTC,
            },
        };
        let shown = format!("{response:?}");
        assert!(!shown.contains("secret-bearer-token"), "{shown}");
        assert!(shown.contains(REDACTED), "{shown}");
    }

    #[test]
    fn the_user_agent_is_kept_up_to_512_characters() {
        assert_eq!(user_agent(&headers(None)), None);
        assert_eq!(user_agent(&headers(Some(b""))), None);
        assert_eq!(
            user_agent(&headers(Some(b"curl/8"))).as_deref(),
            Some("curl/8")
        );
        let long = "x".repeat(600);
        assert_eq!(
            user_agent(&headers(Some(long.as_bytes()))),
            Some("x".repeat(512))
        );
        let exact = "y".repeat(512);
        assert_eq!(user_agent(&headers(Some(exact.as_bytes()))), Some(exact));
    }

    #[test]
    fn a_user_agent_that_is_not_utf8_is_still_stored_readably() {
        let stored = user_agent(&headers(Some(b"agent \xff end"))).unwrap();
        assert!(stored.starts_with("agent "));
        assert!(stored.ends_with(" end"));
    }

    #[test]
    fn credentials_that_no_account_can_have_are_implausible() {
        assert!(plausible("daniel", "x"));
        assert!(plausible(
            &"u".repeat(MAX_USERNAME_CHARS),
            &"p".repeat(MAX_PASSWORD_CHARS)
        ));
        assert!(!plausible("", "password"));
        assert!(!plausible("daniel", ""));
        assert!(!plausible("dan\0iel", "password"));
        assert!(!plausible("dan\niel", "password"));
        assert!(!plausible(&"u".repeat(MAX_USERNAME_CHARS + 1), "password"));
        assert!(!plausible("daniel", &"p".repeat(MAX_PASSWORD_CHARS + 1)));
    }
}
