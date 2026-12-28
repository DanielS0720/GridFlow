use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gridflow_store::ProductKind;
use i_slint_backend_testing::AccessibleRole;
use slint::ComponentHandle;
use sqlx::Connection;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};

use super::Controller;
use super::documents::DocumentKind;
use super::kept_tests::PASSWORD;
use super::retry_tests::{Desk, document_error, post_document_form};
use super::startup::{APP_VERSION, Backend, StartupState};
use super::tests::{GateStore, signed_in_app};
use crate::prefs::{Mode, Prefs};
use crate::ui_common::{
    WAIT, find, has, on_ui_thread, press, run_until, visible_text, wait_for, wait_until,
};
use crate::update::{
    Downloaded, InstallKind, Release, UpdateError, UpdateOffer, UpdateService, decide,
};
use crate::{
    Adjustments, AppWindow, Catalogs, Documents, Messages, MyAccount, Operations, StartupScreen,
    Updates,
};

const NEW: &str = "99.0.1";
const NOTICE: &str = "New version 99.0.1";
const NOTES: &str = "Faster reports";
const RELEASES: &str = "github.com/DanielS0720/GridFlow/releases";
const SERVER: &str = "https://books.example.com/";

type Failure = Mutex<Option<UpdateError>>;
type Look = Box<dyn FnOnce() + Send>;

struct Fake {
    kind: InstallKind,
    release: Mutex<Option<Release>>,
    fail_check: Failure,
    fail_download: Failure,
    fail_apply: Failure,
    hold: AtomicBool,
    checks: AtomicUsize,
    downloads: AtomicUsize,
    applies: AtomicUsize,
    at_apply: Mutex<Option<Look>>,
}

impl Fake {
    fn of(kind: InstallKind) -> Arc<Fake> {
        Arc::new(Fake {
            kind,
            release: Mutex::new(Some(Release::fake(NEW, NOTES, 45_200_000))),
            fail_check: Mutex::default(),
            fail_download: Mutex::default(),
            fail_apply: Mutex::default(),
            hold: AtomicBool::new(false),
            checks: AtomicUsize::new(0),
            downloads: AtomicUsize::new(0),
            applies: AtomicUsize::new(0),
            at_apply: Mutex::default(),
        })
    }

    fn new() -> Arc<Fake> {
        Fake::of(InstallKind::SelfUpdating)
    }

    fn answer(failure: &Failure) -> Result<(), UpdateError> {
        failure.lock().unwrap().take().map_or(Ok(()), Err)
    }

    fn counts(&self) -> (usize, usize, usize) {
        let count = |counter: &AtomicUsize| counter.load(Ordering::SeqCst);
        (
            count(&self.checks),
            count(&self.downloads),
            count(&self.applies),
        )
    }
}

fn fail(failure: &Failure, error: UpdateError) {
    *failure.lock().unwrap() = Some(error);
}

impl UpdateService for Fake {
    fn kind(&self) -> InstallKind {
        self.kind
    }

    fn check(&self) -> Result<Option<Release>, UpdateError> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        Fake::answer(&self.fail_check)?;
        Ok(self.release.lock().unwrap().clone())
    }

    fn offer(&self, release: Option<&Release>, server: Option<&str>) -> UpdateOffer {
        let available = release.map(Release::available);
        decide(APP_VERSION, available, self.kind, server)
    }

    fn download(
        &self,
        _: &Release,
        progress: Sender<i16>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Downloaded, UpdateError> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        progress.send(45).unwrap();
        while self.hold.load(Ordering::SeqCst) {
            if cancel.load(Ordering::SeqCst) {
                return Err(UpdateError::Cancelled);
            }
            std::thread::park_timeout(Duration::from_millis(5));
        }
        Fake::answer(&self.fail_download)?;
        Ok(Downloaded::fake())
    }

    fn apply(&self, _: &Downloaded) -> Result<(), UpdateError> {
        self.applies.fetch_add(1, Ordering::SeqCst);
        if let Some(look) = self.at_apply.lock().unwrap().take() {
            look();
        }
        Fake::answer(&self.fail_apply)
    }
}

fn panel(app: &AppWindow) -> Updates<'_> {
    app.global::<Updates>()
}

fn offer(app: &AppWindow, controller: &Controller, fake: &Arc<Fake>) {
    app.show().unwrap();
    controller.start_updates_with(fake.clone());
    wait_until(app, |app| panel(app).get_offer() != "");
    panel(app).invoke_show();
    assert!(panel(app).get_open());
}

fn offered(fake: &Arc<Fake>) -> (tempfile::TempDir, AppWindow, Controller) {
    let (dir, app, controller) = signed_in_app(GateStore::new());
    controller.keep_lock(controller.paths.lock().unwrap());
    offer(&app, &controller, fake);
    (dir, app, controller)
}

fn offered_desk(fake: &Arc<Fake>) -> Desk {
    let desk = Desk::new();
    desk.product("Afilado", ProductKind::Service);
    desk.account("Caja");
    offer(&desk.app, &desk.controller, fake);
    desk
}

fn wait_closed(app: &AppWindow, controller: &Controller, fake: &Arc<Fake>) {
    let weak = app.as_weak();
    run_until(
        move || weak.upgrade().is_some_and(|app| !app.window().is_visible()),
        WAIT,
    );
    assert_eq!(fake.counts().2, 1);
    assert!(controller.update_started());
}

fn button(app: &AppWindow, label: &str) -> bool {
    has(app, AccessibleRole::Button, label)
}

fn enabled(app: &AppWindow, label: &str) -> bool {
    find(app, AccessibleRole::Button, label).accessible_enabled() == Some(true)
}

fn refreshed(app: &AppWindow) {
    app.invoke_refresh();
    wait_until(app, |app| !app.get_busy());
    assert_eq!(app.get_screen(), StartupScreen::Ready);
}

#[test]
fn notice_appears_and_can_be_dismissed() {
    on_ui_thread(|| {
        let (_dir, app, controller) = signed_in_app(GateStore::new());
        app.show().unwrap();
        assert!(!button(&app, NOTICE));
        let fake = Fake::new();
        controller.start_updates_with(fake.clone());
        wait_until(&app, |app| button(app, NOTICE));
        assert!(!panel(&app).get_open());
        press(&app, NOTICE);
        assert!(visible_text(&app, NOTES));
        assert!(visible_text(&app, "Download size: 46 MB"));
        assert!(enabled(&app, "Update GridFlow"));
        press(&app, "Close the updates panel");
        assert!(!visible_text(&app, NOTES));

        press(&app, "Hide the notice of the new version");
        assert!(!button(&app, NOTICE));
        refreshed(&app);
        assert!(!button(&app, NOTICE));

        press(&app, "My account");
        press(&app, "Look for updates");
        wait_until(&app, |app| panel(app).get_open());
        assert!(!app.get_my_account_open());
        assert!(button(&app, NOTICE));
        assert_eq!(fake.counts(), (2, 0, 0));
        controller.shutdown();
    });
}

#[test]
fn notes_follow_the_language_and_open_the_page_of_their_version() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let notes = "## Español\n\n- Reportes **rápidos**.\n\n## English\n\n- Fast `reports`.\n";
        *fake.release.lock().unwrap() = Some(Release::fake(NEW, notes, 1));
        let (_dir, app, controller) = offered(&fake);
        let opened = Arc::new(Mutex::new(Vec::new()));
        let pages = opened.clone();
        controller.set_path_opener(Arc::new(move |page| {
            let mut pages = pages.lock().unwrap();
            pages.push(page.to_string_lossy().into_owned());
            if pages.len() == 1 {
                return Ok(());
            }
            Err(std::io::ErrorKind::NotFound.into())
        }));
        let failed = "The page could not be opened. Look for this version in:";
        assert!(visible_text(&app, "• Fast reports."));
        app.invoke_switch_language("es".into());
        assert!(visible_text(&app, "• Reportes rápidos."));
        press(&app, "Notas completas en GitHub");
        app.invoke_switch_language("en".into());
        assert!(visible_text(&app, "• Fast reports."));
        assert!(!visible_text(&app, failed));
        press(&app, "Full notes on GitHub");
        assert!(visible_text(&app, failed));
        assert!(visible_text(&app, RELEASES));
        let page = "https://github.com/DanielS0720/GridFlow/releases/tag/v99.0.1";
        assert_eq!(*opened.lock().unwrap(), [page, page]);
        controller.shutdown();
    });
}

#[test]
fn update_waits_for_a_recording() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let desk = offered_desk(&fake);
        let app = &desk.app;
        desk.type_sale("90.00");
        let sent = desk.send_and_hold(post_document_form);
        assert!(!enabled(app, "Update GridFlow"));
        panel(app).invoke_update();
        assert_eq!(panel(app).get_waits(), "recording");

        desk.release(sent);
        assert_eq!(document_error(app), "unconfirmed");
        assert!(enabled(app, "Update GridFlow"));
        panel(app).invoke_confirm();
        assert_eq!(panel(app).get_waits(), "doubt");
        assert_eq!(panel(app).get_losses(), "");
        app.invoke_switch_language("es".into());
        assert_eq!(panel(app).get_waits_for(), "Ventas");
        app.invoke_switch_language("en".into());
        desk.open("dashboard");
        press(app, "Update GridFlow");
        assert_eq!(panel(app).get_waits_for(), "Sales");
        assert_eq!(fake.counts(), (1, 0, 0));

        desk.open_documents("sales");
        desk.post(post_document_form);
        assert_eq!(document_error(app), "");
        wait_until(app, |app| panel(app).get_waits() == "");
        assert_eq!(panel(app).get_waits_for(), "");
        press(app, "Update GridFlow");
        wait_closed(app, &desk.controller, &fake);
        desk.controller.shutdown();
    });
}

#[test]
fn what_the_panel_says_follows_the_forms() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let desk = offered_desk(&fake);
        let app = &desk.app;
        desk.type_sale("90.00");
        let sent = desk.send_and_hold(post_document_form);
        panel(app).invoke_update();
        assert_eq!(panel(app).get_waits(), "recording");
        desk.release(sent);
        wait_until(app, |app| panel(app).get_waits() == "");

        press(app, "Update GridFlow");
        assert_eq!(panel(app).get_waits(), "doubt");
        app.global::<Documents>().invoke_clear();
        wait_until(app, |app| panel(app).get_waits() == "");

        desk.type_sale("90.00");
        press(app, "Update GridFlow");
        assert_eq!(panel(app).get_losses(), "Sales");
        desk.open("adjustments");
        app.global::<Adjustments>().set_memo("Merma".into());
        wait_until(app, |app| {
            panel(app).get_losses() == "Sales, Inventory adjustments"
        });
        app.global::<Adjustments>().invoke_clear();
        desk.open_documents("sales");
        desk.post(post_document_form);
        wait_until(app, |app| panel(app).get_losses() == "");
        assert!(button(app, "Update GridFlow"));
        assert_eq!(fake.counts(), (1, 0, 0));
        desk.controller.shutdown();
    });
}

#[test]
fn a_cancellation_that_got_its_answer_is_not_named() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let desk = offered_desk(&fake);
        let app = &desk.app;
        let service = desk.product("Pintura", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "1", "Ana");
        let confirm = |app: &AppWindow| app.global::<Operations>().invoke_confirm();
        desk.ask_to_correct("Ana");
        app.global::<Operations>().invoke_ask("cancel".into());
        desk.proxy.lose_next();
        desk.post(confirm);
        press(app, "Update GridFlow");
        assert_eq!(panel(app).get_waits_for(), "Operations (Cancellation)");
        wait_until(app, |app| {
            app.global::<Operations>().get_errors().form == "cancel_unconfirmed"
        });
        app.global::<Operations>().invoke_ask("cancel".into());
        desk.post(confirm);
        wait_until(app, |app| panel(app).get_waits() == "");
        assert_eq!(fake.counts(), (1, 0, 0));
        desk.controller.shutdown();
    });
}

#[test]
fn update_asks_before_losing_a_form() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let desk = offered_desk(&fake);
        let app = &desk.app;
        desk.open("adjustments");
        app.global::<Adjustments>().set_memo("Merma".into());
        desk.type_sale("90.00");
        press(app, "Update GridFlow");
        assert!(visible_text(
            app,
            "What you typed here is not recorded and will be lost if you update now: Sales, Inventory adjustments."
        ));
        press(app, "Go back without updating");
        assert_eq!(fake.counts(), (1, 0, 0));
        assert_eq!(app.global::<Adjustments>().get_memo(), "Merma");

        press(app, "Update GridFlow");
        desk.open_documents("expenses");
        app.global::<Documents>().set_memo("Renta".into());
        press(app, "Update and lose it");
        let all = "Sales, Expenses, Inventory adjustments";
        assert_eq!(panel(app).get_losses(), all);
        assert_eq!(fake.counts(), (1, 0, 0));
        press(app, "Update and lose it");
        wait_until(app, |app| panel(app).get_downloaded());
        assert_eq!(panel(app).get_losses(), all);
        assert_eq!(fake.counts(), (1, 1, 0));
        press(app, "Update and lose it");
        wait_closed(app, &desk.controller, &fake);
        desk.controller.shutdown();
    });
}

#[test]
fn what_changed_during_the_download_is_seen_before_installing() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let desk = offered_desk(&fake);
        let app = &desk.app;
        fake.hold.store(true, Ordering::SeqCst);
        press(app, "Update GridFlow");
        wait_until(app, |app| panel(app).get_progress() == 45);
        desk.type_sale("90.00");
        let sent = desk.send_and_hold(post_document_form);
        fake.hold.store(false, Ordering::SeqCst);
        wait_until(app, |app| panel(app).get_downloaded());
        assert_eq!(panel(app).get_waits(), "recording");
        assert!(!enabled(app, "Install and restart"));
        desk.release(sent);
        press(app, "Install and restart");
        assert_eq!(panel(app).get_waits(), "doubt");
        desk.post(post_document_form);

        desk.open("products");
        app.global::<Catalogs>().invoke_new_item();
        app.global::<Catalogs>().set_name("Taladro".into());
        press(app, "Install and restart");
        assert_eq!(panel(app).get_losses(), "Products");
        press(app, "Go back without updating");
        assert_eq!(fake.counts(), (1, 1, 0));
        desk.open("dashboard");
        press(app, "Install and restart");
        wait_closed(app, &desk.controller, &fake);
        desk.controller.shutdown();
    });
}

#[test]
fn a_closed_panel_does_not_restart_the_app() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        fake.hold.store(true, Ordering::SeqCst);
        press(&app, "Update GridFlow");
        press(&app, "Close the updates panel");
        wait_until(&app, |app| button(app, "Downloading… 45 %"));
        fake.hold.store(false, Ordering::SeqCst);
        wait_until(&app, |app| button(app, "Update ready"));
        refreshed(&app);
        assert_eq!(fake.counts(), (1, 1, 0));
        controller.shutdown();
    });
}

#[test]
fn failed_download_leaves_the_app_working() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        for (error, code) in [
            (UpdateError::Network("dns".into()), "network"),
            (UpdateError::Package, "package"),
            (UpdateError::File(std::io::ErrorKind::StorageFull), "file"),
            (UpdateError::Folder, "by_hand"),
        ] {
            fail(&fake.fail_download, error);
            press(&app, "Update GridFlow");
            wait_until(&app, move |app| panel(app).get_error() == code);
            assert_eq!(panel(&app).get_step(), "");
        }
        assert!(!button(&app, "Update GridFlow"));
        assert!(visible_text(&app, RELEASES));
        assert_eq!(fake.counts(), (1, 4, 0));
        refreshed(&app);
        assert_eq!(app.get_toast_code(), "");
        controller.shutdown();
    });
}

#[test]
fn failed_installation_brings_the_app_back() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        app.set_current_screen("adjustments".into());
        app.invoke_navigate("adjustments".into());
        app.global::<Adjustments>().set_memo("Merma".into());
        let client = controller.client().unwrap();
        let address = client.base_url();
        let (server, paths) = (address.clone(), controller.paths.clone());
        let (sender, seen) = std::sync::mpsc::channel();
        *fake.at_apply.lock().unwrap() = Some(Box::new(move || {
            let server = (server.host_str().unwrap(), server.port().unwrap());
            let stopped = std::net::TcpStream::connect(server).is_err();
            sender.send((stopped, paths.lock().is_ok())).unwrap();
        }));
        fail(&fake.fail_apply, UpdateError::Updater("x".into()));
        press(&app, "Update GridFlow");
        press(&app, "Update and lose it");
        wait_until(&app, |app| panel(app).get_downloaded());
        press(&app, "Update and lose it");
        assert_eq!(panel(&app).get_step(), "installing");
        wait_until(&app, |app| panel(app).get_error() == "install");

        assert_eq!(seen.recv().unwrap(), (true, true));
        assert!(controller.paths.lock().is_err());
        assert!(!controller.update_started() && app.window().is_visible());
        assert_ne!(client.base_url(), address);
        assert_eq!(app.global::<Adjustments>().get_memo(), "Merma");
        assert_eq!(panel(&app).get_step(), "");
        assert!(button(&app, "Install and restart"));
        refreshed(&app);
        controller.shutdown();
        assert!(controller.paths.lock().is_ok());
    });
}

#[test]
fn closing_the_window_while_installing_waits_for_the_result() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        app.global::<Adjustments>().set_memo("Merma".into());
        let (release, released) = std::sync::mpsc::channel::<()>();
        *fake.at_apply.lock().unwrap() = Some(Box::new(move || released.recv().unwrap()));
        fail(&fake.fail_apply, UpdateError::Updater("x".into()));
        press(&app, "Update GridFlow");
        press(&app, "Update and lose it");
        wait_until(&app, |app| panel(app).get_downloaded());
        press(&app, "Update and lose it");
        assert!(!controller.request_close());
        release.send(()).unwrap();
        wait_until(&app, |app| panel(app).get_error() == "install");
        assert!(app.window().is_visible());
        assert_eq!(app.get_toast_code(), "");
        assert_eq!(app.global::<Adjustments>().get_memo(), "Merma");
        controller.shutdown();
    });
}

#[test]
fn a_server_that_does_not_stop_keeps_the_app() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        let url = controller.client().unwrap().base_url();
        let server = (url.host_str().unwrap(), url.port().unwrap());
        let mut pending = std::net::TcpStream::connect(server).unwrap();
        let request = "POST /api/v1/auth/login HTTP/1.1\r\nHost: 127.0.0.1\r\n\
                       Content-Type: application/json\r\nContent-Length: 90\r\n\r\n{";
        pending.write_all(request.as_bytes()).unwrap();
        refreshed(&app);
        press(&app, "Update GridFlow");
        wait_until(&app, |app| panel(app).get_error() == "stop");
        assert_eq!(fake.counts(), (1, 1, 0));
        assert!(controller.paths.lock().is_err());
        refreshed(&app);
        drop(pending);
        controller.shutdown();
    });
}

#[test]
fn a_folder_lost_in_server_mode_says_so() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        controller.lock().mode = Some(Mode::Remote { url: SERVER.into() });
        let server = controller.lock().backend.replace(Backend::Remote);
        let paths = controller.paths.clone();
        let (sender, taken) = std::sync::mpsc::channel();
        *fake.at_apply.lock().unwrap() = Some(Box::new(move || sender.send(paths.lock()).unwrap()));
        fail(&fake.fail_apply, UpdateError::Updater("x".into()));
        press(&app, "Update GridFlow");
        wait_for(&app, StartupScreen::Unreachable);
        assert_eq!(app.get_unreachable_code(), "folder_lost");
        assert_ne!(app.get_mode_error_code(), "change_interrupted");
        for language in ["es", "en"] {
            crate::set_language(language);
            let text = |code: &str| {
                let messages = app.global::<Messages>();
                messages.invoke_error_text(code.into(), "".into())
            };
            assert_ne!(text("folder_lost"), text("no_such_code"));
        }
        drop(taken.recv().unwrap());
        drop(server);
        controller.shutdown();
    });
}

#[test]
fn a_newer_local_database_can_be_opened_after_updating() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        let database = controller.paths.default_database();
        app.invoke_logout();
        wait_for(&app, StartupScreen::Login);
        controller.bridge.block_on(async {
            let options = SqliteConnectOptions::new().filename(&database);
            let mut books = SqliteConnection::connect_with(&options).await.unwrap();
            sqlx::query(
                "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
                 VALUES (9999, 'future', 1, x'00', 0)",
            )
            .execute(&mut books)
            .await
            .unwrap();
            books.close().await.unwrap();
        });
        app.invoke_retry();
        wait_for(&app, StartupScreen::Incompatible);
        assert!(controller.lock().backend.is_none());
        fail(&fake.fail_apply, UpdateError::Updater("x".into()));
        press(&app, "Update GridFlow");
        wait_until(&app, |app| panel(app).get_error() == "install");
        assert_eq!(app.get_screen(), StartupScreen::Incompatible);
        assert!(!app.get_busy() && controller.paths.lock().is_err());
        *fake.at_apply.lock().unwrap() = None;
        press(&app, "Install and restart");
        let weak = app.as_weak();
        run_until(
            move || weak.upgrade().is_some_and(|app| !app.window().is_visible()),
            WAIT,
        );
        assert!(controller.update_started());
        assert_eq!(fake.counts().2, 2);
        controller.shutdown();
    });
}

#[test]
fn a_folder_taken_meanwhile_is_not_used() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        let paths = controller.paths.clone();
        let (sender, taken) = std::sync::mpsc::channel();
        *fake.at_apply.lock().unwrap() = Some(Box::new(move || sender.send(paths.lock()).unwrap()));
        fail(&fake.fail_apply, UpdateError::Updater("x".into()));
        press(&app, "Update GridFlow");
        wait_for(&app, StartupScreen::Unreachable);
        let other = taken.recv().unwrap().unwrap();
        assert_eq!(app.get_unreachable_code(), "folder_lost");
        app.set_unreachable_code("".into());
        assert_eq!(panel(&app).get_step(), "");
        app.invoke_retry();
        wait_until(&app, |app| app.get_unreachable_code() == "folder_lost");
        assert!(controller.lock().backend.is_none());
        drop(other);
        app.invoke_retry();
        wait_until(&app, |app| {
            matches!(
                app.get_screen(),
                StartupScreen::Login | StartupScreen::Ready
            )
        });
        assert!(controller.paths.lock().is_err());
        controller.shutdown();
    });
}

#[test]
fn an_installed_update_closes_the_window() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        press(&app, "Update GridFlow");
        wait_closed(&app, &controller, &fake);
        assert!(controller.lock().backend.is_none());
        assert_eq!(panel(&app).get_step(), "installing");
        assert_eq!(app.get_screen(), StartupScreen::Ready);
        assert!(controller.paths.lock().is_ok());
        controller.shutdown();
    });
}

#[test]
fn a_download_does_not_hold_the_user() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        fake.hold.store(true, Ordering::SeqCst);
        press(&app, "Update GridFlow");
        press(&app, "Cancel the download");
        wait_until(&app, |app| panel(app).get_step() == "");
        assert_eq!(panel(&app).get_error(), "");

        press(&app, "Update GridFlow");
        assert_eq!(panel(&app).get_step(), "downloading");
        press(&app, "Sign out");
        wait_for(&app, StartupScreen::Login);
        wait_until(&app, |app| panel(app).get_step() == "");
        assert_eq!(panel(&app).get_offer(), "");
        assert!(!panel(&app).get_open());

        app.set_login_username("daniel".into());
        app.set_login_password(PASSWORD.into());
        app.invoke_submit_login();
        wait_for(&app, StartupScreen::Ready);
        press(&app, NOTICE);
        press(&app, "Update GridFlow");
        wait_until(&app, |app| panel(app).get_progress() == 45);
        controller.shutdown();
        assert_eq!(fake.counts(), (1, 3, 0));
    });
}

#[test]
fn turned_off_makes_no_request() {
    on_ui_thread(|| {
        let (_dir, app, controller) = signed_in_app(GateStore::new());
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 1200.0));
        press(&app, "My account");
        wait_until(&app, |app| app.global::<MyAccount>().get_loaded());
        controller.start_updates_with(Fake::of(InstallKind::Development));
        assert!(!button(&app, "Look for updates"));

        panel(&app).invoke_set_check_on_start(false);
        assert!(!Prefs::load(&controller.paths).check_updates);
        let fake = Fake::new();
        controller.start_updates_with(fake.clone());
        refreshed(&app);
        assert_eq!(fake.counts(), (0, 0, 0));
        assert_eq!(panel(&app).get_offer(), "");
        let choice = find(
            &app,
            AccessibleRole::Checkbox,
            "Look for new versions at start",
        );
        assert_eq!(choice.accessible_checked(), Some(false));

        fail(&fake.fail_check, UpdateError::Network("dns".into()));
        press(&app, "Look for updates");
        wait_until(&app, |app| panel(app).get_check_status() == "network");
        *fake.release.lock().unwrap() = None;
        press(&app, "Look for updates");
        wait_until(&app, |app| panel(app).get_check_status() == "none");
        assert!(visible_text(&app, "There is no new version to install."));
        assert_eq!(fake.counts(), (2, 0, 0));
        controller.shutdown();
    });
}

#[test]
fn a_look_nobody_asked_for_fails_in_silence() {
    on_ui_thread(|| {
        let (_dir, app, controller) = signed_in_app(GateStore::new());
        let fake = Fake::new();
        fail(&fake.fail_check, UpdateError::Signature);
        controller.start_updates_with(fake.clone());
        let answered = controller.clone();
        wait_until(&app, move |_| answered.lock().updates.answers == 1);
        assert_eq!(fake.counts(), (1, 0, 0));
        assert_eq!(panel(&app).get_check_status(), "");
        assert_eq!(panel(&app).get_offer(), "");
        assert_eq!(app.get_toast_code(), "");
        controller.shutdown();
    });
}

#[test]
fn server_first_shows_no_button() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let (_dir, app, controller) = offered(&fake);
        let server_is = |version: &str| {
            {
                let mut inner = controller.lock();
                inner.mode = Some(Mode::Remote { url: SERVER.into() });
                inner.session.as_mut().unwrap().server_version = version.into();
            }
            controller.show_offer(&app);
        };
        server_is(APP_VERSION);
        assert_eq!(panel(&app).get_offer(), "server_first");
        assert!(visible_text(&app, "GridFlow 99.0.1 is available"));
        assert!(!button(&app, "Update GridFlow"));
        assert!(!button(&app, "Full notes on GitHub"));
        panel(&app).invoke_update();
        assert_eq!(fake.counts(), (1, 0, 0));
        server_is("99.1.0");
        assert_eq!(panel(&app).get_offer(), "");
        assert!(!button(&app, NOTICE));
        server_is("99.0.4");
        assert_eq!(panel(&app).get_offer(), "install");
        controller.shutdown();
    });
}

#[test]
fn packaged_copy_says_how_to_get_the_new_version() {
    on_ui_thread(|| {
        let fake = Fake::of(InstallKind::Packaged);
        let (_dir, app, controller) = offered(&fake);
        assert!(visible_text(&app, RELEASES));
        assert_eq!(panel(&app).get_offer(), "notice");
        assert!(!button(&app, "Update GridFlow"));
        assert!(!button(&app, "Full notes on GitHub"));
        panel(&app).invoke_update();
        assert_eq!(fake.counts(), (1, 0, 0));
        controller.shutdown();
    });
}

#[test]
fn a_server_updated_first_lets_the_app_follow() {
    on_ui_thread(|| {
        let fake = Fake::new();
        let desk = offered_desk(&fake);
        let app = &desk.app;
        desk.type_sale("90.00");
        let sent = desk.send_and_hold(post_document_form);
        desk.controller.end_session();
        sent.send(()).unwrap();
        desk.controller.lock().mode = Some(Mode::Remote { url: SERVER.into() });
        let newer = gridflow_client::Compatibility::UpdateApp {
            server: "99.0.4".into(),
            app: APP_VERSION.into(),
        };
        desk.controller.show(StartupState::Incompatible(newer));
        press(app, "Update GridFlow");
        assert_eq!(panel(app).get_losses(), "Sales");
        assert!(panel(app).get_losses_doubt());
        press(app, "Update and lose it");
        wait_until(app, |app| panel(app).get_downloaded());
        press(app, "Update and lose it");
        wait_closed(app, &desk.controller, &fake);
        desk.controller.shutdown();
    });
}

#[test]
fn every_update_error_has_its_own_plain_text() {
    on_ui_thread(|| {
        let app = AppWindow::new().unwrap();
        let codes = [
            "network", "list", "package", "by_hand", "file", "stop", "install",
        ];
        for language in ["es", "en"] {
            crate::set_language(language);
            let mut texts = codes.map(|code| panel(&app).invoke_error_text(code.into()));
            texts.sort();
            assert!(texts.windows(2).all(|pair| pair[0] != pair[1]), "{texts:?}");
        }
    });
}
