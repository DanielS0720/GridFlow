use std::sync::Arc;

use gridflow_core::Currency;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::catalogs::{
    MoneyAccountForm, ProductForm, create_money_account, create_product,
};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, LineForm, PaymentForm, TaxChoice, post_document,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{Adjustments, AppWindow, FixedAssets, OpeningWizard, StartupScreen};
use gridflow_store::MoneyAccountKind;
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::{ComponentHandle, Model};
use tempfile::TempDir;

use super::common::{WAIT, fill, find, on_ui_thread, press, run_until, wait_for};

struct Books {
    _dir: TempDir,
    paths: AppPaths,
    bridge: Arc<Bridge>,
}

fn books(with_stock: bool) -> Books {
    let dir = TempDir::new().unwrap();
    let paths = AppPaths::at(dir.path());
    let bridge = Arc::new(Bridge::new().unwrap());
    let mode = Mode::Local {
        database: paths.default_database(),
    };
    bridge.block_on(async {
        let store = MemoryStore::new();
        let (backend, client, _) = connect(&mode, &store, None).await;
        let form = SetupForm {
            business_name: "Ferretería López".into(),
            base_currency: "MXN".into(),
            locale: "es".into(),
            username: "daniel".into(),
            display_name: "Daniel Suárez".into(),
            password: "correct horse battery".into(),
            password_again: "correct horse battery".into(),
        };
        let session = setup(&client, &form).await.unwrap();
        let client = session.client;
        create_money_account(
            &client,
            &MoneyAccountForm {
                name: "Caja".into(),
                kind: MoneyAccountKind::Cash,
                currency: "MXN".into(),
                active: true,
            },
        )
        .await
        .unwrap();
        if with_stock {
            stock_a_drill(&client).await;
        }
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

async fn stock_a_drill(client: &gridflow_client::ApiClient) {
    let drill = create_product(
        client,
        &ProductForm {
            name: "Taladro".into(),
            unit: "pza".into(),
            ..ProductForm::default()
        },
    )
    .await
    .unwrap();
    let products = client.products().await.unwrap().products;
    let purchase = DocumentForm {
        kind: DocumentKind::Purchase,
        date: "2026-01-05".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: PaymentForm::Credit {
            due_date: String::new(),
        },
        lines: vec![LineForm {
            product_id: Some(drill),
            quantity: "5".into(),
            unit_price: "100.00".into(),
            tax: TaxChoice::Rate(1600),
            serials: Vec::new(),
        }],
    };
    post_document(
        client,
        &purchase,
        Currency::parse("MXN").unwrap(),
        &products,
        &[],
    )
    .await
    .unwrap();
}

fn wait_until(app: &AppWindow, test: impl Fn(&AppWindow) -> bool + 'static) {
    let weak = app.as_weak();
    run_until(move || weak.upgrade().is_some_and(|app| test(&app)), WAIT);
}

fn rect(element: &ElementHandle) -> (f32, f32, f32, f32) {
    let position = element.absolute_position();
    let size = element.size();
    (
        position.x,
        position.y,
        position.x + size.width,
        position.y + size.height,
    )
}

fn in_view(app: &AppWindow, label: &str) {
    let found = rect(&find(app, AccessibleRole::Button, label));
    let size = app.window().size().to_logical(app.window().scale_factor());
    assert!(
        found.0 >= 0.0 && found.1 >= 0.0 && found.2 <= size.width && found.3 <= size.height,
        "{label} at {found:?} is outside the {size:?} window"
    );
}

fn signed_in(books: &Books) -> (AppWindow, gridflow_desktop::controller::Controller) {
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    let prefs = Prefs {
        mode: Some(Mode::Local {
            database: books.paths.default_database(),
        }),
        ..Prefs::default()
    };
    let controller = gridflow_desktop::controller::Controller::install(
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

#[test]
fn opening_wizard_keeps_its_actions_in_view_and_posts() {
    on_ui_thread(|| {
        let books = books(false);
        let (app, controller) = signed_in(&books);

        press(&app, "Opening balances");
        wait_until(&app, |app| {
            app.global::<OpeningWizard>()
                .get_account_names()
                .row_count()
                == 2
        });
        let wizard = app.global::<OpeningWizard>();
        assert!(!wizard.get_date().is_empty());
        for _ in 0..12 {
            press(&app, "Add line");
        }
        assert_eq!(wizard.get_money().row_count(), 13);
        in_view(&app, "Next");
        in_view(&app, "Back");
        in_view(&app, "Add line");
        wizard.invoke_choose_line("money".into(), 0, "account".into(), 1);
        wizard.invoke_edit_line("money".into(), 0, "amount".into(), "15,000.00".into());

        for step in 1..=4 {
            press(&app, "Next");
            assert_eq!(wizard.get_step(), step);
            in_view(&app, "Back");
            in_view(&app, "Clear");
        }
        in_view(&app, "Post opening");
        assert_eq!(wizard.get_money_count(), 1);
        assert_eq!(wizard.get_asset_count(), 0);
        press(&app, "Back");
        assert_eq!(wizard.get_step(), 3);
        in_view(&app, "Next");
        press(&app, "Next");

        press(&app, "Post opening");
        wait_until(&app, |app| app.global::<OpeningWizard>().get_posted());
        assert_eq!(wizard.get_step(), 0);
        assert_eq!(wizard.get_money().row_data(0).unwrap().amount, "");

        wizard.invoke_choose_line("money".into(), 0, "account".into(), 1);
        wizard.invoke_edit_line("money".into(), 0, "amount".into(), "1.00".into());
        wizard.invoke_go(4);
        press(&app, "Post opening");
        wait_until(&app, |app| app.global::<OpeningWizard>().get_exists());
        assert_eq!(wizard.get_errors().form, "opening_exists");
        assert_eq!(wizard.get_errors().form_help, "opening");

        controller.shutdown();
    });
}

#[test]
fn shrinkage_and_assets_keep_their_post_actions_in_view() {
    on_ui_thread(|| {
        let books = books(true);
        let (app, controller) = signed_in(&books);

        press(&app, "Inventory adjustments");
        wait_until(&app, |app| {
            app.global::<Adjustments>().get_product_names().row_count() == 2
        });
        for _ in 0..15 {
            press(&app, "Add line");
        }
        in_view(&app, "Post adjustment");
        in_view(&app, "Clear");
        let adjustments = app.global::<Adjustments>();
        press(&app, "Clear");
        assert_eq!(adjustments.get_lines().row_count(), 1);
        adjustments.invoke_choose_product(0, 1);
        adjustments.invoke_edit_line(0, "quantity".into(), "2".into());
        press(&app, "Post adjustment");
        wait_until(&app, |app| {
            app.global::<Adjustments>().get_recent_rows().row_count() == 1
        });
        assert_eq!(adjustments.get_posted_cost(), "200.00");
        assert_eq!(adjustments.get_lines().row_data(0).unwrap().quantity, "");

        press(&app, "Fixed assets");
        wait_until(&app, |app| {
            app.global::<FixedAssets>().get_category_names().row_count() == 5
        });
        in_view(&app, "Post asset purchase");
        let assets = app.global::<FixedAssets>();
        assert_eq!(assets.get_annual_rate(), "30");
        assets.set_category_index(3);
        assets.invoke_edited("category".into());
        assert_eq!(assets.get_annual_rate(), "25");
        assets.set_name("Camioneta".into());
        assets.set_subtotal("300,000.00".into());
        press(&app, "Post asset purchase");
        wait_until(&app, |app| {
            app.global::<FixedAssets>().get_asset_rows().row_count() == 1
        });
        assert_eq!(assets.get_asset_names().row_count(), 1);

        assets.set_mode_index(1);
        assets.invoke_edited("mode".into());
        assert!(assets.get_disposing());
        in_view(&app, "Post disposal");
        assets.set_outcome_index(1);
        assets.invoke_edited("outcome".into());
        assert!(!assets.get_sold());
        press(&app, "Post disposal");
        wait_until(&app, |app| app.global::<FixedAssets>().get_has_result());
        assert!(!assets.get_result_gain());
        assert_eq!(assets.get_result_amount(), "300,000.00");
        assert_eq!(assets.get_result_asset(), "Camioneta");
        wait_until(&app, |app| {
            app.global::<FixedAssets>().get_asset_names().row_count() == 0
        });

        controller.shutdown();
    });
}
