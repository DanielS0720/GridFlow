use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_api::routes::periods::ClosePeriodRequest;
use gridflow_core::Currency;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::catalogs::{
    ContactForm, MoneyAccountForm, ProductForm, create_contact, create_money_account,
    create_product,
};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, ExpenseForm, ExpenseLineForm, LineForm, PaymentForm, TaxChoice,
    expense_categories, post_document, post_expense,
};
use gridflow_desktop::controller::settlements::{
    OwnerDirection, OwnerMovementForm, post_owner_movement,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{AppWindow, Documents, Operations, Settlements, StartupScreen};
use gridflow_store::{ContactKind, MoneyAccountKind};
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::{ComponentHandle, Model};
use tempfile::TempDir;

use super::common::{WAIT, fill, find, has, on_ui_thread, press, run_until, wait_for};

const LINES: usize = 25;

struct Books {
    _dir: TempDir,
    paths: AppPaths,
    bridge: Arc<Bridge>,
}

fn sale_lines(drill: uuid::Uuid) -> Vec<LineForm> {
    (0..LINES)
        .map(|_| LineForm {
            product_id: Some(drill),
            quantity: "1".into(),
            unit_price: "1,500.00".into(),
            tax: TaxChoice::Rate(1600),
            serials: Vec::new(),
        })
        .collect()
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
        let client = setup(&client, &form).await.unwrap().client;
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
        let till = create_money_account(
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
        let customer = create_contact(
            &client,
            &ContactForm {
                name: "Constructora Ruiz".into(),
                kind: ContactKind::Customer,
                ..ContactForm::default()
            },
        )
        .await
        .unwrap();
        let products = client.products().await.unwrap().products;
        let mxn = Currency::parse("MXN").unwrap();
        let credit = PaymentForm::Credit {
            due_date: String::new(),
        };
        let purchase = DocumentForm {
            kind: DocumentKind::Purchase,
            date: "2026-03-01".into(),
            contact_id: None,
            currency: "MXN".into(),
            rate: String::new(),
            memo: String::new(),
            payment: credit.clone(),
            lines: vec![LineForm {
                product_id: Some(drill),
                quantity: "30".into(),
                unit_price: "1,000.00".into(),
                tax: TaxChoice::Rate(1600),
                serials: Vec::new(),
            }],
        };
        post_document(&client, &purchase, mxn, &products, &[])
            .await
            .unwrap();
        let long = DocumentForm {
            kind: DocumentKind::Sale,
            date: "2026-03-05".into(),
            contact_id: Some(customer),
            memo: "Obra Norte".into(),
            lines: sale_lines(drill),
            ..purchase.clone()
        };
        post_document(&client, &long, mxn, &products, &[])
            .await
            .unwrap();
        let april = DocumentForm {
            kind: DocumentKind::Sale,
            date: "2026-04-15".into(),
            lines: vec![LineForm {
                product_id: Some(drill),
                quantity: "1".into(),
                unit_price: "1,500.00".into(),
                tax: TaxChoice::Rate(1600),
                serials: Vec::new(),
            }],
            ..purchase.clone()
        };
        post_document(&client, &april, mxn, &products, &[])
            .await
            .unwrap();
        let accounts = client.money_accounts().await.unwrap().money_accounts;
        let contribution = OwnerMovementForm {
            direction: OwnerDirection::Contribution,
            date: "2026-04-20".into(),
            money_account_id: Some(till),
            amount: "10.00".into(),
            rate: String::new(),
            memo: "Aporte".into(),
        };
        post_owner_movement(&client, &contribution, mxn, &accounts)
            .await
            .unwrap();
        client
            .close_period(&ClosePeriodRequest {
                through: NaiveDate::from_ymd_opt(2026, 3, 31).unwrap(),
            })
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

fn row_dated(app: &AppWindow, date: &str) -> i32 {
    let rows = app.global::<Operations>().get_rows();
    let index = (0..rows.row_count())
        .find(|row| {
            rows.row_data(*row)
                .and_then(|cells| cells.row_data(0))
                .is_some_and(|cell| cell.text == date)
        })
        .unwrap_or_else(|| panic!("no operation dated {date}"));
    i32::try_from(index).unwrap()
}

#[test]
fn correct_a_long_sale_from_a_closed_period_with_the_actions_in_view() {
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
        let today = chrono::Local::now().date_naive().to_string();

        press(&app, "Operations");
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 4
        });
        let operations = app.global::<Operations>();
        operations.set_status_index(1);
        operations.invoke_filter_edited("status".into());
        wait_until(&app, |app| {
            app.global::<Operations>().get_status_index() == 1
        });
        operations.set_from("2026-04-01".into());
        operations.invoke_filter_edited("from".into());
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 2
        });
        operations.set_from("2026-04".into());
        operations.invoke_filter_edited("from".into());
        assert_eq!(operations.get_errors().from, "");
        operations.set_from("2026-04-31".into());
        operations.invoke_filter_edited("from".into());
        assert_eq!(operations.get_errors().from, "invalid_date");
        assert_eq!(operations.get_rows().row_count(), 2);
        operations.set_from("".into());
        operations.set_status_index(0);
        operations.invoke_filter_edited("from".into());
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 4
        });
        assert!(!has(&app, AccessibleRole::Button, "Load more"));

        operations.invoke_select_row(row_dated(&app, "2026-03-05"));
        wait_until(&app, |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_lines().row_count() == LINES
        });
        assert_eq!(operations.get_kind(), "sale");
        assert_eq!(operations.get_contact(), "Constructora Ruiz");
        assert!(operations.get_period_closed());
        assert_eq!(operations.get_cancel_date(), today.as_str());
        assert_eq!(
            operations.get_entry_debits(),
            operations.get_entry_credits()
        );
        in_view(&app, "Cancel operation");
        in_view(&app, "Correct");

        press(&app, "Correct");
        assert_eq!(operations.get_confirming(), "correct");
        in_view(&app, "Keep it");
        in_view(&app, "Cancel and open the form");
        press(&app, "Keep it");
        assert_eq!(operations.get_confirming(), "");
        press(&app, "Correct");
        press(&app, "Cancel and open the form");
        assert!(app.get_busy());
        press(&app, "Purchases");
        assert_eq!(app.get_current_screen(), "operations");
        wait_until(&app, |app| {
            app.get_current_screen() == "sales"
                && app.global::<Documents>().get_lines().row_count() == LINES
        });
        let documents = app.global::<Documents>();
        assert_eq!(documents.get_date(), today.as_str());
        assert_eq!(documents.get_memo(), "Obra Norte");
        assert_eq!(documents.get_total_text(), "43,500.00");
        assert!(!documents.get_cash());
        press(&app, "Post sale");
        wait_until(&app, |app| {
            app.global::<Documents>().get_lines().row_count() == 1
                && app.global::<Documents>().get_recent_rows().row_count() == 3
        });

        press(&app, "Operations");
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 6
        });
        operations.invoke_select_row(row_dated(&app, "2026-03-01"));
        wait_until(&app, |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_kind() == "purchase"
        });
        press(&app, "Cancel operation");
        press(&app, "Yes, cancel it");
        wait_until(&app, |app| {
            app.global::<Operations>().get_errors().form == "cancel_layer_consumed"
        });
        assert_eq!(operations.get_errors().form_help, "inventory_adjustment");
        in_view(&app, "Cancel operation");

        operations.invoke_select_row(row_dated(&app, "2026-04-20"));
        wait_until(&app, |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_kind() == "owner_contribution"
        });
        press(&app, "Correct");
        press(&app, "Cancel and open the form");
        app.set_current_screen("sales".into());
        wait_until(&app, |app| app.get_toast_code() == "correction_not_opened");
        assert_eq!(app.get_current_screen(), "sales");
        press(&app, "Collections and payments");
        wait_until(&app, |app| {
            let settlements = app.global::<Settlements>();
            settlements.get_mode() == "owner_contribution" && settlements.get_memo() == "Aporte"
        });
        let settlements = app.global::<Settlements>();
        assert_eq!(settlements.get_amount(), "10.00");
        assert_eq!(settlements.get_date(), "2026-04-20");
        press(&app, "Operations");
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 7
        });
        operations.invoke_select_row(row_dated(&app, "2026-03-01"));
        wait_until(&app, |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_kind() == "purchase"
        });

        app.set_can_write(false);
        assert!(!has(&app, AccessibleRole::Button, "Cancel operation"));
        assert!(!has(&app, AccessibleRole::Button, "Correct"));

        controller.shutdown();
    });
}

#[test]
fn an_unposted_correction_blocks_the_next_one_until_it_is_recorded_or_cleared() {
    on_ui_thread(|| {
        let books = books();
        let app = AppWindow::new().unwrap();
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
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

        press(&app, "Operations");
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 4
        });
        let operations = app.global::<Operations>();
        operations.invoke_select_row(row_dated(&app, "2026-04-20"));
        wait_until(&app, |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_kind() == "owner_contribution"
        });
        assert_eq!(operations.get_pending_correction(), "");
        press(&app, "Correct");
        press(&app, "Cancel and open the form");
        wait_until(&app, |app| {
            app.get_current_screen() == "settlements"
                && app.global::<Settlements>().get_memo() == "Aporte"
        });
        let settlements = app.global::<Settlements>();
        settlements.set_memo("Aporte corregido".into());

        press(&app, "Operations");
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 5
        });
        operations.invoke_select_row(row_dated(&app, "2026-04-15"));
        wait_until(&app, |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_kind() == "sale"
        });
        assert_eq!(operations.get_pending_correction(), "settlements");
        assert_eq!(
            find(&app, AccessibleRole::Button, "Correct").accessible_enabled(),
            Some(false)
        );
        operations.invoke_ask("correct".into());
        assert_eq!(operations.get_confirming(), "");
        in_view(&app, "Go to the corrected form");

        press(&app, "Go to the corrected form");
        wait_until(&app, |app| app.get_current_screen() == "settlements");
        assert_eq!(settlements.get_memo(), "Aporte corregido");
        assert_eq!(settlements.get_mode(), "owner_contribution");
        press(&app, "Clear");
        assert_eq!(settlements.get_memo(), "");

        press(&app, "Operations");
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 5
        });
        operations.invoke_select_row(row_dated(&app, "2026-04-15"));
        wait_until(&app, |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_kind() == "sale"
        });
        assert_eq!(operations.get_pending_correction(), "");
        press(&app, "Correct");
        assert_eq!(operations.get_confirming(), "correct");

        controller.shutdown();
    });
}

fn correct_dated(app: &AppWindow, date: &str, kind: &'static str) {
    press(app, "Operations");
    let from = date.to_owned();
    wait_until(app, move |app| {
        let rows = app.global::<Operations>().get_rows();
        (0..rows.row_count()).any(|row| {
            rows.row_data(row)
                .and_then(|cells| cells.row_data(0))
                .is_some_and(|cell| cell.text == from.as_str())
        })
    });
    app.global::<Operations>()
        .invoke_select_row(row_dated(app, date));
    wait_until(app, move |app| {
        let operations = app.global::<Operations>();
        operations.get_has_detail() && operations.get_kind() == kind
    });
    press(app, "Correct");
    press(app, "Cancel and open the form");
}

#[test]
fn switching_kind_keeps_the_unposted_correction() {
    on_ui_thread(|| {
        let books = books();
        let app = AppWindow::new().unwrap();
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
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
        let client = controller.client().unwrap();
        books.bridge.block_on(async {
            let categories = client.categories().await.unwrap().categories;
            let expense = ExpenseForm {
                date: "2026-04-18".into(),
                contact_id: None,
                currency: "MXN".into(),
                rate: String::new(),
                memo: "Luz".into(),
                payment: PaymentForm::Credit {
                    due_date: String::new(),
                },
                lines: vec![ExpenseLineForm {
                    category_id: Some(expense_categories(&categories)[0].id),
                    description: "Recibo".into(),
                    subtotal: "100.00".into(),
                    tax: TaxChoice::Rate(1600),
                }],
            };
            post_expense(&client, &expense, Currency::parse("MXN").unwrap(), &[])
                .await
                .unwrap();
        });
        let documents = app.global::<Documents>();
        let operations = app.global::<Operations>();

        correct_dated(&app, "2026-04-15", "sale");
        wait_until(&app, |app| {
            app.get_current_screen() == "sales"
                && app.global::<Documents>().get_total_text() == "1,740.00"
        });
        documents.set_memo("Venta corregida".into());
        documents.invoke_edit_line(0, "quantity".into(), "2".into());
        documents.invoke_add_line();
        assert_eq!(documents.get_lines().row_count(), 2);
        press(&app, "Purchases");
        assert_eq!(documents.get_memo(), "");
        assert_eq!(documents.get_lines().row_count(), 1);
        press(&app, "Operations");
        assert_eq!(operations.get_pending_correction(), "sales");
        press(&app, "Go to the corrected form");
        wait_until(&app, |app| {
            app.global::<Documents>().get_memo() == "Venta corregida"
        });
        assert_eq!(app.get_current_screen(), "sales");
        assert_eq!(documents.get_lines().row_count(), 2);
        let line = documents.get_lines().row_data(0).unwrap();
        assert_eq!(line.quantity, "2");
        assert_eq!(line.product_index, 1);
        assert!(!documents.get_cash());
        documents.invoke_remove_line(1);
        assert_eq!(documents.get_total_text(), "3,480.00");

        press(&app, "Post sale");
        assert!(app.get_busy());
        press(&app, "Purchases");
        wait_until(&app, |app| !app.get_busy());
        press(&app, "Operations");
        assert_eq!(operations.get_pending_correction(), "");

        correct_dated(&app, "2026-04-18", "expense");
        wait_until(&app, |app| app.global::<Documents>().get_memo() == "Luz");
        documents.set_memo("Luz corregida".into());
        press(&app, "Sales");
        assert_eq!(documents.get_memo(), "");
        press(&app, "Expenses");
        wait_until(&app, |app| {
            app.global::<Documents>().get_memo() == "Luz corregida"
        });
        let line = documents.get_lines().row_data(0).unwrap();
        assert_eq!(line.description, "Recibo");
        assert_eq!(line.category_index, 1);
        press(&app, "Clear");
        press(&app, "Operations");
        assert_eq!(operations.get_pending_correction(), "");

        drop(app);
        controller.shutdown();
    });
}
