use i_slint_backend_testing::ElementHandle;

use super::common::on_ui_thread;

#[test]
fn about_shows_made_with_slint() {
    on_ui_thread(|| {
        let about = gridflow_desktop::about_window().expect("the about window opens");
        assert_eq!(
            ElementHandle::find_by_element_type_name(&about, "AboutSlint").count(),
            1
        );
        let version = ElementHandle::find_by_element_id(&about, "AboutWindow::version")
            .next()
            .expect("the version text exists");
        assert_eq!(
            version.accessible_label().unwrap_or_default(),
            env!("CARGO_PKG_VERSION")
        );
    });
}
