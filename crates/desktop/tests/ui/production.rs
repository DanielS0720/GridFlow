use std::sync::Arc;

use gridflow_client::ApiClient;
use gridflow_core::Currency;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::controller::catalogs::{ProductForm, create_product};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, LineForm, PaymentForm, TaxChoice, post_document,
};
use gridflow_desktop::controller::production::{RecipeForm, RecipeLineForm, create_recipe};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{Adjustments, AppWindow, OrderLine, Orders, Recipes, StartupScreen};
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
            setup_code: None,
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
        press(&app, "Recipes");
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

const PANTRY: [(&str, ProductKind, &str, &str, &str); 7] = [
    ("Betún", ProductKind::FinishedGood, "g", "", ""),
    (
        "Pastel de vainilla",
        ProductKind::FinishedGood,
        "pza",
        "",
        "",
    ),
    ("Harina", ProductKind::RawMaterial, "kg", "25", "18.00"),
    ("Azúcar", ProductKind::RawMaterial, "kg", "10", "26.00"),
    ("Huevo", ProductKind::RawMaterial, "pza", "180", "3.00"),
    ("Mantequilla", ProductKind::RawMaterial, "g", "2000", "0.22"),
    ("Leche", ProductKind::RawMaterial, "L", "12", "28.00"),
];

async fn stock_the_bakery(client: &ApiClient) {
    let mut bought = Vec::new();
    let mut ids = Vec::new();
    for (name, kind, unit, quantity, price) in PANTRY {
        let form = ProductForm {
            name: name.into(),
            kind,
            unit: unit.into(),
            ..ProductForm::default()
        };
        let id = create_product(client, &form).await.unwrap();
        ids.push(id);
        if !quantity.is_empty() {
            bought.push(LineForm {
                product_id: Some(id),
                quantity: quantity.into(),
                unit_price: price.into(),
                tax: TaxChoice::Exempt,
                serials: Vec::new(),
            });
        }
    }
    let products = client.products().await.unwrap().products;
    let purchase = DocumentForm {
        kind: DocumentKind::Purchase,
        date: "2026-01-04".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: PaymentForm::Credit {
            due_date: String::new(),
        },
        lines: bought,
    };
    let base = Currency::parse("MXN").unwrap();
    post_document(client, DraftKey::new(), &purchase, base, &products, &[])
        .await
        .unwrap();
    let line = |index: usize, quantity: &str, unit: &str| RecipeLineForm {
        product_id: Some(ids[index]),
        quantity: quantity.into(),
        unit: unit.into(),
    };
    let recipe = RecipeForm {
        product_id: Some(ids[1]),
        yield_quantity: "2".into(),
        notes: String::new(),
        lines: vec![
            line(2, "500", "g"),
            line(3, "400", "g"),
            line(4, "6", "pza"),
            line(5, "0.25", "kg"),
            line(6, "250", "mL"),
        ],
    };
    create_recipe(client, &recipe, &products).await.unwrap();
}

fn line(app: &AppWindow, row: usize) -> OrderLine {
    app.global::<Orders>().get_lines().row_data(row).unwrap()
}

fn quantities(app: &AppWindow) -> Vec<String> {
    app.global::<Orders>()
        .get_lines()
        .iter()
        .map(|line| line.quantity.into())
        .collect()
}

fn cell(app: &AppWindow, row: usize, column: usize) -> String {
    let row = app.global::<Orders>().get_rows().row_data(row).unwrap();
    row.row_data(column).unwrap().text.into()
}

#[test]
fn produce_cakes_from_the_recipe() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = signed_in(&books);
        let client = controller.client().unwrap();
        books.bridge.block_on(stock_the_bakery(&client));

        press(&app, "Production");
        wait_until(&app, |app| {
            app.global::<Orders>().get_loaded() && app.global::<Recipes>().get_loaded()
        });
        let orders = app.global::<Orders>();
        assert!(visible_text(&app, "No production orders yet."));
        pick_next(&app, "What you made");
        assert_eq!(chosen(&app, "What you made"), "Betún");
        assert!(orders.get_without_recipe());
        press(&app, "Create its recipe");
        assert_eq!(chosen(&app, "Finished good"), "Betún");
        fill(&app, "How much it yields, in g", "500");
        for _ in 0..2 {
            pick_next(&app, "Ingredient, line 1");
        }
        let input = chosen(&app, "Ingredient, line 1");
        fill(&app, "Quantity, line 1", "2");
        press(&app, "Save recipe");
        leave_while_busy(&app);
        assert!(!app.global::<Recipes>().get_form_open());
        press(&app, "Production");
        press(&app, "Orders");
        assert!(!orders.get_without_recipe());
        assert_eq!(chosen(&app, "Ingredient, line 1"), input);

        pick_next(&app, "What you made");
        assert_eq!(chosen(&app, "What you made"), "Pastel de vainilla");
        fill(&app, "How much came out, in pza", "10");
        assert_eq!(quantities(&app), ["2500", "2000", "30", "1.25", "1250"]);
        assert_eq!(chosen(&app, "Ingredient, line 1"), "Harina");
        assert_eq!(chosen(&app, "Unit, line 1"), "g");
        assert_eq!(chosen(&app, "Unit, line 4"), "kg");
        fill(&app, "Quantity, line 1", "2600");
        assert!(visible_text(&app, "Recipe: 2,500 g (+100 g)"));
        fill(&app, "How much came out, in pza", "4");
        assert_eq!(quantities(&app), ["2600", "800", "12", "0.5", "500"]);
        assert_eq!(line(&app, 0).planned, "1,000 g");
        fill(&app, "How much came out, in pza", "10");
        fill(&app, "Quantity, line 1", "2500");
        assert_eq!(line(&app, 0).variance, "");
        press(&app, "Español");
        assert_eq!(chosen(&app, "Qué hiciste"), "Pastel de vainilla");
        assert!(visible_text(&app, "Receta: 2,500 g"));
        press(&app, "English");
        for label in ["Add ingredient", "Clear", "Record order"] {
            in_view(&app, label);
        }

        press(&app, "Record order");
        orders.invoke_post();
        leave_while_busy(&app);
        assert_eq!(orders.get_rows().row_count(), 1);
        assert_eq!(cell(&app, 0, 1), "Pastel de vainilla");
        assert_eq!(cell(&app, 0, 2), "10 pza");
        assert_eq!(cell(&app, 0, 3), "$497.00");
        assert_eq!(cell(&app, 0, 4), "$49.70");
        assert_eq!(orders.get_quantity(), "");
        assert_eq!(quantities(&app), [""]);
        press(&app, "Production");
        assert!(visible_text(
            &app,
            "Recorded: 10 pza of Pastel de vainilla cost $497.00, $49.70 each."
        ));
        assert_eq!(chosen(&app, "What you made"), "Choose a product");
        press(&app, "Record order");
        assert!(!app.get_busy());
        assert_eq!(orders.get_errors().product, "required");

        let adjustments = app.global::<Adjustments>();
        press(&app, "Inventory adjustments");
        adjustments.set_kind_index(1);
        adjustments.invoke_edited("kind".into());
        assert!(!adjustments.get_shrinkage());
        press(&app, "Production");
        press(&app, "Record shrinkage");
        assert_eq!(app.get_current_screen(), "adjustments");
        assert!(adjustments.get_shrinkage());
        assert_eq!(
            chosen(&app, "What happened"),
            "Shrinkage (lost or damaged goods)"
        );

        press(&app, "Production");
        app.set_can_write(false);
        assert!(!has(&app, AccessibleRole::Button, "Record order"));
        assert!(!has(&app, AccessibleRole::Button, "Record shrinkage"));
        controller.shutdown();
    });
}
