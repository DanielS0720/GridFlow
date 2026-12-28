use gridflow_store::ProductKind;
use i_slint_backend_testing::AccessibleRole;
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Model};

use super::closing::MayClose;
use super::documents::DocumentKind;
use super::retry_tests::{Desk, document_error, post_document_form};
use super::tests::{GateStore, open_app, signed_in_app};
use super::{Controller, Screen};
use crate::ui_common::{WAIT, has, on_ui_thread, press, run_until, visible_text, wait_until};
use crate::{
    Adjustments, AppWindow, Catalogs, Closing, Credits, Documents, FixedAssets, OpeningWizard,
    Operations, Recipes, Settings, Settlements, StartupScreen, Updates, Users,
};

const QUESTION: &str = "Close without saving?";
const DOUBT: &str = "Part of it may already be recorded. When you open GridFlow again, look in Operations before you type it again: you could record it twice.";

fn click_close(app: &AppWindow) {
    app.window().dispatch_event(WindowEvent::CloseRequested);
}

fn asked(app: &AppWindow) -> String {
    app.global::<Closing>().get_losses().into()
}

fn asks(app: &AppWindow, forms: &str) {
    click_close(app);
    assert_eq!(asked(app), forms);
    assert!(app.window().is_visible());
}

fn goes_back(app: &AppWindow) {
    press(app, "Go back");
    assert_eq!(asked(app), "");
    assert!(app.window().is_visible());
}

fn closes(app: &AppWindow) {
    click_close(app);
    assert_eq!(asked(app), "");
    assert!(!app.window().is_visible());
}

fn shown_desk() -> Desk {
    let desk = Desk::new();
    desk.product("Afilado", ProductKind::Service);
    desk.account("Caja");
    desk.app.show().unwrap();
    desk
}

#[test]
fn only_a_request_to_close_brings_a_minimized_window_back() {
    on_ui_thread(|| {
        let desk = shown_desk();
        let app = &desk.app;
        desk.type_sale("90.00");
        app.window().set_minimized(true);
        asks(app, "Sales");
        assert!(!app.window().is_minimized());
        app.window().set_minimized(true);
        app.invoke_switch_language("es".into());
        wait_until(app, |app| asked(app) == "Ventas");
        assert!(app.window().is_minimized());
        asks(app, "Ventas");
        assert!(!app.window().is_minimized());
        desk.controller.shutdown();
    });
}

#[test]
fn a_typed_form_is_asked_about_and_kept() {
    on_ui_thread(|| {
        let desk = shown_desk();
        let app = &desk.app;
        desk.type_sale("90.00");
        asks(app, "Sales");
        assert!(has(app, AccessibleRole::Groupbox, QUESTION));
        assert!(visible_text(
            app,
            "If you close GridFlow now, you lose what you typed here: Sales."
        ));
        assert!(!visible_text(app, DOUBT));
        app.invoke_switch_language("es".into());
        wait_until(app, |app| asked(app) == "Ventas");
        app.invoke_switch_language("en".into());
        goes_back(app);
        let line = app.global::<Documents>().get_lines().row_data(0).unwrap();
        assert_eq!(line.unit_price, "90.00");

        asks(app, "Sales");
        press(app, "Close and lose it");
        assert_eq!(asked(app), "");
        assert!(!app.window().is_visible());
        assert_eq!(desk.controller.may_close(), MayClose::Close);
        desk.controller.shutdown();
    });
}

#[test]
fn the_keyboard_answers_the_question() {
    on_ui_thread(|| {
        let desk = shown_desk();
        let app = &desk.app;
        let key = |key: slint::platform::Key| {
            let text: slint::SharedString = key.into();
            let window = app.window();
            window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            window.dispatch_event(WindowEvent::KeyReleased { text });
        };
        desk.type_sale("90.00");
        for answer in [slint::platform::Key::Escape, slint::platform::Key::Return] {
            asks(app, "Sales");
            key(answer);
            assert_eq!(asked(app), "");
            assert!(app.window().is_visible());
        }
        asks(app, "Sales");
        for _ in 0..3 {
            key(slint::platform::Key::Tab);
        }
        key(slint::platform::Key::Return);
        assert!(!app.window().is_visible());
        desk.controller.shutdown();
    });
}

#[test]
fn nothing_typed_is_not_asked_about() {
    on_ui_thread(|| {
        let desk = shown_desk();
        let app = &desk.app;
        let drill = desk.product("Taladro", ProductKind::Resale);
        desk.product("Mesa", ProductKind::FinishedGood);
        desk.document(DocumentKind::Purchase, drill, "9", "");
        for screen in Screen::ALL {
            desk.open(screen.key());
            wait_until(app, |app| !app.get_busy());
            match screen {
                Screen::Sales | Screen::Purchases | Screen::Expenses => {
                    desk.open_documents(screen.key());
                }
                Screen::Settings => wait_until(app, |app| app.global::<Settings>().get_loaded()),
                Screen::Users => wait_until(app, |app| app.global::<Users>().get_loaded()),
                Screen::Products => {
                    wait_until(app, |app| {
                        app.global::<Catalogs>().get_active_rows().row_count() == 3
                    });
                    let catalogs = app.global::<Catalogs>();
                    catalogs.invoke_select(false, 0);
                    catalogs.invoke_edit_item(false);
                    assert!(catalogs.get_form_open() && catalogs.get_editing());
                    assert_eq!(desk.controller.losses(app), (String::new(), false));
                    catalogs.set_active(false);
                    assert_eq!(desk.controller.losses(app).0, "Products");
                    catalogs.invoke_new_item();
                }
                Screen::Contacts | Screen::MoneyAccounts | Screen::Categories => {
                    app.global::<Catalogs>().invoke_new_item();
                    assert!(app.global::<Catalogs>().get_form_open());
                }
                Screen::Production => {
                    app.global::<Recipes>().invoke_new_recipe();
                    assert!(app.global::<Recipes>().get_form_open());
                }
                _ => {}
            }
            assert_eq!(
                desk.controller.losses(app),
                (String::new(), false),
                "{screen:?}"
            );
        }
        desk.open_documents("purchases");
        wait_until(app, |app| {
            app.global::<Documents>().get_recent_rows().row_count() == 1
        });
        let documents = app.global::<Documents>();
        for (mode, name) in [
            ("return", "Purchases (Return to supplier)"),
            ("discount", "Purchases (Purchase discount)"),
        ] {
            documents.invoke_select_recent(0);
            documents.invoke_start_credit(mode.into());
            wait_until(app, move |app| {
                app.global::<Credits>().get_mode() == mode && !app.get_busy()
            });
            assert_eq!(desk.controller.losses(app).0, "", "{mode}");
            app.global::<Credits>()
                .invoke_edit_line(0, "amount".into(), "1".into());
            assert_eq!(desk.controller.losses(app).0, name);
            app.global::<Credits>().invoke_close();
        }
        assert_eq!(desk.controller.losses(app).0, "");
        closes(app);
        desk.controller.shutdown();
    });
}

#[test]
fn every_kind_of_form_is_named() {
    on_ui_thread(|| {
        let desk = shown_desk();
        let app = &desk.app;
        desk.open("adjustments");
        app.global::<Adjustments>().set_memo("Merma".into());
        desk.open("settlements");
        app.global::<Settlements>().set_memo("Abono".into());
        desk.open("fixed_assets");
        app.global::<FixedAssets>().set_name("Horno".into());
        desk.open("opening");
        app.global::<OpeningWizard>().set_memo("Inicio".into());
        desk.open("users");
        app.global::<Users>().set_new_username("ana".into());
        click_close(app);
        let names = asked(app);
        for name in [
            "Inventory adjustments",
            "Fixed assets",
            "Opening balances",
            "Users",
        ] {
            assert!(names.contains(name), "{name}: {names}");
        }
        assert!(names.contains("Collections"), "{names}");
        goes_back(app);
        desk.controller.shutdown();
    });
}

#[test]
fn a_form_in_doubt_says_it_may_be_recorded() {
    on_ui_thread(|| {
        let desk = shown_desk();
        let app = &desk.app;
        desk.type_sale("90.00");
        let sent = desk.send_and_hold(post_document_form);
        asks(app, "Sales");
        assert!(visible_text(app, DOUBT));
        desk.release(sent);
        assert_eq!(document_error(app), "unconfirmed");
        assert_eq!(asked(app), "Sales");
        goes_back(app);

        desk.controller.end_session();
        assert_eq!(app.get_screen(), StartupScreen::Login);
        asks(app, "Sales");
        assert!(visible_text(app, DOUBT));
        press(app, "Close and lose it");
        assert!(!app.window().is_visible());
        desk.controller.shutdown();
    });
}

#[test]
fn a_question_about_a_form_that_gets_recorded_goes_away() {
    on_ui_thread(|| {
        let desk = shown_desk();
        let app = &desk.app;
        desk.type_sale("90.00");
        let release = desk.proxy.hold_next();
        post_document_form(app);
        asks(app, "Sales");
        release.send(()).unwrap();
        wait_until(app, |app| asked(app).is_empty());
        assert!(app.window().is_visible());
        closes(app);
        desk.controller.shutdown();
    });
}

#[test]
fn a_cancellation_being_sent_counts() {
    on_ui_thread(|| {
        let desk = shown_desk();
        let app = &desk.app;
        let service = desk.product("Pintura", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "1", "Ana");
        desk.ask_to_correct("Ana");
        app.global::<Operations>().invoke_ask("cancel".into());
        let release = desk.proxy.hold_next();
        app.global::<Operations>().invoke_confirm();
        asks(app, "Operations (Cancellation)");
        assert!(app.global::<Closing>().get_losses_doubt());
        release.send(()).unwrap();
        wait_until(app, |app| asked(app).is_empty());
        desk.controller.shutdown();
    });
}

#[test]
fn the_first_run_form_counts() {
    on_ui_thread(|| {
        let (_dir, app, controller) = open_app(GateStore::new());
        app.show().unwrap();
        assert_eq!(controller.may_close(), MayClose::Close);
        app.set_setup_business_name("Ferretería López".into());
        asks(&app, "Set up your business");
        goes_back(&app);
        assert_eq!(app.get_setup_business_name(), "Ferretería López");
        app.set_setup_business_name("".into());
        app.invoke_quit();
        assert!(!app.window().is_visible());
        controller.shutdown();
    });
}

fn restart(controller: &Controller) -> tokio::sync::oneshot::Sender<()> {
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    controller.with_backend(
        |backend, _| async move {
            let _ = released.await;
            (Some(backend), ())
        },
        |_, ()| {},
    );
    release
}

#[test]
fn after_waiting_it_asks_like_at_once() {
    on_ui_thread(|| {
        let (_dir, app, controller) = signed_in_app(GateStore::new());
        app.show().unwrap();
        app.global::<Adjustments>().set_memo("Merma".into());
        let release = restart(&controller);
        click_close(&app);
        assert_eq!(controller.may_close(), MayClose::Wait);
        assert_eq!(
            (asked(&app).as_str(), app.get_toast_code().as_str()),
            ("", "wait_to_close")
        );
        release.send(()).unwrap();
        wait_until(&app, |app| asked(app) == "Inventory adjustments");
        assert!(app.window().is_visible());
        assert_eq!(app.get_toast_code(), "");
        goes_back(&app);

        app.global::<Adjustments>().set_memo("".into());
        let release = restart(&controller);
        app.invoke_quit();
        release.send(()).unwrap();
        let weak = app.as_weak();
        run_until(move || !weak.upgrade().unwrap().window().is_visible(), WAIT);
        controller.shutdown();
    });
}

#[test]
fn there_is_only_one_question() {
    on_ui_thread(|| {
        let (_dir, app, controller) = signed_in_app(GateStore::new());
        app.show().unwrap();
        app.global::<Adjustments>().set_memo("Merma".into());
        app.global::<Updates>()
            .set_losses("Inventory adjustments".into());
        asks(&app, "Inventory adjustments");
        assert_eq!(app.global::<Updates>().get_losses(), "");
        app.global::<Updates>().set_offer("install".into());
        app.global::<Updates>().invoke_update();
        assert_eq!(app.global::<Updates>().get_losses(), "");
        app.global::<Settlements>().set_memo("Abono".into());
        press(&app, "Close and lose it");
        assert!(app.window().is_visible());
        assert!(asked(&app).contains("Collections"));
        press(&app, "Close and lose it");
        assert!(!app.window().is_visible());
        controller.shutdown();
    });
}
