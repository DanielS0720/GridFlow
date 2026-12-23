use std::sync::Arc;

use gridflow_api::clock::SystemClock;
use gridflow_api::{
    AppState, BackupLimiter, LoginLimiter, RenderLimiter, SetupCode, SetupGate, TrustedProxies,
    open_sqlite_file,
};
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::files::FakePicker;
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{AppWindow, StartupScreen};
use i_slint_backend_testing::AccessibleRole;
use slint::ComponentHandle;
use tempfile::TempDir;

use super::common::{
    button, fill, find, has, on_ui_thread, press, rect, visible_text, wait_for, wait_until,
};

const SETUP_CODE_LABEL: &str = "Setup code of the server";

fn serve_with_code(database: std::path::PathBuf) -> String {
    let (ready, address) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let state = AppState {
                store: open_sqlite_file(&database).await.unwrap(),
                fx: None,
                clock: Arc::new(SystemClock),
                render: RenderLimiter::default(),
                backup: BackupLimiter::default(),
                login: LoginLimiter::default(),
                trusted_proxies: TrustedProxies::default(),
                setup: SetupGate::new(&SetupCode::parse("7KQ0-M1XW-93TB").unwrap()),
            };
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            ready.send(listener.local_addr().unwrap()).unwrap();
            gridflow_api::serve(listener, state, std::future::pending())
                .await
                .unwrap();
        });
    });
    format!("http://{}", address.recv().unwrap())
}

fn assert_button_fits(app: &AppWindow) {
    for (language, label) in [("es", "Crear negocio"), ("en", "Create business")] {
        gridflow_desktop::set_language(language);
        let bottom = rect(&button(app, label)).3;
        assert!(bottom <= 720.0, "{language}: {bottom}");
    }
}

#[test]
fn a_new_server_asks_for_its_setup_code() {
    on_ui_thread(|| {
        let dir = TempDir::new().unwrap();
        let app = AppWindow::new().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
        let controller = Controller::install(
            &app,
            Arc::new(Bridge::new().unwrap()),
            AppPaths::at(&dir.path().join("app")),
            Prefs {
                mode: Some(Mode::Remote {
                    url: serve_with_code(dir.path().join("server.db")),
                }),
                ..Prefs::default()
            },
            Some(Arc::new(MemoryStore::new())),
        );

        wait_for(&app, StartupScreen::Setup);
        fill(&app, "Currency of the books (ISO code, such as MXN)", "");
        fill(&app, "Password again", "correct");
        press(&app, "Create business");
        wait_until(&app, |app| {
            let errors = app.get_setup_errors();
            !app.get_busy()
                && [
                    errors.setup_code,
                    errors.business_name,
                    errors.base_currency,
                    errors.username,
                    errors.display_name,
                    errors.password,
                    errors.password_again,
                ]
                .iter()
                .all(|error| !error.is_empty())
        });
        assert_button_fits(&app);

        fill(&app, "Currency of the books (ISO code, such as MXN)", "MXN");
        fill(&app, "Business name", "Ferretería López");
        fill(&app, "Your user name", "daniel");
        fill(&app, "Your name", "Daniel Suárez");
        fill(&app, "Password", "correct horse battery");
        fill(&app, "Password again", "correct horse battery");
        fill(&app, SETUP_CODE_LABEL, "7KQ0-M1XW-93TC");
        press(&app, "Create business");
        wait_until(&app, |app| {
            !app.get_busy() && app.get_setup_errors().setup_code == "wrong_code"
        });
        assert_button_fits(&app);

        fill(&app, SETUP_CODE_LABEL, "7kq0 m1xw 93tb");
        press(&app, "Create business");
        wait_for(&app, StartupScreen::Ready);
        assert_eq!(app.get_setup_code(), "");

        controller.shutdown();
    });
}

#[test]
fn local_first_run_setup_login_logout() {
    on_ui_thread(|| {
        let dir = TempDir::new().unwrap();
        let paths = AppPaths::at(dir.path());
        let bridge = Arc::new(Bridge::new().unwrap());
        let app = AppWindow::new().unwrap();
        let controller = Controller::install(
            &app,
            bridge,
            paths.clone(),
            Prefs::default(),
            Some(Arc::new(MemoryStore::new())),
        );

        wait_for(&app, StartupScreen::Mode);
        press(&app, "Use this computer");
        wait_for(&app, StartupScreen::Setup);
        assert_eq!(
            Prefs::load(&paths).mode,
            Some(Mode::Local {
                database: paths.default_database()
            })
        );

        assert!(!has(&app, AccessibleRole::TextInput, SETUP_CODE_LABEL));
        fill(&app, "Business name", "Ferretería López");
        fill(&app, "Your user name", "daniel");
        fill(&app, "Your name", "Daniel Suárez");
        fill(&app, "Password", "correct horse battery");
        fill(&app, "Password again", "correct horse battery");
        press(&app, "Create business");
        wait_for(&app, StartupScreen::Ready);
        assert!(visible_text(&app, "Ferretería López"));

        press(&app, "Sign out");
        wait_for(&app, StartupScreen::Login);
        assert!(!visible_text(&app, "Ferretería López"));
        assert_eq!(
            find(&app, AccessibleRole::TextInput, "User name")
                .accessible_value()
                .unwrap_or_default(),
            "daniel"
        );
        fill(&app, "Password", "correct horse battery");
        press(&app, "Sign in");
        wait_for(&app, StartupScreen::Ready);
        assert!(visible_text(&app, "Ferretería López"));

        controller.shutdown();
    });
}

#[test]
fn a_blocked_owner_sees_how_long_to_wait() {
    on_ui_thread(|| {
        let dir = TempDir::new().unwrap();
        let app = AppWindow::new().unwrap();
        let controller = Controller::install(
            &app,
            Arc::new(Bridge::new().unwrap()),
            AppPaths::at(dir.path()),
            Prefs::default(),
            Some(Arc::new(MemoryStore::new())),
        );

        wait_for(&app, StartupScreen::Mode);
        press(&app, "Use this computer");
        wait_for(&app, StartupScreen::Setup);
        fill(&app, "Business name", "Ferretería López");
        fill(&app, "Your user name", "daniel");
        fill(&app, "Your name", "Daniel Suárez");
        fill(&app, "Password", "correct horse battery");
        fill(&app, "Password again", "correct horse battery");
        press(&app, "Create business");
        wait_for(&app, StartupScreen::Ready);
        press(&app, "Sign out");
        wait_for(&app, StartupScreen::Login);

        fill(&app, "Password", "wrong horse battery");
        for _ in 0..5 {
            press(&app, "Sign in");
            wait_until(&app, |app| {
                !app.get_busy() && app.get_login_error_code() == "invalid_credentials"
            });
        }
        fill(&app, "Password", "correct horse battery");
        press(&app, "Sign in");
        wait_until(&app, |app| {
            !app.get_busy() && app.get_login_error_code() == "too_many_attempts"
        });
        assert_eq!(app.get_screen(), StartupScreen::Login);
        assert!(!visible_text(&app, "Wrong user name or password."));
        assert!(visible_text(
            &app,
            "Too many failed attempts. Wait 15 minutes and try again."
        ));

        controller.shutdown();
    });
}

#[test]
fn browse_opens_the_picked_database() {
    on_ui_thread(|| {
        let dir = TempDir::new().unwrap();
        let paths = AppPaths::at(dir.path());
        let picked = dir.path().join("Libros José.db");
        let app = AppWindow::new().unwrap();
        let controller = Controller::install(
            &app,
            Arc::new(Bridge::new().unwrap()),
            paths.clone(),
            Prefs::default(),
            Some(Arc::new(MemoryStore::new())),
        );
        controller.set_file_picker(Arc::new(FakePicker::new(None, Some(picked.clone()))));

        wait_for(&app, StartupScreen::Mode);
        press(&app, "Browse for a database file");
        wait_for(&app, StartupScreen::Setup);
        assert_eq!(app.get_other_database(), picked.display().to_string());
        assert_eq!(
            Prefs::load(&paths).mode,
            Some(Mode::Local { database: picked })
        );

        controller.shutdown();
    });
}

#[cfg(windows)]
fn not_unicode(dir: &std::path::Path) -> std::path::PathBuf {
    use std::os::windows::ffi::OsStringExt;
    dir.join(std::ffi::OsString::from_wide(&[
        0x4C, 0xD800, 0x2E, 0x64, 0x62,
    ]))
}

#[cfg(unix)]
fn not_unicode(dir: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::ffi::OsStrExt;
    dir.join(std::ffi::OsStr::from_bytes(b"L\xff.db"))
}

#[test]
fn browse_refuses_a_path_that_cannot_be_remembered() {
    on_ui_thread(|| {
        let dir = TempDir::new().unwrap();
        let paths = AppPaths::at(dir.path());
        let picked = not_unicode(dir.path());
        let app = AppWindow::new().unwrap();
        let controller = Controller::install(
            &app,
            Arc::new(Bridge::new().unwrap()),
            paths.clone(),
            Prefs::default(),
            Some(Arc::new(MemoryStore::new())),
        );
        controller.set_file_picker(Arc::new(FakePicker::new(None, Some(picked.clone()))));

        wait_for(&app, StartupScreen::Mode);
        press(&app, "Browse for a database file");
        wait_until(&app, |app| app.get_mode_error_code() == "database_path");
        assert_eq!(app.get_screen(), StartupScreen::Mode);
        assert!(!picked.exists());
        assert_eq!(Prefs::load(&paths).mode, None);

        controller.shutdown();
    });
}

#[test]
fn shutdown_waits_for_a_connect_in_flight() {
    on_ui_thread(|| {
        let dir = TempDir::new().unwrap();
        let paths = AppPaths::at(dir.path());
        let database = paths.default_database();
        let prefs = Prefs {
            mode: Some(Mode::Local {
                database: database.clone(),
            }),
            ..Prefs::default()
        };
        let app = AppWindow::new().unwrap();
        let controller = Controller::install(
            &app,
            Arc::new(Bridge::new().unwrap()),
            paths,
            prefs,
            Some(Arc::new(MemoryStore::new())),
        );
        assert_eq!(app.get_screen(), StartupScreen::Starting);

        controller.shutdown();

        assert!(database.is_file());
        let leftovers: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with("-wal") || name.ends_with("-shm"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        std::fs::rename(&database, dir.path().join("moved.db")).unwrap();
    });
}
