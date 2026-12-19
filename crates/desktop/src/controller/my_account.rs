//! The "My account" panel (agent decision 18, spec §18 item 36), for every role: one's own
//! sessions (see and close them), the app's preferences (language, graphics compatibility mode,
//! change of mode) and the note that only an owner changes passwords (Q3). There is no password
//! action here for any role; owners also get a pointer to the users screen. Every user's
//! sessions are the owner's, in Settings (Task 32).
//!
//! Session times are shown in local time. A session's user agent is shown, never logged.

use chrono::{DateTime, Local, Utc};
use gridflow_api::routes::auth::SessionDto;
use gridflow_client::ApiClient;
use gridflow_store::Role;
use slint::{ComponentHandle, ModelRc, VecModel};
use uuid::Uuid;

use super::startup::{self, LoginNotice, Session, StartupState};
use super::{Controller, UiError, handle_error, resolve_error};
use crate::paths::AppPaths;
use crate::prefs::{Mode, Prefs, initial_language, os_locale};
use crate::secrets::SecretStore;
use crate::{AppWindow, MyAccount, SessionItem};

/// One session, as the panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    pub id: Uuid,
    /// "Display name (username)"; set only in the owner's all-sessions view of Task 32.
    pub user: Option<String>,
    /// Set only in the owner's all-sessions view of Task 32.
    pub role: Option<Role>,
    /// Local time, `YYYY-MM-DD HH:MM`.
    pub created_at: String,
    pub last_seen_at: String,
    pub expires_at: String,
    /// The program the session was opened from, as it said; empty when it said nothing.
    pub user_agent: String,
    /// The session this app is using.
    pub current: bool,
}

/// `at` in this computer's time zone, `YYYY-MM-DD HH:MM`.
pub fn local_time(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

impl SessionRow {
    /// One of the caller's own sessions.
    pub fn own(session: SessionDto) -> SessionRow {
        SessionRow {
            id: session.id,
            user: None,
            role: None,
            created_at: local_time(session.created_at),
            last_seen_at: local_time(session.last_seen_at),
            expires_at: local_time(session.expires_at),
            user_agent: session.user_agent.unwrap_or_default(),
            current: session.current,
        }
    }
}

/// What the panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MyAccountView {
    pub sessions: Vec<SessionRow>,
    /// `es` or `en`: the language of the app.
    pub language: String,
    /// The graphics compatibility mode is on (applied at the next start, D1).
    pub software_renderer: bool,
    /// "Only an owner changes passwords": shown to every role.
    pub show_password_note: bool,
    /// Owners only: a pointer to the users screen.
    pub show_users_link: bool,
}

impl MyAccountView {
    /// The panel of a user with `role`. Without a saved language, the app uses the one of the
    /// first start (agent decision 10).
    pub fn new(role: Role, sessions: Vec<SessionRow>, prefs: &Prefs) -> MyAccountView {
        let language = prefs
            .language
            .clone()
            .unwrap_or_else(|| initial_language(os_locale().as_deref()).to_owned());
        MyAccountView {
            sessions,
            language,
            software_renderer: prefs.software_renderer,
            show_password_note: true,
            show_users_link: role == Role::Owner,
        }
    }
}

/// The client's own active sessions.
async fn sessions_of(client: &ApiClient) -> Result<Vec<SessionRow>, gridflow_client::ClientError> {
    let response = client.sessions().await?;
    Ok(response.sessions.into_iter().map(SessionRow::own).collect())
}

/// The signed-in user's own active sessions; `current` marks the one in use.
pub async fn load_own_sessions(session: &Session) -> Result<Vec<SessionRow>, UiError> {
    sessions_of(&session.client)
        .await
        .map_err(|error| handle_error(&error))
}

/// The panel of the signed-in user.
pub async fn load_my_account(session: &Session, prefs: &Prefs) -> Result<MyAccountView, UiError> {
    let sessions = load_own_sessions(session).await?;
    Ok(MyAccountView::new(session.user.role, sessions, prefs))
}

/// Ends `row`, one of the signed-in user's sessions. Ending the one in use gives
/// [`UiError::SessionEnded`]: the app goes back to the login screen ([`back_to_login`]).
async fn close_with(client: &ApiClient, row: &SessionRow) -> Result<(), UiError> {
    client
        .revoke_session(row.id)
        .await
        .map_err(|error| handle_error(&error))?;
    if row.current {
        client.set_token(None);
        return Err(UiError::SessionEnded);
    }
    Ok(())
}

/// Ends `row`, one of the signed-in user's own sessions. Ending the one in use gives
/// [`UiError::SessionEnded`]: the app then goes back to the login screen ([`back_to_login`]).
pub async fn close_own_session(session: &Session, row: &SessionRow) -> Result<(), UiError> {
    close_with(&session.client, row).await
}

/// The session that sent `used_token` is over: its token leaves the secret store (unless a newer
/// sign-in replaced it) and the login screen shows `notice`. Call it off the UI thread: the store
/// may block.
pub fn back_to_login(
    secrets: &dyn SecretStore,
    mode: &Mode,
    used_token: Option<&str>,
    notice: LoginNotice,
) -> StartupState {
    if let Some(token) = used_token {
        startup::forget_session(secrets, mode, token);
    }
    StartupState::Login {
        notice: Some(notice),
    }
}

/// Back to the mode picker: signs out (the stored token is deleted), forgets the mode and saves
/// the preferences. The embedded API, if any, is the caller's to stop.
pub async fn change_mode(
    current: Session,
    prefs: &mut Prefs,
    paths: &AppPaths,
    secrets: &dyn SecretStore,
) -> Result<StartupState, UiError> {
    match prefs.mode.clone() {
        Some(mode) => startup::logout(current, secrets, &mode).await,
        None => {
            if let Err(error) = current.client.logout().await {
                tracing::warn!(%error, "the server did not confirm the sign-out");
            }
            current.client.set_token(None);
        }
    }
    prefs.mode = None;
    prefs.save(paths).map_err(|error| UiError::Message {
        code: "prefs".to_owned(),
        fallback: error.to_string(),
    })?;
    Ok(StartupState::ChooseMode)
}

/// What the panel keeps.
#[derive(Debug, Default)]
pub(super) struct MyAccountData {
    /// Counts loads and closes: an older answer is dropped.
    generation: u64,
    /// The sessions on screen, in the order of the rows.
    sessions: Vec<SessionRow>,
}

impl Controller {
    pub(super) fn wire_my_account(&self, app: &AppWindow) {
        let this = self.clone();
        app.on_open_my_account(move || {
            if this
                .window
                .upgrade()
                .is_some_and(|app| app.get_my_account_open())
            {
                this.load_my_account_panel();
            }
        });
        let panel = app.global::<MyAccount>();
        let this = self.clone();
        panel.on_close_session(move |row| this.close_session_row(row));
        let this = self.clone();
        panel.on_set_software_renderer(move |on| this.set_software_renderer(on));
        let this = self.clone();
        panel.on_change_mode(move || this.change_mode_from_panel());
        let this = self.clone();
        panel.on_open_users(move || {
            this.with_window(|app| {
                if !app.get_can_administer() || app.get_correcting() || app.get_restarting() {
                    return;
                }
                let key = super::Screen::Users.key();
                app.set_my_account_open(false);
                app.set_current_screen(key.into());
                app.invoke_navigate(key.into());
            });
        });
    }

    /// Empties the panel: after a sign-out.
    pub(super) fn reset_my_account(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            inner.my_account.generation += 1;
            inner.my_account.sessions.clear();
        }
        let panel = app.global::<MyAccount>();
        panel.set_sessions(ModelRc::default());
        panel.set_loaded(false);
        panel.set_show_users_link(false);
        panel.set_status("".into());
    }

    fn my_account_generation(&self) -> u64 {
        let mut inner = self.lock();
        inner.my_account.generation += 1;
        inner.my_account.generation
    }

    /// Reads the user's own sessions and shows the panel.
    pub(super) fn load_my_account_panel(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let (role, prefs) = {
            let inner = self.lock();
            let Some(session) = inner.session.as_ref() else {
                return;
            };
            (session.user.role, inner.prefs.clone())
        };
        let generation = self.my_account_generation();
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                sessions_of(&client).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |loaded| {
                if !this.is_current(shell) || this.lock().my_account.generation != generation {
                    return;
                }
                match loaded {
                    Ok(sessions) => {
                        this.show_my_account(MyAccountView::new(role, sessions, &prefs))
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    fn show_my_account(&self, view: MyAccountView) {
        let items: Vec<SessionItem> = view
            .sessions
            .iter()
            .map(|row| SessionItem {
                created_at: row.created_at.as_str().into(),
                last_seen_at: row.last_seen_at.as_str().into(),
                expires_at: row.expires_at.as_str().into(),
                user_agent: row.user_agent.as_str().into(),
                current: row.current,
            })
            .collect();
        self.lock().my_account.sessions = view.sessions;
        self.with_window(|app| {
            let panel = app.global::<MyAccount>();
            panel.set_sessions(ModelRc::new(VecModel::from(items)));
            panel.set_software_renderer(view.software_renderer);
            panel.set_show_password_note(view.show_password_note);
            panel.set_show_users_link(view.show_users_link);
            panel.set_loaded(true);
        });
    }

    /// Ends the session in row `row`; the list is read again. Ending the one in use goes back
    /// to the login screen.
    fn close_session_row(&self, row: i32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() {
            return;
        }
        let target = usize::try_from(row)
            .ok()
            .and_then(|i| self.lock().my_account.sessions.get(i).cloned());
        let Some(target) = target else {
            return;
        };
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        app.global::<MyAccount>().set_status("".into());
        app.set_busy(true);
        let generation = self.my_account_generation();
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match close_with(&client, &target).await {
                    Ok(()) => Ok(()),
                    Err(UiError::SessionEnded) => {
                        back_to_login(
                            secrets.as_ref(),
                            &mode,
                            used_token.as_deref(),
                            LoginNotice::SessionEnded,
                        );
                        Err(Closed::SignedOut)
                    }
                    Err(error) => Err(Closed::Failed(error)),
                }
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                match result {
                    Ok(()) => {
                        if this.lock().my_account.generation == generation {
                            this.with_window(|app| {
                                app.global::<MyAccount>().set_status("closed".into());
                            });
                            this.load_my_account_panel();
                        }
                    }
                    Err(Closed::SignedOut) => this.signed_out(StartupState::Login {
                        notice: Some(LoginNotice::SessionEnded),
                    }),
                    Err(Closed::Failed(error)) => this.fail(error),
                }
            },
        );
    }

    /// Saves the graphics compatibility mode; it takes effect at the next start (D1).
    fn set_software_renderer(&self, on: bool) {
        // While busy (a change of mode saving the preferences), nothing else saves them.
        if self.window.upgrade().is_none_or(|app| app.get_busy()) {
            return;
        }
        let mut inner = self.lock();
        if inner.prefs.software_renderer == on {
            return;
        }
        inner.prefs.software_renderer = on;
        let saved = inner.prefs.save(&self.paths);
        drop(inner);
        self.with_window(|app| {
            let panel = app.global::<MyAccount>();
            match saved {
                Ok(()) => panel.set_status("renderer".into()),
                Err(error) => {
                    tracing::warn!(%error, "the graphics mode could not be saved");
                    app.set_toast_detail(error.to_string().into());
                    app.set_toast_code("prefs".into());
                }
            }
        });
    }

    /// Signs out, forgets the mode, stops the embedded API (as closing the app does, but the data
    /// folder stays locked: this process goes on) and shows the mode picker.
    fn change_mode_from_panel(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || app.get_restarting() {
            return;
        }
        let (session, backend, connecting, prefs) = {
            let mut inner = self.lock();
            let Some(session) = inner.session.take() else {
                return;
            };
            inner.shell_generation += 1;
            inner.generation += 1;
            inner.client = None;
            let mut prefs = inner.prefs.clone();
            prefs.mode = inner.mode.clone().or(prefs.mode);
            (
                session,
                inner.backend.take(),
                std::mem::take(&mut inner.connecting),
                prefs,
            )
        };
        let secrets = self.secrets();
        let paths = self.paths.clone();
        app.set_busy(true);
        let this = self.clone();
        let handle = self.bridge.spawn_ui(
            async move {
                for running in connecting {
                    if let Err(error) = running.await {
                        tracing::warn!(%error, "a connect ended abnormally");
                    }
                }
                let mut prefs = prefs;
                let changed = change_mode(session, &mut prefs, &paths, secrets.as_ref()).await;
                super::stop_backend(backend).await;
                changed
            },
            move |changed| {
                this.lock().prefs.mode = None;
                this.with_window(|app| {
                    app.set_busy(false);
                    this.clear_shell(app);
                });
                match changed {
                    Ok(state) => this.show(state),
                    Err(UiError::Message { code, fallback }) => {
                        this.show_mode_picker();
                        this.show_mode_error(&code, &fallback);
                    }
                    Err(UiError::SessionEnded) => this.show_mode_picker(),
                }
            },
        );
        let mut inner = self.lock();
        inner.connecting.retain(|running| !running.is_finished());
        inner.connecting.push(handle);
    }
}

/// What closing a session ended with, besides the list going on.
enum Closed {
    /// The session in use ended; its stored token is gone.
    SignedOut,
    Failed(UiError),
}
