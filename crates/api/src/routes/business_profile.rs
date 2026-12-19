//! `/api/v1/business-profile`: the business identity printed on reports (legal name, tax id,
//! contact details and brand colours) and the business logo.

use axum::Json;
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{SubsecRound, Utc};
use gridflow_store::{BusinessProfile, Logo};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::extract::{AuthUser, OwnerOnly};
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiBytes, ApiJson};
use crate::logo;

const MAX_TEXT_CHARS: usize = 200;
const MAX_ADDRESS_CHARS: usize = 500;
/// What the logo is served with: no sniffing, and an SVG that cannot run or load anything even
/// when it is opened on its own.
const LOGO_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'";

/// The business identity as the API shows it.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct BusinessProfileDto {
    /// The business name from the settings (`PATCH /settings` changes it).
    #[schema(example = "Acme Supplies")]
    pub business_name: String,
    #[schema(example = "Acme Supplies S.A. de C.V.")]
    pub legal_name: Option<String>,
    #[schema(example = "ASU010101AB1")]
    pub tax_id: Option<String>,
    pub address: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub website: Option<String>,
    /// `#RRGGBB`, upper case.
    #[schema(example = "#1F2937")]
    pub brand_primary: String,
    /// `#RRGGBB`, upper case.
    #[schema(example = "#4B5563")]
    pub brand_secondary: String,
    /// `#RRGGBB`, upper case.
    #[schema(example = "#1565C0")]
    pub brand_accent: String,
    /// Whether a logo is set (`GET /business-profile/logo` serves it).
    pub has_logo: bool,
}

/// The whole business profile. Text fields left out or blank are cleared.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateBusinessProfileRequest {
    /// At most 200 characters after trimming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legal_name: Option<String>,
    /// At most 200 characters after trimming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tax_id: Option<String>,
    /// At most 500 characters after trimming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// At most 200 characters after trimming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    /// At most 200 characters after trimming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// At most 200 characters after trimming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    /// `#RRGGBB` (either case; stored in upper case).
    #[schema(example = "#1F2937")]
    pub brand_primary: String,
    /// `#RRGGBB` (either case; stored in upper case).
    #[schema(example = "#4B5563")]
    pub brand_secondary: String,
    /// `#RRGGBB` (either case; stored in upper case).
    #[schema(example = "#1565C0")]
    pub brand_accent: String,
}

/// An optional text field: trimmed, at most `max_chars` characters, without control characters.
/// Blank means there is none.
fn optional_text(
    field: &str,
    value: Option<String>,
    max_chars: usize,
) -> Result<Option<String>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let value = value.trim();
    if value.chars().count() > max_chars {
        return Err(ApiError::Validation(format!(
            "{field} must be at most {max_chars} characters"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(ApiError::Validation(format!(
            "{field} must not contain control characters"
        )));
    }
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

/// A `#RRGGBB` colour in upper case.
fn colour(field: &str, value: &str) -> Result<String, ApiError> {
    let digits = value.strip_prefix('#').unwrap_or_default();
    if digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(value.to_ascii_uppercase())
    } else {
        Err(ApiError::Validation(format!(
            "{field} must be a colour like #1F2937"
        )))
    }
}

impl UpdateBusinessProfileRequest {
    fn validate(self) -> Result<BusinessProfile, ApiError> {
        Ok(BusinessProfile {
            legal_name: optional_text("legal_name", self.legal_name, MAX_TEXT_CHARS)?,
            tax_id: optional_text("tax_id", self.tax_id, MAX_TEXT_CHARS)?,
            address: optional_text("address", self.address, MAX_ADDRESS_CHARS)?,
            phone: optional_text("phone", self.phone, MAX_TEXT_CHARS)?,
            email: optional_text("email", self.email, MAX_TEXT_CHARS)?,
            website: optional_text("website", self.website, MAX_TEXT_CHARS)?,
            brand_primary: colour("brand_primary", &self.brand_primary)?,
            brand_secondary: colour("brand_secondary", &self.brand_secondary)?,
            brand_accent: colour("brand_accent", &self.brand_accent)?,
        })
    }
}

async fn shown(state: &AppState, profile: BusinessProfile) -> Result<BusinessProfileDto, ApiError> {
    let business_name = state.store.settings().await?.business_name;
    let has_logo = state.store.logo().await?.is_some();
    Ok(BusinessProfileDto {
        business_name,
        legal_name: profile.legal_name,
        tax_id: profile.tax_id,
        address: profile.address,
        phone: profile.phone,
        email: profile.email,
        website: profile.website,
        brand_primary: profile.brand_primary,
        brand_secondary: profile.brand_secondary,
        brand_accent: profile.brand_accent,
        has_logo,
    })
}

/// The business identity printed on reports.
#[utoipa::path(
    get,
    path = "/business-profile",
    tag = "business-profile",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The business profile", body = BusinessProfileDto),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn get_business_profile(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<BusinessProfileDto>, ApiError> {
    let profile = state.store.business_profile().await?;
    Ok(Json(shown(&state, profile).await?))
}

/// Replaces the business profile: legal name, tax id, contact details and brand colours. Owners
/// only.
#[utoipa::path(
    put,
    path = "/business-profile",
    tag = "business-profile",
    security(("bearer" = [])),
    request_body = UpdateBusinessProfileRequest,
    responses(
        (status = 200, description = "The profile after the change", body = BusinessProfileDto),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is too long, a colour is not `#RRGGBB`, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn update_business_profile(
    State(state): State<AppState>,
    _owner: OwnerOnly,
    ApiJson(request): ApiJson<UpdateBusinessProfileRequest>,
) -> Result<Json<BusinessProfileDto>, ApiError> {
    let profile = state
        .store
        .update_business_profile(request.validate()?)
        .await?;
    Ok(Json(shown(&state, profile).await?))
}

/// The business logo, with the media type it was uploaded as. It is served with
/// `X-Content-Type-Options: nosniff` and a `Content-Security-Policy` that lets an SVG neither run
/// scripts nor load anything. It is private to the business and the owner can replace it at any
/// time, so it is never cached (`Cache-Control: no-store`).
#[utoipa::path(
    get,
    path = "/business-profile/logo",
    tag = "business-profile",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The logo", content(
            ("image/png"),
            ("image/jpeg"),
            ("image/svg+xml"),
        )),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 404, description = "No logo is set (`not_found`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn get_logo(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Response, ApiError> {
    let logo = state.store.logo().await?.ok_or(ApiError::NotFound)?;
    let media_type = HeaderValue::from_str(&logo.media_type)
        .map_err(|_| ApiError::Backend(format!("stored logo type {:?}", logo.media_type)))?;
    Ok((
        [
            (CONTENT_TYPE, media_type),
            (CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
            (
                HeaderName::from_static("content-security-policy"),
                HeaderValue::from_static(LOGO_CSP),
            ),
        ],
        logo.bytes,
    )
        .into_response())
}

/// Uploads the business logo, replacing any previous one. Owners only.
///
/// The body is the raw file, at most 1 MiB, with `Content-Type` `image/png`, `image/jpeg` or
/// `image/svg+xml`, at most 4096 × 4096 pixels. PNG and JPEG are stored as sent. An SVG is
/// stored sanitised: only its drawing is kept, without scripts, event handlers, links, external
/// references or text, and embedded images only as PNG or JPEG `data:` URLs.
#[utoipa::path(
    put,
    path = "/business-profile/logo",
    tag = "business-profile",
    security(("bearer" = [])),
    request_body(description = "The logo file", content(
        ("image/png"),
        ("image/jpeg"),
        ("image/svg+xml"),
    )),
    responses(
        (status = 204, description = "The logo was stored"),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 413, description = "The file is larger than 1 MiB (`payload_too_large`)", body = ErrorBody),
        (status = 422, description = "The type is not accepted, the file does not match it, cannot be read or is larger than 4096 × 4096 (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn put_logo(
    State(state): State<AppState>,
    _owner: OwnerOnly,
    headers: HeaderMap,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let media_type = logo::media_type(&headers)?;
    let bytes = tokio::task::spawn_blocking(move || logo::sanitize(media_type, &body))
        .await
        .map_err(|error| ApiError::Backend(format!("logo check failed: {error}")))??;
    let sha256: [u8; 32] = Sha256::digest(&bytes).into();
    state
        .store
        .set_logo(Some(Logo {
            media_type: media_type.to_owned(),
            bytes,
            sha256,
            updated_at: Utc::now().trunc_subsecs(0),
        }))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Removes the business logo. Removing it when none is set is not an error. Owners only.
#[utoipa::path(
    delete,
    path = "/business-profile/logo",
    tag = "business-profile",
    security(("bearer" = [])),
    responses(
        (status = 204, description = "There is no logo now"),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is not an owner (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn delete_logo(
    State(state): State<AppState>,
    _owner: OwnerOnly,
) -> Result<StatusCode, ApiError> {
    state.store.set_logo(None).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_six_hex_digits_and_upper_cased() {
        assert_eq!(colour("c", "#a1b2c3").unwrap(), "#A1B2C3");
        assert_eq!(colour("c", "#1F2937").unwrap(), "#1F2937");
        for bad in [
            "",
            "#",
            "a1b2c3",
            "#a1b2c",
            "#a1b2c3d",
            "#g1b2c3",
            "##a1b2c",
            "#a1b2c\u{e9}",
        ] {
            assert!(
                matches!(colour("c", bad), Err(ApiError::Validation(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn optional_text_is_trimmed_bounded_and_blank_is_none() {
        assert_eq!(optional_text("f", None, 3).unwrap(), None);
        assert_eq!(optional_text("f", Some("  ".into()), 3).unwrap(), None);
        assert_eq!(
            optional_text("f", Some(" ñññ ".into()), 3)
                .unwrap()
                .as_deref(),
            Some("ñññ")
        );
        assert!(optional_text("f", Some("abcd".into()), 3).is_err());
        assert!(optional_text("f", Some("a\nb".into()), 3).is_err());
    }
}
