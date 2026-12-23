use std::sync::Arc;

use gridflow_client::ApiClient;
use gridflow_core::Currency;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::controller::assets::{OpeningForm, OpeningStockForm, post_opening};
use gridflow_desktop::controller::catalogs::{ProductForm, create_product};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, LineForm, PaymentForm, TaxChoice, post_document,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{AppWindow, OpeningCost, Operations, StartupScreen, set_language};
use i_slint_backend_testing::AccessibleRole;
use slint::{ComponentHandle, Model};
use tempfile::TempDir;
use uuid::Uuid;

use super::common::{
    fill, find, has, on_ui_thread, press, rect, visible_text, wait_for, wait_until,
};

const FIELD: &str = "Correct total cost, Harina";
const ONE_UNIT: &str = "A product with serial numbers has one line for each unit still in stock: write what that unit alone should have cost, not what all the units you loaded cost together.";
const ONE_UNIT_FIELD: &str = "Correct cost of this unit only, Teléfono (B)";
const AGAIN: &str =
    "You can load the opening again afterwards, as long as no other operation has been recorded.";
const NEVER: &str = "There are other active operations, so you could not load the opening again: that is only possible while there is none. Your books would be left without these opening balances.";
const USED_UP: &str = "Nothing is left of this line: it was all sold or used, so there is no cost to correct. What was sold keeps its cost.";

fn mxn() -> Currency {
    Currency::parse("MXN").unwrap()
}

async fn books(mode: &Mode) -> [Uuid; 3] {
    let (backend, client, _) = connect(mode, &MemoryStore::new(), None).await;
    let form = SetupForm {
        business_name: "Panadería López".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: "correct horse battery".into(),
        password_again: "correct horse battery".into(),
        setup_code: None,
    };
    let client = setup(&client, &form).await.unwrap().client;
    let mut ids = Vec::new();
    for (name, serial_tracked) in [("Harina", false), ("Azúcar", false), ("Teléfono", true)] {
        let form = ProductForm {
            name: name.into(),
            unit: if serial_tracked { "pza" } else { "kg" }.into(),
            serial_tracked,
            ..ProductForm::default()
        };
        ids.push(create_product(&client, &form).await.unwrap());
    }
    let products = client.products().await.unwrap().products;
    let opening = OpeningForm {
        date: "2025-12-31".into(),
        memo: String::new(),
        money: Vec::new(),
        stock: [
            (ids[0], "10", "0", &[][..]),
            (ids[1], "10", "10.00", &[]),
            (ids[2], "2", "200.00", &["A", "B"]),
        ]
        .into_iter()
        .map(|(id, quantity, cost, serials)| OpeningStockForm {
            product_id: Some(id),
            quantity: quantity.into(),
            cost: cost.into(),
            serials: serials
                .iter()
                .map(|serial: &&str| (*serial).into())
                .collect(),
        })
        .collect(),
        open_items: Vec::new(),
        assets: Vec::new(),
    };
    post_opening(&client, DraftKey::new(), &opening, mxn(), &[], &products)
        .await
        .unwrap();
    if let Some(Backend::Local(api)) = backend {
        api.stop().await.unwrap();
    }
    [ids[0], ids[1], ids[2]]
}

async fn sell(client: &ApiClient, lines: &[(Uuid, &str, &[&str])]) {
    let form = DocumentForm {
        kind: DocumentKind::Sale,
        date: "2026-01-10".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: PaymentForm::Credit {
            due_date: String::new(),
        },
        lines: lines
            .iter()
            .map(|(product, quantity, serials)| LineForm {
                product_id: Some(*product),
                quantity: (*quantity).into(),
                unit_price: "30.00".into(),
                tax: TaxChoice::Exempt,
                serials: serials.iter().map(|serial| (*serial).into()).collect(),
            })
            .collect(),
    };
    let products = client.products().await.unwrap().products;
    post_document(client, DraftKey::new(), &form, mxn(), &products, &[])
        .await
        .unwrap();
}

fn in_view(app: &AppWindow, label: &str) {
    let found = rect(&find(app, AccessibleRole::Button, label));
    let size = app.window().size().to_logical(app.window().scale_factor());
    assert!(
        found.0 >= 0.0 && found.1 >= 0.0 && found.2 <= size.width && found.3 <= size.height,
        "{label} at {found:?} is outside the {size:?} window"
    );
}

fn open_opening(app: &AppWindow, operations: usize) {
    press(app, "Operations");
    wait_until(app, move |app| {
        app.global::<Operations>().get_rows().row_count() == operations
    });
    app.global::<Operations>()
        .invoke_select_row(i32::try_from(operations - 1).unwrap());
    wait_until(app, |app| {
        app.global::<Operations>().get_kind() == "opening"
            && app.global::<Operations>().get_has_detail()
    });
}

#[test]
fn the_cancel_dialog_offers_the_correction_that_fixes_what_is_left() {
    on_ui_thread(|| {
        let dir = TempDir::new().unwrap();
        let paths = AppPaths::at(dir.path());
        let bridge = Arc::new(Bridge::new().unwrap());
        let mode = Mode::Local {
            database: paths.default_database(),
        };
        let [flour, sugar, phone] = bridge.block_on(books(&mode));
        let app = AppWindow::new().unwrap();
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
        let prefs = Prefs {
            mode: Some(mode),
            ..Prefs::default()
        };
        let secrets = Some(Arc::new(MemoryStore::new()) as _);
        let controller = Controller::install(&app, bridge.clone(), paths, prefs, secrets);
        wait_for(&app, StartupScreen::Login);
        fill(&app, "User name", "daniel");
        fill(&app, "Password", "correct horse battery");
        press(&app, "Sign in");
        wait_for(&app, StartupScreen::Ready);
        let client = controller.client().unwrap();

        open_opening(&app, 1);
        press(&app, "Cancel operation");
        assert!(visible_text(&app, AGAIN));
        assert!(!visible_text(&app, NEVER));
        assert!(!has(&app, AccessibleRole::Button, "Correct opening cost"));
        press(&app, "Keep it");

        bridge.block_on(sell(
            &client,
            &[(flour, "4", &[]), (sugar, "10", &[]), (phone, "1", &["A"])],
        ));
        press(&app, "Operations");
        wait_until(&app, |app| {
            app.global::<Operations>().get_other_operations()
        });
        press(&app, "Cancel operation");
        assert!(visible_text(&app, NEVER));
        assert!(!visible_text(&app, AGAIN));
        in_view(&app, "Yes, cancel it");
        in_view(&app, "Correct opening cost");
        app.set_can_administer(false);
        assert!(!has(&app, AccessibleRole::Button, "Correct opening cost"));
        app.set_can_administer(true);
        press(&app, "Correct opening cost");

        let screen = app.global::<OpeningCost>();
        assert!(!has(&app, AccessibleRole::Button, "Cancel operation"));
        in_view(&app, "Post correction");
        assert!(visible_text(&app, USED_UP));
        assert!(visible_text(&app, ONE_UNIT));
        assert!(has(&app, AccessibleRole::TextInput, ONE_UNIT_FIELD));
        let used_up = find(
            &app,
            AccessibleRole::TextInput,
            "Correct total cost, Azúcar",
        );
        assert_eq!(used_up.accessible_enabled(), Some(false));
        press(&app, "Post correction");
        wait_until(&app, |app| !app.get_busy());
        assert_eq!(screen.get_errors().lines, "nothing_entered");
        fill(&app, FIELD, "180.00");
        assert!(visible_text(&app, "6 kg"));
        assert_eq!(screen.get_lines().row_data(0).unwrap().new_value, "108.00");
        assert_eq!(screen.get_value_left(), "100.00");
        assert_eq!(screen.get_new_value_left(), "208.00");

        press(&app, "Back to the operation");
        press(&app, "Correct opening cost");
        let today = screen.get_date();
        screen.set_date("2026-01-09".into());
        press(&app, "Post correction");
        wait_until(&app, |app| !app.get_busy());
        assert_eq!(screen.get_errors().form, "cost_moved_later");
        assert_eq!(screen.get_errors().date, "later_date");
        in_view(&app, "Post correction");
        screen.set_date(today.clone());
        press(&app, "Post correction");
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 3
        });
        assert!(!screen.get_open());
        let recorded = format!("The cost correction was recorded on {today}.");
        assert!(visible_text(&app, &recorded));
        wait_until(&app, |app| {
            let app = app.global::<Operations>();
            app.get_has_detail() && app.get_kind() == "opening"
        });
        press(&app, "Correct opening cost");
        wait_until(&app, |app| {
            let line = app.global::<OpeningCost>().get_lines().row_data(0).unwrap();
            line.current == "108.00" && line.cost.is_empty()
        });

        set_language("es");
        assert!(has(&app, AccessibleRole::Button, "Registrar corrección"));
        set_language("en");
        drop(app);
        controller.shutdown();
    });
}
