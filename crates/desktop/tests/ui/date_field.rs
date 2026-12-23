use gridflow_desktop::{AppWindow, Orders, StartupScreen};
use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use slint::ComponentHandle;

use super::common::{find, on_ui_thread, rect};

fn labels_above(app: &AppWindow, label: &str) -> usize {
    let (left, top, _, _) = rect(&find(app, AccessibleRole::TextInput, label));
    ElementQuery::from_root(app)
        .match_accessible_role(AccessibleRole::Text)
        .match_accessible_label(label)
        .find_all()
        .iter()
        .map(rect)
        .filter(|text| (text.0 - left).abs() < 20.0 && text.3 <= top + 1.0 && text.3 > top - 60.0)
        .count()
}

#[test]
fn date_fields_show_their_label_once() {
    on_ui_thread(|| {
        let app = AppWindow::new().unwrap();
        app.set_screen(StartupScreen::Ready);
        app.set_can_write(true);
        app.set_can_administer(true);
        app.show().unwrap();

        app.set_current_screen("operations".into());
        assert_eq!(labels_above(&app, "From"), 1);
        assert_eq!(labels_above(&app, "To"), 1);

        app.set_current_screen("production".into());
        app.global::<Orders>().set_loaded(true);
        assert_eq!(labels_above(&app, "Date"), 1);
        app.hide().unwrap();
    });
}
