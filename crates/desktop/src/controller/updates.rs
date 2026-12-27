//! Updates in the app (spec §12.1): the notice in the header, the panel, and the switches of "My
//! account". The work itself is in [`crate::update`].
//!
//! Installing closes GridFlow, so it never starts by itself and never while something is being
//! recorded. The forms live in memory only: with something typed it asks first, and it looks again
//! right before installing, because the user can go on working while the package downloads. A form
//! that nobody knows whether it was recorded holds the key that keeps it from being recorded
//! twice, so while its user can still send it again, or clear it, the update waits for that. Behind
//! the "update the app" screen nobody can, so there it asks like for any other form.
//!
//! The look for updates and the download run on threads of their own, not on the [`Bridge`]: its
//! end waits for the blocking work, and the app must close at once whatever the network does.
//!
//! [`Bridge`]: crate::bridge::Bridge

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;

use gridflow_client::ApiClient;
use gridflow_store::OperationKind;
use slint::ComponentHandle;

use super::startup::Backend;
use super::{Controller, FormName, Screen};
use crate::embedded::{BanxicoConfig, EmbeddedApi};
use crate::paths::{InstanceLock, PathsError};
use crate::prefs::Mode;
use crate::update::{Downloaded, InstallKind, Release, UpdateError, UpdateOffer, UpdateService};
use crate::{AppWindow, Catalogs, Help, StartupScreen, Updates};

/// What is running.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Idle,
    Downloading,
    /// The user cancelled a download that has not ended yet.
    Cancelling,
    Installing,
}

impl Step {
    /// The `Updates.step` of the screen.
    fn key(self) -> &'static str {
        match self {
            Step::Idle => "",
            Step::Downloading => "downloading",
            Step::Cancelling => "cancelling",
            Step::Installing => "installing",
        }
    }
}

/// The new version found and how far its installation is.
#[derive(Default)]
pub(super) struct UpdatesData {
    /// `None` when this copy has no updates: nothing on screen talks about them.
    service: Option<Arc<dyn UpdateService>>,
    release: Option<Release>,
    /// The package of `release`, once downloaded and checked.
    downloaded: Option<Arc<Downloaded>>,
    step: Step,
    /// Stops the download that is running.
    cancel: Arc<AtomicBool>,
    /// The version whose notice the user hid: it stays hidden until the next start.
    hidden: Option<String>,
    /// The updater waits for this process to end.
    started: bool,
    /// The looks for updates whose answer was dealt with.
    #[cfg(test)]
    pub(super) answers: usize,
}

impl UpdatesData {
    /// Tells the download that is running, if there is one, to stop. It ends by itself later.
    pub(super) fn cancel_download(&mut self) {
        if self.step == Step::Downloading {
            self.cancel.store(true, Ordering::Relaxed);
            self.step = Step::Cancelling;
        }
    }
}

/// Why an installation did not start.
enum InstallError {
    /// The local server did not stop in time.
    Stop,
    Update(UpdateError),
}

impl InstallError {
    fn code(&self) -> &'static str {
        match self {
            InstallError::Stop => "stop",
            InstallError::Update(error) => error_code(error),
        }
    }
}

/// The `Updates.error-text` code of `error`.
fn error_code(error: &UpdateError) -> &'static str {
    match error {
        UpdateError::Network(_) => "network",
        UpdateError::Package => "package",
        UpdateError::Folder | UpdateError::NotInstalled => "by_hand",
        UpdateError::File(_) => "file",
        UpdateError::Off
        | UpdateError::Address
        | UpdateError::NotHttps
        | UpdateError::Signature
        | UpdateError::Feed(_) => "list",
        UpdateError::Updater(_) | UpdateError::Cancelled => "install",
    }
}

/// Bytes as whole megabytes, rounded up: 0 when the size is not known.
fn megabytes(bytes: u64) -> i32 {
    i32::try_from(bytes.div_ceil(1_000_000)).unwrap_or(i32::MAX)
}

/// Runs `work`, which may wait for the network, on its own thread, and `done` with its result on
/// the UI thread: `None` when it panicked. The end of the app does not wait for it.
fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(Option<T>) + Send + 'static,
) {
    let run = move || {
        let value = catch_unwind(AssertUnwindSafe(work)).ok();
        if let Err(error) = slint::invoke_from_event_loop(move || done(value)) {
            tracing::debug!(%error, "the UI is gone: an answer about updates was dropped");
        }
    };
    let thread = std::thread::Builder::new().name("gridflow-update".to_owned());
    if let Err(error) = thread.spawn(run) {
        tracing::error!(%error, "a thread for the updates could not start");
    }
}

impl Controller {
    pub(super) fn wire_updates(&self, app: &AppWindow) {
        let panel = app.global::<Updates>();
        panel.set_check_on_start(self.lock().prefs.check_updates);
        let this = self.clone();
        panel.on_hide_notice(move || this.hide_update_notice());
        let this = self.clone();
        panel.on_show(move || this.with_window(|app| this.open_update_panel(app)));
        let this = self.clone();
        panel.on_update(move || this.update(false));
        let this = self.clone();
        panel.on_confirm(move || this.update(true));
        let this = self.clone();
        panel.on_cancel_download(move || {
            this.lock().updates.cancel_download();
            this.with_window(|app| this.render_updates(app));
        });
        let this = self.clone();
        panel.on_check(move || this.look_for_updates(true));
        let this = self.clone();
        panel.on_set_check_on_start(move |on| this.set_check_updates(on));
    }

    /// Finds out, once the window is open, whether this copy can be updated, and then looks for a
    /// new version if the preferences say so. A copy that cannot shows nothing about updates.
    pub fn start_updates(&self) {
        let this = self.clone();
        let opened = slint::invoke_from_event_loop(move || {
            in_background(crate::update::Updater::new, move |updater| match updater {
                Some(Ok(updater)) => this.start_updates_with(Arc::new(updater)),
                Some(Err(error)) => tracing::info!(%error, "updates are off"),
                None => tracing::error!("updates are off: looking for the installation failed"),
            });
        });
        if let Err(error) = opened {
            tracing::warn!(%error, "updates are off: there is no event loop");
        }
    }

    /// [`Controller::start_updates`] with `service`. On the UI thread.
    pub(super) fn start_updates_with(&self, service: Arc<dyn UpdateService>) {
        if service.kind() == InstallKind::Development {
            return;
        }
        let check = {
            let mut inner = self.lock();
            inner.updates.service = Some(service);
            inner.prefs.check_updates
        };
        self.with_window(|app| app.global::<Updates>().set_available(true));
        if check {
            self.look_for_updates(false);
        }
    }

    /// Asks for the newest version. A look that nobody `asked` for says nothing when it fails or
    /// finds nothing.
    fn look_for_updates(&self, asked: bool) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let service = {
            let inner = self.lock();
            if inner.updates.step != Step::Idle {
                return;
            }
            inner.updates.service.clone()
        };
        let Some(service) = service else {
            return;
        };
        if asked {
            app.global::<Updates>().set_check_status("checking".into());
        }
        let this = self.clone();
        in_background(
            move || service.check(),
            move |found| this.updates_found(asked, found),
        );
    }

    fn updates_found(&self, asked: bool, found: Option<Result<Option<Release>, UpdateError>>) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let panel = app.global::<Updates>();
        let status = match found {
            Some(Ok(release)) => {
                self.keep_release(release, asked);
                self.show_offer(&app);
                if panel.get_offer().is_empty() {
                    "none"
                } else {
                    ""
                }
            }
            Some(Err(error)) => {
                tracing::info!(%error, "could not look for updates");
                error_code(&error)
            }
            None => "list",
        };
        if asked {
            panel.set_check_status(status.into());
            if status.is_empty() && app.get_my_account_open() {
                self.open_update_panel(&app);
            }
        }
        #[cfg(test)]
        {
            self.lock().updates.answers += 1;
        }
    }

    /// Keeps the newest version found, unless the one before is being installed.
    fn keep_release(&self, release: Option<Release>, asked: bool) {
        let updates = &mut self.lock().updates;
        if updates.step != Step::Idle {
            return;
        }
        let version = |release: &Option<Release>| {
            let release = release.as_ref()?;
            Some(release.available().version.clone())
        };
        if version(&updates.release) != version(&release) {
            updates.downloaded = None;
        }
        updates.release = release;
        if asked {
            updates.hidden = None;
        }
    }

    /// Works out what to offer where the user is now: in the shell, and on the screen that asks to
    /// update the app, which is where a server that was updated first leads. Nowhere else.
    pub(super) fn show_offer(&self, app: &AppWindow) {
        let offer = {
            let inner = self.lock();
            let remote = matches!(inner.mode, Some(Mode::Remote { .. }));
            // `None`: nothing can be offered here.
            let server = match (app.get_screen(), &inner.session) {
                (StartupScreen::Ready, Some(session)) => {
                    Some(remote.then(|| session.server_version.clone()))
                }
                (StartupScreen::Incompatible, _) if app.get_incompatible_update_app() => {
                    Some(remote.then(|| app.get_server_version().into()))
                }
                _ => None,
            };
            let updates = &inner.updates;
            match (&updates.service, server) {
                (Some(service), Some(server)) => {
                    service.offer(updates.release.as_ref(), server.as_deref())
                }
                _ => UpdateOffer::None,
            }
        };
        let panel = app.global::<Updates>();
        let (key, version, server, notes) = match offer {
            UpdateOffer::None => ("", String::new(), String::new(), String::new()),
            UpdateOffer::Install { version, notes } => ("install", version, String::new(), notes),
            UpdateOffer::Notice { version } => ("notice", version, String::new(), String::new()),
            UpdateOffer::ServerFirst { version, server } => {
                ("server_first", version, server, String::new())
            }
        };
        if key.is_empty() {
            panel.set_open(false);
        }
        panel.set_offer(key.into());
        panel.set_version(version.into());
        panel.set_server(server.into());
        panel.set_notes(notes.into());
        self.render_updates(app);
    }

    /// Puts on screen how far the update is, and what the panel says about the forms.
    pub(super) fn render_updates(&self, app: &AppWindow) {
        let panel = app.global::<Updates>();
        let version = panel.get_version();
        {
            let inner = self.lock();
            let updates = &inner.updates;
            let size = updates.release.as_ref().map_or(0, Release::size);
            panel.set_size_mb(megabytes(size));
            panel.set_step(updates.step.key().into());
            panel.set_downloaded(updates.downloaded.is_some());
            panel.set_notice_hidden(updates.hidden.as_deref() == Some(version.as_str()));
        }
        self.recheck_update(app);
    }

    /// The part of [`Controller::recheck_forms`] about the panel: what it says about the forms is
    /// true now, in the current language, and goes when there is nothing left to say.
    pub(super) fn recheck_update(&self, app: &AppWindow) {
        let panel = app.global::<Updates>();
        if !panel.get_losses().is_empty() {
            let (losses, doubt) = self.losses(app);
            panel.set_losses(losses.into());
            panel.set_losses_doubt(doubt);
        }
        match panel.get_waits().as_str() {
            "recording" if !self.recording(app) => panel.set_waits("".into()),
            "doubt" => {
                let unsettled = self.forms_to_settle(app);
                if unsettled.is_empty() {
                    panel.set_waits("".into());
                }
                panel.set_waits_for(unsettled.into());
            }
            _ => {}
        }
    }

    /// Whether something is being recorded or saved.
    fn recording(&self, app: &AppWindow) -> bool {
        app.get_busy() || self.restarting() || self.saving_report()
    }

    /// Whether the update is being installed: closing the window waits for the result.
    pub(super) fn installing_update(&self) -> bool {
        self.lock().updates.step == Step::Installing
    }

    fn hide_update_notice(&self) {
        self.with_window(|app| {
            let version = app.global::<Updates>().get_version();
            self.lock().updates.hidden = Some(version.into());
            self.render_updates(app);
        });
    }

    /// Opens the panel, which takes the place of the other panels at that side.
    fn open_update_panel(&self, app: &AppWindow) {
        let panel = app.global::<Updates>();
        if panel.get_offer().is_empty() {
            return;
        }
        app.set_my_account_open(false);
        app.global::<Help>().set_open_topic("".into());
        panel.set_check_status("".into());
        panel.set_open(true);
    }

    /// The user goes to another part of the app, with or without a session: the panel closes and
    /// the download stops, as nobody is there to see what it asks at the end.
    pub(super) fn leave_updates(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            inner.updates.cancel_download();
            if inner.updates.step == Step::Installing {
                inner.updates.step = Step::Idle;
            }
        }
        let panel = app.global::<Updates>();
        panel.set_open(false);
        panel.set_offer("".into());
        panel.set_check_status("".into());
        self.clear_update_messages(app);
        self.render_updates(app);
    }

    fn clear_update_messages(&self, app: &AppWindow) {
        let panel = app.global::<Updates>();
        panel.set_error("".into());
        panel.set_waits("".into());
        panel.set_waits_for("".into());
        panel.set_losses("".into());
    }

    fn set_check_updates(&self, on: bool) {
        // While busy (a change of mode saving the preferences), nothing else saves them.
        if self.window.upgrade().is_none_or(|app| app.get_busy()) {
            return;
        }
        let saved = {
            let mut inner = self.lock();
            if inner.prefs.check_updates == on {
                return;
            }
            inner.prefs.check_updates = on;
            inner.prefs.save(&self.paths)
        };
        self.with_window(|app| {
            app.global::<Updates>().set_check_on_start(on);
            if let Err(error) = saved {
                tracing::warn!(
                    error = error.without_path(),
                    "the choice about updates could not be saved"
                );
                app.set_toast_detail(error.to_string().into());
                app.set_toast_code("prefs".into());
            }
        });
    }

    /// Goes on with the update as far as it can: downloads the package, or installs it once it is
    /// here. `confirmed` when the user accepted to lose the forms that the panel names.
    fn update(&self, confirmed: bool) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let panel = app.global::<Updates>();
        if panel.get_offer() != "install" || self.lock().updates.step != Step::Idle {
            return;
        }
        let accepted = panel.get_losses();
        self.clear_update_messages(&app);
        if self.recording(&app) {
            panel.set_waits("recording".into());
            return;
        }
        let unsettled = self.forms_to_settle(&app);
        if !unsettled.is_empty() {
            panel.set_waits("doubt".into());
            panel.set_waits_for(unsettled.into());
            return;
        }
        let (losses, doubt) = self.losses(&app);
        if !losses.is_empty() && !(confirmed && accepted == losses) {
            panel.set_losses(losses.into());
            panel.set_losses_doubt(doubt);
            return;
        }
        let downloaded = self.lock().updates.downloaded.clone();
        match downloaded {
            Some(downloaded) => self.install_update(downloaded),
            None => self.download_update(),
        }
    }

    /// The forms that may be recorded and that the user can still send again or clear.
    fn forms_to_settle(&self, app: &AppWindow) -> String {
        if !app.get_can_write() {
            return String::new();
        }
        let mut forms: Vec<FormName> = self
            .doubtful_forms(app)
            .iter()
            .map(|form| (form.screen, form.kind))
            .collect();
        if self.lock().operations.in_doubt() {
            forms.push((Screen::Operations, Some(OperationKind::Cancellation)));
        }
        Self::form_names(app, forms)
    }

    /// The names of the forms that closing GridFlow would lose, and whether one of them may
    /// already be recorded.
    fn losses(&self, app: &AppWindow) -> (String, bool) {
        let mut forms = self.typed_documents(app);
        forms.extend(self.typed_settlements(app));
        forms.extend(self.typed_assets(app));
        for (typed, screen, kind) in [
            (Self::adjustment_typed(app), Screen::Adjustments, None),
            (
                self.recipe_typed(app) || self.order_typed(app),
                Screen::Production,
                None,
            ),
            (self.opening_typed(app), Screen::Opening, None),
            (
                self.opening_cost_typed(app),
                Screen::Operations,
                Some(OperationKind::CostCorrection),
            ),
            (self.settings_typed(app), Screen::Settings, None),
            (Self::users_typed(app), Screen::Users, None),
        ] {
            if typed {
                forms.push((screen, kind));
            }
        }
        if app.global::<Catalogs>().get_form_open() {
            forms.extend(Screen::from_key(&app.get_current_screen()).map(|screen| (screen, None)));
        }
        let (staged, cancelling) = {
            let operations = &self.lock().operations;
            (operations.staged_screens(), operations.in_doubt())
        };
        forms.extend(staged.into_iter().map(|screen| (screen, None)));
        if cancelling {
            forms.push((Screen::Operations, Some(OperationKind::Cancellation)));
        }
        let doubtful = self.every_doubtful_form(app);
        let in_doubt = cancelling || !doubtful.is_empty();
        forms.extend(doubtful.iter().map(|form| (form.screen, form.kind)));
        (Self::form_names(app, forms), in_doubt)
    }

    fn download_update(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (service, release) = {
            let updates = &mut self.lock().updates;
            let (Some(service), Some(release)) = (&updates.service, &updates.release) else {
                return;
            };
            let found = (service.clone(), release.clone());
            updates.cancel = cancel.clone();
            updates.step = Step::Downloading;
            found
        };
        app.global::<Updates>().set_progress(0);
        self.render_updates(&app);
        let (progress, percentages) = channel::<i16>();
        let this = self.clone();
        in_background(
            move || {
                let mut last = 0;
                for percent in percentages {
                    if percent == last {
                        continue;
                    }
                    last = percent;
                    let window = this.window.clone();
                    let _ = window.upgrade_in_event_loop(move |app| {
                        app.global::<Updates>().set_progress(percent.into());
                    });
                }
            },
            |_| {},
        );
        let this = self.clone();
        in_background(
            move || service.download(&release, progress, cancel),
            move |result| this.update_downloaded(result),
        );
    }

    /// The download ended. The update goes on by itself only while the user looks at it: with the
    /// panel closed, the notice says that it is ready.
    fn update_downloaded(&self, result: Option<Result<Downloaded, UpdateError>>) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let (cancelled, error) = {
            let updates = &mut self.lock().updates;
            let cancelled = updates.step == Step::Cancelling;
            updates.step = Step::Idle;
            let error = match result {
                Some(Ok(downloaded)) => {
                    updates.downloaded = Some(Arc::new(downloaded));
                    None
                }
                Some(Err(error)) => {
                    tracing::warn!(%error, "the update was not downloaded");
                    Some(error_code(&error))
                }
                None => Some("install"),
            };
            (cancelled, error)
        };
        self.render_updates(&app);
        if cancelled {
            return;
        }
        let panel = app.global::<Updates>();
        match error {
            Some(code) => panel.set_error(code.into()),
            None if panel.get_open() || app.get_screen() == StartupScreen::Incompatible => {
                self.update(false);
            }
            None => {}
        }
    }

    /// Stops the local server, releases the data folder and starts the updater, which waits for
    /// GridFlow to close: the window closes as soon as this ends. When something fails, the lock
    /// and the server come back and the user goes on where they were, forms included.
    fn install_update(&self, downloaded: Arc<Downloaded>) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let (service, mode, banxico_url) = {
            let mut inner = self.lock();
            let Some(service) = inner.updates.service.clone() else {
                return;
            };
            // A local database that needs a newer GridFlow has no server: there is nothing to stop.
            if inner.backend.is_none() && app.get_screen() == StartupScreen::Incompatible {
                inner.backend = Some(Backend::Remote);
            }
            (service, inner.mode.clone(), inner.banxico_url.clone())
        };
        let secrets = self.secrets();
        let worker = self.clone();
        self.with_backend(
            |backend, client| {
                self.lock().updates.step = Step::Installing;
                self.render_updates(&app);
                async move {
                    let database = match (&backend, mode) {
                        (Backend::Local(_), Some(Mode::Local { database })) => Some(database),
                        _ => None,
                    };
                    let failed = worker.start_updater(backend, service, downloaded).await;
                    let Err(error) = failed else {
                        worker.close_for_update();
                        return (None, None);
                    };
                    let backend = match (worker.take_lock_again(), database) {
                        (Err(error), _) => {
                            tracing::error!(
                                error = error.without_path(),
                                "the data folder cannot be used again"
                            );
                            None
                        }
                        (Ok(()), None) => Some(Backend::Remote),
                        (Ok(()), Some(database)) => {
                            let banxico = super::read_banxico_token(secrets, banxico_url).await;
                            start_server(&database, banxico, &client).await
                        }
                    };
                    (backend, Some(error.code()))
                }
            },
            |this, error| {
                // Without an error the window is closing: the screen stays covered.
                if let Some(code) = error {
                    this.update_failed(code);
                }
            },
        );
    }

    /// The steps that need GridFlow out of the way, in order.
    async fn start_updater(
        &self,
        backend: Backend,
        service: Arc<dyn UpdateService>,
        downloaded: Arc<Downloaded>,
    ) -> Result<(), InstallError> {
        if let Backend::Local(api) = backend
            && let Err(error) = api.stop().await
        {
            tracing::warn!(%error, "the update waits: the local server did not stop");
            return Err(InstallError::Stop);
        }
        self.release_lock();
        let applied = tokio::task::spawn_blocking(move || service.apply(&downloaded)).await;
        let error = match applied {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(error)) => error,
            Err(_) => UpdateError::Updater("it ended abnormally".to_owned()),
        };
        tracing::warn!(%error, "the update could not be installed");
        Err(InstallError::Update(error))
    }

    /// The updater waits for this process: the window closes once this work ends. The connection
    /// ends on purpose, so having no server is not a failure.
    pub(super) fn close_for_update(&self) {
        let mut inner = self.lock();
        inner.generation += 1;
        inner.close_pending = true;
        inner.updates.started = true;
    }

    fn update_failed(&self, code: &'static str) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        {
            let updates = &mut self.lock().updates;
            updates.step = Step::Idle;
            if code == "package" {
                updates.downloaded = None;
            }
        }
        self.render_updates(&app);
        let panel = app.global::<Updates>();
        if !panel.get_offer().is_empty() {
            panel.set_error(code.into());
        }
    }

    /// Whether the updater was started and waits for this process to end.
    pub fn update_started(&self) -> bool {
        self.lock().updates.started
    }

    /// Takes the lock of the data folder: an update releases it before GridFlow closes, and
    /// [`Controller::shutdown`] in any other case.
    pub fn keep_lock(&self, lock: InstanceLock) {
        self.lock().data_lock = Some(lock);
    }

    fn release_lock(&self) {
        let mut inner = self.lock();
        if inner.data_lock.take().is_some() {
            inner.lock_released = true;
        }
    }

    /// Takes the lock that an update released, if it did. No local server may start without it:
    /// another GridFlow could be using the data by now.
    pub(super) fn take_lock_again(&self) -> Result<(), PathsError> {
        let mut inner = self.lock();
        if inner.lock_released {
            inner.data_lock = Some(self.paths.lock()?);
            inner.lock_released = false;
        }
        Ok(())
    }
}

/// Starts the local server again; `client` follows it.
async fn start_server(
    database: &Path,
    banxico: Option<BanxicoConfig>,
    client: &ApiClient,
) -> Option<Backend> {
    match EmbeddedApi::start(database, banxico).await {
        Ok(api) => {
            client.set_base_url(api.base_url());
            Some(Backend::Local(api))
        }
        Err(error) => {
            tracing::error!(%error, "the local server did not start again");
            None
        }
    }
}
