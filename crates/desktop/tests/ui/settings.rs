use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

use gridflow_desktop::controller::Controller;
use gridflow_desktop::files::{FakePicker, FilePicker};
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::{BANXICO_TOKEN_KEY, MemoryStore, SecretStore};
use gridflow_desktop::{AppWindow, Maintenance, Settings, StartupScreen, Theme};
use i_slint_backend_testing::AccessibleRole;
use slint::{Color, ComponentHandle, Model};
use tempfile::TempDir;

use super::common::{fill, find, has, on_ui_thread, press, visible_text, wait_for, wait_until};
use super::dashboard::books;

async fn banxico_stub() -> String {
    let router = axum::Router::new().route(
        "/v1/series/SF43718/datos/{from}/{to}",
        axum::routing::get(
            |axum::extract::Path((_, to)): axum::extract::Path<(String, String)>| async move {
                let day = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                    .unwrap()
                    .format("%d/%m/%Y")
                    .to_string();
                axum::Json(serde_json::json!({
                    "bmx": { "series": [{
                        "idSerie": "SF43718",
                        "titulo": "FIX",
                        "datos": [{ "fecha": day, "dato": "17.1234" }]
                    }] }
                }))
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    format!("http://{address}/v1")
}

fn in_view(app: &AppWindow, label: &str) {
    let button = find(app, AccessibleRole::Button, label);
    let (at, extent) = (button.absolute_position(), button.size());
    let size = app.window().size().to_logical(app.window().scale_factor());
    assert!(
        at.x >= 0.0
            && at.y >= 0.0
            && at.x + extent.width <= size.width
            && at.y + extent.height <= size.height,
        "{label} is outside the window"
    );
}

#[test]
fn owner_saves_brand_logo_and_banxico_token() {
    on_ui_thread(|| {
        let (_dir, paths, bridge) = books();
        let url = bridge.block_on(banxico_stub());
        let logos = TempDir::new().unwrap();
        let logo = logos.path().join("logo.svg");
        std::fs::write(
            &logo,
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#2E7D32"/></svg>"##,
        )
        .unwrap();
        let secrets = Arc::new(MemoryStore::new());
        let app = AppWindow::new().unwrap();
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
        let prefs = Prefs {
            mode: Some(Mode::Local {
                database: paths.default_database(),
            }),
            ..Prefs::default()
        };
        let controller = Controller::install_with_banxico_url(
            &app,
            bridge,
            paths,
            prefs,
            Some(secrets.clone()),
            Some(url),
        );
        controller.set_file_picker(Arc::new(FakePicker::new(None, Some(logo))));
        wait_for(&app, StartupScreen::Login);
        fill(&app, "User name", "daniel");
        fill(&app, "Password", "correct horse battery");
        press(&app, "Sign in");
        wait_for(&app, StartupScreen::Ready);

        press(&app, "Settings");
        wait_until(&app, |app| app.global::<Settings>().get_loaded());
        in_view(&app, "Save changes");
        let settings = app.global::<Settings>();
        assert_eq!(settings.get_base_currency(), "MXN");
        assert_eq!(settings.get_vat_rates(), "16, 8, 0");
        assert!(settings.get_local_mode());

        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 2000.0));
        fill(&app, "Primary colour", "#12345");
        assert_eq!(settings.get_errors().brand_primary, "invalid_colour");
        press(&app, "Save changes");
        assert_eq!(settings.get_errors().brand_primary, "invalid_colour");
        assert_eq!(settings.get_status(), "");

        fill(&app, "Primary colour", "#c62828");
        let red = Color::from_rgb_u8(0xC6, 0x28, 0x28);
        assert_eq!(settings.get_errors().brand_primary, "");
        assert_eq!(settings.get_preview_primary(), red);
        assert_ne!(app.global::<Theme>().get_brand_primary(), red);
        press(&app, "Save changes");
        wait_until(&app, |app| app.global::<Settings>().get_status() == "saved");
        assert_eq!(app.global::<Theme>().get_brand_primary(), red);
        assert_eq!(settings.get_brand_primary(), "#C62828");
        press(&app, "Save changes");
        assert_eq!(settings.get_status(), "unchanged");

        let long = "x".repeat(300);
        fill(&app, "Legal name", &long);
        fill(&app, "VAT rates (%)", "16, 9, 0");
        press(&app, "Save changes");
        wait_until(&app, |app| {
            !app.get_busy() && !app.global::<Settings>().get_errors().form.is_empty()
        });
        assert_eq!(settings.get_errors().form, "profile_not_saved");
        assert!(settings.get_errors().form_detail.contains("legal_name"));
        assert_eq!(settings.get_vat_rates(), "16, 9, 0");
        assert_eq!(settings.get_legal_name(), long.as_str());
        fill(&app, "Legal name", "Ferretería López S.A.");
        press(&app, "Save changes");
        wait_until(&app, |app| app.global::<Settings>().get_status() == "saved");
        assert_eq!(settings.get_errors().form, "");

        settings.set_regime_index(4);
        settings.invoke_regime_changed();
        assert!(settings.get_takes_rate() && settings.get_takes_basis());
        assert_eq!(
            find(&app, AccessibleRole::Combobox, "Regime")
                .accessible_value()
                .unwrap_or_default(),
            "Custom"
        );
        settings.set_regime_index(0);
        settings.invoke_regime_changed();
        assert!(!settings.get_takes_rate());

        press(&app, "Choose logo…");
        wait_until(&app, |app| {
            app.get_has_logo() && app.global::<Settings>().get_status() == "logo"
        });

        assert!(!settings.get_token_saved());
        fill(&app, "Banxico token", "stub-token");
        press(&app, "Save token");
        assert!(app.get_restarting());
        assert!(app.get_busy());
        assert!(has(
            &app,
            AccessibleRole::Text,
            "One moment: GridFlow is applying the change…"
        ));
        assert_eq!(settings.get_token(), "");
        assert_eq!(
            find(&app, AccessibleRole::Button, "Sales").accessible_enabled(),
            Some(false)
        );
        wait_until(&app, |app| !app.get_restarting());
        assert_eq!(settings.get_status(), "token");
        assert!(settings.get_token_saved());
        assert!(settings.get_session_only());
        assert_eq!(
            secrets.get(BANXICO_TOKEN_KEY).unwrap().as_deref(),
            Some("stub-token")
        );
        assert_eq!(
            find(&app, AccessibleRole::Button, "Sales").accessible_enabled(),
            Some(true)
        );

        wait_until(&app, |app| {
            app.global::<Settings>().get_probe_status() == "ok"
        });
        assert_eq!(settings.get_probe_rate(), "17.123400");

        press(&app, "Dashboard");
        wait_until(&app, |app| !app.get_busy());
        assert_eq!(app.get_toast_code(), "");

        drop(app);
        controller.shutdown();
    });
}

#[test]
fn backup_tab_keeps_its_footer_in_view() {
    on_ui_thread(|| {
        let (_dir, paths, bridge) = books();
        let out = TempDir::new().unwrap();
        let path = out.path().join("copia.db");
        let app = AppWindow::new().unwrap();
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
        let prefs = Prefs {
            mode: Some(Mode::Local {
                database: paths.default_database(),
            }),
            ..Prefs::default()
        };
        let controller = Controller::install(
            &app,
            bridge,
            paths,
            prefs,
            Some(Arc::new(MemoryStore::new())),
        );
        controller.set_file_picker(Arc::new(FakePicker::new(Some(path.clone()), None)));
        wait_for(&app, StartupScreen::Login);
        fill(&app, "User name", "daniel");
        fill(&app, "Password", "correct horse battery");
        press(&app, "Sign in");
        wait_for(&app, StartupScreen::Ready);

        press(&app, "Settings");
        wait_until(&app, |app| app.global::<Settings>().get_loaded());
        press(&app, "Backup and sessions");
        wait_until(&app, |app| {
            app.global::<Maintenance>().get_sessions_loaded()
        });
        in_view(&app, "Make a backup…");
        let tab = app.global::<Maintenance>();
        assert!(tab.get_show_move());
        assert!(tab.get_sessions().iter().any(|item| item.current));

        press(&app, "Make a backup…");
        wait_until(&app, |app| {
            app.global::<Maintenance>().get_backup_status() == "saved"
        });
        assert!(
            std::fs::read(&path)
                .unwrap()
                .starts_with(b"SQLite format 3\0")
        );
        assert_eq!(tab.get_backup_path(), path.display().to_string().as_str());

        let use_pg_dump =
            "This server keeps its data in PostgreSQL; back it up with `pg_dump` (see the README)";
        assert!(!visible_text(&app, use_pg_dump));
        tab.set_can_backup(false);
        assert!(visible_text(&app, use_pg_dump));
        assert!(!has(&app, AccessibleRole::Button, "Make a backup…"));

        press(&app, "General");
        in_view(&app, "Save changes");
    });
}

struct GatePicker {
    gate: Mutex<mpsc::Receiver<()>>,
    path: PathBuf,
}

impl FilePicker for GatePicker {
    fn save(&self, _suggested_name: &str) -> Option<PathBuf> {
        self.gate.lock().unwrap().recv().ok()?;
        Some(self.path.clone())
    }

    fn open_image(&self) -> Option<PathBuf> {
        None
    }

    fn open_database(&self) -> Option<PathBuf> {
        None
    }
}

#[test]
fn leaving_settings_forgets_the_typed_secrets_and_saving_waits_for_a_path() {
    on_ui_thread(|| {
        let (_dir, paths, bridge) = books();
        let out = TempDir::new().unwrap();
        let path = out.path().join("copia.db");
        let (open_gate, gate) = mpsc::channel();
        let app = AppWindow::new().unwrap();
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
        let prefs = Prefs {
            mode: Some(Mode::Local {
                database: paths.default_database(),
            }),
            ..Prefs::default()
        };
        let controller = Controller::install(
            &app,
            bridge,
            paths,
            prefs,
            Some(Arc::new(MemoryStore::new())),
        );
        controller.set_file_picker(Arc::new(GatePicker {
            gate: Mutex::new(gate),
            path: path.clone(),
        }));
        wait_for(&app, StartupScreen::Login);
        fill(&app, "User name", "daniel");
        fill(&app, "Password", "correct horse battery");
        press(&app, "Sign in");
        wait_for(&app, StartupScreen::Ready);

        press(&app, "Settings");
        wait_until(&app, |app| app.global::<Settings>().get_loaded());
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 2000.0));
        let settings = app.global::<Settings>();
        let tab = app.global::<Maintenance>();
        tab.set_pg_url("postgres://gridflow:secret@db.example/books".into());
        tab.invoke_start_move();
        assert_eq!(tab.get_move_error(), "move_not_understood");
        assert_eq!(tab.get_pg_url(), "");

        fill(&app, "Banxico token", "typed-token");
        tab.set_pg_url("postgres://gridflow:secret@db.example/books".into());
        tab.set_understood(true);
        press(&app, "Dashboard");
        assert_eq!(settings.get_token(), "");
        assert_eq!(tab.get_pg_url(), "");
        assert!(!tab.get_understood());

        press(&app, "Settings");
        wait_until(&app, |app| app.global::<Settings>().get_loaded());
        press(&app, "Backup and sessions");
        wait_until(&app, |app| {
            app.global::<Maintenance>().get_sessions_loaded()
        });
        press(&app, "Make a backup…");
        assert!(app.get_busy());
        assert_eq!(tab.get_backup_status(), "");
        open_gate.send(()).unwrap();
        wait_until(&app, |app| {
            app.global::<Maintenance>().get_backup_status() == "saved"
        });
        assert!(path.exists());

        drop(app);
        controller.shutdown();
    });
}

#[test]
fn closing_while_the_local_server_restarts_waits_then_closes() {
    on_ui_thread(|| {
        let (_dir, paths, bridge) = books();
        let url = bridge.block_on(banxico_stub());
        let app = AppWindow::new().unwrap();
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
        let prefs = Prefs {
            mode: Some(Mode::Local {
                database: paths.default_database(),
            }),
            ..Prefs::default()
        };
        let controller = Controller::install_with_banxico_url(
            &app,
            bridge,
            paths,
            prefs,
            Some(Arc::new(MemoryStore::new())),
            Some(url),
        );
        wait_for(&app, StartupScreen::Login);
        fill(&app, "User name", "daniel");
        fill(&app, "Password", "correct horse battery");
        press(&app, "Sign in");
        wait_for(&app, StartupScreen::Ready);

        app.window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        assert!(!app.window().is_visible());
        app.show().unwrap();

        press(&app, "Settings");
        wait_until(&app, |app| app.global::<Settings>().get_loaded());
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 2000.0));
        fill(&app, "Banxico token", "stub-token");
        press(&app, "Save token");
        assert!(app.get_restarting());
        app.window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        assert!(app.window().is_visible());
        assert_eq!(app.get_toast_code(), "wait_to_close");
        wait_until(&app, |app| !app.get_restarting());
        assert!(!app.window().is_visible());

        drop(app);
        controller.shutdown();
    });
}
