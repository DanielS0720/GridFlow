//! The users screen (spec §6, §18 items 3 and 33): owners add users, change their role, turn
//! them off and on, and set a new password for anyone, another owner or themselves included.
//! Every route behind it is owners only in the API, and the screen checks the same before each
//! action. Only an owner changes passwords (Q3): no other role has a password action anywhere.
//!
//! A role or active change, and a new password, end every session of that user at once. Setting
//! one's own password therefore ends the session in use: the app goes back to the login screen
//! with [`LoginNotice::PasswordChanged`]. When no owner can sign in any more,
//! `gridflow-api reset-owner <usuario>` on the server or the PC sets an owner's password again.

use std::fmt;

use gridflow_api::auth::password::{MAX_PASSWORD_CHARS, MIN_PASSWORD_CHARS};
use gridflow_api::dto::UserDto;
use gridflow_api::routes::users::{
    CreateUserRequest, SetPasswordRequest, UpdateUserRequest, UsersResponse,
};
use gridflow_client::{ApiClient, ClientError};
use gridflow_store::Role;
use slint::{ComponentHandle, ModelRc, VecModel};
use uuid::Uuid;

use super::my_account::back_to_login;
use super::settings::SaveError;
use super::startup::{FormErrors, LoginNotice, StartupState};
use super::{Controller, Screen, UiError, can_administer, resolve_error};
use crate::prefs::Mode;
use crate::secrets::SecretStore;
use crate::{AppWindow, UserErrors, UserRow, Users};

/// The roles, in the order of the screen's lists.
pub const ROLES: [Role; 3] = [Role::Owner, Role::Bookkeeper, Role::Viewer];

/// A new user, as typed.
#[derive(Clone)]
pub struct UserForm {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub password_again: String,
    pub role: Role,
}

/// Hides both passwords, so a form can be logged safely.
impl fmt::Debug for UserForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserForm")
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("password", &"***")
            .field("password_again", &"***")
            .field("role", &self.role)
            .finish()
    }
}

/// A new password for `user_id`, typed twice.
#[derive(Clone)]
pub struct PasswordResetForm {
    pub user_id: Uuid,
    pub password: String,
    pub password_again: String,
}

/// Hides both passwords, so a form can be logged safely.
impl fmt::Debug for PasswordResetForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordResetForm")
            .field("user_id", &self.user_id)
            .field("password", &"***")
            .field("password_again", &"***")
            .finish()
    }
}

/// The API's password length rule (`too_short`, `too_long`) under `password`, and `mismatch`
/// under `password_again`.
fn check_password(errors: &mut FormErrors, password: &str, again: &str) {
    let length = password.chars().count();
    if length < MIN_PASSWORD_CHARS {
        errors.add("password", "too_short");
    } else if length > MAX_PASSWORD_CHARS {
        errors.add("password", "too_long");
    }
    if password != again {
        errors.add("password_again", "mismatch");
    }
}

impl UserForm {
    /// The request, or the fields to fix. The API checks the user name's characters and the
    /// lengths of the names; the app checks what it can say better under the field.
    pub fn to_request(&self) -> Result<CreateUserRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let username = self.username.trim().to_lowercase();
        if username.is_empty() {
            errors.add("username", "required");
        }
        let display_name = self.display_name.trim().to_owned();
        if display_name.is_empty() {
            errors.add("display_name", "required");
        }
        check_password(&mut errors, &self.password, &self.password_again);
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(CreateUserRequest {
            username,
            display_name,
            password: self.password.clone(),
            role: self.role,
        })
    }
}

impl PasswordResetForm {
    /// The request, or the password errors.
    pub fn to_request(&self) -> Result<SetPasswordRequest, FormErrors> {
        let mut errors = FormErrors::default();
        check_password(&mut errors, &self.password, &self.password_again);
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(SetPasswordRequest {
            password: self.password.clone(),
        })
    }
}

/// Every user, inactive ones included, oldest first.
pub async fn load_users(client: &ApiClient) -> Result<Vec<UserDto>, ClientError> {
    client.users().await.map(|UsersResponse { users }| users)
}

/// What the API refused as invalid, or a taken user name, goes under `form`; any other error is
/// [`SaveError::Failed`].
fn refused(error: ClientError) -> SaveError {
    if error.code() == "username_taken" {
        SaveError::Invalid(FormErrors::from_client(&error))
    } else {
        error.into()
    }
}

/// Checks `form` and adds the user. A form with errors sends nothing.
pub async fn create_user(client: &ApiClient, form: &UserForm) -> Result<UserDto, SaveError> {
    let request = form.to_request().map_err(SaveError::Invalid)?;
    client
        .create_user(&request)
        .await
        .map(|created| created.user)
        .map_err(refused)
}

/// Gives the user `id` the role `role`. A change that would leave no active owner is refused
/// with `last_owner`.
pub async fn change_role(client: &ApiClient, id: Uuid, role: Role) -> Result<UserDto, ClientError> {
    let request = UpdateUserRequest {
        role: Some(role),
        active: None,
    };
    client.update_user(id, &request).await.map(|r| r.user)
}

/// Turns the user `id` off (`false`) or on again. Turning off the last active owner is refused
/// with `last_owner`.
pub async fn set_active(
    client: &ApiClient,
    id: Uuid,
    active: bool,
) -> Result<UserDto, ClientError> {
    let request = UpdateUserRequest {
        role: None,
        active: Some(active),
    };
    client.update_user(id, &request).await.map(|r| r.user)
}

/// A change to one user's role or active flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserUpdate {
    Role(Role),
    Active(bool),
}

/// Sends `update` for the user `id` through `client`, signed in as the user `me`. The API ends
/// every session of the changed user. When it is `me`, the session in use ended too: its token
/// is forgotten, here and in the secret store, and the result is the login screen with
/// [`LoginNotice::AccessChanged`]; otherwise `None`. A change that would leave no active owner is
/// refused with `last_owner` and changes nothing.
pub async fn update_user(
    client: &ApiClient,
    me: Uuid,
    id: Uuid,
    update: UserUpdate,
    secrets: &dyn SecretStore,
    mode: &Mode,
) -> Result<Option<StartupState>, ClientError> {
    let used_token = client.token();
    match update {
        UserUpdate::Role(role) => change_role(client, id, role).await?,
        UserUpdate::Active(active) => set_active(client, id, active).await?,
    };
    if id != me {
        return Ok(None);
    }
    client.set_token(None);
    Ok(Some(back_to_login(
        secrets,
        mode,
        used_token.as_deref(),
        LoginNotice::AccessChanged,
    )))
}

/// Sets the new password of `form` (§18 item 3) through `client`, signed in as the user `me`.
/// Every session of that user ends. When it is `me`, the session in use ended too: its token is
/// forgotten, here and in the secret store, and the result is the login screen with
/// [`LoginNotice::PasswordChanged`]; otherwise `None`. A form with errors sends nothing.
pub async fn reset_password(
    client: &ApiClient,
    me: Uuid,
    form: &PasswordResetForm,
    secrets: &dyn SecretStore,
    mode: &Mode,
) -> Result<Option<StartupState>, SaveError> {
    let request = form.to_request().map_err(SaveError::Invalid)?;
    let used_token = client.token();
    client
        .set_password(form.user_id, &request)
        .await
        .map_err(SaveError::from)?;
    if form.user_id != me {
        return Ok(None);
    }
    client.set_token(None);
    Ok(Some(back_to_login(
        secrets,
        mode,
        used_token.as_deref(),
        LoginNotice::PasswordChanged,
    )))
}

/// What the users screen keeps.
#[derive(Debug, Default)]
pub(super) struct UsersData {
    /// Counts loads and changes: an older answer is dropped.
    generation: u64,
    /// The users on screen, in the order of the rows.
    users: Vec<Known>,
    /// The user whose new password is being typed.
    reset_user: Option<Uuid>,
    /// A change to one's own row, waiting for the owner to confirm it.
    pending_own: Option<UserUpdate>,
}

/// What the screen keeps of a user on screen.
#[derive(Debug, Clone)]
struct Known {
    id: Uuid,
    display_name: String,
    role: Role,
    active: bool,
}

fn user_errors(errors: &FormErrors) -> UserErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    UserErrors {
        username: get("username"),
        display_name: get("display_name"),
        password: get("password"),
        password_again: get("password_again"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}

fn role_index(role: Role) -> i32 {
    ROLES
        .iter()
        .position(|r| *r == role)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(0)
}

fn role_at(index: i32) -> Option<Role> {
    usize::try_from(index)
        .ok()
        .and_then(|i| ROLES.get(i))
        .copied()
}

/// What a change on the screen ended with, besides success.
enum Change {
    Invalid(FormErrors),
    Failed(UiError),
}

/// What a password reset or a change to one user ended with.
enum Reset {
    Done,
    /// One's own password, role or active flag: the session ended and its stored token is gone.
    SignedOut,
}

impl Controller {
    pub(super) fn wire_users(&self, app: &AppWindow) {
        let screen = app.global::<Users>();
        let this = self.clone();
        screen.on_create(move || this.create_user_screen());
        let this = self.clone();
        screen.on_change_role(move |row, role| this.change_user(row, UserChange::Role(role)));
        let this = self.clone();
        screen.on_set_active(move |row, active| this.change_user(row, UserChange::Active(active)));
        let this = self.clone();
        screen.on_choose_reset(move |row| this.choose_reset(row));
        let this = self.clone();
        screen.on_ask_reset(move || this.ask_reset());
        let this = self.clone();
        screen.on_confirm_reset(move || this.confirm_reset());
        let this = self.clone();
        screen.on_cancel_reset(move || this.with_window(clear_reset));
        let this = self.clone();
        screen.on_confirm_own_change(move || this.confirm_own_change());
        let this = self.clone();
        screen.on_cancel_own_change(move || this.cancel_own_change());
    }

    /// The shell opened the screen `key`: the users are read again (an owner only).
    pub(super) fn open_users(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::Users) {
            return;
        }
        if self.is_owner() {
            self.with_window(clear_reset);
            self.load_users_screen(None);
        }
    }

    /// Whether a new user or a new password is typed on the screen, if it is on view.
    pub(super) fn users_typed(app: &AppWindow) -> bool {
        let screen = app.global::<Users>();
        app.get_current_screen() == Screen::Users.key()
            && [
                screen.get_new_username(),
                screen.get_new_display_name(),
                screen.get_new_password(),
                screen.get_reset_password(),
            ]
            .iter()
            .any(|text| !text.is_empty())
    }

    /// Another screen opened: an answer still running is dropped, and the typed passwords and a
    /// pending change leave the screen.
    pub(super) fn leave_users(&self) {
        {
            let mut inner = self.lock();
            inner.users.generation += 1;
            inner.users.pending_own = None;
        }
        self.with_window(|app| {
            clear_reset(app);
            clear_new_passwords(app);
            clear_own_change(app);
        });
    }

    /// Empties the screen: after a sign-out.
    pub(super) fn reset_users(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            inner.users.generation += 1;
            inner.users.users.clear();
            inner.users.reset_user = None;
            inner.users.pending_own = None;
        }
        let screen = app.global::<Users>();
        clear_own_change(app);
        screen.set_rows(ModelRc::default());
        screen.set_loaded(false);
        screen.set_status("".into());
        clear_new_user(app);
        clear_reset(app);
    }

    fn is_owner(&self) -> bool {
        self.lock()
            .session
            .as_ref()
            .is_some_and(|session| can_administer(session.user.role))
    }

    fn users_generation(&self) -> u64 {
        let mut inner = self.lock();
        inner.users.generation += 1;
        inner.users.generation
    }

    /// Reads the users and shows them; `status` is shown once they are on screen.
    fn load_users_screen(&self, status: Option<&'static str>) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = self.users_generation();
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                load_users(&client).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |loaded| {
                if !this.is_current(shell) || this.lock().users.generation != generation {
                    return;
                }
                match loaded {
                    Ok(users) => {
                        this.show_users(users);
                        if let Some(status) = status {
                            this.with_window(|app| {
                                app.global::<Users>().set_status(status.into());
                            });
                        }
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    fn show_users(&self, users: Vec<UserDto>) {
        let me = self.lock().session.as_ref().map(|session| session.user.id);
        let rows: Vec<UserRow> = users
            .iter()
            .map(|user| UserRow {
                display_name: user.display_name.as_str().into(),
                username: user.username.as_str().into(),
                role_index: role_index(user.role),
                active: user.active,
                me: Some(user.id) == me,
            })
            .collect();
        self.lock().users.users = users
            .into_iter()
            .map(|user| Known {
                id: user.id,
                display_name: user.display_name,
                role: user.role,
                active: user.active,
            })
            .collect();
        self.with_window(|app| {
            let screen = app.global::<Users>();
            screen.set_rows(ModelRc::new(VecModel::from(rows)));
            screen.set_loaded(true);
        });
    }

    /// Whether an action may start now: an owner is signed in and nothing else is running.
    fn may_act(&self, app: &AppWindow) -> bool {
        !app.get_busy() && app.get_can_administer() && self.is_owner()
    }

    fn create_user_screen(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if !self.may_act(&app) {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let screen = app.global::<Users>();
        let form = UserForm {
            username: screen.get_new_username().into(),
            display_name: screen.get_new_display_name().into(),
            password: screen.get_new_password().into(),
            password_again: screen.get_new_password_again().into(),
            role: role_at(screen.get_new_role_index()).unwrap_or(Role::Bookkeeper),
        };
        screen.set_status("".into());
        if let Err(errors) = form.to_request() {
            screen.set_errors(user_errors(&errors));
            return;
        }
        screen.set_errors(UserErrors::default());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match create_user(&client, &form).await {
                    Ok(_) => Ok(()),
                    Err(SaveError::Invalid(errors)) => Err(Change::Invalid(errors)),
                    Err(SaveError::Failed(error) | SaveError::Partial { error, .. }) => {
                        Err(Change::Failed(resolve_error(
                            &error,
                            used_token.as_deref(),
                            secrets.as_ref(),
                            &mode,
                        )))
                    }
                }
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                match result {
                    Ok(()) => {
                        this.with_window(clear_new_user);
                        this.load_users_screen(Some("created"));
                    }
                    Err(Change::Invalid(errors)) => this.with_window(|app| {
                        app.global::<Users>().set_errors(user_errors(&errors));
                    }),
                    Err(Change::Failed(error)) => {
                        this.with_window(clear_new_passwords);
                        this.fail(error);
                    }
                }
            },
        );
    }

    /// Changes the role or the active flag of the user in row `row`. The list is read again
    /// either way, so a refused change (`last_owner`) shows what the API holds. A change to one's
    /// own row waits for a confirmation: it signs the owner out.
    fn change_user(&self, row: i32, change: UserChange) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let user = usize::try_from(row)
            .ok()
            .and_then(|i| self.lock().users.users.get(i).cloned());
        let (Some(user), true) = (user, self.may_act(&app)) else {
            self.load_users_screen(None);
            return;
        };
        let update = match change {
            UserChange::Role(index) => match role_at(index) {
                Some(role) if role != user.role => UserUpdate::Role(role),
                _ => return,
            },
            UserChange::Active(active) if active != user.active => UserUpdate::Active(active),
            UserChange::Active(_) => return,
        };
        let me = self.lock().session.as_ref().map(|session| session.user.id);
        if Some(user.id) == me {
            self.lock().users.pending_own = Some(update);
            let screen = app.global::<Users>();
            screen.set_status("".into());
            screen.set_own_change(
                match update {
                    UserUpdate::Active(false) => "off",
                    _ => "role",
                }
                .into(),
            );
            screen.set_own_confirming(true);
            self.load_users_screen(None);
            return;
        }
        self.send_user_update(user.id, update);
    }

    /// Sends the change to one's own row that the owner confirmed.
    fn confirm_own_change(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if !self.may_act(&app) {
            return;
        }
        let pending = self.lock().users.pending_own.take();
        let me = self.lock().session.as_ref().map(|session| session.user.id);
        clear_own_change(&app);
        if let (Some(update), Some(me)) = (pending, me) {
            self.send_user_update(me, update);
        }
    }

    fn cancel_own_change(&self) {
        self.lock().users.pending_own = None;
        self.with_window(clear_own_change);
        self.load_users_screen(None);
    }

    fn send_user_update(&self, id: Uuid, update: UserUpdate) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(me) = self.lock().session.as_ref().map(|session| session.user.id) else {
            return;
        };
        app.global::<Users>().set_status("".into());
        app.set_busy(true);
        let generation = self.users_generation();
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match update_user(&client, me, id, update, secrets.as_ref(), &mode).await {
                    Ok(None) => Ok(Reset::Done),
                    Ok(Some(_)) => Ok(Reset::SignedOut),
                    Err(error) => Err(resolve_error(
                        &error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    )),
                }
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                let current = this.lock().users.generation == generation;
                match result {
                    Ok(Reset::SignedOut) => this.session_ended(LoginNotice::AccessChanged),
                    Ok(Reset::Done) if current => this.load_users_screen(Some("changed")),
                    Ok(Reset::Done) => {}
                    Err(UiError::SessionEnded) => this.end_session(),
                    Err(error) => {
                        if current {
                            this.load_users_screen(None);
                        }
                        this.fail(error);
                    }
                }
            },
        );
    }

    /// Opens the new-password form for the user in row `row`.
    fn choose_reset(&self, row: i32) {
        let user = usize::try_from(row)
            .ok()
            .and_then(|i| self.lock().users.users.get(i).cloned());
        let Some(user) = user else {
            return;
        };
        let me = self.lock().session.as_ref().map(|session| session.user.id);
        self.lock().users.reset_user = Some(user.id);
        self.with_window(|app| {
            clear_reset(app);
            let screen = app.global::<Users>();
            screen.set_reset_row(row);
            screen.set_reset_name(user.display_name.as_str().into());
            screen.set_reset_own(Some(user.id) == me);
            screen.set_status("".into());
        });
    }

    /// Checks the new password and asks the owner to confirm it.
    fn ask_reset(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if !self.may_act(&app) {
            return;
        }
        let Some(form) = self.reset_form(&app) else {
            return;
        };
        let screen = app.global::<Users>();
        match form.to_request() {
            Ok(_) => {
                screen.set_reset_errors(UserErrors::default());
                screen.set_reset_confirming(true);
            }
            Err(errors) => screen.set_reset_errors(user_errors(&errors)),
        }
    }

    fn reset_form(&self, app: &AppWindow) -> Option<PasswordResetForm> {
        let screen = app.global::<Users>();
        if screen.get_reset_row() < 0 {
            return None;
        }
        let user_id = self.lock().users.reset_user?;
        Some(PasswordResetForm {
            user_id,
            password: screen.get_reset_password().into(),
            password_again: screen.get_reset_password_again().into(),
        })
    }

    /// Sets the confirmed new password. One's own ends the session: back to the login screen.
    fn confirm_reset(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if !self.may_act(&app) || !app.global::<Users>().get_reset_confirming() {
            return;
        }
        let Some(form) = self.reset_form(&app) else {
            return;
        };
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(me) = self.lock().session.as_ref().map(|session| session.user.id) else {
            return;
        };
        let secrets = self.secrets();
        let used_token = client.token();
        app.set_busy(true);
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match reset_password(&client, me, &form, secrets.as_ref(), &mode).await {
                    Ok(None) => Ok(Reset::Done),
                    Ok(Some(_)) => Ok(Reset::SignedOut),
                    Err(SaveError::Invalid(errors)) => Err(Change::Invalid(errors)),
                    Err(SaveError::Failed(error) | SaveError::Partial { error, .. }) => {
                        Err(Change::Failed(resolve_error(
                            &error,
                            used_token.as_deref(),
                            secrets.as_ref(),
                            &mode,
                        )))
                    }
                }
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                match result {
                    Ok(Reset::Done) => this.with_window(|app| {
                        clear_reset(app);
                        app.global::<Users>().set_status("password".into());
                    }),
                    Ok(Reset::SignedOut) => this.session_ended(LoginNotice::PasswordChanged),
                    Err(Change::Invalid(errors)) => this.with_window(|app| {
                        let screen = app.global::<Users>();
                        screen.set_reset_confirming(false);
                        screen.set_reset_errors(user_errors(&errors));
                    }),
                    Err(Change::Failed(error)) => {
                        this.with_window(|app| {
                            let screen = app.global::<Users>();
                            screen.set_reset_confirming(false);
                            screen.set_reset_password("".into());
                            screen.set_reset_password_again("".into());
                        });
                        this.fail(error);
                    }
                }
            },
        );
    }
}

/// A change to one user, as the list asks for it.
#[derive(Debug, Clone, Copy)]
enum UserChange {
    /// An index of [`ROLES`].
    Role(i32),
    Active(bool),
}

/// Both typed passwords of the new-user form leave the screen.
fn clear_new_passwords(app: &AppWindow) {
    let screen = app.global::<Users>();
    screen.set_new_password("".into());
    screen.set_new_password_again("".into());
}

fn clear_own_change(app: &AppWindow) {
    let screen = app.global::<Users>();
    screen.set_own_confirming(false);
    screen.set_own_change("".into());
}

fn clear_new_user(app: &AppWindow) {
    let screen = app.global::<Users>();
    screen.set_new_username("".into());
    screen.set_new_display_name("".into());
    screen.set_new_password("".into());
    screen.set_new_password_again("".into());
    screen.set_new_role_index(1);
    screen.set_errors(UserErrors::default());
}

/// Closes the new-password form; both passwords leave the screen.
fn clear_reset(app: &AppWindow) {
    let screen = app.global::<Users>();
    screen.set_reset_row(-1);
    screen.set_reset_name("".into());
    screen.set_reset_own(false);
    screen.set_reset_password("".into());
    screen.set_reset_password_again("".into());
    screen.set_reset_confirming(false);
    screen.set_reset_errors(UserErrors::default());
}
