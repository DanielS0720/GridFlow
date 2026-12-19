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
use gridflow_desktop::{AppWindow, Settlements, StartupScreen};
use gridflow_store::MoneyAccountKind;
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::{ComponentHandle, Model};
use tempfile::TempDir;

use super::common::{WAIT, fill, find, on_ui_thread, press, run_until, wait_for};

const PAYABLES: usize = 12;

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
        let drill = create_product(
            &client,
            &ProductForm {
                name: "Taladro".into(),
                unit: "pza".into(),
                ..ProductForm::default()
            },
        )
        .await
        .unwrap();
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
        let products = client.products().await.unwrap().products;
        let mxn = Currency::parse("MXN").unwrap();
        for day in 1..=PAYABLES {
            let purchase = DocumentForm {
                kind: DocumentKind::Purchase,
                date: format!("2026-01-{day:02}"),
                contact_id: None,
                currency: "MXN".into(),
                rate: String::new(),
                memo: String::new(),
                payment: PaymentForm::Credit {
                    due_date: String::new(),
                },
                lines: vec![LineForm {
                    product_id: Some(drill),
                    quantity: "1".into(),
                    unit_price: "1,000.00".into(),
                    tax: TaxChoice::Rate(1600),
                    serials: Vec::new(),
                }],
            };
            post_document(&client, &purchase, mxn, &products, &[])
                .await
                .unwrap();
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

#[test]
fn pay_every_payable_with_the_post_action_in_view() {
    on_ui_thread(|| {
        let books = books();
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

        press(&app, "Collections and payments");
        wait_until(&app, |app| {
            app.global::<Settlements>().get_account_names().row_count() == 1
        });
        in_view(&app, "Post collection");
        let settlements = app.global::<Settlements>();
        settlements.set_mode_index(1);
        settlements.invoke_edited("mode".into());
        wait_until(&app, |app| {
            app.global::<Settlements>().get_items().row_count() == PAYABLES
        });
        in_view(&app, "Post payment");
        in_view(&app, "Clear");

        press(&app, "Everything in full");
        assert_eq!(settlements.get_allocated_text(), "13,920.00 MXN");
        assert!(!settlements.get_show_amount());
        press(&app, "Post payment");
        wait_until(&app, |app| {
            app.global::<Settlements>().get_items().row_count() == 0
                && app.global::<Settlements>().get_recent_rows().row_count() == 1
                && app.get_warnings().row_count() == 1
        });
        let warning = app.get_warnings().row_data(0).unwrap();
        assert_eq!(warning.code, "negative_balance");
        assert_eq!(warning.detail, "Caja");
        assert_eq!(settlements.get_recent_rows().row_count(), 1);

        settlements.set_mode_index(2);
        settlements.invoke_edited("mode".into());
        in_view(&app, "Post transfer");
        assert!(settlements.get_show_amount());
        assert_eq!(settlements.get_amount_currency(), "MXN");

        controller.shutdown();
    });
}
