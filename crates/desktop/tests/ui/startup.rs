use std::sync::Arc;

use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::files::FakePicker;
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{AppWindow, StartupScreen};
use i_slint_backend_testing::AccessibleRole;
use tempfile::TempDir;

use super::common::{fill, find, on_ui_thread, press, visible_text, wait_for, wait_until};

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
