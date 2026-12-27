//! The startup flow without any UI: reach the API (embedded or remote), check that both sides can
//! work together, and find out whether the business must be set up, the user must sign in, or a
//! remembered session can be used.

use std::collections::BTreeMap;
use std::fmt;

use gridflow_api::auth::password::{MAX_PASSWORD_CHARS, MIN_PASSWORD_CHARS};
use gridflow_api::dto::UserDto;
use gridflow_api::routes::business_profile::BusinessProfileDto;
use gridflow_api::routes::health::SETUP_CODE_CAPABILITY;
use gridflow_api::routes::settings::SettingsDto;
use gridflow_api::routes::setup::{Locale, SetupRequest};
use gridflow_client::{ApiClient, ClientError, Compatibility, Url, check_compatibility};

use crate::embedded::{BanxicoConfig, EmbedError, EmbeddedApi};
use crate::prefs::Mode;
use crate::secrets::SecretStore;

/// The version of this app, compared with the server's.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What serves the API: the server embedded in the app, or a remote one.
#[derive(Debug)]
pub enum Backend {
    /// The embedded API of local mode; stop it when the app closes.
    Local(EmbeddedApi),
    /// A GridFlow server elsewhere.
    Remote,
}

/// A signed-in user, with what every screen needs to know about the business.
#[derive(Debug)]
pub struct Session {
    /// The client, holding the session token.
    pub client: ApiClient,
    pub user: UserDto,
    pub settings: SettingsDto,
    pub profile: BusinessProfileDto,
    /// The server's `/health` capabilities.
    pub capabilities: Vec<String>,
    /// The server's version, from `/health`.
    pub server_version: String,
}

/// A message shown above the login form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginNotice {
    /// This PC has no secure store: the session is not remembered (D3-B).
    NoSecureStore,
    /// The remembered session expired or was closed.
    SessionEnded,
    /// The password was changed: sign in with the new one.
    PasswordChanged,
    /// The user's own role or active flag was changed, which ended their sessions.
    AccessChanged,
}

impl LoginNotice {
    /// The code the UI translates with `Messages.notice-text`.
    pub fn code(self) -> &'static str {
        match self {
            LoginNotice::NoSecureStore => "no_secure_store",
            LoginNotice::SessionEnded => "session_ended",
            LoginNotice::PasswordChanged => "password_changed",
            LoginNotice::AccessChanged => "access_changed",
        }
    }
}

/// Where the startup flow stands.
#[expect(
    clippy::large_enum_variant,
    reason = "one value per start or sign-in, moved a few times: boxing `Ready` buys nothing"
)]
#[derive(Debug)]
pub enum StartupState {
    /// No mode chosen yet.
    ChooseMode,
    /// The API could not be reached or started; `message_code` is the code the UI translates
    /// (a [`ClientError::code`], `local_database` or `local_server`).
    Unreachable { message_code: String },
    /// The app and the server (or the local database) cannot work together.
    Incompatible(Compatibility),
    /// The business has not been set up. `needs_code`: the server asks for its setup code.
    Setup { needs_code: bool },
    /// The user must sign in.
    Login { notice: Option<LoginNotice> },
    /// A remembered session was accepted.
    Ready(Session),
}

/// The first-run form, as the UI holds it.
#[derive(Clone, Default)]
pub struct SetupForm {
    pub business_name: String,
    pub base_currency: String,
    /// `es` or `en`: the language of the starting categories.
    pub locale: String,
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub password_again: String,
    /// The server's setup code; `None` when the server does not ask for one.
    pub setup_code: Option<String>,
}

/// Hides both passwords and the setup code, so a form can be logged safely.
impl fmt::Debug for SetupForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetupForm")
            .field("business_name", &self.business_name)
            .field("base_currency", &self.base_currency)
            .field("locale", &self.locale)
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("password", &"***")
            .field("password_again", &"***")
            .field("setup_code", &self.setup_code.as_ref().map(|_| "***"))
            .finish()
    }
}

/// Errors of a form, keyed by field name (`business_name`, `password`, …, and for a line of a
/// document `lines[2].unit_price`), each with a code the UI translates (`required`, `too_short`,
/// `too_long`, `mismatch`, `invalid`). An error from the server is under `form`, with the
/// server's English message under `form_detail` as the fallback text for a code the UI does not
/// know. The first error of a field is kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormErrors(pub BTreeMap<String, String>);

impl FormErrors {
    pub(crate) fn add(&mut self, field: impl Into<String>, code: &str) {
        self.0
            .entry(field.into())
            .or_insert_with(|| code.to_owned());
    }

    /// The error code of `field`, if it has one.
    pub fn get(&self, field: &str) -> Option<&str> {
        self.0.get(field).map(String::as_str)
    }

    /// Whether there is no error at all.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds the errors of `other` to fields that have none yet.
    pub(crate) fn merge(&mut self, other: FormErrors) {
        for (field, code) in other.0 {
            self.0.entry(field).or_insert(code);
        }
    }

    pub(crate) fn from_client(error: &ClientError) -> FormErrors {
        let mut errors = FormErrors::default();
        errors.add("form", error.code());
        errors.add("form_detail", &message_of(error));
        errors
    }
}

/// The server's message for an API error, the whole minutes to wait (rounded up, empty when the
/// server does not say) for too many attempts, the error's own text otherwise. Never holds a
/// secret.
pub fn message_of(error: &ClientError) -> String {
    match error {
        ClientError::Api { message, .. } => message.clone(),
        ClientError::TooManyAttempts { retry_after } => retry_after
            .map(|seconds| seconds.div_ceil(60).max(1).to_string())
            .unwrap_or_default(),
        other => other.to_string(),
    }
}

/// Reaches the API of `mode` and finds out where the startup flow stands.
///
/// Local mode starts the embedded API over the database file (`banxico` turns exchange-rate
/// suggestions on); it always runs this app's version, so only a database written by a newer
/// GridFlow is incompatible. Remote mode reads the URL with the https rule first, so a plain
/// `http://` address that is not this computer is refused before any request. Then `health`
/// tells whether the business is set up, and a remembered token that the server still accepts
/// gives [`StartupState::Ready`]; a token it refuses is deleted and gives the login screen with
/// [`LoginNotice::SessionEnded`].
///
/// The returned backend, if any, must be kept while the client is used and stopped at the end.
pub async fn connect(
    mode: &Mode,
    secrets: &dyn SecretStore,
    banxico: Option<BanxicoConfig>,
) -> (Option<Backend>, ApiClient, StartupState) {
    let (backend, base) = match mode {
        Mode::Local { database } => match EmbeddedApi::start(database, banxico).await {
            Ok(api) => {
                let base = api.base_url();
                (Backend::Local(api), base)
            }
            Err(error) => {
                tracing::error!(%error, "the local database could not be opened");
                let state = match error {
                    EmbedError::DatabaseTooNew => {
                        StartupState::Incompatible(Compatibility::UpdateApp {
                            server: String::new(),
                            app: APP_VERSION.to_owned(),
                        })
                    }
                    EmbedError::Database(_) => unreachable_state("local_database"),
                    EmbedError::Bind(_) | EmbedError::Stopped(_) => {
                        unreachable_state("local_server")
                    }
                };
                return (None, placeholder_client(), state);
            }
        },
        Mode::Remote { url } => match gridflow_client::parse_server_url(url) {
            Ok(base) => (Backend::Remote, base),
            Err(error) => {
                return (None, placeholder_client(), unreachable_state(error.code()));
            }
        },
    };
    let client = match ApiClient::new(base) {
        Ok(client) => client,
        Err(error) => {
            return (
                Some(backend),
                placeholder_client(),
                unreachable_state(error.code()),
            );
        }
    };
    let state = check_server(mode, &client, secrets, matches!(backend, Backend::Local(_))).await;
    (Some(backend), client, state)
}

async fn check_server(
    mode: &Mode,
    client: &ApiClient,
    secrets: &dyn SecretStore,
    local: bool,
) -> StartupState {
    let health = match client.health().await {
        Ok(health) => health,
        Err(error) => {
            tracing::warn!(%error, "the server did not answer the health check");
            return unreachable_state(error.code());
        }
    };
    // Which version runs, for whoever reads the log, and packaging/test-update.sh.
    tracing::info!(
        app = APP_VERSION,
        has_business = health.initialized,
        "the server answers"
    );
    if !local {
        let compatibility = check_compatibility(APP_VERSION, &health);
        if compatibility != Compatibility::Compatible {
            return StartupState::Incompatible(compatibility);
        }
    }
    if !health.initialized {
        let needs_code = health
            .capabilities
            .iter()
            .any(|name| name == SETUP_CODE_CAPABILITY);
        return StartupState::Setup { needs_code };
    }
    let key = mode.secret_key();
    let token = off_worker(|| secrets.get(&key)).unwrap_or_else(|error| {
        tracing::warn!(%error, "the remembered session could not be read");
        None
    });
    let Some(token) = token else {
        return login_state(secrets, None);
    };
    client.set_token(Some(token));
    match load_session(client).await {
        Ok(session) => StartupState::Ready(session),
        Err(ClientError::Unauthenticated) => {
            client.set_token(None);
            forget_token(secrets, &key);
            login_state(secrets, Some(LoginNotice::SessionEnded))
        }
        Err(error) => {
            client.set_token(None);
            unreachable_state(error.code())
        }
    }
}

fn login_state(secrets: &dyn SecretStore, notice: Option<LoginNotice>) -> StartupState {
    let notice = notice.or_else(|| (!secrets.persistent()).then_some(LoginNotice::NoSecureStore));
    StartupState::Login { notice }
}

fn unreachable_state(code: &str) -> StartupState {
    StartupState::Unreachable {
        message_code: code.to_owned(),
    }
}

/// A client that points nowhere, for states where no server could be named.
fn placeholder_client() -> ApiClient {
    let url = Url::parse("http://127.0.0.1/").expect("a constant URL parses");
    ApiClient::new(url).expect("an HTTP client with the app's fixed settings builds")
}

/// Runs a call into the secret store without holding up a Tokio worker: the operating system's
/// store may wait on D-Bus or the Keychain, and the two workers also serve the embedded API.
///
/// The store is borrowed (`&dyn SecretStore`, as the flow's functions take it), so it cannot move
/// to `spawn_blocking`; `block_in_place` hands the worker's other tasks to another thread for the
/// duration instead. It needs a multi-thread runtime; anywhere else the call runs as it is.
pub(crate) fn off_worker<T>(call: impl FnOnce() -> T) -> T {
    use tokio::runtime::{Handle, RuntimeFlavor};
    match Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(call)
        }
        _ => call(),
    }
}

/// Deletes the session token of `mode` from the secret store when it is still `token`, without
/// holding up a Tokio worker. A different stored token belongs to a newer sign-in and is kept, so
/// a late answer to an old call cannot end a new session. A store that refuses is logged; the
/// token expires on its own.
pub fn forget_session(secrets: &dyn SecretStore, mode: &Mode, token: &str) {
    let key = mode.secret_key();
    let stored = off_worker(|| secrets.get(&key)).unwrap_or_else(|error| {
        tracing::warn!(%error, "the remembered session could not be read");
        None
    });
    if stored.as_deref() == Some(token) {
        forget_token(secrets, &key);
    }
}

fn forget_token(secrets: &dyn SecretStore, key: &str) {
    if let Err(error) = off_worker(|| secrets.delete(key)) {
        tracing::warn!(%error, "the stale session could not be deleted from the secret store");
    }
}

/// The user, settings and business profile behind the client's token, and what the server offers.
pub async fn load_session(client: &ApiClient) -> Result<Session, ClientError> {
    let (me, settings, profile, health) = tokio::try_join!(
        client.me(),
        client.settings(),
        client.business_profile(),
        client.health()
    )?;
    Ok(Session {
        client: client.clone(),
        user: me.user,
        settings,
        profile,
        capabilities: health.capabilities,
        server_version: health.version,
    })
}

/// Checks the form, creates the business and its owner, and signs the owner in. The session is
/// not remembered here: see [`remember_session`]. A form with errors sends no request. A setup
/// code that the server refuses is the error `wrong_code` of the field `setup_code`.
pub async fn setup(client: &ApiClient, form: &SetupForm) -> Result<Session, FormErrors> {
    let request = validate_setup(form)?;
    client
        .setup(&request)
        .await
        .map_err(|error| match error.code() {
            "setup_code_required" => {
                let mut errors = FormErrors::default();
                errors.add("setup_code", "wrong_code");
                errors
            }
            _ => FormErrors::from_client(&error),
        })?;
    client
        .login(&request.username, &request.password)
        .await
        .map_err(|error| FormErrors::from_client(&error))?;
    load_session(client)
        .await
        .map_err(|error| FormErrors::from_client(&error))
}

fn validate_setup(form: &SetupForm) -> Result<SetupRequest, FormErrors> {
    let mut errors = FormErrors::default();
    let required = |errors: &mut FormErrors, field: &'static str, value: &str| {
        if value.trim().is_empty() {
            errors.add(field, "required");
        }
    };
    required(&mut errors, "business_name", &form.business_name);
    required(&mut errors, "base_currency", &form.base_currency);
    required(&mut errors, "username", &form.username);
    required(&mut errors, "display_name", &form.display_name);
    if let Some(code) = &form.setup_code {
        required(&mut errors, "setup_code", code);
    }
    let locale = match form.locale.trim() {
        "" | "es" => Locale::Es,
        "en" => Locale::En,
        _ => {
            errors.add("locale", "invalid");
            Locale::Es
        }
    };
    let length = form.password.chars().count();
    if length < MIN_PASSWORD_CHARS {
        errors.add("password", "too_short");
    } else if length > MAX_PASSWORD_CHARS {
        errors.add("password", "too_long");
    }
    if form.password != form.password_again {
        errors.add("password_again", "mismatch");
    }
    if !errors.0.is_empty() {
        return Err(errors);
    }
    Ok(SetupRequest {
        business_name: form.business_name.trim().to_owned(),
        base_currency: form.base_currency.trim().to_uppercase(),
        username: form.username.trim().to_owned(),
        display_name: form.display_name.trim().to_owned(),
        password: form.password.clone(),
        locale,
        setup_code: form.setup_code.clone(),
    })
}

/// Signs in and, when the secret store outlives the app, remembers the session there. A store
/// that refuses the token is not a login error: the user is signed in for this run only.
pub async fn login(
    client: &ApiClient,
    secrets: &dyn SecretStore,
    mode: &Mode,
    username: &str,
    password: &str,
) -> Result<Session, ClientError> {
    client.login(username, password).await?;
    let session = match load_session(client).await {
        Ok(session) => session,
        Err(error) => {
            client.set_token(None);
            return Err(error);
        }
    };
    remember_session(client, secrets, mode);
    Ok(session)
}

/// Keeps the client's token in the secret store when the store outlives the app. Returns whether
/// the session is remembered for the next start.
pub fn remember_session(client: &ApiClient, secrets: &dyn SecretStore, mode: &Mode) -> bool {
    let Some(token) = client.token() else {
        return false;
    };
    if !secrets.persistent() {
        return false;
    }
    match off_worker(|| secrets.set(&mode.secret_key(), &token)) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, "the session could not be saved: signed in for this run only");
            false
        }
    }
}

/// Ends the session on the server and forgets its token, here and in the secret store. When the
/// server cannot be reached the token is forgotten anyway; it expires on its own.
pub async fn logout(session: Session, secrets: &dyn SecretStore, mode: &Mode) {
    if let Err(error) = session.client.logout().await {
        tracing::warn!(%error, "the server did not confirm the sign-out");
    }
    session.client.set_token(None);
    forget_token(secrets, &mode.secret_key());
}
