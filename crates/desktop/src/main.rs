#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::{Command, ExitCode};

use gridflow_desktop::{RENDERER_ENV, RendererChoice, renderer_choice, select_backend};

/// Set on the process that `main` restarts with the software renderer, so that it never
/// restarts again.
const RELAUNCHED_ENV: &str = "GRIDFLOW_RENDERER_RELAUNCHED";

fn main() -> ExitCode {
    let env = std::env::var(RENDERER_ENV).ok();
    let choice = renderer_choice(false, env.as_deref());
    if let Err(err) = select_backend(choice) {
        eprintln!("gridflow: no window system is available: {err}");
        return ExitCode::FAILURE;
    }
    match gridflow_desktop::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err)
            if !err.rendered
                && choice == RendererChoice::FemtoVgThenSoftware
                && std::env::var_os(RELAUNCHED_ENV).is_none() =>
        {
            // On Linux and macOS, a missing OpenGL shows only when the window is mapped, inside
            // the event loop, and the backend cannot change renderer any more: start again with
            // the software renderer. Only before the first frame: an error later in the session
            // is not a renderer problem and must not restart the app.
            eprintln!(
                "gridflow: the OpenGL renderer failed ({err}); restarting with the software renderer"
            );
            relaunch_with_software_renderer()
        }
        Err(err) => {
            eprintln!("gridflow: {err}");
            ExitCode::FAILURE
        }
    }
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
            eprintln!("gridflow: could not restart: {err}");
            ExitCode::FAILURE
        }
    }
}
