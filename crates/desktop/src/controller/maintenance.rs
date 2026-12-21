//! The owner's "Backup and sessions" tab of Settings (spec §9, §18 items 30 to 34): a backup of
//! the business's SQLite database (agent decision 13), every user's sessions (Q4), and the move
//! from the local SQLite file to a PostgreSQL server (Q2, agent decisions 14 to 17).
//!
//! The move stops the embedded API (nothing writes during the copy), runs the API's own
//! migration ([`sqlite_to_postgres`]), which backs the file up next to itself and copies every
//! row in one PostgreSQL transaction, and starts the embedded API again on the same file whatever
//! the outcome. The PostgreSQL URL holds a password: it is never saved, logged or shown, and the
//! field is emptied as soon as the move starts.

use std::fmt;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use gridflow_api::backup_file_name;
use gridflow_api::migrate::{MigrateError, MigrateProgress, MigrationSummary, sqlite_to_postgres};
use gridflow_api::reports::i18n::Lang;
use gridflow_api::routes::health::BACKUP_CAPABILITY;
use gridflow_api::routes::sessions::UserSessionDto;
use gridflow_client::{ApiClient, BackupSaved, ClientError, Compatibility};
use gridflow_store::Role;
use slint::{ComponentHandle, ModelRc, VecModel};
use uuid::Uuid;

use super::my_account::{SessionRow, back_to_login, local_time};
use super::startup::{self, Backend, LoginNotice, Session, StartupState};
use super::{Controller, UiError, handle_error, resolve_error};
use crate::embedded::{BanxicoConfig, EmbedError, EmbeddedApi};
use crate::files::FilePicker;
use crate::paths::AppPaths;
use crate::prefs::{Mode, Prefs};
use crate::secrets::SecretStore;
use crate::{AnySessionItem, AppWindow, Maintenance, TableCount};

/// What the tab shows to a user with a given role and mode, on a given server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaintenanceView {
    pub show_backup: bool,
    /// The backup button; without it the section says to use `pg_dump`.
    pub can_backup: bool,
    pub show_all_sessions: bool,
    pub show_move_to_server: bool,
}

impl MaintenanceView {
    /// Backup and every user's sessions: owners only. The move to a server: owners in local mode
    /// only. A server whose `capabilities` lack `backup` gets no backup button; one that does
    /// not list them (`None`, an older server) keeps it, and its refusal explains itself.
    pub fn new(role: Role, mode: &Mode, capabilities: Option<&[String]>) -> MaintenanceView {
        let owner = role == Role::Owner;
        let supported =
            capabilities.is_none_or(|all| all.iter().any(|name| name == BACKUP_CAPABILITY));
        MaintenanceView {
            show_backup: owner,
            can_backup: owner && supported,
            show_all_sessions: owner,
            show_move_to_server: owner && matches!(mode, Mode::Local { .. }),
        }
    }
}

fn message(code: &str, fallback: impl Into<String>) -> UiError {
    UiError::Message {
        code: code.to_owned(),
        fallback: fallback.into(),
    }
}

fn any_row(session: UserSessionDto) -> SessionRow {
    SessionRow {
        id: session.id,
        user: Some(format!("{} ({})", session.display_name, session.username)),
        role: Some(session.role),
        created_at: local_time(session.created_at),
        last_seen_at: local_time(session.last_seen_at),
        expires_at: local_time(session.expires_at),
        user_agent: session.user_agent.unwrap_or_default(),
        current: session.current,
    }
}

/// Every user's active sessions, grouped by user: the caller's own first, then the others by
/// name; each user's sessions keep the server's order (the most recently used first).
async fn sessions_of_everyone(
    client: &ApiClient,
    own: Uuid,
) -> Result<Vec<SessionRow>, ClientError> {
    let mut sessions = client.all_sessions().await?.sessions;
    sessions.sort_by_cached_key(|session| {
        (
            session.user_id != own,
            session.display_name.to_lowercase(),
            session.username.clone(),
            session.user_id,
        )
    });
    Ok(sessions.into_iter().map(any_row).collect())
}

/// Every user's active sessions (owners only); `user` and `role` are set on every row.
pub async fn load_all_sessions(session: &Session) -> Result<Vec<SessionRow>, UiError> {
    sessions_of_everyone(&session.client, session.user.id)
        .await
        .map_err(|error| handle_error(&error))
}

async fn close_on(client: &ApiClient, row: &SessionRow) -> Result<(), UiError> {
    client
        .revoke_any_session(row.id)
        .await
        .map_err(|error| handle_error(&error))?;
    if row.current {
        client.set_token(None);
        return Err(UiError::SessionEnded);
    }
    Ok(())
}

/// Ends `row`, any user's session (owners only). Ending the one in use gives
/// [`UiError::SessionEnded`]: the app then goes back to the login screen.
pub async fn close_any_session(session: &Session, row: &SessionRow) -> Result<(), UiError> {
    close_on(&session.client, row).await
}

/// A failed backup: a file that could not be written shows the system's reason alone.
fn backup_error(error: ClientError) -> Result<ClientError, UiError> {
    match error {
        ClientError::File(reason) => Err(message("file", reason)),
        other => Ok(other),
    }
}

async fn save_backup(
    client: &ApiClient,
    picker: &dyn FilePicker,
    lang: Lang,
    today: NaiveDate,
    picked: impl FnOnce(),
) -> Result<Option<(PathBuf, BackupSaved)>, ClientError> {
    let name = backup_file_name(lang, today);
    let Some(path) = startup::off_worker(|| picker.save(&name)) else {
        return Ok(None);
    };
    picked();
    let saved = client.backup(Some(lang), &path).await?;
    Ok(Some((path, saved)))
}

/// Asks where to save a backup of the business's database, offering
/// `gridflow-respaldo-<today>.db` (`gridflow-backup-…` in English), and saves it there. `None`
/// when the dialog is cancelled. A PostgreSQL server answers `backup_not_supported` (back it up
/// with `pg_dump`); a file that cannot be written gives `file` with the system's reason, and
/// leaves no partial file and any previous file at the path untouched.
pub async fn backup(
    session: &Session,
    picker: &dyn FilePicker,
    lang: Lang,
    today: NaiveDate,
) -> Result<Option<(PathBuf, BackupSaved)>, UiError> {
    match save_backup(&session.client, picker, lang, today, || {}).await {
        Ok(saved) => Ok(saved),
        Err(error) => Err(match backup_error(error) {
            Ok(error) => handle_error(&error),
            Err(file) => file,
        }),
    }
}

/// The size of a file for people: bytes, KB or MB with one decimal (1 KB = 1024 bytes).
pub fn size_text(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    let (unit, size) = match bytes {
        b if b < KB => return format!("{b} B"),
        b if b < MB => ("KB", KB),
        _ => ("MB", MB),
    };
    let tenths = (u128::from(bytes) * 10 + u128::from(size) / 2) / u128::from(size);
    format!("{}.{} {unit}", tenths / 10, tenths % 10)
}

/// The move form as the screen holds it. The URL holds the PostgreSQL password, so `Debug`
/// shows neither (agent decision 17).
#[derive(Clone, Default)]
pub struct MoveForm {
    /// `postgres://user:password@host/database` of an empty PostgreSQL database.
    pub pg_url: String,
    /// The "I understand" box is ticked.
    pub understood: bool,
}

impl fmt::Debug for MoveForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MoveForm")
            .field("pg_url", &"***")
            .field("understood", &self.understood)
            .finish()
    }
}

fn looks_like_postgres(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("postgres://") || lower.starts_with("postgresql://")
}

/// A failed migration as the UI shows it. The messages never hold the password (the migration
/// hides it); `inexact` and `mismatch` keep only their detail.
fn migrate_error(error: MigrateError) -> UiError {
    let fallback = match &error {
        MigrateError::Inexact(detail) | MigrateError::Mismatch(detail) => detail.clone(),
        other => other.to_string(),
    };
    message(error.code(), fallback)
}

/// Starts the embedded API on `database`, a second time when the first fails.
async fn start_again(
    database: &Path,
    banxico: Option<BanxicoConfig>,
) -> Result<EmbeddedApi, EmbedError> {
    match EmbeddedApi::start(database, banxico.clone()).await {
        Ok(api) => Ok(api),
        Err(error) => {
            tracing::warn!(%error, "the local server did not start again; trying once more");
            EmbeddedApi::start(database, banxico).await
        }
    }
}

/// Copies the business in the local `database` into the empty PostgreSQL database of `form`.
///
/// Without the "I understand" box (`move_not_understood`), with a URL that is not a PostgreSQL
/// one (`not_postgres`) or without a running embedded API (`local_server`) nothing happens.
/// Otherwise the embedded API in `backend` stops, so nothing is written during the copy;
/// [`sqlite_to_postgres`] backs the file up next to itself and copies it, reporting each step to
/// `progress`; then the embedded API starts again on the same file whatever the outcome, and
/// `client` (with its clones) follows its new port. When it cannot start again `backend` is left
/// empty: the session cannot go on. The SQLite file is only read; the sessions are not copied.
pub async fn move_to_postgres(
    backend: &mut Option<Backend>,
    client: &ApiClient,
    database: &Path,
    banxico: Option<BanxicoConfig>,
    form: &MoveForm,
    progress: impl Fn(MigrateProgress) + Send + Sync + 'static,
) -> Result<MigrationSummary, UiError> {
    if !form.understood {
        return Err(message("move_not_understood", ""));
    }
    let url = form.pg_url.trim();
    if !looks_like_postgres(url) {
        return Err(migrate_error(MigrateError::NotPostgres));
    }
    if !matches!(backend, Some(Backend::Local(_))) {
        return Err(message("local_server", ""));
    }
    super::stop_backend(backend.take()).await;
    let moved = sqlite_to_postgres(database, url, &progress).await;
    match start_again(database, banxico).await {
        Ok(api) => {
            client.set_base_url(api.base_url());
            *backend = Some(Backend::Local(api));
        }
        Err(error) => {
            tracing::error!(%error, "the local server did not start again after the move");
        }
    }
    moved.map_err(migrate_error)
}

/// What a switch to a server produced: keep `backend` while `client` is used.
#[derive(Debug)]
pub struct RemoteSwitch {
    pub backend: Option<Backend>,
    pub client: ApiClient,
    /// The login screen of the server (or a session it still remembers).
    pub state: StartupState,
}

/// A switch that did not happen: nothing changed, and the session and the embedded API are
/// handed back.
#[derive(Debug)]
pub struct SwitchRefused {
    pub error: UiError,
    pub session: Session,
    pub backend: Backend,
}

/// Why the server at the end of a switch cannot be used, if it cannot.
fn unusable(state: &StartupState) -> Option<UiError> {
    match state {
        StartupState::Login { .. } | StartupState::Ready(_) => None,
        StartupState::Setup => Some(message("remote_not_initialized", "")),
        StartupState::Unreachable { message_code } => Some(message(message_code, "")),
        StartupState::Incompatible(compatibility) => {
            let server = match compatibility {
                Compatibility::UpdateApp { server, .. }
                | Compatibility::UpdateServer { server, .. } => server.clone(),
                Compatibility::Compatible => String::new(),
            };
            Some(message("remote_incompatible", server))
        }
        StartupState::ChooseMode => Some(message("invalid_url", "")),
    }
}

/// Moves the app to the GridFlow server at `url` (one started with `GRIDFLOW_DATABASE_URL`
/// pointing to the PostgreSQL database, not that database's address).
///
/// The server is checked first with [`startup::connect`]: the https rule (plain `http://` only
/// to this computer), the health check, the version check and a set-up business. Only then is
/// `Prefs.mode = Remote { url }` saved; then the local session signs out (its stored token is
/// deleted) and the embedded API in `backend` stops. Any refusal hands back `current` and
/// `backend` unchanged, with nothing saved.
pub async fn switch_to_remote(
    url: &str,
    prefs: &mut Prefs,
    paths: &AppPaths,
    secrets: &dyn SecretStore,
    current: Session,
    backend: Backend,
) -> Result<RemoteSwitch, Box<SwitchRefused>> {
    let refuse = |error: UiError, session: Session, backend: Backend| {
        Box::new(SwitchRefused {
            error,
            session,
            backend,
        })
    };
    let url = match gridflow_client::parse_server_url(url.trim()) {
        Ok(url) => url.to_string(),
        Err(error) => return Err(refuse(handle_error(&error), current, backend)),
    };
    let remote = Mode::Remote { url };
    let (remote_backend, client, state) = startup::connect(&remote, secrets, None).await;
    if let Some(error) = unusable(&state) {
        super::stop_backend(remote_backend).await;
        return Err(refuse(error, current, backend));
    }
    let local = prefs.mode.clone();
    let mut saved = prefs.clone();
    saved.mode = Some(remote);
    if let Err(error) = saved.save(paths) {
        return Err(refuse(
            message("prefs", error.to_string()),
            current,
            backend,
        ));
    }
    *prefs = saved;
    match local {
        Some(mode) => startup::logout(current, secrets, &mode).await,
        None => {
            if let Err(error) = current.client.logout().await {
                tracing::warn!(%error, "the server did not confirm the sign-out");
            }
            current.client.set_token(None);
        }
    }
    super::stop_backend(Some(backend)).await;
    Ok(RemoteSwitch {
        backend: remote_backend,
        client,
        state,
    })
}

/// A migration step as the progress bar shows it: a step code, the table and the share done.
fn step(progress: MigrateProgress) -> (&'static str, &'static str, f32) {
    match progress {
        MigrateProgress::PreparingTarget => ("preparing", "", 0.0),
        MigrateProgress::BackingUp => ("backing_up", "", 0.05),
        MigrateProgress::Copying {
            table,
            done_tables,
            total_tables,
            ..
        } => {
            let share = if total_tables == 0 {
                1.0
            } else {
                done_tables as f32 / total_tables as f32
            };
            ("copying", table, 0.05 + 0.8 * share)
        }
        MigrateProgress::Verifying => ("verifying", "", 0.9),
        MigrateProgress::Done => ("done", "", 1.0),
    }
}

/// What the tab keeps.
#[derive(Debug, Default)]
pub(super) struct MaintenanceData {
    /// Counts loads and closes: an older answer is dropped.
    generation: u64,
    /// The sessions on screen, in the order of the rows.
    sessions: Vec<SessionRow>,
}

/// What closing a session ended with, besides the list going on.
enum Closed {
    SignedOut,
    Failed(UiError),
}

impl Controller {
    pub(super) fn wire_maintenance(&self, app: &AppWindow) {
        let tab = app.global::<Maintenance>();
        let this = self.clone();
        tab.on_open(move || this.open_maintenance());
        let this = self.clone();
        tab.on_backup(move || this.backup_from_tab());
        let this = self.clone();
        tab.on_close_session(move |row| this.close_any_session_row(row));
        let this = self.clone();
        tab.on_start_move(move || this.move_from_tab());
        let this = self.clone();
        tab.on_switch_to_remote(move || this.switch_from_tab());
    }

    /// Empties the tab: after a sign-out.
    pub(super) fn reset_maintenance(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            inner.maintenance.generation += 1;
            inner.maintenance.sessions.clear();
        }
        let tab = app.global::<Maintenance>();
        tab.set_tab(0);
        tab.set_show_backup(false);
        tab.set_can_backup(false);
        tab.set_show_all_sessions(false);
        tab.set_show_move(false);
        tab.set_backup_status("".into());
        tab.set_backup_path("".into());
        tab.set_backup_size("".into());
        tab.set_backup_error("".into());
        tab.set_backup_error_detail("".into());
        tab.set_sessions(ModelRc::default());
        tab.set_sessions_loaded(false);
        tab.set_sessions_status("".into());
        tab.set_pg_url("".into());
        tab.set_understood(false);
        clear_move(app);
        tab.set_moved_tables(ModelRc::default());
        tab.set_sessions_skipped("".into());
        tab.set_move_backup("".into());
    }

    /// Another screen opened: an answer still running is dropped, and the PostgreSQL address
    /// (it holds a password) is forgotten.
    pub(super) fn leave_maintenance(&self) {
        self.lock().maintenance.generation += 1;
        self.with_window(|app| {
            let tab = app.global::<Maintenance>();
            tab.set_pg_url("".into());
            tab.set_understood(false);
        });
    }

    fn maintenance_generation(&self) -> u64 {
        let mut inner = self.lock();
        inner.maintenance.generation += 1;
        inner.maintenance.generation
    }

    /// The tab opened (or Settings opened on it): shows what the role and mode allow and reads
    /// every user's sessions.
    pub(super) fn open_maintenance(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let view = {
            let inner = self.lock();
            let (Some(session), Some(mode)) = (inner.session.as_ref(), inner.mode.as_ref()) else {
                return;
            };
            MaintenanceView::new(session.user.role, mode, session.capabilities.as_deref())
        };
        let tab = app.global::<Maintenance>();
        tab.set_show_backup(view.show_backup);
        tab.set_can_backup(view.can_backup);
        tab.set_show_all_sessions(view.show_all_sessions);
        tab.set_show_move(view.show_move_to_server);
        if view.show_all_sessions && tab.get_tab() == 1 {
            self.load_all_sessions_tab();
        }
    }

    fn load_all_sessions_tab(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(own) = self.lock().session.as_ref().map(|session| session.user.id) else {
            return;
        };
        let generation = self.maintenance_generation();
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                sessions_of_everyone(&client, own).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |loaded| {
                if !this.is_current(shell) || this.lock().maintenance.generation != generation {
                    return;
                }
                match loaded {
                    Ok(sessions) => this.show_all_sessions(sessions),
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    fn show_all_sessions(&self, sessions: Vec<SessionRow>) {
        let items: Vec<AnySessionItem> = sessions
            .iter()
            .map(|row| AnySessionItem {
                user: row.user.clone().unwrap_or_default().into(),
                role: row
                    .role
                    .map(|role| role.as_str())
                    .unwrap_or_default()
                    .into(),
                created_at: row.created_at.as_str().into(),
                last_seen_at: row.last_seen_at.as_str().into(),
                expires_at: row.expires_at.as_str().into(),
                user_agent: row.user_agent.as_str().into(),
                current: row.current,
            })
            .collect();
        self.lock().maintenance.sessions = sessions;
        self.with_window(|app| {
            let tab = app.global::<Maintenance>();
            tab.set_sessions(ModelRc::new(VecModel::from(items)));
            tab.set_sessions_loaded(true);
        });
    }

    /// Ends the session in row `row`; the list is read again. Ending the one in use goes back
    /// to the login screen.
    fn close_any_session_row(&self, row: i32) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || app.get_restarting() || !app.get_can_administer() {
            return;
        }
        let target = usize::try_from(row)
            .ok()
            .and_then(|i| self.lock().maintenance.sessions.get(i).cloned());
        let Some(target) = target else {
            return;
        };
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        app.global::<Maintenance>().set_sessions_status("".into());
        app.set_busy(true);
        let generation = self.maintenance_generation();
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match close_on(&client, &target).await {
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
                        if this.lock().maintenance.generation == generation {
                            this.with_window(|app| {
                                app.global::<Maintenance>()
                                    .set_sessions_status("closed".into());
                            });
                            this.load_all_sessions_tab();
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

    /// Asks where to save a backup and saves it there; the path and size show when done.
    fn backup_from_tab(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || app.get_restarting() || !app.get_can_administer() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let picker = self.lock().picker.clone();
        let lang = if app.get_language() == "en" {
            Lang::En
        } else {
            Lang::Es
        };
        let today = super::dashboard::today_date();
        let tab = app.global::<Maintenance>();
        tab.set_backup_status("".into());
        tab.set_backup_error("".into());
        tab.set_backup_error_detail("".into());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let window = self.window.clone();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                // "Saving" shows once a path is picked, not while the dialog is open.
                let picked = move || {
                    let _ = window.upgrade_in_event_loop(|app| {
                        app.global::<Maintenance>()
                            .set_backup_status("saving".into());
                    });
                };
                let saved = save_backup(&client, picker.as_ref(), lang, today, picked).await;
                saved.map_err(|error| match backup_error(error) {
                    Ok(error) => {
                        resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                    }
                    Err(file) => file,
                })
            },
            move |saved| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| {
                    app.set_busy(false);
                    app.global::<Maintenance>().set_backup_status("".into());
                });
                match saved {
                    Ok(None) => {}
                    Ok(Some((path, saved))) => this.with_window(|app| {
                        let tab = app.global::<Maintenance>();
                        tab.set_backup_path(path.display().to_string().into());
                        tab.set_backup_size(size_text(saved.bytes).into());
                        tab.set_backup_status("saved".into());
                    }),
                    Err(UiError::SessionEnded) => this.end_session(),
                    Err(UiError::Message { code, fallback }) => this.with_window(|app| {
                        let tab = app.global::<Maintenance>();
                        tab.set_backup_error(code.into());
                        tab.set_backup_error_detail(fallback.into());
                    }),
                }
            },
        );
    }

    /// Moves the business to the PostgreSQL database typed in the tab. Until the move ends,
    /// `busy` and `restarting` keep the navigation, the sign-out and the other actions waiting,
    /// and closing the window waits for it (the work is a connect for
    /// [`Controller::shutdown`]). The URL field is emptied at once, even when the move does not
    /// start.
    fn move_from_tab(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let tab = app.global::<Maintenance>();
        let form = MoveForm {
            pg_url: tab.get_pg_url().into(),
            understood: tab.get_understood(),
        };
        tab.set_pg_url("".into());
        if app.get_busy() || app.get_restarting() || !app.get_can_administer() {
            return;
        }
        clear_move(&app);
        if !form.understood {
            tab.set_move_error("move_not_understood".into());
            return;
        }
        let Some((client, _, shell)) = self.signed_in() else {
            return;
        };
        let (database, backend, generation, banxico_url) = {
            let mut inner = self.lock();
            let Some(Mode::Local { database }) = inner.mode.clone() else {
                return;
            };
            if inner.closing || !matches!(inner.backend, Some(Backend::Local(_))) {
                return;
            }
            (
                database,
                inner.backend.take(),
                inner.generation,
                inner.banxico_url.clone(),
            )
        };
        tab.set_move_status("moving".into());
        tab.set_move_step("preparing".into());
        tab.set_moved_tables(ModelRc::default());
        app.set_busy(true);
        app.set_restarting(true);
        let window = self.window.clone();
        let progress = move |progress: MigrateProgress| {
            let (code, table, share) = step(progress);
            let _ = window.upgrade_in_event_loop(move |app| {
                let tab = app.global::<Maintenance>();
                tab.set_move_step(code.into());
                tab.set_move_table(table.into());
                tab.set_move_progress(share);
            });
        };
        let secrets = self.secrets();
        let worker = self.clone();
        let this = self.clone();
        let handle = self.bridge.spawn_ui(
            async move {
                let banxico = super::read_banxico_token(secrets, banxico_url).await;
                let mut backend = backend;
                let moved =
                    move_to_postgres(&mut backend, &client, &database, banxico, &form, progress)
                        .await;
                drop(form);
                let running = backend.is_some();
                worker.store_backend(generation, backend, client).await;
                (moved, running)
            },
            move |(moved, running)| {
                this.with_window(|app| {
                    app.set_busy(false);
                    this.restart_ended(app);
                });
                if !this.is_current(shell) {
                    return;
                }
                if !running {
                    if let Ok(summary) = &moved {
                        tracing::warn!(
                            backup = %summary.source_backup.display(),
                            "the business was copied, but the local server did not start again"
                        );
                    }
                    this.server_lost();
                    return;
                }
                match moved {
                    Ok(summary) => this.with_window(|app| show_summary(app, &summary)),
                    Err(UiError::SessionEnded) => this.end_session(),
                    Err(UiError::Message { code, fallback }) => this.with_window(|app| {
                        let tab = app.global::<Maintenance>();
                        tab.set_move_status("".into());
                        tab.set_move_error(code.into());
                        tab.set_move_error_detail(fallback.into());
                    }),
                }
            },
        );
        let mut inner = self.lock();
        inner.connecting.retain(|running| !running.is_finished());
        inner.connecting.push(handle);
    }

    /// Switches the app to the server typed in the tab once it answers as a usable GridFlow
    /// server; the login screen of that server follows. A refusal changes nothing.
    fn switch_from_tab(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || app.get_restarting() || !app.get_can_administer() {
            return;
        }
        let url: String = app.global::<Maintenance>().get_server_url().into();
        let (session, backend, prefs) = {
            let mut inner = self.lock();
            if inner.closing
                || inner.session.is_none()
                || !matches!(inner.backend, Some(Backend::Local(_)))
            {
                return;
            }
            let mut prefs = inner.prefs.clone();
            prefs.mode = inner.mode.clone().or(prefs.mode);
            let (Some(session), Some(backend)) = (inner.session.take(), inner.backend.take())
            else {
                return;
            };
            (session, backend, prefs)
        };
        let tab = app.global::<Maintenance>();
        tab.set_switch_error("".into());
        tab.set_switch_error_detail("".into());
        app.set_busy(true);
        app.set_restarting(true);
        let secrets = self.secrets();
        let paths = self.paths.clone();
        let worker = self.clone();
        let this = self.clone();
        let handle = self.bridge.spawn_ui(
            async move {
                let mut prefs = prefs;
                match switch_to_remote(&url, &mut prefs, &paths, secrets.as_ref(), session, backend)
                    .await
                {
                    Ok(switched) => Ok(worker.keep_switch(switched, prefs).await),
                    Err(refused) => {
                        let SwitchRefused {
                            error,
                            session,
                            backend,
                        } = *refused;
                        worker.hand_back(session, backend).await;
                        Err(error)
                    }
                }
            },
            move |result| {
                this.with_window(|app| {
                    app.set_busy(false);
                    this.restart_ended(app);
                });
                match result {
                    Ok(Some(state)) => {
                        this.with_window(|app| this.clear_shell(app));
                        this.show(state);
                    }
                    Ok(None) => {}
                    Err(UiError::SessionEnded) => this.end_session(),
                    Err(UiError::Message { code, fallback }) => this.with_window(|app| {
                        let tab = app.global::<Maintenance>();
                        tab.set_switch_error(code.into());
                        tab.set_switch_error_detail(fallback.into());
                    }),
                }
            },
        );
        let mut inner = self.lock();
        inner.connecting.retain(|running| !running.is_finished());
        inner.connecting.push(handle);
    }

    /// Keeps the server a switch reached, unless the app is closing. Returns the state to show.
    async fn keep_switch(&self, switched: RemoteSwitch, prefs: Prefs) -> Option<StartupState> {
        let unused = {
            let mut inner = self.lock();
            if inner.closing {
                Some(switched.backend)
            } else {
                inner.generation += 1;
                inner.shell_generation += 1;
                inner.mode = prefs.mode.clone();
                inner.prefs = prefs;
                inner.backend = switched.backend;
                inner.client = Some(switched.client);
                None
            }
        };
        match unused {
            Some(backend) => {
                super::stop_backend(backend).await;
                None
            }
            None => Some(switched.state),
        }
    }

    /// A refused switch: the session and the embedded API go back where they were, unless the
    /// app is closing; then the embedded API stops here.
    async fn hand_back(&self, session: Session, backend: Backend) {
        let unused = {
            let mut inner = self.lock();
            if inner.closing {
                Some(backend)
            } else {
                inner.session = Some(session);
                inner.backend = Some(backend);
                None
            }
        };
        super::stop_backend(unused).await;
    }
}

/// Clears the progress and errors of the move and the switch.
fn clear_move(app: &AppWindow) {
    let tab = app.global::<Maintenance>();
    tab.set_move_status("".into());
    tab.set_move_step("".into());
    tab.set_move_table("".into());
    tab.set_move_progress(0.0);
    tab.set_move_error("".into());
    tab.set_move_error_detail("".into());
    tab.set_move_choice("".into());
    tab.set_server_url("".into());
    tab.set_switch_error("".into());
    tab.set_switch_error_detail("".into());
}

fn show_summary(app: &AppWindow, summary: &MigrationSummary) {
    let tab = app.global::<Maintenance>();
    let tables: Vec<TableCount> = summary
        .tables
        .iter()
        .map(|(table, rows)| TableCount {
            table: table.as_str().into(),
            rows: rows.to_string().into(),
        })
        .collect();
    tab.set_moved_tables(ModelRc::new(VecModel::from(tables)));
    tab.set_sessions_skipped(summary.sessions_skipped.to_string().into());
    tab.set_move_backup(summary.source_backup.display().to_string().into());
    tab.set_move_status("done".into());
    tab.set_move_progress(1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_people_write_them() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1024), "1.0 KB");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(size_text(5 * 1024 * 1024 + 300 * 1024), "5.3 MB");
    }

    #[test]
    fn progress_moves_forward() {
        let copying = |done| MigrateProgress::Copying {
            table: "users",
            rows: 3,
            done_tables: done,
            total_tables: 4,
        };
        let shares: Vec<f32> = [
            MigrateProgress::PreparingTarget,
            MigrateProgress::BackingUp,
            copying(1),
            copying(4),
            MigrateProgress::Verifying,
            MigrateProgress::Done,
        ]
        .into_iter()
        .map(|progress| step(progress).2)
        .collect();
        assert!(
            shares.windows(2).all(|pair| pair[0] <= pair[1]),
            "{shares:?}"
        );
        assert_eq!(step(copying(1)).1, "users");
    }

    #[test]
    fn migrate_errors_keep_their_code_and_hide_nothing_new() {
        let error = migrate_error(MigrateError::Inexact("a value".into()));
        assert_eq!(
            error,
            UiError::Message {
                code: "inexact".into(),
                fallback: "a value".into()
            }
        );
        let UiError::Message { code, .. } = migrate_error(MigrateError::TargetNotEmpty) else {
            panic!("a message expected");
        };
        assert_eq!(code, "target_not_empty");
    }
}
