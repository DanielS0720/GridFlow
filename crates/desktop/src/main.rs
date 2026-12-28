#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::{Command, ExitCode};
use std::sync::{Arc, Mutex};

use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::log_file::{LOG_FILE, MAX_LOG_BYTES, RotatingFile};
use gridflow_desktop::paths::{AppPaths, PathsError};
use gridflow_desktop::prefs::{Prefs, initial_language, os_locale};
use gridflow_desktop::{
    AppWindow, RENDERER_ENV, RendererChoice, RunError, StartupScreen, renderer_choice,
    select_backend, self_check, set_language,
};
use tracing_subscriber::EnvFilter;

/// Set on the process that `main` restarts with the software renderer, so that it never
/// restarts again.
const RELAUNCHED_ENV: &str = "GRIDFLOW_RENDERER_RELAUNCHED";

fn main() -> ExitCode {
    // First of all: the installer and the updater start this program with their own arguments and
    // wait for it to end.
    gridflow_desktop::update::run_velopack_app();
    // Before anything touches the data folder, the log, the keyring or the window system.
    if let Some(request) = self_check::requested(std::env::args_os()) {
        return self_check::run(&request);
    }
    let paths = AppPaths::from_os().and_then(|paths| paths.ensure().map(|()| paths));
    let has_log_file = init_tracing(paths.as_ref().ok());
    let prefs = paths.as_ref().map(Prefs::load).unwrap_or_default();
    let env = std::env::var(RENDERER_ENV).ok();
    let choice = renderer_choice(prefs.gpu_renderer, env.as_deref());
    if let Err(err) = select_backend(choice) {
        tracing::error!(%err, "no window system is available");
        eprintln!("gridflow: no window system is available: {err}");
        return ExitCode::FAILURE;
    }
    #[cfg(target_os = "macos")]
    gridflow_desktop::mac_quit::install();
    // Linux finds the name and the icon of a window in the `gridflow.desktop` of the packages.
    let _ = slint::set_xdg_app_id("gridflow");
    match open_and_run(paths, prefs, has_log_file) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err)
            if !err.rendered
                && choice == RendererChoice::FemtoVgThenSoftware
                && std::env::var_os(RELAUNCHED_ENV).is_none() =>
        {
            // On Linux and macOS, a missing OpenGL shows only when the window is mapped, inside
            // the event loop, and the backend cannot change renderer any more: start again with
            // the software renderer. Only before the first frame: an error later in the session
            // is not a renderer problem and must not restart the app. By now this process has
            // released the data folder lock and stopped its local server.
            tracing::warn!(%err, "the OpenGL renderer failed; restarting with the software renderer");
            relaunch_with_software_renderer()
        }
        Err(err) => {
            tracing::error!(%err, "the window failed");
            eprintln!("gridflow: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Logs to stderr in debug builds; release builds have no console, so they append to
/// `gridflow.log` in the data folder (stderr when it cannot be opened). `RUST_LOG` overrides the
/// `info` level, and turns on the messages of Velopack, which have paths with the user's name.
/// Returns whether the log goes to the file.
fn init_tracing(paths: Option<&AppPaths>) -> bool {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,velopack=off"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let file = if cfg!(debug_assertions) {
        None
    } else {
        paths.and_then(|paths| {
            RotatingFile::open(&paths.data_dir.join(LOG_FILE), MAX_LOG_BYTES).ok()
        })
    };
    let has_log_file = file.is_some();
    let _ = match file {
        Some(file) => builder
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .try_init(),
        None => builder.with_writer(std::io::stderr).try_init(),
    };
    has_log_file
}

/// Opens the window and runs the app until it closes. `Ok(false)` means the app could not work
/// and said why on screen (the data folder is in use or unusable).
///
/// The data folder lock is taken here, in the process that shows the window, and released before
/// this returns (by [`Controller::finish`]), so a restart with the software renderer can take it.
fn open_and_run(
    paths: Result<AppPaths, PathsError>,
    prefs: Prefs,
    has_log_file: bool,
) -> Result<bool, RunError> {
    let app = AppWindow::new().map_err(|error| RunError {
        error,
        rendered: false,
    })?;
    app.set_has_log_file(has_log_file);
    let language = prefs
        .language
        .clone()
        .unwrap_or_else(|| initial_language(os_locale().as_deref()).to_owned());
    set_language(&language);
    app.set_language(if language == "es" { "es" } else { "en" }.into());
    let locked = paths.and_then(|paths| paths.lock().map(|lock| (paths, lock)));
    let (paths, lock) = match locked {
        Ok(locked) => locked,
        Err(error) => {
            tracing::error!(
                error = error.without_path(),
                "the data folder cannot be used"
            );
            let code = match error {
                PathsError::AlreadyRunning => "already_running",
                _ => "paths",
            };
            show_fatal(&app, code, &error.to_string());
            return gridflow_desktop::run(&app).map(|()| false);
        }
    };
    let bridge = match Bridge::new() {
        Ok(bridge) => Arc::new(bridge),
        Err(error) => {
            tracing::error!(%error, "the background runtime could not start");
            show_fatal(&app, "runtime", &error.to_string());
            return gridflow_desktop::run(&app).map(|()| false);
        }
    };
    let controller = Controller::install(&app, bridge, paths, prefs, None);
    controller.keep_lock(lock);
    controller.start_updates();
    #[cfg(target_os = "macos")]
    ask_before_macos_ends_it(&app, &controller);
    let result = gridflow_desktop::run(&app);
    controller.finish();
    if controller.update_started() {
        // The updater waits for this process, and not for long: nothing that still runs in the
        // background may keep it alive.
        std::process::exit(0);
    }
    result.map(|()| true)
}

/// Cmd+Q, Quit in the Dock and the end of the session follow the rule of the close button. macOS ends
/// the process without coming back to [`open_and_run`], so the last steps are done here.
#[cfg(target_os = "macos")]
fn ask_before_macos_ends_it(app: &AppWindow, controller: &Controller) {
    use slint::ComponentHandle;

    let window = app.as_weak();
    let controller = controller.clone();
    gridflow_desktop::mac_quit::set_rule(move || {
        let may_end = controller.request_close();
        if may_end {
            controller.finish();
        } else {
            // The question, or why it has to wait, is in the window.
            if let Some(app) = window.upgrade() {
                app.window().set_minimized(false);
            }
            gridflow_desktop::mac_quit::come_to_front();
        }
        may_end
    });
}

fn show_fatal(app: &AppWindow, code: &str, detail: &str) {
    app.set_fatal_code(code.into());
    app.set_fatal_detail(detail.into());
    app.set_screen(StartupScreen::Fatal);
    app.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
}

fn relaunch_with_software_renderer() -> ExitCode {
    let status = std::env::current_exe().and_then(|exe| {
        Command::new(exe)
            .args(std::env::args_os().skip(1))
            .env(RENDERER_ENV, "software")
            .env(RELAUNCHED_ENV, "1")
            .status()
    });
    match status {
        Ok(status) => match status.code() {
            Some(0) => ExitCode::SUCCESS,
            Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
            None => ExitCode::FAILURE,
        },
        Err(err) => {
            tracing::error!(%err, "could not restart");
            eprintln!("gridflow: could not restart: {err}");
            ExitCode::FAILURE
        }
    }
}
