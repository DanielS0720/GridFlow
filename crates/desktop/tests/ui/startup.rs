use std::sync::Arc;

use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{AppWindow, StartupScreen};
use i_slint_backend_testing::AccessibleRole;
use tempfile::TempDir;

use super::common::{fill, find, on_ui_thread, press, visible_text, wait_for};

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
