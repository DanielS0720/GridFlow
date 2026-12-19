use std::sync::Arc;
use std::time::Duration;

use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{AppWindow, StartupScreen};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use slint::ComponentHandle;
use tempfile::TempDir;

use super::common::{on_ui_thread, run_until};

const WAIT: Duration = Duration::from_secs(20);

fn find(app: &AppWindow, role: AccessibleRole, label: &str) -> ElementHandle {
    ElementQuery::from_root(app)
        .match_accessible_role(role)
        .match_accessible_label(label)
        .find_first()
        .unwrap_or_else(|| panic!("no {role:?} labelled {label:?}"))
}

fn fill(app: &AppWindow, label: &str, text: &str) {
    find(app, AccessibleRole::TextInput, label).set_accessible_value(text);
}

fn press(app: &AppWindow, label: &str) {
    find(app, AccessibleRole::Button, label).invoke_accessible_default_action();
}

fn wait_for(app: &AppWindow, screen: StartupScreen) {
    let weak = app.as_weak();
    run_until(
        move || weak.upgrade().is_some_and(|app| app.get_screen() == screen),
        WAIT,
    );
}

fn visible_text(app: &AppWindow, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(app, text)
        .next()
        .is_some()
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
