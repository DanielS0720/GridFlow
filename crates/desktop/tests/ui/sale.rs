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
use gridflow_desktop::{AppWindow, Credits, Documents, Messages, PostedWarning, StartupScreen};
use gridflow_store::MoneyAccountKind;
use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use tempfile::TempDir;

use i_slint_backend_testing::AccessibleRole;

use super::common::{WAIT, fill, find, on_ui_thread, press, run_until, visible_text, wait_for};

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
        post_document(&client, &purchase, mxn, &products, &[])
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

fn sign_in(books: &Books) -> (AppWindow, Controller) {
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
    (app, controller)
}

fn open_sales(app: &AppWindow) {
    press(app, "Sales");
    wait_until(app, |app| {
        let documents = app.global::<Documents>();
        documents.get_product_names().row_count() == 2
            && documents.get_account_names().row_count() == 1
    });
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

#[test]
fn refusal_after_leaving_is_a_toast() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = sign_in(&books);
        open_sales(&app);
        let documents = app.global::<Documents>();
        documents.invoke_choose_line(0, "product".into(), 1);
        fill(&app, "Quantity, line 1", "9");
        fill(&app, "Unit price, line 1", "1,500.00");
        press(&app, "Post sale");
        press(&app, "Purchases");
        wait_until(&app, |app| app.get_toast_code() == "insufficient_stock");
        assert_eq!(
            app.get_toast_detail(),
            "insufficient stock for Taladro: 5 available"
        );
        assert_eq!(app.get_current_screen(), "purchases");
        controller.shutdown();
    });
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

fn overlaps(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

#[test]
fn warnings_and_error_stack_below_the_form() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = sign_in(&books);
        open_sales(&app);
        let named = app
            .global::<Messages>()
            .invoke_warning_text("serial_suggested".into(), "Generador".into());
        assert!(named.contains("Generador"), "{named}");
        let warnings: Vec<PostedWarning> = ["Generador", "Taladro", "Sierra", "Lijadora"]
            .into_iter()
            .map(|name| PostedWarning {
                code: "serial_suggested".into(),
                detail: name.into(),
                topic: "serial_threshold".into(),
            })
            .collect();
        app.set_warnings(ModelRc::new(VecModel::from(warnings)));
        app.set_toast_detail("".into());
        app.set_toast_code("period_closed".into());
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 1400.0));

        let post = rect(&find(&app, AccessibleRole::Button, "Post sale"));
        let clear = rect(&find(&app, AccessibleRole::Button, "Clear"));
        let dismiss_warnings = rect(&find(&app, AccessibleRole::Button, "Dismiss warnings"));
        let dismiss_error = rect(&find(&app, AccessibleRole::Button, "Dismiss"));
        let texts: Vec<(f32, f32, f32, f32)> =
            ElementHandle::find_by_accessible_label(&app, &named)
                .map(|element| rect(&element))
                .collect();
        let last = ElementHandle::find_by_accessible_label(
            &app,
            app.global::<Messages>()
                .invoke_warning_text("serial_suggested".into(), "Lijadora".into())
                .as_str(),
        )
        .map(|element| rect(&element))
        .next()
        .unwrap();
        assert_eq!(texts.len(), 1);
        let error_text = app
            .global::<Messages>()
            .invoke_error_text("period_closed".into(), "".into());
        let error = ElementHandle::find_by_accessible_label(&app, error_text.as_str())
            .map(|element| rect(&element))
            .next()
            .unwrap();
        for toast in [texts[0], last, dismiss_warnings, dismiss_error, error] {
            assert!(!overlaps(post, toast), "{post:?} {toast:?}");
            assert!(!overlaps(clear, toast), "{clear:?} {toast:?}");
        }
        for warning in [texts[0], last, dismiss_warnings] {
            assert!(!overlaps(warning, error), "{warning:?} {error:?}");
            assert!(
                !overlaps(warning, dismiss_error),
                "{warning:?} {dismiss_error:?}"
            );
        }
        assert!(
            dismiss_warnings.3 <= error.1,
            "{dismiss_warnings:?} {error:?}"
        );
        controller.shutdown();
    });
}

#[test]
fn expense_and_supplier_return_from_the_screens() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = sign_in(&books);
        let client = controller.client().unwrap();

        press(&app, "Expenses");
        wait_until(&app, |app| {
            app.global::<Documents>().get_category_names().row_count() > 1
        });
        let documents = app.global::<Documents>();
        let names: Vec<String> = documents
            .get_category_names()
            .iter()
            .map(|name| name.to_string())
            .collect();
        let isr = names
            .iter()
            .position(|name| name.starts_with("ISR"))
            .unwrap();
        documents.invoke_choose_line(0, "category".into(), i32::try_from(isr).unwrap());
        documents.set_payment_index(1);
        documents.invoke_header_edited("payment".into());
        fill(&app, "Description, line 1", "ISR de febrero");
        fill(&app, "Amount, line 1", "2,500.00");
        assert_eq!(documents.get_total_text(), "2,900.00");
        press(&app, "Post expense");
        wait_until(&app, |app| {
            !app.get_busy() && app.global::<Documents>().get_recent_rows().row_count() == 1
        });
        assert_eq!(documents.get_errors().form, "");

        press(&app, "Purchases");
        wait_until(&app, |app| {
            app.global::<Documents>().get_recent_rows().row_count() == 1
        });
        documents.invoke_select_recent(0);
        assert!(documents.get_row_selected());
        press(&app, "Return to the supplier");
        wait_until(&app, |app| app.global::<Credits>().get_mode() == "return");
        let credits = app.global::<Credits>();
        let line = credits.get_lines().row_data(0).unwrap();
        assert_eq!(line.description, "Taladro");
        assert_eq!(line.returnable, "5");
        assert_eq!(line.amount, "5");
        fill(&app, "Quantity returned, line 1", "9");
        press(&app, "Post return");
        wait_until(&app, |app| {
            !app.get_busy()
                && app
                    .global::<Credits>()
                    .get_lines()
                    .row_data(0)
                    .is_some_and(|line| line.amount_error == "exceeds_returnable")
        });
        fill(&app, "Quantity returned, line 1", "1");
        press(&app, "Post return");
        wait_until(&app, |app| {
            !app.get_busy() && app.global::<Credits>().get_mode().is_empty()
        });

        let query = gridflow_api::routes::operations::OperationsQuery {
            kind: Some(gridflow_store::OperationKind::SupplierReturn),
            from: None,
            to: None,
            status: None,
            contact_id: None,
            limit: None,
            cursor: None,
        };
        let returns = books.bridge.block_on(client.operations(&query)).unwrap();
        assert_eq!(returns.operations.len(), 1);
        let query = gridflow_api::routes::operations::OperationsQuery {
            kind: Some(gridflow_store::OperationKind::Expense),
            ..query
        };
        let expenses = books.bridge.block_on(client.operations(&query)).unwrap();
        assert_eq!(expenses.operations.len(), 1);

        controller.shutdown();
    });
}
