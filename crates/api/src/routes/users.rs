//! `/api/v1/users`: user management, for owners only.

use std::fmt;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use gridflow_store::{NewUser, Role};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::OwnerOnly;
use crate::auth::password::{hash_password_blocking, validate_password};
use crate::dto::{REDACTED, UserDto};
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiJson, ApiPath};
use crate::validate;

/// Every user of the business.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UsersResponse {
    pub users: Vec<UserDto>,
}

/// What it takes to add a user.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateUserRequest {
    /// The login name: 3 to 32 characters of `a-z`, `0-9`, `.`, `_` and `-`, compared without
    /// regard to case or surrounding spaces.
    #[schema(example = "maria")]
    pub username: String,
    /// The display name, 1 to 100 characters after trimming.
    #[schema(example = "Maria Lopez")]
    pub display_name: String,
    /// The initial password, 10 to 128 characters.
    #[schema(
        format = Password,
        write_only,
        min_length = 10,
        max_length = 128,
        example = "another good password"
    )]
    pub password: String,
    /// One of `owner`, `bookkeeper` or `viewer`.
    #[schema(value_type = String, example = "bookkeeper")]
    pub role: Role,
}

/// Shows the password as `<redacted>`, so a request can be logged safely.
impl fmt::Debug for CreateUserRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateUserRequest")
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("password", &REDACTED)
            .field("role", &self.role)
            .finish()
    }
}

/// The created user.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CreateUserResponse {
    pub user: UserDto,
}

/// What to change about a user. Fields left out stay as they are.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UpdateUserRequest {
    /// The new role: `owner`, `bookkeeper` or `viewer`.
    #[schema(value_type = Option<String>, example = "viewer")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// `false` deactivates the user, `true` reactivates them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

/// The user after the change.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UpdateUserResponse {
    pub user: UserDto,
}

/// The new password of a user.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetPasswordRequest {
    /// The new password, 10 to 128 characters.
    #[schema(
        format = Password,
        write_only,
        min_length = 10,
        max_length = 128,
        example = "a brand new password"
    )]
    pub password: String,
}

/// Shows the password as `<redacted>`, so a request can be logged safely.
impl fmt::Debug for SetPasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetPasswordRequest")
            .field("password", &REDACTED)
            .finish()
    }
}

/// Lists every user, inactive ones included, oldest first.
#[utoipa::path(
    get,
    path = "/users",
    tag = "users",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every user", body = UsersResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_users(
    State(state): State<AppState>,
    _owner: OwnerOnly,
) -> Result<Json<UsersResponse>, ApiError> {
    let users = state.store.list_users().await?;
    Ok(Json(UsersResponse {
        users: users.into_iter().map(UserDto::from).collect(),
    }))
}

/// Adds an active user with the given role and initial password.
#[utoipa::path(
    post,
    path = "/users",
    tag = "users",
    security(("bearer" = [])),
    request_body = CreateUserRequest,
    responses(
        (status = 201, description = "The user was created", body = CreateUserResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The username is taken (`username_taken`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid, the role is unknown, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_user(
    State(state): State<AppState>,
    _owner: OwnerOnly,
    ApiJson(request): ApiJson<CreateUserRequest>,
) -> Result<(StatusCode, Json<CreateUserResponse>), ApiError> {
    let username = validate::username(&request.username)?;
    let display_name = validate::display_name(&request.display_name)?;
    validate_password(&request.password)?;
    let password_hash = hash_password_blocking(request.password).await?;
    let user = state
        .store
        .create_user(NewUser {
            username,
            display_name,
            password_hash,
            role: request.role,
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(CreateUserResponse { user: user.into() }),
    ))
}

/// Changes a user's role and/or whether they are active.
///
/// When the role or the active flag actually changes, all of the user's sessions end at once:
/// their old token gets `401` on the next request. Restating the current values changes nothing.
/// A change that would leave the business without an active owner is refused.
#[utoipa::path(
    patch,
    path = "/users/{id}",
    tag = "users",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the user to change")),
    request_body = UpdateUserRequest,
    responses(
        (status = 200, description = "The user after the change", body = UpdateUserResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 404, description = "There is no such user (`not_found`)", body = ErrorBody),
        (status = 409, description = "The change would leave no active owner (`last_owner`), or the business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID, the role is unknown, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn update_user(
    State(state): State<AppState>,
    _owner: OwnerOnly,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<UpdateUserRequest>,
) -> Result<Json<UpdateUserResponse>, ApiError> {
    let user = state
        .store
        .update_user(id, request.role, request.active)
        .await?;
    Ok(Json(UpdateUserResponse { user: user.into() }))
}

/// Replaces a user's password. Owners only.
///
/// Meant for an owner who sets a new password for someone who forgot theirs. All of the user's
/// sessions end at once: their old tokens get `401` on the next request, and so does the
/// caller's own token when the caller resets their own password through this route. It does not
/// change whether the user is active: an inactive user stays inactive. When no owner can sign
/// in any more, `gridflow-api reset-owner <username>` on the server's machine sets an owner's
/// password and activates them.
#[utoipa::path(
    put,
    path = "/users/{id}/password",
    tag = "users",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the user whose password is replaced")),
    request_body = SetPasswordRequest,
    responses(
        (status = 204, description = "The password was replaced and the user's sessions were revoked"),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 404, description = "There is no such user (`not_found`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID, the password is not 10 to 128 characters, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn set_password(
    State(state): State<AppState>,
    _owner: OwnerOnly,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<SetPasswordRequest>,
) -> Result<StatusCode, ApiError> {
    validate_password(&request.password)?;
    let password_hash = hash_password_blocking(request.password).await?;
    state.store.set_password(id, &password_hash, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_the_passwords() {
        let create = CreateUserRequest {
            username: "maria".into(),
            display_name: "Maria Lopez".into(),
            password: "another good password".into(),
            role: Role::Bookkeeper,
        };
        let shown = format!("{create:?}");
        assert!(!shown.contains("another good password"), "{shown}");
        assert!(
            shown.contains("maria") && shown.contains(REDACTED),
            "{shown}"
        );
        let set = SetPasswordRequest {
            password: "a brand new password".into(),
        };
        let shown = format!("{set:?}");
        assert!(!shown.contains("a brand new password"), "{shown}");
        assert!(shown.contains(REDACTED), "{shown}");
    }
}
