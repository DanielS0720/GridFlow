use std::path::Path;

use gridflow_desktop::{AppWindow, Theme, about_window};
use slint::ComponentHandle;
use slint::language::ColorScheme;
use slint::private_unstable_api::re_exports::WindowInner;

use super::common::on_ui_thread;

fn set_system(window: &slint::Window, scheme: ColorScheme) {
    WindowInner::from_pub(window)
        .context()
        .set_color_scheme(scheme);
}

#[test]
fn every_window_stays_light_on_a_dark_system() {
    on_ui_thread(|| {
        let before = AppWindow::new().unwrap();
        set_system(before.window(), ColorScheme::Dark);
        let app = AppWindow::new().unwrap();
        let about = about_window().unwrap();
        let schemes = [
            before.global::<Theme>().get_widget_scheme(),
            app.global::<Theme>().get_widget_scheme(),
            about.global::<Theme>().get_widget_scheme(),
        ];
        set_system(before.window(), ColorScheme::Unknown);
        assert_eq!(schemes, [ColorScheme::Light; 3]);
    });
}

#[test]
fn only_the_light_window_inherits_window() {
    fn windows(dir: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                windows(&path, found);
            } else if path.extension().is_some_and(|end| end == "slint") {
                let source = std::fs::read_to_string(&path).unwrap();
                found.extend(
                    source
                        .lines()
                        .filter(|line| {
                            line.contains("inherits Window") || line.contains("inherits Dialog")
                        })
                        .map(str::to_owned),
                );
            }
        }
    }
    let mut found = Vec::new();
    windows(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("ui"),
        &mut found,
    );
    assert_eq!(found, ["export component LightWindow inherits Window {"]);
}
