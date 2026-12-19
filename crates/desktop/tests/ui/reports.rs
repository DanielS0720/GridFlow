use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gridflow_desktop::controller::Controller;
use gridflow_desktop::files::{FakePicker, FilePicker};
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{AppWindow, Reports, StartupScreen};
use i_slint_backend_testing::AccessibleRole;
use slint::{ComponentHandle, Model};
use tempfile::TempDir;

use super::common::{fill, find, has, on_ui_thread, press, run_until, wait_for};
use super::dashboard::{books, wait_until};

#[test]
fn report_shows_and_its_pdf_is_saved() {
    on_ui_thread(|| {
        let (_dir, paths, bridge) = books();
        let saved = TempDir::new().unwrap();
        let path = saved.path().join("estado.pdf");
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

        press(&app, "Reports");
        wait_until(&app, |app| app.global::<Reports>().get_loaded());
        let reports = app.global::<Reports>();
        assert_eq!(reports.get_title(), "Estado de resultados");
        assert_eq!(reports.get_kpis().row_data(0).unwrap().amount, "$1,000.00");
        assert!(has(&app, AccessibleRole::Image, "Flow diagram"));
        wait_until(&app, |app| {
            app.global::<Reports>().get_bands().row_count() > 0
        });

        let size = app.window().size().to_logical(app.window().scale_factor());
        for label in ["Show report", "Download PDF", "Download all reports (PDF)"] {
            let button = find(&app, AccessibleRole::Button, label);
            let (at, extent) = (button.absolute_position(), button.size());
            assert!(
                at.x >= 0.0
                    && at.y >= 0.0
                    && at.x + extent.width <= size.width
                    && at.y + extent.height <= size.height,
                "{label} is outside the window"
            );
        }

        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 1600.0));
        wait_until(&app, |app| {
            has(app, AccessibleRole::Table, "Estado de resultados")
        });

        press(&app, "Download PDF");
        wait_until(&app, |app| app.global::<Reports>().get_saved_path() != "");
        assert_eq!(reports.get_saved_path(), path.display().to_string());
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"));

        reports.set_report_index(4);
        reports.invoke_report_changed();
        wait_until(&app, |app| {
            app.global::<Reports>().get_title() == "Inventario"
        });
        assert!(reports.get_point_in_time());
        assert_eq!(
            find(&app, AccessibleRole::Combobox, "Report")
                .accessible_value()
                .unwrap_or_default(),
            "Inventory"
        );

        reports.set_language_index(2);
        reports.invoke_show();
        wait_until(&app, |app| {
            app.global::<Reports>().get_title() == "Inventory"
        });

        reports.set_period_index(1);
        reports.set_quarter_index(4);
        reports.invoke_show();
        assert_eq!(reports.get_errors().quarter, "out_of_range");

        drop(app);
        controller.shutdown();
    });
}

struct GatedPicker {
    path: PathBuf,
    calls: AtomicUsize,
    gate: Mutex<Receiver<()>>,
}

impl GatedPicker {
    fn new(path: PathBuf) -> (Arc<GatedPicker>, Sender<()>) {
        let (open, gate) = channel();
        let picker = GatedPicker {
            path,
            calls: AtomicUsize::new(0),
            gate: Mutex::new(gate),
        };
        (Arc::new(picker), open)
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl FilePicker for GatedPicker {
    fn save(&self, _: &str) -> Option<PathBuf> {
        self.calls.fetch_add(1, Ordering::SeqCst);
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

fn sign_in_to_reports(app: &AppWindow) {
    fill(app, "User name", "daniel");
    fill(app, "Password", "correct horse battery");
    press(app, "Sign in");
    wait_for(app, StartupScreen::Ready);
    press(app, "Reports");
    wait_until(app, |app| app.global::<Reports>().get_loaded());
}

#[test]
fn one_save_dialog_at_a_time_even_across_sign_out() {
    on_ui_thread(|| {
        let (_dir, paths, bridge) = books();
        let saved = TempDir::new().unwrap();
        let (picker, open) = GatedPicker::new(saved.path().join("estado.pdf"));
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
        controller.set_file_picker(picker.clone());
        wait_for(&app, StartupScreen::Login);
        sign_in_to_reports(&app);

        let reports = app.global::<Reports>();
        reports.invoke_download_pdf();
        let asked = picker.clone();
        wait_until(&app, move |_| asked.calls() == 1);

        press(&app, "Sign out");
        wait_for(&app, StartupScreen::Login);
        assert!(reports.get_downloading());
        sign_in_to_reports(&app);
        assert!(reports.get_downloading());
        reports.invoke_download_pdf();
        let until = Instant::now() + Duration::from_millis(300);
        run_until(move || Instant::now() >= until, Duration::from_secs(5));
        assert_eq!(picker.calls(), 1);

        open.send(()).unwrap();
        wait_until(&app, |app| !app.global::<Reports>().get_downloading());
        assert_eq!(reports.get_saved_path(), "");
        reports.invoke_download_pdf();
        let asked = picker.clone();
        wait_until(&app, move |_| asked.calls() == 2);
        open.send(()).unwrap();
        wait_until(&app, |app| app.global::<Reports>().get_saved_path() != "");

        drop(app);
        controller.shutdown();
    });
}
