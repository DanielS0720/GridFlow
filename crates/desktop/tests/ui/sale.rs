use std::sync::Arc;

use gridflow_core::Currency;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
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
use gridflow_desktop::{AppWindow, Documents, StartupScreen};
use gridflow_store::MoneyAccountKind;
use slint::{ComponentHandle, Model};
use tempfile::TempDir;

use super::common::{WAIT, fill, on_ui_thread, press, run_until, visible_text, wait_for};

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
        let purchase = DocumentForm {
            kind: DocumentKind::Purchase,
            date: "2026-01-02".into(),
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
                unit_price: "1,000.00".into(),
                tax: TaxChoice::Rate(1600),
                serials: Vec::new(),
            }],
        };
        let products = client.products().await.unwrap().products;
        let mxn = Currency::parse("MXN").unwrap();
        post_document(&client, &purchase, mxn, &products)
            .await
            .unwrap();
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

#[test]
fn record_cash_sale_and_see_it_listed() {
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

        press(&app, "Sales");
        wait_until(&app, |app| {
            let documents = app.global::<Documents>();
            documents.get_product_names().row_count() == 2
                && documents.get_account_names().row_count() == 1
        });
        let documents = app.global::<Documents>();
        assert_eq!(documents.get_recent_rows().row_count(), 0);
        assert_eq!(
            documents.get_tax_names().iter().collect::<Vec<_>>(),
            ["16%", "8%", "0%", "Exempt"]
        );
        documents.invoke_choose_line(0, "product".into(), 1);
        fill(&app, "Quantity, line 1", "2");
        fill(&app, "Unit price, line 1", "1,500.00");
        assert_eq!(documents.get_subtotal_text(), "3,000.00");
        assert_eq!(documents.get_tax_text(), "480.00");
        assert_eq!(documents.get_total_text(), "3,480.00");
        assert!(visible_text(&app, "3,480.00"));

        press(&app, "Post sale");
        press(&app, "Post sale");
        wait_until(&app, |app| {
            !app.get_busy() && app.global::<Documents>().get_recent_rows().row_count() == 1
        });
        let date = documents.get_date().to_string();
        let row = documents.get_recent_rows().row_data(0).unwrap();
        assert_eq!(row.row_data(0).unwrap().text, date);
        assert_eq!(documents.get_errors().form, "");
        assert_eq!(documents.get_total_text(), "—");

        let client = controller.client().unwrap();
        let query = gridflow_api::routes::operations::OperationsQuery {
            kind: Some(gridflow_store::OperationKind::Sale),
            from: None,
            to: None,
            status: None,
            contact_id: None,
            limit: None,
            cursor: None,
        };
        let sales = books.bridge.block_on(client.operations(&query)).unwrap();
        assert_eq!(sales.operations.len(), 1);

        controller.shutdown();
    });
}
