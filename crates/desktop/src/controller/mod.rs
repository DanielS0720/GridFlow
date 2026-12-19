//! The controllers: the Rust side of the screens. They take what the user typed from the window,
//! run the work on the [`Bridge`] and put the result back on screen.

pub mod startup;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gridflow_api::auth::password::{MAX_PASSWORD_CHARS, MIN_PASSWORD_CHARS};
use gridflow_client::{ApiClient, ClientError, Compatibility};
use slint::ComponentHandle;
use tokio::task::JoinHandle;

use crate::bridge::Bridge;
use crate::embedded::BanxicoConfig;
use crate::paths::AppPaths;
use crate::prefs::{Mode, Prefs};
use crate::secrets::{BANXICO_TOKEN_KEY, SecretStore, open_secret_store};
use crate::{AppWindow, Messages, SetupErrors, StartupScreen};
use startup::{
    APP_VERSION, Backend, FormErrors, LoginNotice, Session, SetupForm, StartupState, message_of,
};

/// What the startup flow keeps between screens.
struct Inner {
    prefs: Prefs,
    secrets: Option<Arc<dyn SecretStore>>,
    mode: Option<Mode>,
    backend: Option<Backend>,
    client: Option<ApiClient>,
    session: Option<Session>,
    /// The "no secure store" notice is shown once per start (D3-B).
    store_notice_shown: bool,
    /// Counts connects; a connect whose number is no longer current is stale.
    generation: u64,
    /// Connects still running on the bridge, so that [`Controller::shutdown`] can wait for them.
    connecting: Vec<JoinHandle<()>>,
    /// Set by [`Controller::shutdown`]: a connect that finishes afterwards stops its own server.
    closing: bool,
}

/// The startup flow on screen: mode picker, version check, first-run setup, login and logout.
///
/// Cheap to clone; every clone drives the same window. Results of background work come back on
/// the UI thread, where the window is reached through a weak handle.
#[derive(Clone)]
pub struct Controller {
    window: slint::Weak<AppWindow>,
    bridge: Arc<Bridge>,
    paths: AppPaths,
    inner: Arc<Mutex<Inner>>,
}

impl Controller {
    /// Connects the window's callbacks and starts the flow: opens the secret store off the UI
    /// thread (unless `secrets` is given, as in tests), then reconnects to the saved mode or
    /// shows the mode picker.
    pub fn install(
        app: &AppWindow,
        bridge: Arc<Bridge>,
        paths: AppPaths,
        prefs: Prefs,
        secrets: Option<Arc<dyn SecretStore>>,
    ) -> Controller {
        let messages = app.global::<Messages>();
        messages.set_min_password_chars(i32::try_from(MIN_PASSWORD_CHARS).unwrap_or(i32::MAX));
        messages.set_max_password_chars(i32::try_from(MAX_PASSWORD_CHARS).unwrap_or(i32::MAX));
        app.set_app_version(APP_VERSION.into());
        app.set_default_database(paths.default_database().display().to_string().into());
        app.set_setup_locale_index(i32::from(prefs.language.as_deref() == Some("en")));
        if let Some(username) = &prefs.last_username {
            app.set_login_username(username.as_str().into());
        }
        let controller = Controller {
            window: app.as_weak(),
            bridge,
            paths,
            inner: Arc::new(Mutex::new(Inner {
                prefs,
                secrets: None,
                mode: None,
                backend: None,
                client: None,
                session: None,
                store_notice_shown: false,
                generation: 0,
                connecting: Vec::new(),
                closing: false,
            })),
        };
        controller.wire(app);
        controller.start(secrets);
        controller
    }

    fn wire(&self, app: &AppWindow) {
        let this = self.clone();
        app.on_choose_local(move || {
            let database = this.paths.default_database();
            this.choose(Mode::Local { database });
        });
        let this = self.clone();
        app.on_open_database(move || this.open_database());
        let this = self.clone();
        app.on_choose_remote(move || this.choose_remote());
        let this = self.clone();
        app.on_retry(move || this.retry());
        let this = self.clone();
        app.on_change_mode(move || this.show_mode_picker());
        let this = self.clone();
        app.on_submit_setup(move || this.submit_setup());
        let this = self.clone();
        app.on_submit_login(move || this.submit_login());
        let this = self.clone();
        app.on_logout(move || this.logout());
        app.on_quit(|| {
            let _ = slint::quit_event_loop();
        });
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with_window(&self, f: impl FnOnce(&AppWindow)) {
        if let Some(app) = self.window.upgrade() {
            f(&app);
        }
    }

    fn start(&self, secrets: Option<Arc<dyn SecretStore>>) {
        self.with_window(|app| app.set_screen(StartupScreen::Starting));
        if let Some(secrets) = secrets {
            self.store_ready(secrets);
            return;
        }
        let this = self.clone();
        self.bridge.spawn_ui(
            async {
                // The operating system's store may block (D-Bus on Linux): never on the UI thread.
                match tokio::task::spawn_blocking(open_secret_store).await {
                    Ok(store) => Arc::<dyn SecretStore>::from(store),
                    Err(error) => {
                        tracing::error!(%error, "the secret store could not be opened");
                        Arc::new(crate::secrets::MemoryStore::new())
                    }
                }
            },
            move |secrets| this.store_ready(secrets),
        );
    }

    fn store_ready(&self, secrets: Arc<dyn SecretStore>) {
        let saved = {
            let mut inner = self.lock();
            inner.secrets = Some(secrets);
            inner.prefs.mode.clone()
        };
        match saved {
            Some(mode) => self.connect(mode),
            None => self.show_mode_picker(),
        }
    }

    fn secrets(&self) -> Arc<dyn SecretStore> {
        self.lock()
            .secrets
            .clone()
            .unwrap_or_else(|| Arc::new(crate::secrets::MemoryStore::new()))
    }

    fn show_mode_picker(&self) {
        let mode = self.lock().mode.clone();
        self.with_window(|app| {
            app.set_mode_error_code("".into());
            app.set_mode_error_detail("".into());
            match mode {
                Some(Mode::Remote { url }) => app.set_server_url(url.into()),
                Some(Mode::Local { database }) => {
                    app.set_other_database(database.display().to_string().into());
                }
                None => {}
            }
            app.set_busy(false);
            app.set_screen(StartupScreen::Mode);
        });
    }

    fn show_mode_error(&self, code: &str, detail: &str) {
        self.with_window(|app| {
            app.set_mode_error_code(code.into());
            app.set_mode_error_detail(detail.into());
            app.set_screen(StartupScreen::Mode);
        });
    }

    fn open_database(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let text = app.get_other_database().trim().to_owned();
        if text.is_empty() {
            self.show_mode_error("local_database", "");
            return;
        }
        self.choose(Mode::Local {
            database: PathBuf::from(text),
        });
    }

    fn choose_remote(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        // Only the normalized address (https rule applied, no user name or password) is kept.
        match gridflow_client::parse_server_url(&app.get_server_url()) {
            Ok(url) => self.choose(Mode::Remote {
                url: url.to_string(),
            }),
            Err(error) => self.show_mode_error(error.code(), &message_of(&error)),
        }
    }

    fn choose(&self, mode: Mode) {
        self.connect(mode);
    }

    fn retry(&self) {
        match self.lock().mode.clone() {
            Some(mode) => self.connect(mode),
            None => self.show_mode_picker(),
        }
    }

    /// Stops the previous backend, reaches `mode` and shows where the flow stands. The mode is
    /// saved to the preferences only once its API answered the health check.
    ///
    /// The backend is stored by the background work itself, not on the UI thread, so that
    /// [`Controller::shutdown`] finds it even when the event loop has already stopped. A connect
    /// that was superseded by another one, or that ends after the shutdown, stops its own server.
    fn connect(&self, mode: Mode) {
        let (old, secrets, generation) = {
            let mut inner = self.lock();
            if inner.closing {
                return;
            }
            inner.session = None;
            inner.client = None;
            inner.mode = Some(mode.clone());
            inner.generation += 1;
            (
                inner.backend.take(),
                inner.secrets.clone(),
                inner.generation,
            )
        };
        let secrets = secrets.unwrap_or_else(|| Arc::new(crate::secrets::MemoryStore::new()));
        self.with_window(|app| {
            app.set_busy(true);
            app.set_screen(StartupScreen::Starting);
        });
        let this = self.clone();
        let worker = self.clone();
        let work_mode = mode.clone();
        let handle = self.bridge.spawn_ui(
            async move {
                stop_backend(old).await;
                let banxico = match &work_mode {
                    Mode::Local { .. } => read_banxico_token(secrets.clone()).await,
                    Mode::Remote { .. } => None,
                };
                let (backend, client, state) =
                    startup::connect(&work_mode, secrets.as_ref(), banxico).await;
                worker.store_backend(generation, backend, client).await;
                state
            },
            move |state| this.connected(generation, mode, state),
        );
        let mut inner = self.lock();
        inner.connecting.retain(|running| !running.is_finished());
        inner.connecting.push(handle);
    }

    /// Keeps what a connect produced, unless that connect is stale or the app is closing; then
    /// its server is stopped here.
    async fn store_backend(&self, generation: u64, backend: Option<Backend>, client: ApiClient) {
        let unused = {
            let mut inner = self.lock();
            if inner.closing || inner.generation != generation {
                backend
            } else {
                inner.backend = backend;
                inner.client = Some(client);
                None
            }
        };
        stop_backend(unused).await;
    }

    fn connected(&self, generation: u64, mode: Mode, state: StartupState) {
        let reached = matches!(
            state,
            StartupState::Setup | StartupState::Login { .. } | StartupState::Ready(_)
        );
        {
            let mut inner = self.lock();
            if inner.closing || inner.generation != generation {
                // The user picked another mode meanwhile; this result is stale.
                return;
            }
            if reached && inner.prefs.mode.as_ref() != Some(&mode) {
                inner.prefs.mode = Some(mode);
                if let Err(error) = inner.prefs.save(&self.paths) {
                    tracing::warn!(%error, "the chosen mode could not be saved");
                }
            }
        }
        self.show(state);
    }

    fn show(&self, state: StartupState) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        app.set_busy(false);
        match state {
            StartupState::ChooseMode => self.show_mode_picker(),
            StartupState::Unreachable { message_code } => {
                app.set_unreachable_code(message_code.into());
                app.set_screen(StartupScreen::Unreachable);
            }
            StartupState::Incompatible(compatibility) => {
                let (update_app, server, app_version) = match compatibility {
                    Compatibility::UpdateApp { server, app } => (true, server, app),
                    Compatibility::UpdateServer { server, app } => (false, server, app),
                    Compatibility::Compatible => (false, String::new(), APP_VERSION.to_owned()),
                };
                app.set_incompatible_update_app(update_app);
                app.set_server_version(server.into());
                app.set_app_version(app_version.into());
                app.set_screen(StartupScreen::Incompatible);
            }
            StartupState::Setup => {
                app.set_setup_errors(SetupErrors::default());
                app.set_screen(StartupScreen::Setup);
            }
            StartupState::Login { notice } => self.show_login(&app, notice),
            StartupState::Ready(session) => self.show_ready(&app, session),
        }
    }

    fn show_login(&self, app: &AppWindow, notice: Option<LoginNotice>) {
        let notice = {
            let mut inner = self.lock();
            match notice {
                Some(LoginNotice::NoSecureStore) if inner.store_notice_shown => None,
                Some(LoginNotice::NoSecureStore) => {
                    inner.store_notice_shown = true;
                    notice
                }
                other => other,
            }
        };
        app.set_login_notice(notice.map(LoginNotice::code).unwrap_or_default().into());
        app.set_login_error_code("".into());
        app.set_login_error_detail("".into());
        app.set_login_password("".into());
        app.set_screen(StartupScreen::Login);
    }

    fn show_ready(&self, app: &AppWindow, session: Session) {
        app.set_business_name(session.profile.business_name.as_str().into());
        app.set_user_name(session.user.display_name.as_str().into());
        app.set_login_password("".into());
        app.set_setup_password("".into());
        app.set_setup_password_again("".into());
        self.lock().session = Some(session);
        app.set_screen(StartupScreen::Ready);
    }

    /// The client, secret store and mode of the current connection.
    fn connection(&self) -> Option<(ApiClient, Arc<dyn SecretStore>, Mode)> {
        let (client, mode) = {
            let inner = self.lock();
            (inner.client.clone()?, inner.mode.clone()?)
        };
        Some((client, self.secrets(), mode))
    }

    fn remember_username(&self, username: &str) {
        let mut inner = self.lock();
        if inner.prefs.last_username.as_deref() == Some(username) {
            return;
        }
        inner.prefs.last_username = Some(username.to_owned());
        if let Err(error) = inner.prefs.save(&self.paths) {
            tracing::warn!(%error, "the user name could not be saved");
        }
    }

    fn submit_setup(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let Some((client, secrets, mode)) = self.connection() else {
            return;
        };
        let form = SetupForm {
            business_name: app.get_setup_business_name().into(),
            base_currency: app.get_setup_base_currency().into(),
            locale: if app.get_setup_locale_index() == 1 {
                "en".into()
            } else {
                "es".into()
            },
            username: app.get_setup_username().into(),
            display_name: app.get_setup_display_name().into(),
            password: app.get_setup_password().into(),
            password_again: app.get_setup_password_again().into(),
        };
        app.set_busy(true);
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let session = startup::setup(&client, &form).await;
                if session.is_ok() {
                    startup::remember_session(&client, secrets.as_ref(), &mode);
                }
                session.map(|session| (session, form.username.trim().to_owned()))
            },
            move |result| {
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                match result {
                    Ok((session, username)) => {
                        this.remember_username(&username);
                        app.set_login_username(username.into());
                        this.show_ready(&app, session);
                    }
                    Err(errors) => app.set_setup_errors(setup_errors(&errors)),
                }
            },
        );
    }

    fn submit_login(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let Some((client, secrets, mode)) = self.connection() else {
            return;
        };
        let username = app.get_login_username().trim().to_owned();
        let password: String = app.get_login_password().into();
        app.set_busy(true);
        app.set_login_error_code("".into());
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let result =
                    startup::login(&client, secrets.as_ref(), &mode, &username, &password).await;
                (result, username)
            },
            move |(result, username): (Result<Session, ClientError>, String)| {
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                match result {
                    Ok(session) => {
                        this.remember_username(&username);
                        this.show_ready(&app, session);
                    }
                    Err(error) => {
                        app.set_login_error_code(error.code().into());
                        app.set_login_error_detail(message_of(&error).into());
                    }
                }
            },
        );
    }

    fn logout(&self) {
        let (session, mode) = {
            let mut inner = self.lock();
            (inner.session.take(), inner.mode.clone())
        };
        let (Some(session), Some(mode)) = (session, mode) else {
            return;
        };
        let secrets = self.secrets();
        self.with_window(|app| app.set_busy(true));
        let this = self.clone();
        self.bridge.spawn_ui(
            async move { startup::logout(session, secrets.as_ref(), &mode).await },
            move |()| {
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                app.set_business_name("".into());
                app.set_user_name("".into());
                this.show_login(&app, None);
            },
        );
    }

    /// Waits for any connect still running, then stops the embedded API, if any (at most 5 s
    /// for the stop). Call once the window has closed, from the thread that ran it, and before
    /// the data folder lock is released: afterwards no server of this app has the database open.
    /// Logging out does not stop the server; closing the app does.
    pub fn shutdown(&self) {
        let connecting = {
            let mut inner = self.lock();
            inner.closing = true;
            std::mem::take(&mut inner.connecting)
        };
        self.bridge.block_on(async {
            for running in connecting {
                if let Err(error) = running.await {
                    tracing::warn!(%error, "a connect ended abnormally");
                }
            }
        });
        let backend = {
            let mut inner = self.lock();
            inner.session = None;
            inner.client = None;
            inner.backend.take()
        };
        self.bridge.block_on(stop_backend(backend));
    }
}

/// Stops the embedded API, if `backend` is one.
async fn stop_backend(backend: Option<Backend>) {
    if let Some(Backend::Local(api)) = backend
        && let Err(error) = api.stop().await
    {
        tracing::warn!(%error, "the local server did not stop cleanly");
    }
}

/// The Banxico token from the secret store, read on a blocking thread (the store may wait on
/// D-Bus or the Keychain).
async fn read_banxico_token(secrets: Arc<dyn SecretStore>) -> Option<BanxicoConfig> {
    let token = tokio::task::spawn_blocking(move || secrets.get(BANXICO_TOKEN_KEY)).await;
    match token {
        Ok(Ok(token)) => token
            .filter(|token| !token.trim().is_empty())
            .map(BanxicoConfig::new),
        Ok(Err(error)) => {
            tracing::warn!(%error, "the Banxico token could not be read");
            None
        }
        Err(error) => {
            tracing::warn!(%error, "the Banxico token could not be read");
            None
        }
    }
}

fn setup_errors(errors: &FormErrors) -> SetupErrors {
    let get = |field: &str| errors.0.get(field).cloned().unwrap_or_default().into();
    SetupErrors {
        business_name: get("business_name"),
        base_currency: get("base_currency"),
        locale: get("locale"),
        username: get("username"),
        display_name: get("display_name"),
        password: get("password"),
        password_again: get("password_again"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}
