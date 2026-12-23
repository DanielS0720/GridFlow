//! Health, first-run setup, login, logout, the current user and the user's sessions.

use gridflow_api::routes::auth::{LoginRequest, LoginResponse, MeResponse, SessionsResponse};
use gridflow_api::routes::health::HealthResponse;
use gridflow_api::routes::setup::{SetupRequest, SetupResponse};
use reqwest::Method;
use uuid::Uuid;

use crate::{ApiClient, ClientError, On401};

impl ApiClient {
    /// `GET /health`: whether the server is up, set up, and which version it runs.
    pub async fn health(&self) -> Result<HealthResponse, ClientError> {
        let request = self.request(Method::GET, "health")?;
        self.json(request, On401::Unauthenticated).await
    }

    /// `POST /setup`: creates the business and its owner. It does not log in.
    ///
    /// A new server asks for the code in its log (`/health` lists `setup_code`): a missing or wrong
    /// one is [`ClientError::Api`] with `setup_code_required`, and too many wrong ones are
    /// [`ClientError::TooManyAttempts`].
    pub async fn setup(&self, request: &SetupRequest) -> Result<SetupResponse, ClientError> {
        let request = self.request(Method::POST, "setup")?.json(request);
        self.json(request, On401::Unauthenticated).await
    }

    /// `POST /auth/login`: starts a session and keeps its token for the following requests.
    ///
    /// Wrong credentials are [`ClientError::Api`] with `invalid_credentials`, not
    /// [`ClientError::Unauthenticated`]. After too many of them the server stops checking passwords
    /// for a while: [`ClientError::TooManyAttempts`].
    pub async fn login(
        &self,
        username: &str,
        password: &str,
    ) -> Result<LoginResponse, ClientError> {
        let body = LoginRequest {
            username: username.to_owned(),
            password: password.to_owned(),
        };
        let request = self.request(Method::POST, "auth/login")?.json(&body);
        let response: LoginResponse = self.json(request, On401::KeepBody).await?;
        self.set_token(Some(response.token.clone()));
        Ok(response)
    }

    /// `POST /auth/logout`: ends the session and forgets the token. A session the server no
    /// longer knows (`401`) counts as ended; on any other failure the token is kept.
    pub async fn logout(&self) -> Result<(), ClientError> {
        let request = self.request(Method::POST, "auth/logout")?;
        match self.empty(request).await {
            Ok(()) | Err(ClientError::Unauthenticated) => {
                self.set_token(None);
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// `GET /auth/me`: the user the token belongs to.
    pub async fn me(&self) -> Result<MeResponse, ClientError> {
        let request = self.request(Method::GET, "auth/me")?;
        self.json(request, On401::Unauthenticated).await
    }

    /// `GET /auth/sessions`: the caller's active sessions.
    pub async fn sessions(&self) -> Result<SessionsResponse, ClientError> {
        let request = self.request(Method::GET, "auth/sessions")?;
        self.json(request, On401::Unauthenticated).await
    }

    /// `DELETE /auth/sessions/{id}`: ends one of the caller's sessions.
    pub async fn revoke_session(&self, id: Uuid) -> Result<(), ClientError> {
        let request = self.request(Method::DELETE, &format!("auth/sessions/{id}"))?;
        self.empty(request).await
    }
}
