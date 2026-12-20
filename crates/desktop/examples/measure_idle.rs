//! Drives the real window for the memory measurement of Task 33 (D9), without a human.
//!
//! `measure_idle <dir> <password> [--stage start|login|dashboard] [--sankey-size WxH]
//! [--screenshot <png>]` opens the app over `<dir>` (made by `seed_demo`) with the renderer
//! `main` would pick (`GRIDFLOW_RENDERER=software` forces the software one), signs in as `demo`
//! through the controller, opens the dashboard as a click in the menu would, and then stays
//! idle until the window is closed, so a script can sample its memory. It prints `pid=<n>` and
//! `stage=<name>` lines to stdout as it goes; with `GRIDFLOW_TRACE_TIMING=1` the dashboard prints
//! its timings to stderr. `--stage` stops earlier: `start` at the sign-in screen, `login` signed
//! in on the categories screen. `--sankey-size` resizes the window until the Sankey widget has
//! that size (its timing is `dashboard_resize_ms`); `--screenshot` (debug builds only: it finds
//! the widget through Slint's debug info) then saves the widget's pixels as a PNG, the API's
//! `sankey.png` of the same month next to it (`<name>.api.png`), and closes the app.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gridflow_api::reports::i18n::Lang;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::controller::dashboard::month_query;
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::Prefs;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{
    AppWindow, Dashboard, RENDERER_ENV, StartupScreen, renderer_choice, select_backend,
    set_language,
};
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use slint::{ComponentHandle, Model};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Start,
    Login,
    Dashboard,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    WaitLogin,
    WaitShell,
    WaitDashboard,
    WaitSize(u32),
    Capture(u32),
    Idle,
}

struct Args {
    dir: PathBuf,
    password: String,
    stage: Stage,
    sankey_size: Option<(f32, f32)>,
    screenshot: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("missing <dir>")?.into();
    let password = args.next().ok_or("missing <password>")?;
    let mut parsed = Args {
        dir,
        password,
        stage: Stage::Dashboard,
        sankey_size: None,
        screenshot: None,
    };
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--stage" => {
                parsed.stage = match value.as_str() {
                    "start" => Stage::Start,
                    "login" => Stage::Login,
                    "dashboard" => Stage::Dashboard,
                    _ => return Err(format!("unknown stage {value}")),
                }
            }
            "--sankey-size" => {
                let (w, h) = value.split_once('x').ok_or("size is WxH")?;
                let w = w.parse().map_err(|_| "bad width")?;
                let h = h.parse().map_err(|_| "bad height")?;
                parsed.sankey_size = Some((w, h));
            }
            "--screenshot" => parsed.screenshot = Some(value.into()),
            _ => return Err(format!("unknown flag {flag}")),
        }
    }
    Ok(parsed)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("measure_idle: {error}");
            return ExitCode::from(2);
        }
    };
    println!("pid={}", std::process::id());
    let paths = AppPaths::at(&args.dir);
    let _lock = match paths.ensure().and_then(|()| paths.lock()) {
        Ok(lock) => lock,
        Err(error) => {
            eprintln!("measure_idle: {error}");
            return ExitCode::FAILURE;
        }
    };
    let prefs = Prefs::load(&paths);
    let env = std::env::var(RENDERER_ENV).ok();
    if let Err(error) = select_backend(renderer_choice(prefs.software_renderer, env.as_deref())) {
        eprintln!("measure_idle: {error}");
        return ExitCode::FAILURE;
    }
    let app = AppWindow::new().expect("the window opens");
    set_language("es");
    app.set_language("es".into());
    let bridge = Arc::new(Bridge::new().expect("the runtime starts"));
    let controller = Controller::install(
        &app,
        bridge.clone(),
        paths,
        prefs,
        Some(Arc::new(MemoryStore::new())),
    );
    let phase = Rc::new(Cell::new(Phase::WaitLogin));
    let failed = Rc::new(RefCell::new(None::<String>));
    let timer = slint::Timer::default();
    let weak = app.as_weak();
    let (phase_in, failed_in) = (phase.clone(), failed.clone());
    let (controller_in, bridge_in) = (controller.clone(), bridge.clone());
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            match step(&app, &args, &controller_in, &bridge_in, phase_in.get()) {
                Ok(next) => phase_in.set(next),
                Err(error) => {
                    *failed_in.borrow_mut() = Some(error);
                    let _ = slint::quit_event_loop();
                }
            }
        },
    );
    let result = gridflow_desktop::run(&app);
    drop(timer);
    controller.shutdown();
    if let Some(error) = failed.borrow().as_ref() {
        eprintln!("measure_idle: {error}");
        return ExitCode::FAILURE;
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("measure_idle: {error}");
            ExitCode::FAILURE
        }
    }
}

fn sankey(app: &AppWindow) -> Option<ElementHandle> {
    ElementQuery::from_root(app)
        .match_descendants()
        .match_accessible_role(AccessibleRole::Image)
        .find_all()
        .into_iter()
        .max_by(|a, b| {
            let area = |e: &ElementHandle| e.size().width * e.size().height;
            area(a).total_cmp(&area(b))
        })
}

fn step(
    app: &AppWindow,
    args: &Args,
    controller: &Controller,
    bridge: &Bridge,
    phase: Phase,
) -> Result<Phase, String> {
    let dashboard = app.global::<Dashboard>();
    Ok(match phase {
        Phase::WaitLogin => {
            match app.get_screen() {
                StartupScreen::Login => {}
                StartupScreen::Fatal | StartupScreen::Unreachable | StartupScreen::Incompatible => {
                    return Err(format!("the app stopped at {:?}", app.get_screen()));
                }
                _ => return Ok(phase),
            }
            println!("stage=start");
            if args.stage == Stage::Start {
                return Ok(Phase::Idle);
            }
            app.set_current_screen("categories".into());
            app.set_login_username("demo".into());
            app.set_login_password(args.password.as_str().into());
            app.invoke_submit_login();
            Phase::WaitShell
        }
        Phase::WaitShell => {
            if app.get_screen() != StartupScreen::Ready {
                if !app.get_login_error_code().is_empty() {
                    return Err(format!("sign-in failed: {}", app.get_login_error_code()));
                }
                return Ok(phase);
            }
            println!("stage=login");
            if args.stage == Stage::Login {
                return Ok(Phase::Idle);
            }
            app.set_current_screen("dashboard".into());
            app.invoke_navigate("dashboard".into());
            Phase::WaitDashboard
        }
        Phase::WaitDashboard => {
            if !dashboard.get_loaded() || dashboard.get_bands().row_count() == 0 {
                return Ok(phase);
            }
            println!("stage=dashboard");
            match args.sankey_size {
                Some(_) => Phase::WaitSize(0),
                None => Phase::Idle,
            }
        }
        Phase::WaitSize(tries) => {
            let (want_w, want_h) = args.sankey_size.unwrap_or_default();
            let scene = (dashboard.get_scene_width(), dashboard.get_scene_height());
            if scene == (want_w, want_h) {
                println!("stage=sized");
                return Ok(match args.screenshot {
                    Some(_) => Phase::Capture(0),
                    None => Phase::Idle,
                });
            }
            if tries > 200 {
                return Err(format!("the Sankey stays at {}x{}", scene.0, scene.1));
            }
            if tries % 10 == 0 {
                let window = app.window().size().to_logical(app.window().scale_factor());
                app.window().set_size(slint::LogicalSize::new(
                    window.width + want_w - scene.0,
                    window.height + want_h - scene.1,
                ));
            }
            Phase::WaitSize(tries + 1)
        }
        Phase::Capture(ticks) if ticks < 20 => Phase::Capture(ticks + 1),
        Phase::Capture(_) => {
            let element = sankey(app).ok_or("no Sankey found: --screenshot needs a debug build")?;
            let scale = app.window().scale_factor();
            let at = element.absolute_position();
            let size = element.size();
            let shot = app
                .window()
                .take_snapshot()
                .map_err(|error| format!("snapshot: {error}"))?;
            let (x, y) = ((at.x * scale) as u32, (at.y * scale) as u32);
            let (w, h) = ((size.width * scale) as u32, (size.height * scale) as u32);
            let image =
                image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec())
                    .ok_or("bad snapshot")?;
            let crop = image::imageops::crop_imm(&image, x, y, w, h).to_image();
            let file = args.screenshot.as_ref().ok_or("no screenshot path")?;
            crop.save(file).map_err(|error| format!("save: {error}"))?;
            println!("screenshot={} {}x{} scale={scale}", file.display(), w, h);
            let client = controller.client().ok_or("not signed in")?;
            let api_file = file.with_extension("api.png");
            let query = month_query(chrono::Local::now().date_naive(), Lang::Es);
            bridge.spawn_ui(
                async move { client.sankey_png(&query, 1).await },
                move |result| {
                    match result.map(|download| std::fs::write(&api_file, download.bytes)) {
                        Ok(Ok(())) => println!("api_png={}", api_file.display()),
                        Ok(Err(error)) => eprintln!("measure_idle: {error}"),
                        Err(error) => eprintln!("measure_idle: {error}"),
                    }
                    let _ = slint::quit_event_loop();
                },
            );
            Phase::Idle
        }
        Phase::Idle => Phase::Idle,
    })
}
