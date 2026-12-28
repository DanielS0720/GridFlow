//! The controllers: the Rust side of the screens. They take what the user typed from the window,
//! run the work on the [`Bridge`] and put the result back on screen.

pub mod assets;
pub mod catalogs;
#[cfg(test)]
mod close_tests;
mod closing;
pub mod dashboard;
pub mod documents;
#[cfg(test)]
mod kept_tests;
pub mod maintenance;
pub mod my_account;
pub mod opening_cost;
pub mod operations;
pub mod production;
pub mod production_orders;
pub mod reports;
#[cfg(test)]
mod retry_tests;
pub mod settings;
pub mod settlements;
pub mod startup;
#[cfg(test)]
mod update_tests;
mod updates;
pub mod users;

use std::future::Future;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gridflow_api::auth::password::{MAX_PASSWORD_CHARS, MIN_PASSWORD_CHARS};
use gridflow_api::routes::business_profile::BusinessProfileDto;
use gridflow_client::{ApiClient, ClientError, Compatibility, LogoFile};
use gridflow_core::{AmountError, Currency, Sign, parse_amount};
use gridflow_store::{OperationKind, Role};
use slint::{
    Color, ComponentHandle, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::bridge::Bridge;
use crate::embedded::BanxicoConfig;
use crate::files::{FilePicker, RfdPicker, notices_beside, open_path};
use crate::paths::{AppPaths, InstanceLock};
use crate::prefs::{Mode, Prefs};
use crate::secrets::{BANXICO_TOKEN_KEY, SecretStore, open_secret_store};
use crate::{AppWindow, Forms, Messages, SetupErrors, StartupScreen, Theme};
use startup::{
    APP_VERSION, Backend, FormErrors, LoginNotice, Session, SetupForm, StartupState, message_of,
};

/// A screen of the signed-in app, in menu order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Screen {
    Dashboard,
    Sales,
    Purchases,
    Expenses,
    Settlements,
    MoneyAccounts,
    Products,
    Contacts,
    Categories,
    FixedAssets,
    Adjustments,
    Production,
    Opening,
    Operations,
    Reports,
    Settings,
    Users,
}

impl Screen {
    /// Every screen, in menu order.
    pub const ALL: [Screen; 17] = [
        Screen::Dashboard,
        Screen::Sales,
        Screen::Purchases,
        Screen::Expenses,
        Screen::Settlements,
        Screen::MoneyAccounts,
        Screen::Products,
        Screen::Contacts,
        Screen::Categories,
        Screen::FixedAssets,
        Screen::Adjustments,
        Screen::Production,
        Screen::Opening,
        Screen::Operations,
        Screen::Reports,
        Screen::Settings,
        Screen::Users,
    ];

    /// The stable name the UI knows the screen by (`Messages.screen-title`).
    pub fn key(self) -> &'static str {
        match self {
            Screen::Dashboard => "dashboard",
            Screen::Sales => "sales",
            Screen::Purchases => "purchases",
            Screen::Expenses => "expenses",
            Screen::Settlements => "settlements",
            Screen::MoneyAccounts => "money_accounts",
            Screen::Products => "products",
            Screen::Contacts => "contacts",
            Screen::Categories => "categories",
            Screen::FixedAssets => "fixed_assets",
            Screen::Adjustments => "adjustments",
            Screen::Production => "production",
            Screen::Opening => "opening",
            Screen::Operations => "operations",
            Screen::Reports => "reports",
            Screen::Settings => "settings",
            Screen::Users => "users",
        }
    }

    /// The screen named `key`, if any.
    pub fn from_key(key: &str) -> Option<Screen> {
        Screen::ALL.into_iter().find(|screen| screen.key() == key)
    }

    /// A screen whose purpose is to record operations: a viewer has no use for it.
    fn records(self) -> bool {
        matches!(
            self,
            Screen::Sales
                | Screen::Purchases
                | Screen::Expenses
                | Screen::Settlements
                | Screen::Adjustments
        )
    }

    /// A screen of the business's administration: owners only. The opening is one: the API lets
    /// only an owner record it.
    fn administers(self) -> bool {
        matches!(self, Screen::Opening | Screen::Settings | Screen::Users)
    }
}

/// The screens `role` may open, in menu order (§6): a viewer gets the dashboard, the operations,
/// the reports and the lists (read-only); a bookkeeper everything but the opening, settings and
/// users; an owner everything. The API stays the authority: hiding a screen is a convenience, not the check.
pub fn screens_for(role: Role) -> Vec<Screen> {
    Screen::ALL
        .into_iter()
        .filter(|screen| {
            if screen.administers() {
                can_administer(role)
            } else if screen.records() {
                can_write(role)
            } else {
                true
            }
        })
        .collect()
}

/// Whether `role` may record operations and edit the catalogs.
pub fn can_write(role: Role) -> bool {
    matches!(role, Role::Owner | Role::Bookkeeper)
}

/// Whether `role` may record the opening and change the settings, the users and the closed
/// periods.
pub fn can_administer(role: Role) -> bool {
    matches!(role, Role::Owner)
}

/// What the UI does with a failed call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiError {
    /// The session expired or was closed: back to the login screen.
    SessionEnded,
    /// A message to show: `code` for `Messages.error-text`, `fallback` for a code it does not know.
    Message { code: String, fallback: String },
}

/// How the UI shows `error`.
pub fn handle_error(error: &ClientError) -> UiError {
    match error {
        ClientError::Unauthenticated => UiError::SessionEnded,
        other => UiError::Message {
            code: other.code().to_owned(),
            fallback: message_of(other),
        },
    }
}

/// [`handle_error`], and when the session ended, its token is deleted from the secret store
/// (without holding up a Tokio worker), but only while the store still holds `used_token`, the
/// token the failed call was sent with: a newer sign-in's token is never deleted by a late
/// answer. Run it in the background work, never on the UI thread: the store may block.
pub fn resolve_error(
    error: &ClientError,
    used_token: Option<&str>,
    secrets: &dyn SecretStore,
    mode: &Mode,
) -> UiError {
    let ui = handle_error(error);
    if ui == UiError::SessionEnded
        && let Some(token) = used_token
    {
        startup::forget_session(secrets, mode, token);
    }
    ui
}

/// Parses an amount the user typed (D6) into minor units of `currency`, or gives the
/// `Messages.field-error` code to show under the field.
pub fn parse_money(text: &str, currency: Currency, sign: Sign) -> Result<i64, &'static str> {
    parse_amount(text, currency, sign).map_err(|error| match error {
        AmountError::Empty => "required",
        AmountError::InvalidFormat => "invalid_amount",
        AmountError::TooManyDecimals { .. } => "too_many_decimals",
        AmountError::Negative => "negative",
        AmountError::Zero => "zero",
        AmountError::TooLarge => "too_large",
    })
}

/// A brand colour of the business profile (`#RRGGBB`, any case, surrounding spaces ignored);
/// `None` for anything else, so the caller keeps its default.
pub fn parse_brand_color(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let [_, red, green, blue] = value.to_be_bytes();
    Some(Color::from_rgb_u8(red, green, blue))
}

/// The default brand colours (`theme.slint`), used when the profile has none that parse.
const DEFAULT_PRIMARY: Color = Color::from_argb_u8(0xFF, 0x1F, 0x29, 0x37);
const DEFAULT_SECONDARY: Color = Color::from_argb_u8(0xFF, 0x4B, 0x55, 0x63);
const DEFAULT_ACCENT: Color = Color::from_argb_u8(0xFF, 0x15, 0x65, 0xC0);

/// Dark text on a light background, white text on a dark one (perceived brightness, YIQ).
fn text_on(background: Color) -> Color {
    let brightness = u32::from(background.red()) * 299
        + u32::from(background.green()) * 587
        + u32::from(background.blue()) * 114;
    if brightness > 150_000 {
        Color::from_argb_u8(0xFF, 0x1F, 0x29, 0x37)
    } else {
        Color::from_argb_u8(0xFF, 0xFF, 0xFF, 0xFF)
    }
}

/// The largest side of the logo kept in memory, in pixels; the header shows it at 40 px.
const LOGO_PIXELS: u32 = 128;

/// A logo decoded off the UI thread, ready for the header.
enum LogoData {
    /// PNG and JPEG: straight RGBA.
    Straight(SharedPixelBuffer<Rgba8Pixel>),
    /// SVG, drawn here by resvg: premultiplied RGBA.
    Premultiplied(SharedPixelBuffer<Rgba8Pixel>),
}

impl LogoData {
    fn into_image(self) -> slint::Image {
        match self {
            LogoData::Straight(pixels) => slint::Image::from_rgba8(pixels),
            LogoData::Premultiplied(pixels) => slint::Image::from_rgba8_premultiplied(pixels),
        }
    }
}

/// Draws an SVG logo so that its longer side is [`LOGO_PIXELS`]. Only `data:` images inside the
/// SVG are read (the API already sanitised it); nothing is loaded from disk or the network.
fn render_svg_logo(bytes: &[u8]) -> Option<LogoData> {
    let options = usvg::Options {
        resources_dir: None,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            ..usvg::ImageHrefResolver::default()
        },
        ..usvg::Options::default()
    };
    let tree = match usvg::Tree::from_data(bytes, &options) {
        Ok(tree) => tree,
        Err(error) => {
            tracing::warn!(%error, "the SVG logo could not be read");
            return None;
        }
    };
    let size = tree.size();
    let scale = LOGO_PIXELS as f32 / size.width().max(size.height());
    let width = (size.width() * scale)
        .round()
        .clamp(1.0, LOGO_PIXELS as f32) as u32;
    let height = (size.height() * scale)
        .round()
        .clamp(1.0, LOGO_PIXELS as f32) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(LogoData::Premultiplied(
        SharedPixelBuffer::clone_from_slice(pixmap.data(), width, height),
    ))
}

/// Decodes the business logo, refusing images that would take too much memory.
fn decode_logo(file: LogoFile) -> Option<LogoData> {
    let media_type = file.media_type.split(';').next().unwrap_or_default().trim();
    let format = match media_type {
        "image/svg+xml" => return render_svg_logo(&file.bytes),
        "image/png" => image::ImageFormat::Png,
        "image/jpeg" => image::ImageFormat::Jpeg,
        other => {
            tracing::warn!(media_type = other, "the logo has an unknown type");
            return None;
        }
    };
    let mut reader = image::ImageReader::with_format(Cursor::new(file.bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let decoded = match reader.decode() {
        Ok(decoded) => decoded,
        Err(error) => {
            tracing::warn!(%error, "the logo could not be decoded");
            return None;
        }
    };
    let decoded = if decoded.width() > LOGO_PIXELS || decoded.height() > LOGO_PIXELS {
        decoded.thumbnail(LOGO_PIXELS, LOGO_PIXELS)
    } else {
        decoded
    };
    let rgba = decoded.to_rgba8();
    Some(LogoData::Straight(SharedPixelBuffer::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    )))
}

/// Who typed the forms in memory: a user of one server or local file. The name is not enough, as
/// another server can have a user with the same one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FormsOwner {
    mode: Mode,
    user_id: Uuid,
}

/// A form, as the texts name it: its screen and, when that screen has several, what it records.
type FormName = (Screen, Option<OperationKind>);

/// A form that nobody knows whether it was recorded.
struct DoubtfulForm {
    screen: Screen,
    /// What it records, when its screen has several forms.
    kind: Option<OperationKind>,
    /// It is the form that its screen shows.
    on_view: bool,
}

/// The file dialogs of one session. When it ends while a dialog is open or before it opens, the
/// answer is as if the user had cancelled: whoever signed in meanwhile neither sees nor saves a
/// file of somebody else, nor sends one in their name. A refresh is still the same session.
struct SessionPicker {
    picker: Arc<dyn FilePicker>,
    controller: Controller,
    /// The token of the session.
    token: Option<String>,
}

impl SessionPicker {
    fn is_current(&self) -> bool {
        let inner = self.controller.lock();
        let session = inner.session.as_ref();
        self.token.is_some() && session.and_then(|session| session.client.token()) == self.token
    }

    fn ask(&self, dialog: impl FnOnce(&dyn FilePicker) -> Option<PathBuf>) -> Option<PathBuf> {
        if !self.is_current() {
            return None;
        }
        dialog(self.picker.as_ref()).filter(|_| self.is_current())
    }
}

impl FilePicker for SessionPicker {
    fn save(&self, suggested_name: &str) -> Option<PathBuf> {
        self.ask(|picker| picker.save(suggested_name))
    }

    fn open_image(&self) -> Option<PathBuf> {
        self.ask(|picker| picker.open_image())
    }

    fn open_database(&self) -> Option<PathBuf> {
        self.ask(|picker| picker.open_database())
    }
}

/// What the startup flow keeps between screens.
struct Inner {
    prefs: Prefs,
    secrets: Option<Arc<dyn SecretStore>>,
    mode: Option<Mode>,
    backend: Option<Backend>,
    client: Option<ApiClient>,
    session: Option<Session>,
    /// Whose forms the data below and the window hold. They outlive a session that ends by itself,
    /// in memory only, and are emptied before anybody else sees the shell.
    forms_owner: Option<FormsOwner>,
    /// The "no secure store" notice is shown once per start (D3-B).
    store_notice_shown: bool,
    /// Counts connects; a connect whose number is no longer current is stale.
    generation: u64,
    /// Connects still running on the bridge, so that [`Controller::shutdown`] can wait for them.
    connecting: Vec<JoinHandle<()>>,
    /// Set by [`Controller::shutdown`]: a connect that finishes afterwards stops its own server.
    closing: bool,
    /// The user asked to close the window while the local server was restarting or the mode was
    /// changing: it closes when that ends.
    close_pending: bool,
    /// The user accepted to lose what is typed, in the question about closing or in the updates
    /// panel: nothing is asked again.
    close_accepted: bool,
    /// Counts sign-ins and sign-outs; a shell result (refresh, logo) whose number is no longer
    /// current belongs to a session that has ended.
    shell_generation: u64,
    /// What the catalog screens loaded.
    catalogs: catalogs::CatalogData,
    /// What the sale, purchase and expense screens loaded.
    documents: documents::DocumentData,
    /// What the collections, payments and money movements screen loaded.
    settlements: settlements::SettlementData,
    /// What the inventory adjustment screen loaded.
    adjustments: assets::AdjustmentData,
    /// What the production screen loaded.
    production: production::ProductionData,
    /// What its orders tab loaded.
    orders: production_orders::OrderData,
    /// What the fixed assets screen loaded.
    fixed_assets: assets::AssetData,
    /// What the opening wizard loaded.
    opening: assets::OpeningData,
    /// What the operations screen loaded.
    operations: operations::OperationsData,
    /// The correction of the opening's cost on its form.
    opening_cost: opening_cost::OpeningCostData,
    /// What the dashboard loaded and the Sankey laid out at its size.
    dashboard: dashboard::DashboardData,
    /// What the report screen loaded and the Sankey laid out at its size.
    reports: reports::ReportData,
    /// What the settings screen keeps.
    settings: settings::SettingsData,
    /// What the users screen keeps.
    users: users::UsersData,
    /// What the "My account" panel keeps.
    my_account: my_account::MyAccountData,
    /// What the "Backup and sessions" tab of Settings keeps.
    maintenance: maintenance::MaintenanceData,
    /// The new version found and how far its installation is.
    updates: updates::UpdatesData,
    /// The lock of the data folder, while the app has it ([`Controller::keep_lock`]).
    data_lock: Option<InstanceLock>,
    /// An update released the lock and the app went on: it has to be taken again before a local
    /// server starts.
    lock_released: bool,
    /// The dialogs that ask where to save a file and which one to open.
    picker: Arc<dyn FilePicker>,
    /// Opens the data folder, the third-party licences and the notes of a new version.
    path_opener: PathOpener,
    /// Where the embedded API asks Banxico for suggested rates; `None` is Banxico's own URL.
    /// Only tests point it elsewhere ([`Controller::install_with_banxico_url`]).
    banxico_url: Option<String>,
}

/// Opens a folder, a file or a page with the system's own program: [`open_path`], except in tests.
pub type PathOpener = Arc<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>;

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

/// Dropped with its controller still in it when the work of a [`Controller::with_backend`] did
/// not finish.
struct Unfinished {
    controller: Option<Controller>,
    generation: u64,
}

impl Unfinished {
    /// The work ended by itself: nothing to report.
    fn finished(mut self) {
        self.controller = None;
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        let Some(controller) = self.controller.take() else {
            return;
        };
        let generation = self.generation;
        if let Err(error) =
            slint::invoke_from_event_loop(move || controller.restart_aborted(generation))
        {
            tracing::debug!(%error, "the UI is gone: an aborted restart was not reported");
        }
    }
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
        Controller::install_with_banxico_url(app, bridge, paths, prefs, secrets, None)
    }

    /// [`Controller::install`], with the embedded API asking for suggested rates at
    /// `banxico_url` instead of Banxico's own URL (a local stub in tests).
    pub fn install_with_banxico_url(
        app: &AppWindow,
        bridge: Arc<Bridge>,
        paths: AppPaths,
        prefs: Prefs,
        secrets: Option<Arc<dyn SecretStore>>,
        banxico_url: Option<String>,
    ) -> Controller {
        let messages = app.global::<Messages>();
        messages.set_min_password_chars(i32::try_from(MIN_PASSWORD_CHARS).unwrap_or(i32::MAX));
        messages.set_max_password_chars(i32::try_from(MAX_PASSWORD_CHARS).unwrap_or(i32::MAX));
        messages.set_max_allocations(
            i32::try_from(gridflow_api::ops::settlement::MAX_ALLOCATIONS).unwrap_or(i32::MAX),
        );
        app.set_app_version(APP_VERSION.into());
        app.set_default_database(paths.default_database().display().to_string().into());
        app.set_data_folder(paths.data_dir.display().to_string().into());
        app.set_preferences_folder(paths.config_dir.display().to_string().into());
        let notices = std::env::current_exe()
            .ok()
            .and_then(|program| notices_beside(&program));
        if let Some(notices) = notices {
            app.set_notices_file(notices.display().to_string().into());
        }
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
                forms_owner: None,
                store_notice_shown: false,
                generation: 0,
                connecting: Vec::new(),
                closing: false,
                close_pending: false,
                close_accepted: false,
                shell_generation: 0,
                catalogs: catalogs::CatalogData::default(),
                documents: documents::DocumentData::default(),
                settlements: settlements::SettlementData::default(),
                adjustments: assets::AdjustmentData::default(),
                production: production::ProductionData::default(),
                orders: production_orders::OrderData::default(),
                fixed_assets: assets::AssetData::default(),
                opening: assets::OpeningData::default(),
                operations: operations::OperationsData::default(),
                opening_cost: opening_cost::OpeningCostData::default(),
                dashboard: dashboard::DashboardData::default(),
                reports: reports::ReportData::default(),
                settings: settings::SettingsData::default(),
                users: users::UsersData::default(),
                my_account: my_account::MyAccountData::default(),
                maintenance: maintenance::MaintenanceData::default(),
                updates: updates::UpdatesData::default(),
                data_lock: None,
                lock_released: false,
                picker: Arc::new(RfdPicker),
                path_opener: Arc::new(open_path),
                banxico_url,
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
        app.on_browse_database(move || this.browse_database());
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
        let this = self.clone();
        app.on_refresh(move || this.refresh());
        let this = self.clone();
        app.on_switch_language(move |code| this.switch_language(&code));
        let this = self.clone();
        app.on_navigate(move |key| this.navigate(&key));
        let this = self.clone();
        app.global::<Forms>().on_open_operations(move || {
            let key = Screen::Operations.key();
            // The list is under the form of the opening's cost.
            this.hide_opening_cost();
            this.with_window(|app| app.set_current_screen(key.into()));
            this.navigate(key);
        });
        self.wire_catalogs(app);
        self.wire_documents(app);
        self.wire_settlements(app);
        self.wire_adjustments(app);
        self.wire_production(app);
        self.wire_fixed_assets(app);
        self.wire_opening(app);
        self.wire_operations(app);
        self.wire_opening_cost(app);
        self.wire_dashboard(app);
        self.wire_reports(app);
        self.wire_settings(app);
        self.wire_users(app);
        self.wire_my_account(app);
        self.wire_maintenance(app);
        self.wire_updates(app);
        self.wire_closing(app);
        let this = self.clone();
        app.window()
            .on_close_requested(move || this.close_requested());
        let this = self.clone();
        app.on_open_log_folder(move || this.open_log_folder());
        let this = self.clone();
        app.on_open_notices(move || this.open_notices());
        let this = self.clone();
        app.on_recheck_forms(move || this.with_window(|app| this.recheck_forms(app)));
        let this = self.clone();
        app.on_quit(move || {
            if this.request_close() {
                this.with_window(|app| this.close_window(app));
            }
        });
    }

    /// Opens folders and files with `opener` instead of the system's own program, for tests.
    pub fn set_path_opener(&self, opener: PathOpener) {
        self.lock().path_opener = opener;
    }

    /// Shows the data folder, where the log is. False when it could not be opened.
    fn open_log_folder(&self) -> bool {
        let opener = self.lock().path_opener.clone();
        let opened = opener(&self.paths.data_dir);
        if let Err(error) = &opened {
            tracing::warn!(%error, "the data folder could not be shown");
        }
        opened.is_ok()
    }

    /// Shows the third-party licences. False when they could not be opened.
    fn open_notices(&self) -> bool {
        let Some(app) = self.window.upgrade() else {
            return false;
        };
        let opener = self.lock().path_opener.clone();
        let opened = opener(Path::new(app.get_notices_file().as_str()));
        if let Err(error) = &opened {
            tracing::warn!(%error, "the third-party licences could not be shown");
        }
        opened.is_ok()
    }

    /// The window's close button ([`Controller::request_close`]).
    fn close_requested(&self) -> slint::CloseRequestResponse {
        if self.request_close() {
            slint::CloseRequestResponse::HideWindow
        } else {
            slint::CloseRequestResponse::KeepWindowShown
        }
    }

    /// While the local server restarts (a new Banxico token, a move to PostgreSQL) or the mode
    /// changes (a switch to a server, "Change mode" in My account), closing would leave the app
    /// running without a window until the work ends, still holding the data folder. The window
    /// stays, says why, and closes once the work ends.
    fn wait_to_close(&self) {
        if self.installing_update() {
            // The window closes by itself if it goes well; if not, the user has to see why.
            return;
        }
        self.lock().close_pending = true;
        self.with_window(|app| {
            app.set_toast_detail("".into());
            app.set_toast_code("wait_to_close".into());
        });
    }

    /// Whether the embedded API is restarting or the mode is changing: navigation and the other
    /// actions wait. The window's `restarting` property is the only flag.
    fn restarting(&self) -> bool {
        self.window
            .upgrade()
            .is_some_and(|app| app.get_restarting())
    }

    /// The work of [`Controller::with_backend`] ended and its result is on screen: the window
    /// closes now if the user asked to close it meanwhile, by the same rule as then.
    fn restart_ended(&self, app: &AppWindow) {
        let close = std::mem::take(&mut self.lock().close_pending);
        if close && self.request_close() {
            self.close_window(app);
        }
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
        self.with_window(|app| self.leave_updates(app));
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

    /// Asks for a database file with the native dialog (off the UI thread) and opens it. The
    /// picked path is used as it is, not read back from the text field. The preferences keep
    /// paths as text, so a path that is not valid Unicode is refused (`database_path`).
    fn browse_database(&self) {
        let picker = self.lock().picker.clone();
        self.with_window(|app| app.set_busy(true));
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                tokio::task::spawn_blocking(move || picker.open_database())
                    .await
                    .ok()
                    .flatten()
            },
            move |path| {
                this.with_window(|app| app.set_busy(false));
                let Some(path) = path else {
                    return;
                };
                let Some(text) = path.to_str() else {
                    this.show_mode_error("database_path", &path.to_string_lossy());
                    return;
                };
                this.with_window(|app| app.set_other_database(text.into()));
                this.choose(Mode::Local { database: path });
            },
        );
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
        // Not in the `match`: it would hold the lock that `connect` takes, and freeze the app.
        let mode = self.lock().mode.clone();
        match mode {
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
        let (old, secrets, generation, banxico_url) = {
            let mut inner = self.lock();
            if inner.closing {
                return;
            }
            inner.session = None;
            inner.client = None;
            inner.mode = Some(mode.clone());
            inner.generation += 1;
            inner.shell_generation += 1;
            (
                inner.backend.take(),
                inner.secrets.clone(),
                inner.generation,
                inner.banxico_url.clone(),
            )
        };
        let secrets = secrets.unwrap_or_else(|| Arc::new(crate::secrets::MemoryStore::new()));
        self.with_window(|app| {
            self.leave_updates(app);
            app.set_busy(true);
            app.set_screen(StartupScreen::Starting);
        });
        let this = self.clone();
        let worker = self.clone();
        let work_mode = mode.clone();
        let handle = self.bridge.spawn_ui(
            async move {
                stop_backend(old).await;
                if let Err(error) = worker.take_lock_again() {
                    tracing::error!(
                        error = error.without_path(),
                        "the data folder cannot be used again"
                    );
                    return StartupState::Unreachable {
                        message_code: "folder_lost".to_owned(),
                    };
                }
                let banxico = match &work_mode {
                    Mode::Local { .. } => read_banxico_token(secrets.clone(), banxico_url).await,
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

    /// Runs `work` with the backend taken out: the one way to restart, move or stop the embedded
    /// API under a signed-in user. Does nothing while another one runs, without a connection or
    /// once the app is closing.
    ///
    /// Until it ends, `busy` and [`Controller::restarting`] keep the navigation and the other
    /// actions waiting, and closing the window waits too (the work counts as a connect for
    /// [`Controller::shutdown`]). `work` is called at once, on the UI thread; its future runs once
    /// the connects before it have ended, and gives back the backend that runs afterwards.
    ///
    /// That backend is kept while the connection is still the one it was taken from (`generation`
    /// did not move); otherwise it is stopped. `None` on the same connection means that the
    /// server is lost, even when the session ended meanwhile; work that leaves the connection on
    /// purpose moves `generation` itself. `done` follows, on the UI thread, and checks for itself
    /// whether its session is still current. Work that panics or is dropped has no result, so
    /// `done` does not run: [`Controller::restart_aborted`] does instead.
    fn with_backend<T, F, Fut>(&self, work: F, done: impl FnOnce(&Controller, T) + Send + 'static)
    where
        T: Send + 'static,
        F: FnOnce(Backend, ApiClient) -> Fut,
        Fut: Future<Output = (Option<Backend>, T)> + Send + 'static,
    {
        if self.restarting() {
            return;
        }
        let (backend, client, generation, connecting) = {
            let mut inner = self.lock();
            if inner.closing {
                return;
            }
            let Some(client) = inner.client.clone() else {
                return;
            };
            let Some(backend) = inner.backend.take() else {
                return;
            };
            let connecting = std::mem::take(&mut inner.connecting);
            (backend, client, inner.generation, connecting)
        };
        self.with_window(|app| {
            app.set_busy(true);
            app.set_restarting(true);
        });
        let unfinished = Unfinished {
            controller: Some(self.clone()),
            generation,
        };
        let work = work(backend, client.clone());
        let worker = self.clone();
        let this = self.clone();
        let handle = self.bridge.spawn_ui(
            async move {
                wait_for_connects(connecting).await;
                let (backend, value) = work.await;
                let running = backend.is_some();
                worker.store_backend(generation, backend, client).await;
                unfinished.finished();
                (running, value)
            },
            move |(running, value)| {
                let same = {
                    let inner = this.lock();
                    !inner.closing && inner.generation == generation
                };
                if same {
                    this.with_window(|app| app.set_busy(false));
                    if !running {
                        this.server_lost();
                    }
                }
                this.with_window(|app| app.set_restarting(false));
                done(&this, value);
                this.with_window(|app| this.restart_ended(app));
            },
        );
        self.lock().connecting.push(handle);
    }

    /// The work of a [`Controller::with_backend`] over connection `generation` panicked or was
    /// dropped, and its backend with it: the server is lost, unless another connection took its
    /// place. The window no longer waits for it.
    fn restart_aborted(&self, generation: u64) {
        tracing::error!("the work that held the local server ended abnormally");
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let lost = {
            let inner = self.lock();
            // Work that left the connection on purpose moved `generation`; the shell of the
            // session it closed is still on screen.
            let shell_left = app.get_screen() == StartupScreen::Ready && inner.session.is_none();
            !inner.closing && (inner.generation == generation || shell_left)
        };
        if lost {
            self.server_lost();
        }
        app.set_restarting(false);
        self.restart_ended(&app);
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
            StartupState::Setup { .. } | StartupState::Login { .. } | StartupState::Ready(_)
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
                    tracing::warn!(
                        error = error.without_path(),
                        "the chosen mode could not be saved"
                    );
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
                self.show_offer(&app);
            }
            StartupState::Setup { needs_code } => {
                app.set_setup_needs_code(needs_code);
                app.set_setup_code("".into());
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

    /// Shows the shell for `session`: after a sign-in, or again after a refresh (the current
    /// screen is kept when the role still allows it). The forms left by a session that ended are
    /// still there for the user who typed them; for anybody else they are emptied first.
    fn show_ready(&self, app: &AppWindow, session: Session) {
        let role = session.user.role;
        let (kept, same, returning) = {
            let inner = self.lock();
            let owner = inner.mode.clone().map(|mode| FormsOwner {
                mode,
                user_id: session.user.id,
            });
            let same = owner.is_some() && inner.forms_owner == owner;
            (
                inner.forms_owner.is_some(),
                same,
                same && inner.session.is_none(),
            )
        };
        if kept && !same {
            self.clear_shell(app);
        }
        app.set_business_name(session.profile.business_name.as_str().into());
        app.set_user_name(session.user.display_name.as_str().into());
        app.set_user_role(role.as_str().into());
        app.set_can_write(can_write(role));
        app.set_can_administer(can_administer(role));
        let screens = screens_for(role);
        let current = Screen::from_key(&app.get_current_screen());
        if !current.is_some_and(|screen| screens.contains(&screen)) {
            app.set_current_screen(Screen::Dashboard.key().into());
        }
        let keys: Vec<SharedString> = screens.iter().map(|screen| screen.key().into()).collect();
        app.set_screens(ModelRc::new(VecModel::from(keys)));
        apply_brand(app, Some(&session.profile));
        app.set_login_password("".into());
        app.set_setup_password("".into());
        app.set_setup_password_again("".into());
        app.set_setup_code("".into());
        let has_logo = session.profile.has_logo;
        let client = session.client.clone();
        let generation = {
            let mut inner = self.lock();
            inner.shell_generation += 1;
            inner.forms_owner = inner.mode.clone().map(|mode| FormsOwner {
                mode,
                user_id: session.user.id,
            });
            inner.session = Some(session);
            inner.shell_generation
        };
        if has_logo {
            self.load_logo(generation, client);
        } else {
            app.set_has_logo(false);
            app.set_business_logo(slint::Image::default());
        }
        if returning {
            // The language, the VAT rates or the role may be others now.
            self.render_forms(app);
            if !can_administer(role) {
                self.hide_opening_cost();
            }
        }
        app.set_screen(StartupScreen::Ready);
        let current = app.get_current_screen();
        if returning {
            self.release_corrections();
            self.remind_of_doubt(app);
        }
        self.open_catalog(&current);
        self.open_documents(&current);
        self.open_settlements(&current);
        self.open_adjustments(&current);
        self.open_production(&current);
        self.open_fixed_assets(&current);
        self.open_opening(&current);
        self.open_operations(&current);
        self.open_dashboard(&current);
        self.open_reports(&current);
        self.open_settings(&current);
        self.open_users(&current);
        if app.get_my_account_open() {
            self.load_my_account_panel();
        }
        self.show_offer(app);
    }

    /// The forms that nobody knows whether they were recorded, of the screens the user may open.
    fn doubtful_forms(&self, app: &AppWindow) -> Vec<DoubtfulForm> {
        let mut forms = self.every_doubtful_form(app);
        let inner = self.lock();
        let Some(session) = inner.session.as_ref() else {
            return Vec::new();
        };
        let role = session.user.role;
        let screens = screens_for(role);
        forms.retain(|form| {
            screens.contains(&form.screen)
                && (form.kind != Some(OperationKind::CostCorrection) || can_administer(role))
        });
        forms
    }

    /// The forms that nobody knows whether they were recorded, also the ones that wait for their
    /// user to sign in again.
    fn every_doubtful_form(&self, app: &AppWindow) -> Vec<DoubtfulForm> {
        let disposing = app.global::<crate::FixedAssets>().get_disposing();
        let correcting_cost = app.global::<crate::OpeningCost>().get_open();
        let inner = self.lock();
        let mut forms = inner.documents.doubtful_forms();
        forms.extend(inner.settlements.doubtful_forms());
        forms.extend(inner.fixed_assets.doubtful_forms(disposing));
        for (doubt, screen) in [
            (inner.adjustments.in_doubt(), Screen::Adjustments),
            (inner.orders.in_doubt(), Screen::Production),
            (inner.opening.in_doubt(), Screen::Opening),
        ] {
            if doubt {
                forms.push(DoubtfulForm {
                    screen,
                    kind: None,
                    on_view: true,
                });
            }
        }
        if inner.opening_cost.in_doubt() {
            forms.push(DoubtfulForm {
                screen: Screen::Operations,
                kind: Some(OperationKind::CostCorrection),
                on_view: correcting_cost,
            });
        }
        forms
    }

    /// The names of `forms`, each one once, in the current language.
    fn form_names(app: &AppWindow, forms: impl IntoIterator<Item = FormName>) -> String {
        let messages = app.global::<Messages>();
        let mut names: Vec<String> = Vec::new();
        for (screen, kind) in forms {
            let title = messages.invoke_screen_title(screen.key().into());
            let name = match kind {
                Some(kind) => {
                    format!("{title} ({})", messages.invoke_kind_text(kind.key().into()))
                }
                None => title.into(),
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.join(", ")
    }

    /// Something that is not on view may be recorded: a toast names every form in doubt, so that
    /// the user sends each one again. A single form that is alone on its screen gets the toast of
    /// a lost answer ([`documents::left_behind`]), and so does a cancellation.
    fn remind_of_doubt(&self, app: &AppWindow) {
        if let Some((code, detail)) = self.doubt_reminder(app) {
            self.fail(UiError::Message {
                code: code.to_owned(),
                fallback: detail,
            });
        }
    }

    /// The code and the detail of the toast of [`Controller::remind_of_doubt`], if it has
    /// something to say.
    fn doubt_reminder(&self, app: &AppWindow) -> Option<(&'static str, String)> {
        if !app.get_can_write() {
            return None;
        }
        let current = Screen::from_key(&app.get_current_screen());
        let mut hidden = self.doubtful_forms(app);
        hidden.retain(|form| !form.on_view || Some(form.screen) != current);
        let cancelling = self.lock().operations.in_doubt() && current != Some(Screen::Operations);
        Some(match hidden.as_slice() {
            [] if !cancelling => return None,
            [] => ("cancel_unconfirmed", String::new()),
            [form] if form.kind.is_none() && Some(form.screen) != current && !cancelling => {
                ("unconfirmed_kept", form.screen.key().to_owned())
            }
            _ => {
                if cancelling {
                    hidden.push(DoubtfulForm {
                        screen: Screen::Operations,
                        kind: Some(OperationKind::Cancellation),
                        on_view: false,
                    });
                }
                let names = hidden.iter().map(|form| (form.screen, form.kind));
                ("unconfirmed_forms", Self::form_names(app, names))
            }
        })
    }

    /// Works out again what is on view about the forms: the toast that sends the user to the ones
    /// in doubt, the updates panel and the question about closing. A form that is recorded or cleared must not be named: the
    /// user would record it a second time. The one place for this: the window calls it when a
    /// request ends and while such a message shows, and the screens when another form is on view.
    fn recheck_forms(&self, app: &AppWindow) {
        self.refresh_doubt_toast(app);
        self.recheck_update(app);
        self.recheck_closing(app);
    }

    /// The part of [`Controller::recheck_forms`] about the toast: it names the forms that are off
    /// view now, and goes when there are none.
    fn refresh_doubt_toast(&self, app: &AppWindow) {
        let (code, detail) = (app.get_toast_code(), app.get_toast_detail());
        let (code_now, detail_now) = match code.as_str() {
            "unconfirmed_forms" => self.doubt_reminder(app).unwrap_or_default(),
            "unconfirmed_kept" => {
                let forms = self.every_doubtful_form(app);
                if forms.iter().any(|form| detail == form.screen.key()) {
                    return;
                }
                Default::default()
            }
            "cancel_unconfirmed" if !self.lock().operations.in_doubt() => Default::default(),
            _ => return,
        };
        if code != code_now || detail != detail_now {
            app.set_toast_detail(detail_now.into());
            app.set_toast_code(code_now.into());
        }
    }

    /// Draws the forms that outlive a session again, translated into the current language.
    fn render_forms(&self, app: &AppWindow) {
        self.render_documents(app);
        self.render_settlements(app);
        self.render_adjustments(app);
        self.render_production(app);
        self.render_fixed_assets(app);
        self.render_opening(app);
        self.render_operations(app);
    }

    /// The session ended without the user asking for it: the shell closes, but what was typed on
    /// the forms stays in memory, with the keys of the operations that may be recorded, for the
    /// same user ([`Controller::show_ready`]). Nothing goes to disk. The screens that take
    /// passwords or tokens are emptied, and so is everything when nobody knows whose forms they
    /// are.
    fn suspend_shell(&self, app: &AppWindow) {
        if self.lock().forms_owner.is_none() {
            self.clear_shell(app);
            return;
        }
        self.close_shell(app);
        self.suspend_documents(app);
        self.suspend_settlements(app);
        self.suspend_adjustments(app);
        self.suspend_orders(app);
        self.suspend_fixed_assets(app);
        self.suspend_opening(app);
        self.suspend_operations();
        self.suspend_opening_cost(app);
    }

    /// Puts the shell back as it is before anyone signs in, forms included.
    fn clear_shell(&self, app: &AppWindow) {
        self.lock().forms_owner = None;
        self.close_shell(app);
        app.set_current_screen(Screen::Dashboard.key().into());
        self.reset_documents(app);
        self.reset_settlements(app);
        self.reset_adjustments(app);
        self.reset_production(app);
        self.reset_fixed_assets(app);
        self.reset_opening(app);
        self.reset_operations(app);
        self.reset_opening_cost(app);
        app.global::<crate::OpeningCost>().set_recorded("".into());
    }

    /// Empties everything in the shell but the forms that record operations.
    fn close_shell(&self, app: &AppWindow) {
        self.leave_updates(app);
        app.set_correcting(false);
        app.set_business_name("".into());
        app.set_user_name("".into());
        app.set_user_role("".into());
        app.set_can_write(false);
        app.set_can_administer(false);
        app.set_screens(ModelRc::default());
        app.set_has_logo(false);
        app.set_business_logo(slint::Image::default());
        app.set_my_account_open(false);
        app.set_about_open(false);
        app.global::<crate::Help>().set_open_topic("".into());
        app.set_toast_code("".into());
        app.set_toast_detail("".into());
        app.set_warnings(ModelRc::default());
        self.reset_catalogs(app);
        self.reset_dashboard(app);
        self.reset_reports(app);
        self.reset_settings(app);
        self.reset_users(app);
        self.reset_my_account(app);
        self.reset_maintenance(app);
        apply_brand(app, None);
    }

    /// The client of the signed-in session, if any. Its clones share the token.
    pub fn client(&self) -> Option<ApiClient> {
        self.lock()
            .session
            .as_ref()
            .map(|session| session.client.clone())
    }

    /// The session client, the mode and the shell generation, while someone is signed in.
    fn signed_in(&self) -> Option<(ApiClient, Mode, u64)> {
        let inner = self.lock();
        let client = inner.session.as_ref()?.client.clone();
        Some((client, inner.mode.clone()?, inner.shell_generation))
    }

    fn is_current(&self, generation: u64) -> bool {
        let inner = self.lock();
        inner.session.is_some() && inner.shell_generation == generation
    }

    /// The file dialogs for the session of `client` ([`SessionPicker`]): every download, backup
    /// and upload asks through them.
    fn session_picker(&self, client: &ApiClient) -> Arc<dyn FilePicker> {
        Arc::new(SessionPicker {
            picker: self.lock().picker.clone(),
            controller: self.clone(),
            token: client.token(),
        })
    }

    fn load_logo(&self, generation: u64, client: ApiClient) {
        let Some(mode) = self.lock().mode.clone() else {
            return;
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match client.logo().await {
                    Ok(Some(file)) => Ok(tokio::task::spawn_blocking(move || decode_logo(file))
                        .await
                        .ok()
                        .flatten()),
                    Ok(None) => Ok(None),
                    Err(error) => Err(resolve_error(
                        &error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    )),
                }
            },
            move |result| {
                if !this.is_current(generation) {
                    return;
                }
                match result {
                    Ok(logo) => {
                        let image = logo.map(LogoData::into_image);
                        this.with_window(|app| {
                            app.set_has_logo(image.is_some());
                            app.set_business_logo(image.unwrap_or_default());
                        });
                    }
                    Err(UiError::SessionEnded) => this.end_session(),
                    Err(UiError::Message { code, .. }) => {
                        tracing::warn!(code, "the logo could not be loaded");
                    }
                }
            },
        );
    }

    /// Reloads the user, settings and business profile: picks up a new role, name or brand, and
    /// finds out whether the session is still open.
    fn refresh(&self) {
        let Some((client, mode, generation)) = self.signed_in() else {
            return;
        };
        let secrets = self.secrets();
        let used_token = client.token();
        self.with_window(|app| app.set_busy(true));
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                startup::load_session(&client).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                // A stale answer leaves `busy` alone: whatever replaced the session owns it now.
                if !this.is_current(generation) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                match result {
                    Ok(session) => this.with_window(|app| this.show_ready(app, session)),
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Shows a failed call: back to the login screen when the session ended, a message otherwise.
    fn fail(&self, error: UiError) {
        match error {
            UiError::SessionEnded => self.end_session(),
            UiError::Message { code, fallback } => self.with_window(|app| {
                app.set_toast_detail(fallback.into());
                app.set_toast_code(code.into());
            }),
        }
    }

    /// The session ended on the server: forget it here and ask for a new sign-in. The mode is
    /// kept, and so are the forms ([`Controller::suspend_shell`]); the stored token was already
    /// deleted by [`resolve_error`].
    fn end_session(&self) {
        self.session_ended(LoginNotice::SessionEnded);
    }

    /// [`Controller::end_session`], with the `notice` that says why.
    fn session_ended(&self, notice: LoginNotice) {
        let session = {
            let mut inner = self.lock();
            inner.shell_generation += 1;
            inner.session.take()
        };
        if let Some(session) = session {
            session.client.set_token(None);
        }
        self.with_window(|app| {
            app.set_busy(false);
            self.suspend_shell(app);
            self.show_login(app, Some(notice));
        });
    }

    /// The user closed the session in use: the shell closes, the forms are emptied and `state` is
    /// shown. The stored token was already dealt with.
    fn signed_out(&self, state: StartupState) {
        let session = {
            let mut inner = self.lock();
            inner.shell_generation += 1;
            inner.session.take()
        };
        if let Some(session) = session {
            session.client.set_token(None);
        }
        self.with_window(|app| {
            app.set_busy(false);
            self.clear_shell(app);
        });
        self.show(state);
    }

    /// Shows the UI in `code` (`es` or `en`) at once and remembers the choice.
    fn switch_language(&self, code: &str) {
        // While busy (a change of mode saving the preferences), nothing else saves them.
        if self.window.upgrade().is_none_or(|app| app.get_busy()) {
            return;
        }
        let code = if code == "en" { "en" } else { "es" };
        crate::set_language(code);
        self.with_window(|app| {
            app.set_language(code.into());
            self.render_catalog(app);
            // Without a session there are no VAT rates to draw the kept forms with: they are
            // drawn again when their user is back.
            if self.client().is_some() {
                self.render_forms(app);
            }
            self.render_dashboard(app);
            // The notes of the new version are in both languages.
            self.show_offer(app);
            self.recheck_forms(app);
        });
        let mut inner = self.lock();
        if inner.prefs.language.as_deref() == Some(code) {
            return;
        }
        inner.prefs.language = Some(code.to_owned());
        if let Err(error) = inner.prefs.save(&self.paths) {
            tracing::warn!(
                error = error.without_path(),
                "the language could not be saved"
            );
        }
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
            tracing::warn!(
                error = error.without_path(),
                "the user name could not be saved"
            );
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
            setup_code: app
                .get_setup_needs_code()
                .then(|| app.get_setup_code().into()),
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
                    Err(errors) => {
                        if errors.get("setup_code").is_some() {
                            // The server may have started to ask for it after the screen opened.
                            app.set_setup_needs_code(true);
                        }
                        app.set_setup_errors(setup_errors(&errors));
                    }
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
                    Err(error) => match handle_error(&error) {
                        UiError::SessionEnded => {
                            this.show_login(&app, Some(LoginNotice::SessionEnded));
                        }
                        UiError::Message { code, fallback } => {
                            app.set_login_error_code(code.into());
                            app.set_login_error_detail(fallback.into());
                        }
                    },
                }
            },
        );
    }

    fn logout(&self) {
        let (session, mode) = {
            let mut inner = self.lock();
            inner.shell_generation += 1;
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
                this.clear_shell(&app);
                this.show_login(&app, None);
            },
        );
    }

    /// Waits for any connect still running, then stops the embedded API, if any (at most 5 s
    /// for the stop), then releases the data folder ([`Controller::keep_lock`]): no server of this
    /// app has the database open any more. Call once the window has closed, from the thread that
    /// ran it. A download of an update is cancelled, and nobody waits for it. Logging out does not
    /// stop the server; closing the app does.
    pub fn shutdown(&self) {
        let connecting = {
            let mut inner = self.lock();
            inner.closing = true;
            inner.updates.cancel_download();
            std::mem::take(&mut inner.connecting)
        };
        self.bridge.block_on(wait_for_connects(connecting));
        let backend = {
            let mut inner = self.lock();
            inner.session = None;
            inner.client = None;
            inner.backend.take()
        };
        self.bridge.block_on(stop_backend(backend));
        self.lock().data_lock = None;
    }
}

impl Controller {
    /// The last step of the app: [`Controller::shutdown`], and then the end of the background work
    /// ([`Bridge::end`]). An update does not wait for that work ([`Bridge::abandon`]): the caller
    /// ends the process.
    pub fn finish(&self) {
        self.shutdown();
        if self.update_started() {
            self.bridge.abandon();
        } else {
            self.bridge.end();
        }
        // The last line of a clean end: packaging/test-macos.sh and test-update.sh look for it.
        tracing::info!("GridFlow closed");
    }
}

/// Waits until every connect in `connecting` has ended.
async fn wait_for_connects(connecting: Vec<JoinHandle<()>>) {
    for running in connecting {
        if let Err(error) = running.await {
            tracing::warn!(%error, "a connect ended abnormally");
        }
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
async fn read_banxico_token(
    secrets: Arc<dyn SecretStore>,
    url: Option<String>,
) -> Option<BanxicoConfig> {
    let token = tokio::task::spawn_blocking(move || secrets.get(BANXICO_TOKEN_KEY)).await;
    match token {
        Ok(Ok(token)) => token
            .filter(|token| !token.trim().is_empty())
            .map(|token| match url {
                Some(url) => BanxicoConfig { token, url },
                None => BanxicoConfig::new(token),
            }),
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

/// Paints the header and accents with the business's brand colours (§8.4); a colour that is
/// missing or does not parse keeps the default. `None` puts the defaults back.
fn apply_brand(app: &AppWindow, profile: Option<&BusinessProfileDto>) {
    let pick = |text: Option<&String>, default: Color| {
        text.and_then(|text| parse_brand_color(text))
            .unwrap_or(default)
    };
    let primary = pick(profile.map(|p| &p.brand_primary), DEFAULT_PRIMARY);
    let theme = app.global::<Theme>();
    theme.set_brand_primary(primary);
    theme.set_brand_on_primary(text_on(primary));
    theme.set_brand_secondary(pick(profile.map(|p| &p.brand_secondary), DEFAULT_SECONDARY));
    theme.set_brand_accent(pick(profile.map(|p| &p.brand_accent), DEFAULT_ACCENT));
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
        setup_code: get("setup_code"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Condvar;

    use crate::embedded::EmbeddedApi;
    use crate::secrets::{MemoryStore, SecretError};
    use crate::ui_common::{WAIT, on_ui_thread, run_until, wait_for};
    use crate::{Maintenance, Settings};

    /// A secret store whose calls wait while the gate is closed, which holds a restart.
    pub(super) struct GateStore {
        store: MemoryStore,
        open: Mutex<bool>,
        opened: Condvar,
    }

    impl GateStore {
        pub(super) fn new() -> Arc<GateStore> {
            Arc::new(GateStore {
                store: MemoryStore::new(),
                open: Mutex::new(true),
                opened: Condvar::new(),
            })
        }

        fn set_open(&self, open: bool) {
            *self.open.lock().unwrap() = open;
            self.opened.notify_all();
        }

        fn pass(&self) -> &MemoryStore {
            let open = self.open.lock().unwrap();
            drop(self.opened.wait_while(open, |open| !*open).unwrap());
            &self.store
        }
    }

    impl SecretStore for GateStore {
        fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
            self.pass().get(key)
        }

        fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
            self.pass().set(key, value)
        }

        fn delete(&self, key: &str) -> Result<(), SecretError> {
            self.pass().delete(key)
        }

        fn persistent(&self) -> bool {
            true
        }
    }

    /// The app on a new local database, on the first-run setup screen.
    pub(super) fn open_app(secrets: Arc<GateStore>) -> (tempfile::TempDir, AppWindow, Controller) {
        let dir = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::at(dir.path());
        let app = AppWindow::new().unwrap();
        let prefs = Prefs {
            mode: Some(Mode::Local {
                database: paths.default_database(),
            }),
            ..Prefs::default()
        };
        let bridge = Arc::new(Bridge::new().unwrap());
        let controller = Controller::install(&app, bridge, paths, prefs, Some(secrets));
        wait_for(&app, StartupScreen::Setup);
        (dir, app, controller)
    }

    /// [`open_app`], with the business set up and its owner signed in.
    pub(super) fn signed_in_app(
        secrets: Arc<GateStore>,
    ) -> (tempfile::TempDir, AppWindow, Controller) {
        let (dir, app, controller) = open_app(secrets);
        app.set_setup_business_name("Ferretería López".into());
        app.set_setup_base_currency("MXN".into());
        app.set_setup_username("daniel".into());
        app.set_setup_display_name("Daniel Suárez".into());
        app.set_setup_password("correct horse battery".into());
        app.set_setup_password_again("correct horse battery".into());
        controller.submit_setup();
        wait_for(&app, StartupScreen::Ready);
        (dir, app, controller)
    }

    fn wait_restarted(controller: &Controller) {
        let controller = controller.clone();
        run_until(move || !controller.restarting(), WAIT);
    }

    #[test]
    fn every_restart_sets_and_clears_one_flag() {
        on_ui_thread(|| {
            let secrets = GateStore::new();
            let (_dir, app, controller) = signed_in_app(secrets.clone());
            let held = |action: &dyn Fn()| {
                assert!(!controller.restarting());
                secrets.set_open(false);
                action();
                assert!(controller.restarting() && app.get_busy());
                assert!(!controller.request_close());
                assert!(controller.lock().close_pending);
                controller.lock().close_pending = false;
                secrets.set_open(true);
                wait_restarted(&controller);
                assert!(!app.get_busy());
            };

            held(&|| {
                app.global::<Settings>().set_token("a-token".into());
                app.global::<Settings>().invoke_save_token();
            });
            assert_eq!(app.global::<Settings>().get_status(), "token");

            let tab = app.global::<Maintenance>();
            held(&|| {
                tab.set_pg_url("not-a-postgres-url".into());
                tab.set_understood(true);
                tab.invoke_start_move();
            });
            assert_eq!(tab.get_move_error(), "not_postgres");

            // A server that accepts the connection and never answers, until it is dropped.
            let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            tab.set_server_url(format!("http://{}", silent.local_addr().unwrap()).into());
            tab.invoke_switch_to_remote();
            assert!(controller.restarting() && app.get_busy());
            drop(silent);
            wait_restarted(&controller);
            assert!(!app.get_busy());
            assert_ne!(tab.get_switch_error(), "");
            assert_eq!(app.get_screen(), StartupScreen::Ready);
            assert!(controller.signed_in().is_some());
            assert!(matches!(controller.lock().backend, Some(Backend::Local(_))));

            held(&|| app.global::<crate::MyAccount>().invoke_change_mode());
            assert_eq!(app.get_screen(), StartupScreen::Mode);
            assert_eq!(app.get_unreachable_code(), "");
            assert!(controller.lock().backend.is_none());

            controller.shutdown();
        });
    }

    /// An answer that comes once the window has closed stays in the queue of the event loop, with
    /// its controller, and goes away with the main thread. Windows has ended every other thread
    /// by then.
    #[test]
    fn a_late_answer_does_not_break_the_end_of_the_program() {
        ends_with_a_late_answer(|_| {});
    }

    /// The same when the updater waits for the program, which then ends at once.
    #[test]
    fn a_late_answer_does_not_break_the_end_for_an_update() {
        ends_with_a_late_answer(Controller::close_for_update);
    }

    /// Runs the test that calls it again, in a program of its own that must end well and in time. It
    /// says that it got to the end: a name that finds no test ends well too.
    fn ends_with_a_late_answer(before_the_end: fn(&Controller)) {
        const CHILD: &str = "GRIDFLOW_TEST_LATE_ANSWER";
        const AT_THE_END: &str = "the window has closed";
        thread_local! {
            static QUEUE: std::cell::OnceCell<Controller> = const { std::cell::OnceCell::new() };
        }
        if std::env::var_os(CHILD).is_some() {
            on_ui_thread(move || {
                let (dir, app, controller) = open_app(GateStore::new());
                assert!(QUEUE.with(|queue| queue.set(controller.clone()).is_ok()));
                before_the_end(&controller);
                controller.finish();
                drop((controller, app, dir));
                println!("{AT_THE_END}");
                std::process::exit(0);
            });
        }
        let name = std::thread::current().name().unwrap().to_owned();
        let written = tempfile::NamedTempFile::new().unwrap();
        let output = written.reopen().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .env(CHILD, "1")
            .stdout(output.try_clone().unwrap())
            .stderr(output)
            .spawn()
            .unwrap();
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let status = loop {
            match child.try_wait().unwrap() {
                Some(status) => break Some(status),
                None if std::time::Instant::now() > limit => {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    break None;
                }
                None => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        };
        let written = std::fs::read(written.path()).unwrap();
        let written = String::from_utf8_lossy(&written);
        assert!(
            status.is_some_and(|status| status.success()) && written.contains(AT_THE_END),
            "{status:?} (none is no end in 60 s): {written}"
        );
    }

    #[test]
    fn restart_of_a_replaced_connection_stops_its_server() {
        on_ui_thread(|| {
            let (_dir, app, controller) = open_app(GateStore::new());
            let (release, released) = tokio::sync::oneshot::channel::<()>();
            let (sender, address) = std::sync::mpsc::channel();
            controller.with_backend(
                |backend, _| async move {
                    if let Backend::Local(api) = &backend {
                        sender.send(api.addr()).unwrap();
                    }
                    let _ = released.await;
                    (Some(backend), ())
                },
                |_, ()| {},
            );
            assert!(controller.restarting());
            controller.lock().generation += 1;
            release.send(()).unwrap();
            wait_restarted(&controller);
            assert!(controller.lock().backend.is_none());
            assert_eq!(app.get_screen(), StartupScreen::Setup);
            assert!(std::net::TcpStream::connect(address.recv().unwrap()).is_err());
            controller.shutdown();
        });
    }

    #[test]
    fn a_restart_that_panics_lets_the_window_close() {
        on_ui_thread(|| {
            let (_dir, app, controller) = signed_in_app(GateStore::new());
            app.show().unwrap();
            let (release, released) = tokio::sync::oneshot::channel::<()>();
            controller.with_backend(
                |backend, _| async move {
                    released.await.expect("the test makes this work panic");
                    (Some(backend), ())
                },
                |_, ()| panic!("work that panicked has no result"),
            );
            assert!(!controller.request_close());
            drop(release);
            wait_restarted(&controller);
            assert!(!app.window().is_visible());
            assert!(!app.get_busy() && controller.may_close() == closing::MayClose::Close);
            assert_eq!(app.get_screen(), StartupScreen::Unreachable);
            assert!(controller.client().is_none());
            controller.shutdown();
        });
    }

    /// Runs a change of mode that panics once it has left the connection.
    fn abort_mode_change(controller: &Controller) {
        let leaving = controller.clone();
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        controller.with_backend(
            |backend, _| {
                let mut inner = leaving.lock();
                inner.generation += 1;
                inner.client = None;
                inner.session = None;
                async move {
                    released.await.expect("the test makes this work panic");
                    (Some(backend), ())
                }
            },
            |_, ()| panic!("work that panicked has no result"),
        );
        drop(release);
        wait_restarted(controller);
    }

    #[test]
    fn a_change_of_mode_that_panics_does_not_wait_forever() {
        on_ui_thread(|| {
            let (_dir, app, controller) = signed_in_app(GateStore::new());
            abort_mode_change(&controller);
            assert!(!app.get_busy());
            assert_eq!(app.get_screen(), StartupScreen::Unreachable);
            controller.shutdown();
        });
    }

    #[test]
    fn a_remote_user_sees_why_the_mode_picker_is_back() {
        on_ui_thread(|| {
            let (_dir, app, controller) = signed_in_app(GateStore::new());
            let url = "https://gridflow.example.com/";
            controller.lock().mode = Some(Mode::Remote { url: url.into() });
            abort_mode_change(&controller);
            assert!(!app.get_busy() && controller.may_close() == closing::MayClose::Close);
            assert_eq!(app.get_screen(), StartupScreen::Mode);
            assert_eq!(app.get_server_url(), url);
            assert_eq!(app.get_mode_error_code(), "change_interrupted");
            controller.shutdown();
        });
    }

    #[test]
    fn a_switch_to_a_server_ends_on_its_login_with_the_local_one_stopped() {
        on_ui_thread(|| {
            let (_dir, app, controller) = signed_in_app(GateStore::new());
            let other = tempfile::TempDir::new().unwrap();
            let server = controller.bridge.block_on(async {
                let database = other.path().join("server.db");
                let server = EmbeddedApi::start(&database, None).await.unwrap();
                let form = SetupForm {
                    business_name: "Sucursal Norte".into(),
                    base_currency: "MXN".into(),
                    locale: "es".into(),
                    username: "daniel".into(),
                    display_name: "Daniel Suárez".into(),
                    password: "correct horse battery".into(),
                    password_again: "correct horse battery".into(),
                    setup_code: None,
                };
                let client = ApiClient::new(server.base_url()).unwrap();
                startup::setup(&client, &form).await.unwrap();
                server
            });
            let local = match &controller.lock().backend {
                Some(Backend::Local(api)) => api.addr(),
                other => panic!("expected the embedded API, got {other:?}"),
            };
            let tab = app.global::<Maintenance>();
            tab.set_server_url(server.base_url().to_string().into());
            tab.invoke_switch_to_remote();
            assert!(controller.restarting() && app.get_busy());
            wait_restarted(&controller);

            assert_eq!(tab.get_switch_error(), "");
            assert_eq!(app.get_screen(), StartupScreen::Login);
            assert!(!app.get_busy() && controller.may_close() == closing::MayClose::Close);
            let remote = Mode::Remote {
                url: server.base_url().to_string(),
            };
            {
                let inner = controller.lock();
                assert!(matches!(inner.backend, Some(Backend::Remote)));
                assert!(inner.session.is_none());
                assert_eq!(inner.mode, Some(remote.clone()));
            }
            assert_eq!(Prefs::load(&controller.paths).mode, Some(remote));
            assert!(std::net::TcpStream::connect(local).is_err());

            controller.shutdown();
            controller.bridge.block_on(server.stop()).unwrap();
        });
    }

    #[test]
    fn failed_restart_after_session_end_reports_server_lost() {
        on_ui_thread(|| {
            let secrets = GateStore::new();
            let (dir, app, controller) = signed_in_app(secrets.clone());
            // A folder is no database: neither start works.
            controller.lock().mode = Some(Mode::Local {
                database: dir.path().to_path_buf(),
            });
            let before = controller.lock().generation;
            secrets.set_open(false);
            app.global::<Settings>().set_token("a-token".into());
            app.global::<Settings>().invoke_save_token();
            assert!(controller.restarting());
            controller.end_session();
            assert_eq!(app.get_screen(), StartupScreen::Login);
            assert_eq!(controller.lock().generation, before);
            secrets.set_open(true);
            wait_restarted(&controller);
            assert_eq!(app.get_screen(), StartupScreen::Unreachable);
            assert_eq!(app.get_unreachable_code(), "local_server");
            assert!(controller.client().is_none());
            controller.shutdown();
        });
    }

    fn pixels(logo: LogoData) -> SharedPixelBuffer<Rgba8Pixel> {
        match logo {
            LogoData::Straight(pixels) | LogoData::Premultiplied(pixels) => pixels,
        }
    }

    #[test]
    fn svg_logo_is_drawn_off_the_ui_thread_at_logo_size() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#C62828"/></svg>"##;
        let file = LogoFile {
            media_type: "image/svg+xml".into(),
            bytes: svg.to_vec(),
        };
        let logo = std::thread::spawn(move || decode_logo(file).map(pixels))
            .join()
            .unwrap()
            .unwrap();
        assert_eq!((logo.width(), logo.height()), (128, 64));
        let centre = logo.as_slice()[32 * 128 + 64];
        assert_eq!(
            (centre.r, centre.g, centre.b, centre.a),
            (0xC6, 0x28, 0x28, 0xFF)
        );
    }

    #[test]
    fn unreadable_or_unknown_logos_are_skipped() {
        for (media_type, bytes) in [
            ("image/svg+xml", b"not svg".to_vec()),
            ("image/png", b"not png".to_vec()),
            ("image/gif", b"GIF89a".to_vec()),
        ] {
            let file = LogoFile {
                media_type: media_type.into(),
                bytes,
            };
            assert!(decode_logo(file).is_none(), "{media_type}");
        }
    }
}
