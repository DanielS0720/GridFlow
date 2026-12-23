#![doc = "Typed async HTTP client for the GridFlow REST API.\n\nThe requests and responses are the API's own types (re-exported as [`api`]), so the client and the server cannot drift apart."]

mod admin;
mod auth;
mod catalog;
mod disposition;
mod error;
mod ops;
mod reports;
mod url;
mod version;

use std::error::Error;
use std::fmt;
use std::io;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use reqwest::header::RETRY_AFTER;
use reqwest::redirect::Policy;
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use rustls::CertificateError;
use serde::Serialize;
use serde::de::DeserializeOwned;

pub use ::url::Url;
pub use admin::{BackupSaved, LogoFile};
pub use disposition::safe_file_name;
pub use error::ClientError;
pub use gridflow_api as api;
pub use gridflow_api::error::ErrorDetails;
pub use reports::{Download, ReportFile};
pub use url::parse_server_url;
pub use version::{Compatibility, MIN_SCHEMA_VERSION, check_compatibility};

use gridflow_api::API_PREFIX;
use gridflow_api::error::ErrorBody;
use gridflow_api::extract::IDEMPOTENCY_KEY;
use url::is_loopback;
use uuid::Uuid;

/// How long connecting to the server may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a whole request, response body included, may take, unless it has its own limit.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// A client for one GridFlow server.
///
/// Cheap to clone: clones share the HTTP connection pool, the base URL and the session token, so
/// a login, a logout or a new base URL through one clone is seen by all of them.
#[derive(Clone)]
pub struct ApiClient {
    /// For remote servers: follows the proxy environment variables (`HTTPS_PROXY` and the like).
    http: reqwest::Client,
    /// For loopback addresses: never uses a proxy.
    loopback: reqwest::Client,
    base: Arc<RwLock<Url>>,
    token: Arc<RwLock<Option<String>>>,
}

/// Never shows the token, only whether there is one.
impl fmt::Debug for ApiClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiClient")
            .field("base_url", &self.base_url().as_str())
            .field("has_token", &self.token().is_some())
            .finish_non_exhaustive()
    }
}

/// What a `401` means for a request.
#[derive(Clone, Copy, PartialEq, Eq)]
enum On401 {
    /// The token is missing or no longer valid: [`ClientError::Unauthenticated`].
    Unauthenticated,
    /// The server's error body is the answer, such as `invalid_credentials` on login.
    KeepBody,
}

impl ApiClient {
    /// A client for the server at `base`, without a token.
    ///
    /// `base` must come from [`parse_server_url`] or be the embedded server's own loopback URL
    /// (`http://127.0.0.1:<port>/`): this constructor does not check the https rule itself.
    ///
    /// Connecting times out after 5 s and a whole request after 30 s, except the backup (600 s)
    /// and report downloads (120 s). Redirects are never followed, so the token cannot be sent to
    /// a host `base` did not name. A remote server is reached through the proxy that the
    /// environment variables name, if any; the proxy settings of the system are not read. This
    /// computer is never reached through one, so what the app sends to its embedded server,
    /// passwords included, stays on it. TLS is rustls with the `ring` provider, which this
    /// installs for the process if none is installed yet.
    pub fn new(base: Url) -> Result<ApiClient, ClientError> {
        gridflow_api::fx::install_crypto_provider();
        let builder = || {
            reqwest::Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .timeout(REQUEST_TIMEOUT)
                .redirect(Policy::none())
        };
        let build = |builder: reqwest::ClientBuilder| {
            builder
                .build()
                .map_err(|error| ClientError::Network(error_chain(&error)))
        };
        Ok(ApiClient {
            http: build(builder())?,
            loopback: build(builder().no_proxy())?,
            base: Arc::new(RwLock::new(base)),
            token: Arc::new(RwLock::new(None)),
        })
    }

    /// The server URL requests go to.
    pub fn base_url(&self) -> Url {
        self.base
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Points this client and all its clones at another server URL, such as the embedded server
    /// after it restarted on a new port. The token is kept.
    ///
    /// Like [`ApiClient::new`], `url` must come from [`parse_server_url`] or be the embedded
    /// server's own loopback URL: the https rule is not checked here.
    pub fn set_base_url(&self, url: Url) {
        *self.base.write().unwrap_or_else(PoisonError::into_inner) = url;
    }

    /// The session token sent as `Authorization: Bearer`, if any.
    pub fn token(&self) -> Option<String> {
        self.token
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Replaces the session token of this client and all its clones.
    pub fn set_token(&self, token: Option<String>) {
        *self.token.write().unwrap_or_else(PoisonError::into_inner) = token;
    }

    /// A request to `path` under `/api/v1/` (such as `auth/me`), with the token if there is one.
    fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, ClientError> {
        let relative = format!("{}/{path}", API_PREFIX.trim_start_matches('/'));
        let url = self
            .base_url()
            .join(&relative)
            .map_err(|error| ClientError::InvalidUrl(error.to_string()))?;
        // Decided for each request: `set_base_url` can move the client from one to the other.
        let http = if is_loopback(&url) {
            &self.loopback
        } else {
            &self.http
        };
        let request = http.request(method, url);
        Ok(match self.token() {
            Some(token) => request.bearer_auth(token),
            None => request,
        })
    }

    /// Sends `request` and turns a transport failure or an error status into a [`ClientError`].
    async fn send(&self, request: RequestBuilder, on_401: On401) -> Result<Response, ClientError> {
        let response = request.send().await.map_err(transport_error)?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        if status == StatusCode::UNAUTHORIZED && on_401 == On401::Unauthenticated {
            return Err(ClientError::Unauthenticated);
        }
        if status == StatusCode::SERVICE_UNAVAILABLE {
            let retry_after = retry_after(&response);
            return Err(ClientError::Busy { retry_after });
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry_after = retry_after(&response);
            return Err(ClientError::TooManyAttempts { retry_after });
        }
        let body: ErrorBody = decode(response).await?;
        Err(ClientError::Api {
            status: status.as_u16(),
            code: body.code,
            message: body.message,
            details: body.details,
        })
    }

    /// Sends `request` and decodes the JSON body of a successful response.
    async fn json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        on_401: On401,
    ) -> Result<T, ClientError> {
        let response = self.send(request, on_401).await?;
        decode(response).await
    }

    /// Sends `request` and ignores the body of a successful response.
    async fn empty(&self, request: RequestBuilder) -> Result<(), ClientError> {
        self.send(request, On401::Unauthenticated).await.map(drop)
    }

    /// `GET path` and decodes the JSON answer.
    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ClientError> {
        let request = self.request(Method::GET, path)?;
        self.json(request, On401::Unauthenticated).await
    }

    /// `GET path?query` and decodes the JSON answer.
    async fn get_with<Q: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        path: &str,
        query: &Q,
    ) -> Result<T, ClientError> {
        let request = self.request(Method::GET, path)?.query(query);
        self.json(request, On401::Unauthenticated).await
    }

    /// `method path` with a JSON body, and decodes the JSON answer.
    async fn send_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &B,
    ) -> Result<T, ClientError> {
        let request = self.request(method, path)?.json(body);
        self.json(request, On401::Unauthenticated).await
    }

    /// `POST path` with a JSON body that records one operation, under the idempotency `key`, and
    /// decodes the JSON answer.
    async fn record_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        path: &str,
        key: Uuid,
        body: &B,
    ) -> Result<T, ClientError> {
        let request = self
            .request(Method::POST, path)?
            .header(IDEMPOTENCY_KEY, key.to_string())
            .json(body);
        self.json(request, On401::Unauthenticated).await
    }
}

/// The `Retry-After` of `response` when it is a number of seconds.
fn retry_after(response: &Response) -> Option<u64> {
    let value = response.headers().get(RETRY_AFTER)?;
    value.to_str().ok()?.trim().parse().ok()
}

/// Reads `response` as JSON of type `T`; anything else is [`ClientError::Decode`].
async fn decode<T: DeserializeOwned>(response: Response) -> Result<T, ClientError> {
    let bytes = response.bytes().await.map_err(transport_error)?;
    serde_json::from_slice(&bytes).map_err(|error| {
        ClientError::Decode(format!(
            "the response is not a GridFlow API answer: {error}"
        ))
    })
}

fn transport_error(error: reqwest::Error) -> ClientError {
    if error.is_timeout() {
        ClientError::Timeout
    } else if error.is_decode() {
        ClientError::Decode(error_chain(&error))
    } else if let Some(reason) = certificate_error(&error) {
        ClientError::Tls(reason.to_string())
    } else {
        ClientError::Network(error_chain(&error))
    }
}

/// Why the server's certificate was refused, if that is what is behind `error`.
fn certificate_error<'a>(error: &'a (dyn Error + 'static)) -> Option<&'a CertificateError> {
    let mut next = Some(error);
    while let Some(error) = next {
        if let Some(rustls::Error::InvalidCertificate(reason)) = error.downcast_ref() {
            return Some(reason);
        }
        // The `source` of an I/O error skips the error that it wraps, which here is rustls's.
        let wrapped = error
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref);
        next = match wrapped {
            Some(wrapped) => Some(wrapped),
            None => error.source(),
        };
    }
    None
}

/// The error and its causes, joined with `: `.
fn error_chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> ApiClient {
        ApiClient::new(Url::parse("http://127.0.0.1:1/").unwrap()).unwrap()
    }

    #[test]
    fn debug_never_shows_the_token() {
        let client = client();
        client.set_token(Some("secret-token-value".into()));
        let text = format!("{client:?}");
        assert!(!text.contains("secret-token-value"), "{text}");
        assert!(text.contains("has_token: true"), "{text}");
    }

    #[test]
    fn only_a_refused_certificate_is_a_certificate_error() {
        let wrapped = |error: rustls::Error| {
            io::Error::other(io::Error::new(io::ErrorKind::InvalidData, error))
        };
        for reason in [
            CertificateError::Expired,
            CertificateError::NotValidForName,
            CertificateError::UnknownIssuer,
        ] {
            let error = wrapped(rustls::Error::InvalidCertificate(reason.clone()));
            assert_eq!(certificate_error(&error), Some(&reason));
        }
        let alert = rustls::Error::AlertReceived(rustls::AlertDescription::HandshakeFailure);
        assert_eq!(certificate_error(&wrapped(alert)), None);
        let refused = io::Error::from(io::ErrorKind::ConnectionRefused);
        assert_eq!(certificate_error(&refused), None);
    }

    #[test]
    fn clones_share_the_token_and_the_base_url() {
        let client = client();
        let clone = client.clone();
        client.set_token(Some("abc".into()));
        assert_eq!(clone.token().as_deref(), Some("abc"));
        let moved = Url::parse("http://127.0.0.1:4242/").unwrap();
        clone.set_base_url(moved.clone());
        assert_eq!(client.base_url(), moved);
        client.set_token(None);
        assert_eq!(clone.token(), None);
    }

    #[test]
    fn requests_go_under_the_api_prefix() {
        let client = client();
        let request = client
            .request(Method::GET, "auth/me")
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(request.url().as_str(), "http://127.0.0.1:1/api/v1/auth/me");
        assert!(request.headers().get("authorization").is_none());
        client.set_token(Some("abc".into()));
        let request = client
            .request(Method::GET, "health")
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(request.headers()["authorization"], "Bearer abc");
    }
}
