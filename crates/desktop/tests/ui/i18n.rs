use gridflow_desktop::help::HelpTopic;
use gridflow_desktop::{AppWindow, Help, Messages, StartupScreen, set_language};
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, SharedString};

use super::common::{find, has, on_ui_thread, press};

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

#[test]
fn every_help_topic_has_both_languages() {
    on_ui_thread(|| {
        let app = AppWindow::new().expect("the app window opens");
        let help = app.global::<Help>();
        let text = |key: &str| {
            (
                help.invoke_title(key.into()).to_string(),
                help.invoke_body(key.into()).to_string(),
            )
        };
        let mut problems = Vec::new();
        for topic in HelpTopic::ALL {
            let key = topic.key();
            set_language("es");
            let (es_title, es_body) = text(key);
            set_language("en");
            let (en_title, en_body) = text(key);
            if es_title.is_empty() || en_title.is_empty() {
                problems.push(format!("{key}: empty title"));
            }
            if es_body.is_empty() || en_body.is_empty() {
                problems.push(format!("{key}: empty body"));
            }
            if es_body == en_body {
                problems.push(format!("{key}: body not translated"));
            }
            if !es_body.chars().any(|c| c.is_ascii_digit())
                || !en_body.chars().any(|c| c.is_ascii_digit())
            {
                problems.push(format!("{key}: body has no worked example with numbers"));
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        assert!(help.invoke_title("no_such_topic".into()).is_empty());
        assert!(help.invoke_body("no_such_topic".into()).is_empty());
    });
}

#[test]
fn estimated_isr_help_says_it_is_not_the_tax_owed() {
    on_ui_thread(|| {
        let app = AppWindow::new().expect("the app window opens");
        let help = app.global::<Help>();
        set_language("es");
        let spanish = help.invoke_body("estimated_isr".into()).to_lowercase();
        set_language("en");
        let english = help.invoke_body("estimated_isr".into()).to_lowercase();
        assert!(spanish.contains("estimación") && spanish.contains("contador"));
        assert!(english.contains("estimate") && english.contains("accountant"));
    });
}

#[test]
fn help_button_opens_and_closes_the_side_panel() {
    on_ui_thread(|| {
        set_language("en");
        let app = shell();
        let button = find(&app, AccessibleRole::Button, "Help: Roles");
        assert_eq!(button.accessible_expanded(), Some(false));
        assert!(!has(&app, AccessibleRole::Button, "Close help"));
        press(&app, "Help: Roles");
        assert_eq!(app.global::<Help>().get_open_topic(), "roles");
        assert!(has(&app, AccessibleRole::Button, "Close help"));
        assert_eq!(
            find(&app, AccessibleRole::Button, "Help: Roles").accessible_expanded(),
            Some(true)
        );
        press(&app, "Close help");
        assert_eq!(app.global::<Help>().get_open_topic(), "");
        assert!(!has(&app, AccessibleRole::Button, "Close help"));
    });
}

#[test]
fn pressing_the_same_help_button_again_closes_the_panel() {
    on_ui_thread(|| {
        set_language("en");
        let app = shell();
        press(&app, "Help: Roles");
        assert!(has(&app, AccessibleRole::Button, "Close help"));
        press(&app, "Help: Roles");
        assert_eq!(app.global::<Help>().get_open_topic(), "");
        assert!(!has(&app, AccessibleRole::Button, "Close help"));
    });
}

#[test]
fn help_and_my_account_panels_open_together() {
    on_ui_thread(|| {
        set_language("en");
        let app = shell();
        press(&app, "Help: Roles");
        press(&app, "My account");
        assert!(app.get_my_account_open());
        assert_eq!(
            ElementHandle::find_by_element_id(&app, "Shell::my-account-panel").count(),
            1
        );
        assert!(has(&app, AccessibleRole::Button, "Close help"));
    });
}

#[test]
fn escape_closes_the_panel_and_focus_returns_to_the_button() {
    on_ui_thread(|| {
        set_language("en");
        let app = shell();
        press(&app, "Help: Roles");
        assert!(has(&app, AccessibleRole::Button, "Close help"));
        key(&app, Key::Escape.into());
        assert_eq!(app.global::<Help>().get_open_topic(), "");
        assert!(!has(&app, AccessibleRole::Button, "Close help"));
        key(&app, " ".into());
        assert_eq!(app.global::<Help>().get_open_topic(), "roles");
    });
}

fn shell() -> AppWindow {
    let app = AppWindow::new().expect("the app window opens");
    app.set_user_name("Daniel".into());
    app.set_user_role("owner".into());
    app.set_screen(StartupScreen::Ready);
    app
}

fn key(app: &AppWindow, text: SharedString) {
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
