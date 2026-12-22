//! Request extractors whose rejections are the API's own JSON errors, and the idempotency headers.

use std::convert::Infallible;

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::rejection::{BytesRejection, PathRejection};
use axum::extract::{FromRequest, FromRequestParts, OriginalUri, Path, Query, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponseParts, ResponseParts};
use serde::de::DeserializeOwned;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::IdempotencyKey;

/// A JSON request body that is rejected with an [`ApiError`] instead of axum's plain-text
/// rejection.
///
/// Malformed JSON, a missing or mistyped field, a wrong `Content-Type` and an unreadable or
/// oversized body all become `422 validation_error`: clients handle one stable code for "your
/// request body is not acceptable" and never have to parse a plain-text error.
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(request, state).await {
            Ok(Json(value)) => Ok(ApiJson(value)),
            Err(rejection) => Err(ApiError::Validation(rejection.body_text())),
        }
    }
}

/// The header with the idempotency key of a request.
pub const IDEMPOTENCY_KEY: &str = "Idempotency-Key";
/// The header that marks an answer as a replay.
pub const IDEMPOTENCY_REPLAYED: &str = "Idempotency-Replayed";

/// The OpenAPI documentation of [`IDEMPOTENCY_KEY`]; [`Recording`] reads it.
#[derive(IntoParams)]
#[into_params(parameter_in = Header)]
pub struct IdempotencyHeader {
    /// A UUID the client makes for this operation and sends again when it retries, so that it is
    /// never recorded twice. The same request with the same key answers with the operation
    /// already recorded, as it stands now, and `Idempotency-Replayed: true`. The key with another
    /// request or another user is `409 idempotency_key_reused`; a value that is not a UUID is
    /// `422 validation_error`. A refused request leaves its key free.
    #[param(rename = "Idempotency-Key")]
    pub key: Option<Uuid>,
}

/// The JSON body of a request that records one operation, and its idempotency key if it has one.
///
/// The body is rejected exactly as [`ApiJson`] rejects it; before that, an `Idempotency-Key`
/// that is not a single UUID is `422 validation_error`.
pub struct Recording<T> {
    pub key: Option<IdempotencyKey>,
    pub request: T,
}

impl<S, T> FromRequest<S> for Recording<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Some(key) = idempotency_key(request.headers())? else {
            let ApiJson(request) = ApiJson::from_request(request, state).await?;
            return Ok(Recording { key: None, request });
        };
        let (mut parts, body) = request.into_parts();
        // A nested router sees the path without its prefix; the client sent the original one.
        let Ok(OriginalUri(uri)) = OriginalUri::from_request_parts(&mut parts, state).await;
        let whole = Request::from_parts(parts.clone(), body);
        let body = Bytes::from_request(whole, state)
            .await
            .map_err(|rejection| ApiError::Validation(rejection.body_text()))?;
        let key = IdempotencyKey::new(key, parts.method.as_str(), uri.path(), &body);
        let request = Request::from_parts(parts, Body::from(body));
        let ApiJson(request) = ApiJson::from_request(request, state).await?;
        Ok(Recording {
            key: Some(key),
            request,
        })
    }
}

fn idempotency_key(headers: &HeaderMap) -> Result<Option<Uuid>, ApiError> {
    let mut values = headers.get_all(IDEMPOTENCY_KEY).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    value
        .to_str()
        .ok()
        .filter(|_| values.next().is_none())
        .and_then(|text| Uuid::parse_str(text).ok())
        .map(Some)
        .ok_or_else(|| ApiError::Validation(format!("{IDEMPOTENCY_KEY} must be one UUID")))
}

/// Adds `Idempotency-Replayed: true` to the answer when it is a replay, and nothing otherwise.
pub struct Replayed(pub bool);

impl IntoResponseParts for Replayed {
    type Error = Infallible;

    fn into_response_parts(self, mut parts: ResponseParts) -> Result<ResponseParts, Infallible> {
        if self.0 {
            parts
                .headers_mut()
                .insert(IDEMPOTENCY_REPLAYED, HeaderValue::from_static("true"));
        }
        Ok(parts)
    }
}

/// A raw request body, such as an uploaded image, that is rejected with an [`ApiError`] instead
/// of axum's plain-text rejection.
///
/// A body over the route's limit (axum's `DefaultBodyLimit`) becomes `413 payload_too_large`;
/// any other failure to read it becomes `422 validation_error`.
pub struct ApiBytes(pub Bytes);

impl<S> FromRequest<S> for ApiBytes
where
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Bytes::from_request(request, state).await {
            Ok(bytes) => Ok(ApiBytes(bytes)),
            Err(rejection) => Err(bytes_rejection_to_error(&rejection)),
        }
    }
}

fn bytes_rejection_to_error(rejection: &BytesRejection) -> ApiError {
    if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
        ApiError::PayloadTooLarge
    } else {
        ApiError::Validation(rejection.body_text())
    }
}

/// Path parameters that are rejected with an [`ApiError`] instead of axum's plain-text rejection.
///
/// A value that does not parse, such as `not-a-uuid` for a `Uuid`, becomes
/// `422 validation_error`. A route that asks for a parameter it does not declare is a bug of the
/// server, not of the client, and becomes `500 internal_error`.
pub struct ApiPath<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiPath<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Send,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Path::<T>::from_request_parts(parts, state).await {
            Ok(Path(value)) => Ok(ApiPath(value)),
            Err(rejection) => Err(path_rejection_to_error(&rejection)),
        }
    }
}

/// Query-string parameters that are rejected with an [`ApiError`] instead of axum's plain-text
/// rejection.
///
/// A value that does not parse, such as an unknown status for an enum, becomes
/// `422 validation_error`. Parameters left out are the handler's defaults: declare them as
/// `Option` or with `#[serde(default)]`.
pub struct ApiQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiQuery<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(value)) => Ok(ApiQuery(value)),
            Err(rejection) => Err(ApiError::Validation(rejection.body_text())),
        }
    }
}

fn path_rejection_to_error(rejection: &PathRejection) -> ApiError {
    if rejection.status() == StatusCode::INTERNAL_SERVER_ERROR {
        ApiError::Backend(rejection.body_text())
    } else {
        ApiError::Validation(rejection.body_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{Method, header};
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct Probe {
        name: String,
    }

    fn request(content_type: Option<&str>, body: &str) -> Request {
        let mut builder = Request::builder().method(Method::POST).uri("/");
        if let Some(content_type) = content_type {
            builder = builder.header(header::CONTENT_TYPE, content_type);
        }
        builder.body(Body::from(body.to_owned())).unwrap()
    }

    async fn extract(content_type: Option<&str>, body: &str) -> Result<Probe, ApiError> {
        ApiJson::<Probe>::from_request(request(content_type, body), &())
            .await
            .map(|ApiJson(probe)| probe)
    }

    #[tokio::test]
    async fn a_valid_body_is_extracted() {
        let probe = extract(Some("application/json"), r#"{"name":"x"}"#)
            .await
            .unwrap();
        assert_eq!(probe.name, "x");
    }

    #[tokio::test]
    async fn every_kind_of_bad_body_is_a_validation_error() {
        let cases = [
            (Some("application/json"), "{ nope"),
            (Some("application/json"), "{}"),
            (Some("application/json"), r#"{"name":1}"#),
            (Some("text/plain"), r#"{"name":"x"}"#),
            (None, r#"{"name":"x"}"#),
        ];
        for (content_type, body) in cases {
            let error = extract(content_type, body).await.unwrap_err();
            assert!(
                matches!(&error, ApiError::Validation(message) if !message.is_empty()),
                "{content_type:?} {body:?}: {error:?}"
            );
        }
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Filter {
        status: Option<String>,
        limit: Option<u32>,
    }

    async fn query(uri: &str) -> Result<Filter, ApiError> {
        let (mut parts, _) = Request::builder()
            .uri(uri)
            .body(Body::empty())
            .unwrap()
            .into_parts();
        ApiQuery::<Filter>::from_request_parts(&mut parts, &())
            .await
            .map(|ApiQuery(filter)| filter)
    }

    #[tokio::test]
    async fn a_valid_query_is_extracted_and_parameters_are_optional() {
        let filter = query("/?status=sold&limit=3").await.unwrap();
        assert_eq!(
            (filter.status.as_deref(), filter.limit),
            (Some("sold"), Some(3))
        );
        let filter = query("/").await.unwrap();
        assert_eq!((filter.status, filter.limit), (None, None));
    }

    #[tokio::test]
    async fn a_bad_query_is_a_validation_error() {
        for uri in [
            "/?limit=many",
            "/?limit=-1",
            "/?unknown=1",
            "/?status=a&status=b",
        ] {
            let error = query(uri).await.unwrap_err();
            assert!(
                matches!(&error, ApiError::Validation(message) if !message.is_empty()),
                "{uri}: {error:?}"
            );
        }
    }

    async fn bytes(body: Vec<u8>) -> Result<Bytes, ApiError> {
        let request = Request::builder()
            .method(Method::PUT)
            .uri("/")
            .body(Body::from(body))
            .unwrap();
        ApiBytes::from_request(request, &())
            .await
            .map(|ApiBytes(bytes)| bytes)
    }

    #[tokio::test]
    async fn a_raw_body_within_the_limit_is_extracted() {
        let body = bytes(vec![7; 16]).await.unwrap();
        assert_eq!(body.as_ref(), &[7; 16]);
    }

    #[tokio::test]
    async fn a_raw_body_over_the_default_limit_is_payload_too_large() {
        let error = bytes(vec![7; 2 * 1024 * 1024 + 1]).await.unwrap_err();
        assert!(matches!(error, ApiError::PayloadTooLarge), "{error:?}");
    }

    #[tokio::test]
    async fn a_route_without_the_declared_parameter_is_a_server_error() {
        let (mut parts, _) = request(None, "").into_parts();
        let error = match ApiPath::<uuid::Uuid>::from_request_parts(&mut parts, &()).await {
            Ok(_) => panic!("a request without path parameters was accepted"),
            Err(error) => error,
        };
        assert!(matches!(error, ApiError::Backend(_)), "{error:?}");
    }
}
