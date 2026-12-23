use gridflow_desktop::{
    AppWindow, Credits, Documents, FixedAssets, Orders, Reports, Settlements, StartupScreen,
};
use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use slint::ComponentHandle;

use super::common::{on_ui_thread, rect};

type Rect = (f32, f32, f32, f32);

fn elements(app: &AppWindow, role: AccessibleRole) -> Vec<(String, Rect)> {
    ElementQuery::from_root(app)
        .match_accessible_role(role)
        .find_all()
        .iter()
        .map(|element| {
            let label = element.accessible_label().unwrap_or_default();
            (label.to_string(), rect(element))
        })
        .collect()
}

fn misplaced(app: &AppWindow, place: &str) -> Vec<String> {
    let mut inputs = elements(app, AccessibleRole::TextInput);
    inputs.extend(elements(app, AccessibleRole::Combobox));
    let buttons = elements(app, AccessibleRole::Button);
    let beside = buttons
        .iter()
        .filter(|(label, _)| label == "Calendar" || label.starts_with("Help: "));
    let mut problems = Vec::new();
    for (label, at) in beside {
        let height = at.3 - at.1;
        let off = inputs.iter().find(|(_, input)| {
            let beside = input.1 < at.3 && input.3 > at.1;
            beside && ((input.1 + input.3) - (at.1 + at.3)).abs() > 6.0
        });
        let wide = label != "Calendar" && at.2 - at.0 > 40.0;
        if height > 40.0 || wide || off.is_some() {
            problems.push(format!("{place}: {label} at {at:?}, beside {off:?}"));
        }
    }
    problems
}

#[test]
fn buttons_beside_fields_keep_their_size_and_line() {
    on_ui_thread(|| {
        let app = AppWindow::new().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 1600.0));
        app.set_screen(StartupScreen::Ready);
        app.set_can_write(true);
        app.set_can_administer(true);
        app.show().unwrap();
        let documents = app.global::<Documents>();
        let assets = app.global::<FixedAssets>();
        let settlements = app.global::<Settlements>();
        let reports = app.global::<Reports>();
        app.global::<Orders>().set_loaded(true);
        settlements.set_mode("collection".into());
        settlements.set_show_rate(true);
        reports.set_topic("receivables".into());
        reports.set_point_in_time(true);
        let mut problems = Vec::new();
        for error in ["", "required"] {
            let mut errors = documents.get_errors();
            errors.date = error.into();
            errors.rate = error.into();
            errors.due_date = error.into();
            documents.set_errors(errors);
            let mut errors = assets.get_errors();
            errors.date = error.into();
            errors.name = error.into();
            errors.subtotal = error.into();
            errors.amount = error.into();
            assets.set_errors(errors);
            let mut errors = settlements.get_errors();
            errors.date = error.into();
            errors.rate = error.into();
            settlements.set_errors(errors);
            let mut errors = reports.get_errors();
            errors.from = error.into();
            errors.as_of = error.into();
            errors.year = error.into();
            reports.set_errors(errors);
            for screen in [
                "sales",
                "adjustments",
                "settlements",
                "fixed_assets",
                "production",
                "opening",
                "operations",
                "reports",
            ] {
                app.set_current_screen(screen.into());
                for other in [false, true] {
                    documents.set_foreign(other);
                    documents.set_cash(other);
                    assets.set_foreign(other);
                    assets.set_disposing(other);
                    assets.set_cash(false);
                    reports.set_period_index(if other { 3 } else { 0 });
                    let place = format!("{screen} {error} {other}");
                    problems.extend(misplaced(&app, &place));
                }
            }
            app.set_current_screen("sales".into());
            let credits = app.global::<Credits>();
            credits.set_mode("return".into());
            let mut errors = credits.get_errors();
            errors.date = error.into();
            credits.set_errors(errors);
            problems.extend(misplaced(&app, &format!("return {error}")));
            credits.set_mode("".into());
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        app.hide().unwrap();
    });
}
