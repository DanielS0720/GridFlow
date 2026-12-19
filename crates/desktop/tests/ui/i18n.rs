use gridflow_desktop::{AppWindow, Messages, set_language};
use slint::ComponentHandle;

use super::common::on_ui_thread;

#[test]
fn spanish_is_selected_at_runtime() {
    on_ui_thread(|| {
        let app = AppWindow::new().expect("the app window opens");
        let messages = app.global::<Messages>();
        set_language("es");
        let spanish = messages.invoke_error_text("network".into(), "".into());
        set_language("en");
        let english = messages.invoke_error_text("network".into(), "".into());
        assert_eq!(
            spanish,
            "No se puede conectar con el servidor. Revisa tu conexión a internet."
        );
        assert_eq!(
            english,
            "Cannot reach the server. Check your internet connection."
        );
        assert_eq!(
            messages.invoke_error_text("no_such_code".into(), "Server said no".into()),
            "Server error: Server said no"
        );
        assert_eq!(
            messages.invoke_error_text("no_such_code".into(), "".into()),
            "Something went wrong. Try again."
        );
    });
}
