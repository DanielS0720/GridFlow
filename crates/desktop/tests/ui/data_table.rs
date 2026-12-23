use gridflow_desktop::{AppWindow, StartupScreen};
use i_slint_backend_testing::AccessibleRole;
use slint::ComponentHandle;

use super::common::{find, on_ui_thread, rect};

#[test]
fn the_text_of_an_empty_list_stays_above_the_buttons() {
    on_ui_thread(|| {
        let app = AppWindow::new().unwrap();
        app.set_screen(StartupScreen::Ready);
        app.set_can_write(true);
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));

        app.set_current_screen("sales".into());
        let text = rect(&find(&app, AccessibleRole::Text, "No sales recorded yet."));
        let button = rect(&find(&app, AccessibleRole::Button, "Customer return"));
        assert!(text.3 <= button.1, "{text:?} {button:?}");

        app.set_current_screen("settlements".into());
        let text = rect(&find(&app, AccessibleRole::Text, "Nothing recorded yet."));
        assert!(text.3 <= 720.0, "{text:?}");
        app.hide().unwrap();
    });
}
