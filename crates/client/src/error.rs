//! The client error type.

use gridflow_api::error::ErrorDetails;
use thiserror::Error;

/// Every way a client call can fail.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ClientError {
    /// The server answered with a GridFlow error body, such as `404 not_found` or, on login,
    /// `401 invalid_credentials`.
    #[error("{message} ({code}, HTTP {status})")]
    Api {
        status: u16,
        code: String,
        message: String,
        /// Which line of the request the error is about, when the server names one.
        details: Option<ErrorDetails>,
    },
    /// The token is missing, expired or revoked: the user must log in again.
    #[error("authentication is required")]
    Unauthenticated,
    /// The server is too busy (`503`); `retry_after` is its `Retry-After` in seconds, if any.
    #[error("the server is busy")]
    Busy { retry_after: Option<u64> },
    /// Too many sign-ins failed, so the server refuses more for now (`429`); `retry_after` is its
    /// `Retry-After` in seconds, if any. The password was not checked.
    #[error("too many failed attempts")]
    TooManyAttempts { retry_after: Option<u64> },
    /// The server took too long to accept the connection or to answer.
    #[error("the server took too long to answer")]
    Timeout,
    /// The server's certificate is not trusted: expired, for another name, or from an unknown
    /// issuer. The connection ended there, so the request was not sent.
    #[error("the server's certificate is not valid: {0}")]
    Tls(String),
    /// The server could not be reached.
    #[error("the server could not be reached: {0}")]
    Network(String),
    /// A remote server URL that is not `https`.
    #[error("a remote server must use https")]
    InsecureUrl,
    /// A server URL that cannot be used.
    #[error("the server URL is not valid: {0}")]
    InvalidUrl(String),
    /// The answer is not a GridFlow API answer, such as a web page.
    #[error("the answer could not be read: {0}")]
    Decode(String),
    /// A file on this computer could not be written, such as a backup being saved.
    #[error("the file could not be written: {0}")]
    File(String),
}

impl ClientError {
    /// A stable machine-readable code: the server's own code for [`ClientError::Api`], otherwise
    /// `unauthenticated`, `server_busy`, `too_many_attempts`, `timeout`, `tls`,
    /// `network`, `insecure_url`, `invalid_url`, `decode` or `file`.
    pub fn code(&self) -> &str {
        match self {
            ClientError::Api { code, .. } => code,
            ClientError::Unauthenticated => "unauthenticated",
            ClientError::Busy { .. } => "server_busy",
            ClientError::TooManyAttempts { .. } => "too_many_attempts",
            ClientError::Timeout => "timeout",
            ClientError::Tls(_) => "tls",
            ClientError::Network(_) => "network",
            ClientError::InsecureUrl => "insecure_url",
            ClientError::InvalidUrl(_) => "invalid_url",
            ClientError::Decode(_) => "decode",
            ClientError::File(_) => "file",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_stable() {
        let api = ClientError::Api {
            status: 404,
            code: "not_found".into(),
            message: "not found".into(),
            details: None,
        };
        assert_eq!(api.code(), "not_found");
        assert_eq!(ClientError::Unauthenticated.code(), "unauthenticated");
        assert_eq!(
            ClientError::Busy {
                retry_after: Some(5)
            }
            .code(),
            "server_busy"
        );
        assert_eq!(
            ClientError::TooManyAttempts { retry_after: None }.code(),
            "too_many_attempts"
        );
        assert_eq!(ClientError::Timeout.code(), "timeout");
        assert_eq!(ClientError::Tls(String::new()).code(), "tls");
        assert_eq!(ClientError::Network(String::new()).code(), "network");
        assert_eq!(ClientError::InsecureUrl.code(), "insecure_url");
        assert_eq!(ClientError::InvalidUrl(String::new()).code(), "invalid_url");
        assert_eq!(ClientError::Decode(String::new()).code(), "decode");
        assert_eq!(ClientError::File(String::new()).code(), "file");
    }
}
