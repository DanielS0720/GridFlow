use std::sync::Arc;

use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::controller::catalogs::{ProductForm, create_product};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{AppWindow, Recipes, StartupScreen};
use gridflow_store::ProductKind;
use i_slint_backend_testing::AccessibleRole;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model};
use tempfile::TempDir;

use super::common::{
    fill, find, has, on_ui_thread, press, rect, visible_text, wait_for, wait_until,
};

struct Books {
    _dir: TempDir,
    paths: AppPaths,
    bridge: Arc<Bridge>,
}

fn books() -> Books {
    let dir = TempDir::new().unwrap();
    let paths = AppPaths::at(dir.path());
    let bridge = Arc::new(Bridge::new().unwrap());
    let mode = Mode::Local {
        database: paths.default_database(),
    };
    bridge.block_on(async {
        let (backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
        let form = SetupForm {
            business_name: "Pastelería Sol".into(),
            base_currency: "MXN".into(),
            locale: "es".into(),
            username: "daniel".into(),
            display_name: "Daniel Suárez".into(),
            password: "correct horse battery".into(),
            password_again: "correct horse battery".into(),
        };
        setup(&client, &form).await.unwrap();
        if let Some(Backend::Local(api)) = backend {
            api.stop().await.unwrap();
        }
    });
    Books {
        _dir: dir,
        paths,
        bridge,
    }
}

fn signed_in(books: &Books) -> (AppWindow, Controller) {
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    let prefs = Prefs {
        mode: Some(Mode::Local {
            database: books.paths.default_database(),
        }),
        ..Prefs::default()
    };
    let controller = Controller::install(
        &app,
        books.bridge.clone(),
        books.paths.clone(),
        prefs,
        Some(Arc::new(MemoryStore::new())),
    );
    wait_for(&app, StartupScreen::Login);
    fill(&app, "User name", "daniel");
    fill(&app, "Password", "correct horse battery");
    press(&app, "Sign in");
    wait_for(&app, StartupScreen::Ready);
    app.window()
        .set_size(slint::LogicalSize::new(1280.0, 720.0));
    (app, controller)
}

fn in_view(app: &AppWindow, label: &str) {
    let found = rect(&find(app, AccessibleRole::Button, label));
    let size = app.window().size().to_logical(app.window().scale_factor());
    assert!(
        found.0 >= 0.0 && found.1 >= 0.0 && found.2 <= size.width && found.3 <= size.height,
        "{label} at {found:?} is outside the {size:?} window"
    );
}

fn chosen(app: &AppWindow, label: &str) -> String {
    find(app, AccessibleRole::Combobox, label)
        .accessible_value()
        .unwrap()
        .into()
}

fn pick_next(app: &AppWindow, label: &str) {
    find(app, AccessibleRole::Combobox, label).invoke_accessible_expand_action();
    for key in [Key::DownArrow, Key::Return] {
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    }
}

fn leave_while_busy(app: &AppWindow) {
    assert!(app.get_busy());
    press(app, "Sales");
    wait_until(app, |app| !app.get_busy());
}

fn enabled(app: &AppWindow, role: AccessibleRole, label: &str) -> bool {
    find(app, role, label).accessible_enabled().unwrap()
}

#[test]
fn write_change_and_delete_a_recipe() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = signed_in(&books);
        let client = controller.client().unwrap();

        press(&app, "Production");
        wait_until(&app, |app| app.global::<Recipes>().get_loaded());
        let recipes = app.global::<Recipes>();
        assert_eq!(recipes.get_missing(), "both");
        assert!(visible_text(
            &app,
            "To write your first recipe, open Products in the menu and add what you make (kind “Finished good”) and the ingredients you use (kind “Raw material”, or “Finished good” if you also make them)."
        ));
        for (name, kind, unit) in [
            ("Pastel", ProductKind::FinishedGood, "pza"),
            ("Huevo", ProductKind::RawMaterial, "pza"),
            ("Harina", ProductKind::RawMaterial, "kg"),
        ] {
            let form = ProductForm {
                name: name.into(),
                kind,
                unit: unit.into(),
                ..ProductForm::default()
            };
            books
                .bridge
                .block_on(create_product(&client, &form))
                .unwrap();
        }
        press(&app, "Refresh");
        wait_until(&app, |app| {
            !app.get_busy() && app.global::<Recipes>().get_missing().is_empty()
        });

        press(&app, "New recipe");
        pick_next(&app, "Finished good");
        assert_eq!(chosen(&app, "Finished good"), "Pastel");
        fill(&app, "How much it yields, in pza", "2");
        for _ in 0..12 {
            press(&app, "Add ingredient");
        }
        in_view(&app, "Add ingredient");
        in_view(&app, "Cancel");
        in_view(&app, "Save recipe");
        for name in ["Pastel", "Huevo"] {
            pick_next(&app, "Ingredient, line 2");
            assert_eq!(chosen(&app, "Ingredient, line 2"), name);
            assert_eq!(chosen(&app, "Unit, line 2"), "pza");
        }
        pick_next(&app, "Ingredient, line 2");
        assert_eq!(chosen(&app, "Ingredient, line 2"), "Harina");
        assert_eq!(chosen(&app, "Unit, line 2"), "kg");
        pick_next(&app, "Unit, line 2");
        assert_eq!(chosen(&app, "Unit, line 2"), "g");
        fill(&app, "Quantity, line 2", "2.5");
        press(&app, "Save recipe");
        wait_until(&app, |app| !app.get_busy());
        assert_eq!(
            recipes.get_lines().row_data(1).unwrap().unit_error,
            "inexact_unit"
        );
        assert!(visible_text(
            &app,
            "The recipe was not saved. Fix what is marked in red above."
        ));
        fill(&app, "Quantity, line 2", "500");
        assert_eq!(recipes.get_lines().row_data(1).unwrap().unit_error, "");
        press(&app, "Español");
        assert_eq!(chosen(&app, "Ingrediente, línea 2"), "Harina");
        assert_eq!(chosen(&app, "Unidad, línea 2"), "g");
        press(&app, "English");
        press(&app, "Save recipe");
        leave_while_busy(&app);
        assert!(!recipes.get_form_open());
        assert_eq!(recipes.get_rows().row_count(), 1);
        recipes.invoke_select(0);
        recipes.invoke_open_recipe();
        assert_eq!(recipes.get_yield_quantity(), "2");
        recipes.set_yield_quantity("3".into());
        recipes.invoke_save();
        wait_until(&app, |app| !app.get_busy());
        recipes.invoke_select(0);
        recipes.invoke_open_recipe();
        assert_eq!(recipes.get_yield_quantity(), "3");
        recipes.invoke_close_form();
        assert!(!recipes.get_row_selected());
        recipes.invoke_open_recipe();
        assert!(!recipes.get_form_open());
        press(&app, "Production");
        let epoch = recipes.get_selection_epoch();
        wait_until(&app, move |app| {
            app.global::<Recipes>().get_selection_epoch() != epoch
        });
        in_view(&app, "Edit recipe");
        in_view(&app, "Delete recipe");

        recipes.invoke_select(0);
        app.set_can_write(false);
        assert!(!has(&app, AccessibleRole::Button, "New recipe"));
        assert!(!has(&app, AccessibleRole::Button, "Delete recipe"));
        press(&app, "See recipe");
        assert_eq!(chosen(&app, "Ingredient, line 1"), "Harina");
        assert_eq!(chosen(&app, "Unit, line 1"), "g");
        for label in ["Finished good", "Ingredient, line 1", "Unit, line 1"] {
            assert!(!enabled(&app, AccessibleRole::Combobox, label), "{label}");
        }
        for label in ["How much it yields, in pza", "Notes", "Quantity, line 1"] {
            assert!(!enabled(&app, AccessibleRole::TextInput, label), "{label}");
        }
        assert!(!has(&app, AccessibleRole::Button, "Save recipe"));
        assert!(!has(&app, AccessibleRole::Button, "Remove line 1"));
        press(&app, "Back to the recipes");
        app.set_can_write(true);
        assert!(!enabled(&app, AccessibleRole::Button, "Delete recipe"));
        recipes.invoke_select(0);

        press(&app, "Delete recipe");
        in_view(&app, "Yes, delete it");
        press(&app, "Keep the recipe");
        press(&app, "Delete recipe");
        press(&app, "Yes, delete it");
        leave_while_busy(&app);
        assert_eq!(recipes.get_rows().row_count(), 0);

        controller.shutdown();
    });
}
