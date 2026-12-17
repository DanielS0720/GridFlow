//! The `AuthUser` extractor and role checks.

use axum::extract::FromRequestParts;
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use chrono::Utc;
use gridflow_store::{Role, User};
use uuid::Uuid;

use crate::AppState;
use crate::auth::token::hash_token;
use crate::error::ApiError;

/// The user behind a valid `Authorization: Bearer <token>` header, and the session it belongs to.
///
/// As an extractor it first checks that the business is set up (`409 not_initialized` if not,
/// whatever the request carries), then looks the token up. A missing, malformed, unknown,
/// revoked or expired token, and a token of an inactive user, are all `401 unauthenticated`.
/// Putting it first among a handler's extractors makes authentication come before any
/// validation of the rest of the request.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user: User,
    pub session_id: Uuid,
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if !state.store.is_initialized().await? {
            return Err(ApiError::NotInitialized);
        }
        let token_hash = bearer_token(&parts.headers)
            .and_then(hash_token)
            .ok_or(ApiError::Unauthenticated)?;
        let (session, user) = state
            .store
            .session_by_token_hash(token_hash, Utc::now())
            .await?
            .ok_or(ApiError::Unauthenticated)?;
        Ok(AuthUser {
            user,
            session_id: session.id,
        })
    }
}

/// The token of the request's single `Authorization: Bearer <token>` header. The scheme name is
/// case-insensitive; a second `Authorization` header makes the request ambiguous, so it has no
/// token.
fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let (scheme, token) = value.to_str().ok()?.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then_some(token.trim_start_matches(' '))
}

/// Succeeds if the user has one of the `allowed` roles, and is `403 forbidden` otherwise.
pub fn require_role(user: &AuthUser, allowed: &[Role]) -> Result<(), ApiError> {
    if allowed.contains(&user.user.role) {
        Ok(())
    } else {
        Err(ApiError::Forbidden)
    }
}

/// Proof that the request is authenticated and made by an owner, with the user behind it.
///
/// Because it is an extractor, it runs before the body and the path of the request are read:
/// authentication and then authorization come before any validation, so a caller who is not an
/// owner gets `403 forbidden` whatever else is wrong with the request.
#[derive(Debug, Clone)]
pub struct OwnerOnly(pub AuthUser);

impl FromRequestParts<AppState> for OwnerOnly {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = AuthUser::from_request_parts(parts, state).await?;
        require_role(&auth, &[Role::Owner])?;
        Ok(OwnerOnly(auth))
    }
}

/// Proof that the request is authenticated and made by an owner or a bookkeeper, with the user
/// behind it.
///
/// Like [`OwnerOnly`] it is an extractor, so it runs before the body and the path are read: a
/// viewer gets `403 forbidden` whatever else is wrong with the request.
#[derive(Debug, Clone)]
pub struct Writer(pub AuthUser);

impl FromRequestParts<AppState> for Writer {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = AuthUser::from_request_parts(parts, state).await?;
        require_role(&auth, &[Role::Owner, Role::Bookkeeper])?;
        Ok(Writer(auth))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use chrono::DateTime;

    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    fn auth_user(role: Role) -> AuthUser {
        AuthUser {
            user: User {
                id: Uuid::from_u128(1),
                username: "daniel".into(),
                display_name: "Daniel".into(),
                role,
                active: true,
                created_at: DateTime::from_timestamp(0, 0).unwrap(),
            },
            session_id: Uuid::from_u128(2),
        }
    }

    #[test]
    fn the_token_follows_a_case_insensitive_bearer_scheme() {
        for scheme in ["Bearer", "bearer", "BEARER", "bEaReR"] {
            let value = format!("{scheme} abc");
            assert_eq!(bearer_token(&headers(&[&value])), Some("abc"), "{scheme}");
        }
        assert_eq!(bearer_token(&headers(&["Bearer   abc"])), Some("abc"));
    }

    #[test]
    fn anything_else_has_no_token() {
        let cases: [&[&str]; 8] = [
            &[],
            &[""],
            &["Bearer"],
            &["Basic abc"],
            &["Token abc"],
            &["abc"],
            &["Bearerabc"],
            &["Bearer abc", "Bearer def"],
        ];
        for values in cases {
            assert_eq!(bearer_token(&headers(values)), None, "{values:?}");
        }
    }

    #[test]
    fn an_unreadable_header_has_no_token() {
        let mut map = HeaderMap::new();
        map.insert(
            AUTHORIZATION,
            HeaderValue::from_bytes(b"Bearer \xff\xfe").unwrap(),
        );
        assert_eq!(bearer_token(&map), None);
    }

    #[test]
    fn require_role_allows_only_the_listed_roles() {
        let all = [Role::Owner, Role::Bookkeeper, Role::Viewer];
        for role in all {
            let user = auth_user(role);
            for allowed in [
                &[][..],
                &[Role::Owner][..],
                &[Role::Owner, Role::Bookkeeper][..],
                &all[..],
            ] {
                let result = require_role(&user, allowed);
                if allowed.contains(&role) {
                    assert!(result.is_ok(), "{role:?} in {allowed:?}");
                } else {
                    assert!(
                        matches!(result, Err(ApiError::Forbidden)),
                        "{role:?} in {allowed:?}"
                    );
                }
            }
        }
    }
}
