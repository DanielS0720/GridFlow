//! The GridFlow desktop app: the Slint UI and the Rust code around it.

slint::include_modules!();

pub mod bridge;
pub mod controller;
pub mod embedded;
pub mod files;
pub mod help;
pub mod log_file;
#[cfg(target_os = "macos")]
pub mod mac_quit;
pub mod paths;
pub mod prefs;
pub mod sankey_view;
pub mod secrets;
pub mod self_check;
pub mod update;

// The UI tests' event loop helpers, for the unit tests that drive a private part of a `Controller`.
#[cfg(test)]
extern crate self as gridflow_desktop;
#[cfg(test)]
#[allow(dead_code)]
#[path = "../tests/ui/common.rs"]
mod ui_common;
#[cfg(test)]
#[path = "../tests/ui/proxy.rs"]
mod ui_proxy;

/// The environment variable that forces a renderer: `GRIDFLOW_RENDERER=software` or `=femtovg`.
pub const RENDERER_ENV: &str = "GRIDFLOW_RENDERER";

/// Which renderer draws the window (owner decisions D1-A and D9-A).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RendererChoice {
    /// FemtoVG over OpenGL ("GPU acceleration"), and the software renderer when OpenGL is
    /// missing.
    FemtoVgThenSoftware,
    /// The software renderer: the default.
    Software,
}

/// The renderer to use. `GRIDFLOW_RENDERER=software` or `=femtovg` wins; otherwise FemtoVG (with
/// its fallback) when the user turned GPU acceleration on in the preferences, and the software
/// renderer by default. The owner chose software by default (D9-A, 2026-12-19): idle memory with
/// the dashboard open measured 46 MB (Windows) and 60 MB (Linux), against 105 to 184 MB with
/// FemtoVG, most of it the OpenGL driver's (Task 33).
pub fn renderer_choice(gpu_pref: bool, env: Option<&str>) -> RendererChoice {
    let env = env.map(str::trim);
    if env.is_some_and(|value| value.eq_ignore_ascii_case("software")) {
        RendererChoice::Software
    } else if env.is_some_and(|value| value.eq_ignore_ascii_case("femtovg")) || gpu_pref {
        RendererChoice::FemtoVgThenSoftware
    } else {
        RendererChoice::Software
    }
}

/// Selects the winit backend with the chosen renderer. Must run before any window exists.
///
/// With [`RendererChoice::FemtoVgThenSoftware`], a failure to set up FemtoVG falls back to the
/// software renderer. Slint itself already falls back when a window cannot get an OpenGL
/// renderer on Windows; on Linux and macOS a missing OpenGL only shows when the window is
/// mapped, so `main` restarts the app once with the software renderer in that case.
pub fn select_backend(choice: RendererChoice) -> Result<(), slint::PlatformError> {
    let select = |renderer: &str| {
        slint::BackendSelector::new()
            .backend_name("winit".to_owned())
            .renderer_name(renderer.to_owned())
            .select()
    };
    match choice {
        RendererChoice::Software => select("software"),
        RendererChoice::FemtoVgThenSoftware => select("femtovg").or_else(|_| select("software")),
    }
}

/// Switches the UI language at runtime: `"es"` selects Spanish, anything else English (the
/// language of the source texts).
pub fn set_language(code: &str) {
    let language = if code == "es" { "es" } else { "" };
    // This only fails before the first component exists or when the language was not bundled;
    // either way the UI keeps its current language, which is the right outcome.
    let _ = slint::select_bundled_translation(language);
}

/// The About window, with the app version filled in.
pub fn about_window() -> Result<AboutWindow, slint::PlatformError> {
    let about = AboutWindow::new()?;
    about.set_version(env!("CARGO_PKG_VERSION").into());
    Ok(about)
}

/// Why [`run`] stopped with an error.
#[derive(Debug)]
pub struct RunError {
    /// The error from Slint.
    pub error: slint::PlatformError,
    /// Whether the window had drawn at least one frame before the error. When it had not, the
    /// renderer most likely could not start (for example no OpenGL on Linux or macOS).
    pub rendered: bool,
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for RunError {}

static FRAMES_OBSERVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether [`run`] is told when a frame was drawn (FemtoVG is; the software renderer is not).
pub(crate) fn frames_observed() -> bool {
    FRAMES_OBSERVED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Shows `app` and runs the event loop until the window closes.
pub fn run(app: &AppWindow) -> Result<(), RunError> {
    use slint::ComponentHandle;
    use std::cell::Cell;
    use std::rc::Rc;

    let rendered = Rc::new(Cell::new(false));
    let seen = rendered.clone();
    // The software renderer has no rendering notifier; it needs no OpenGL, so an error from it is
    // never a renderer start-up failure and `rendered` stays meaningful only for FemtoVG.
    let notifier = app.window().set_rendering_notifier(move |state, _| {
        if matches!(
            state,
            slint::RenderingState::RenderingSetup | slint::RenderingState::AfterRendering
        ) {
            seen.set(true);
        }
        if matches!(state, slint::RenderingState::AfterRendering) {
            controller::dashboard::frame_rendered();
        }
    });
    if notifier.is_err() {
        rendered.set(true);
    }
    FRAMES_OBSERVED.store(notifier.is_ok(), std::sync::atomic::Ordering::Relaxed);
    app.run().map_err(|error| RunError {
        error,
        rendered: rendered.get(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_choice_rules() {
        use RendererChoice::{FemtoVgThenSoftware as Gpu, Software};
        assert_eq!(renderer_choice(false, None), Software);
        assert_eq!(renderer_choice(true, None), Gpu);
        assert_eq!(renderer_choice(false, Some("")), Software);
        assert_eq!(renderer_choice(true, Some("")), Gpu);
        assert_eq!(renderer_choice(false, Some("femtovg")), Gpu);
        assert_eq!(renderer_choice(false, Some(" FemtoVG ")), Gpu);
        assert_eq!(renderer_choice(true, Some("software")), Software);
        assert_eq!(renderer_choice(true, Some(" Software ")), Software);
        assert_eq!(renderer_choice(false, Some("vulkan")), Software);
    }

    #[test]
    fn default_prefs_draw_with_the_software_renderer() {
        let prefs = crate::prefs::Prefs::default();
        assert!(!prefs.gpu_renderer);
        assert_eq!(
            renderer_choice(prefs.gpu_renderer, None),
            RendererChoice::Software
        );
    }
}
