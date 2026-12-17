//! Request extractors whose rejections are the API's own JSON errors.

use axum::Json;
use axum::extract::{FromRequest, Request};
use serde::de::DeserializeOwned;

use crate::error::ApiError;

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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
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
}
