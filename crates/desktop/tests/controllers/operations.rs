use chrono::{Days, NaiveDate};
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::periods::ClosePeriodRequest;
use gridflow_client::ApiClient;
use gridflow_core::{AssetCategory, Currency};
use gridflow_desktop::controller::Screen;
use gridflow_desktop::controller::assets::{AssetForm, DisposalForm, post_asset, post_disposal};
use gridflow_desktop::controller::catalogs::{
    ContactForm, MoneyAccountForm, ProductForm, create_contact, create_money_account,
    create_product,
};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, ExpenseForm, ExpenseLineForm, LineForm, PaymentForm,
    PostError, TaxChoice, expense_categories, post_document, post_expense,
};
use gridflow_desktop::controller::operations::{
    CorrectionDraft, LoadedOperation, OperationDetailView, OperationsFilter, PAGE_SIZE, cancel,
    correct, load_operation, load_page,
};
use gridflow_desktop::controller::production_orders::{
    ProductionForm, ProductionInputForm, post_production,
};
use gridflow_desktop::controller::settlements::{
    AllocationForm, OwnerDirection, OwnerMovementForm, SettlementForm, TransferForm,
    open_item_rows, post_owner_movement, post_settlement, post_transfer,
};
use gridflow_desktop::controller::startup::{Backend, FormErrors, SetupForm, connect, setup};
use gridflow_desktop::help::HelpTopic;
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{
    ContactKind, MoneyAccountKind, OpenItemKind, OperationKind, OperationStatus, ProductKind,
};
use serde_json::Value;
use tempfile::TempDir;
use uuid::Uuid;

use crate::proxy::Proxy;

const IVA16: TaxChoice = TaxChoice::Rate(1600);

struct Books {
    _dir: TempDir,
    backend: Option<Backend>,
    client: ApiClient,
}

impl Books {
    async fn close(self) {
        if let Some(Backend::Local(api)) = self.backend {
            api.stop().await.unwrap();
        }
    }

    async fn accounts(&self) -> Vec<MoneyAccountDto> {
        self.client.money_accounts().await.unwrap().money_accounts
    }

    async fn document(&self, form: &DocumentForm) -> Uuid {
        let products = self.client.products().await.unwrap().products;
        let accounts = self.accounts().await;
        post_document(
            &self.client,
            DraftKey::new(),
            form,
            mxn(),
            &products,
            &accounts,
        )
        .await
        .unwrap()
        .operation_id
    }

    async fn contribution(&self, account: Uuid, date: &str) -> Uuid {
        let form = OwnerMovementForm {
            direction: OwnerDirection::Contribution,
            date: date.into(),
            money_account_id: Some(account),
            amount: "10.00".into(),
            rate: String::new(),
            memo: String::new(),
        };
        post_owner_movement(
            &self.client,
            DraftKey::new(),
            &form,
            mxn(),
            &self.accounts().await,
        )
        .await
        .unwrap()
        .operation_id
    }

    async fn loaded(&self, id: Uuid) -> LoadedOperation {
        load_operation(&self.client, id).await.unwrap()
    }

    async fn view(&self, id: Uuid, today: NaiveDate) -> OperationDetailView {
        let loaded = self.loaded(id).await;
        let contacts = self.client.contacts().await.unwrap().contacts;
        let categories = self.client.categories().await.unwrap().categories;
        OperationDetailView::new(
            &loaded,
            &contacts,
            &self.accounts().await,
            &categories,
            mxn(),
            today,
        )
    }

    async fn status(&self, id: Uuid) -> OperationStatus {
        self.client
            .operation(id)
            .await
            .unwrap()
            .operation
            .header
            .status
    }
}

async fn books() -> Books {
    let dir = TempDir::new().unwrap();
    let mode = Mode::Local {
        database: dir.path().join("books.db"),
    };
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
        setup_code: None,
    };
    let session = setup(&client, &form).await.unwrap();
    Books {
        _dir: dir,
        backend,
        client: session.client,
    }
}

fn mxn() -> Currency {
    Currency::parse("MXN").unwrap()
}

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

async fn account(client: &ApiClient, name: &str, currency: &str) -> Uuid {
    let form = MoneyAccountForm {
        name: name.into(),
        kind: MoneyAccountKind::Cash,
        currency: currency.into(),
        active: true,
    };
    create_money_account(client, &form).await.unwrap()
}

async fn contact(client: &ApiClient, name: &str, kind: ContactKind) -> Uuid {
    let form = ContactForm {
        name: name.into(),
        kind,
        ..ContactForm::default()
    };
    create_contact(client, &form).await.unwrap()
}

async fn drill(client: &ApiClient) -> Uuid {
    let form = ProductForm {
        name: "Taladro".into(),
        unit: "pza".into(),
        ..ProductForm::default()
    };
    create_product(client, &form).await.unwrap()
}

fn line(product_id: Uuid, quantity: &str, unit_price: &str, tax: TaxChoice) -> LineForm {
    LineForm {
        product_id: Some(product_id),
        quantity: quantity.into(),
        unit_price: unit_price.into(),
        tax,
        serials: Vec::new(),
    }
}

fn document(
    kind: DocumentKind,
    date: &str,
    payment: PaymentForm,
    lines: Vec<LineForm>,
) -> DocumentForm {
    DocumentForm {
        kind,
        date: date.into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment,
        lines,
    }
}

fn credit(due_date: &str) -> PaymentForm {
    PaymentForm::Credit {
        due_date: due_date.into(),
    }
}

fn cash(money_account_id: Uuid) -> PaymentForm {
    PaymentForm::Cash {
        money_account_id: Some(money_account_id),
        amount: String::new(),
    }
}

fn invalid<T>(result: Result<T, PostError>) -> FormErrors {
    match result {
        Err(PostError::Invalid(errors)) => errors,
        Err(PostError::Failed(error)) => panic!("expected form errors, got {error:?}"),
        Ok(_) => panic!("expected form errors, it was recorded"),
    }
}

fn without_date(request: impl serde::Serialize) -> Value {
    let mut value = serde_json::to_value(request).unwrap();
    value.as_object_mut().unwrap().remove("date");
    value
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pages_follow_the_cursor() {
    let books = books().await;
    let client = &books.client;
    let till = account(client, "Caja", "MXN").await;
    let supplier = contact(client, "Ferremayoreo", ContactKind::Supplier).await;
    let drill = drill(client).await;
    let start = day("2026-01-01");
    let mut contributions = Vec::new();
    for offset in 0..150 {
        let date = start.checked_add_days(Days::new(offset)).unwrap();
        contributions.push(books.contribution(till, &date.to_string()).await);
    }
    let mut purchase = document(
        DocumentKind::Purchase,
        "2026-06-01",
        credit(""),
        vec![line(drill, "1", "100.00", IVA16)],
    );
    purchase.contact_id = Some(supplier);
    let bought = books.document(&purchase).await;

    let everything = OperationsFilter::default();
    assert_eq!(everything.query(None).unwrap().limit, Some(PAGE_SIZE));
    let first = load_page(client, &everything, None).await.unwrap();
    assert_eq!(first.rows.len(), 100);
    assert_eq!(first.rows[0].id, bought);
    assert_eq!(first.rows[0].date, "2026-06-01");
    assert_eq!(first.rows[0].kind_key, "purchase");
    assert_eq!(first.rows[0].contact, "Ferremayoreo");
    assert_eq!(first.rows[1].kind_key, "owner_contribution");
    let cursor = first.next_cursor.clone().unwrap();
    let second = load_page(client, &everything, Some(cursor)).await.unwrap();
    assert_eq!(second.rows.len(), 51);
    assert!(second.next_cursor.is_none());
    let mut ids: Vec<Uuid> = first
        .rows
        .iter()
        .chain(&second.rows)
        .map(|row| row.id)
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 151);
    assert_eq!(second.rows.last().unwrap().date, "2026-01-01");

    let february = OperationsFilter {
        kind: Some(OperationKind::OwnerContribution),
        from: "2026-02-01".into(),
        to: " 2026-02-28 ".into(),
        ..OperationsFilter::default()
    };
    let page = load_page(client, &february, None).await.unwrap();
    assert_eq!(page.rows.len(), 28);
    assert!(page.next_cursor.is_none());
    assert!(
        page.rows
            .iter()
            .all(|row| row.kind_key == "owner_contribution" && row.date.starts_with("2026-02"))
    );

    let theirs = OperationsFilter {
        contact_id: Some(supplier),
        ..OperationsFilter::default()
    };
    let page = load_page(client, &theirs, None).await.unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].id, bought);

    cancel(
        client,
        DraftKey::new(),
        contributions[10],
        OperationKind::OwnerContribution,
        "2026-01-11",
    )
    .await
    .unwrap();
    let cancelled = OperationsFilter {
        status: Some(OperationStatus::Cancelled),
        ..OperationsFilter::default()
    };
    let page = load_page(client, &cancelled, None).await.unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].id, contributions[10]);
    assert_eq!(page.rows[0].status_key, "cancelled");

    let wrong = OperationsFilter {
        from: "2026-13-01".into(),
        ..OperationsFilter::default()
    };
    assert_eq!(
        wrong.query(None).unwrap_err().get("from"),
        Some("invalid_date")
    );
    let backwards = OperationsFilter {
        from: "2026-03-01".into(),
        to: "2026-02-01".into(),
        ..OperationsFilter::default()
    };
    assert_eq!(
        backwards.query(None).unwrap_err().get("to"),
        Some("date_range")
    );
    assert_eq!(
        invalid(load_page(client, &backwards, None).await).get("to"),
        Some("date_range")
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_in_closed_period_uses_today() {
    let books = books().await;
    let client = &books.client;
    let till = account(client, "Caja", "MXN").await;
    let march = books.contribution(till, "2026-03-10").await;
    let april = books.contribution(till, "2026-04-10").await;
    client
        .close_period(&ClosePeriodRequest {
            through: day("2026-03-31"),
        })
        .await
        .unwrap();
    let today = chrono::Local::now().date_naive();

    let open = books.view(april, today).await;
    assert!(!open.period_closed);
    assert_eq!(open.cancel_date, "2026-04-10");
    assert_eq!(open.blocked, None);

    let closed = books.view(march, today).await;
    assert!(closed.period_closed);
    assert_eq!(closed.closed_through, Some(day("2026-03-31")));
    assert_eq!(closed.cancel_date, today.to_string());
    assert_eq!(closed.blocked, None);
    assert_eq!(closed.movements.len(), 1);
    assert_eq!(closed.movements[0].account, "Caja");
    assert_eq!(closed.movements[0].amount, "10.00 MXN");

    let refused = invalid(
        cancel(
            client,
            DraftKey::new(),
            march,
            OperationKind::OwnerContribution,
            "2026-03-31",
        )
        .await,
    );
    assert_eq!(refused.get("date"), Some("period_closed"));
    assert_eq!(refused.get("form"), Some("period_closed"));
    assert_eq!(refused.get("form_help"), Some(HelpTopic::PeriodClose.key()));
    assert_eq!(
        invalid(
            cancel(
                client,
                DraftKey::new(),
                march,
                OperationKind::OwnerContribution,
                "31/03/2026"
            )
            .await
        )
        .get("date"),
        Some("invalid_date")
    );
    assert_eq!(books.status(march).await, OperationStatus::Active);

    let posted = cancel(
        client,
        DraftKey::new(),
        march,
        OperationKind::OwnerContribution,
        &closed.cancel_date,
    )
    .await
    .unwrap();
    let reversal = &posted.operation.header;
    assert_eq!(reversal.kind, OperationKind::Cancellation);
    assert_eq!(reversal.cancels_id, Some(march));
    assert_eq!(reversal.date, today);
    assert_eq!(books.status(march).await, OperationStatus::Cancelled);
    let after = books.view(posted.operation.header.id, today).await;
    assert_eq!(after.entry.len(), 2);
    assert_eq!(after.entry_date, today);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn correct_sale_prefills_every_field() {
    let books = books().await;
    let client = &books.client;
    let till = account(client, "Caja", "MXN").await;
    let customer = contact(client, "Constructora Ruiz", ContactKind::Customer).await;
    let drill = drill(client).await;
    books
        .document(&document(
            DocumentKind::Purchase,
            "2026-03-01",
            credit(""),
            vec![line(drill, "10", "100.00", IVA16)],
        ))
        .await;
    let accounts = books.accounts().await;

    let mut sale = document(
        DocumentKind::Sale,
        "2026-03-10",
        cash(till),
        vec![
            line(drill, "2", "1,500.00", IVA16),
            line(drill, "1.5", "99.99", TaxChoice::Exempt),
        ],
    );
    sale.contact_id = Some(customer);
    sale.memo = "Factura A-17".into();
    let request = sale.to_sale(mxn(), &accounts).unwrap();
    let sold = books.document(&sale).await;

    let loaded = books.loaded(sold).await;
    let today = chrono::Local::now().date_naive();
    let view = books.view(sold, today).await;
    assert!(view.correctable);
    assert_eq!(view.contact, "Constructora Ruiz");
    assert_eq!(view.lines.len(), 2);
    assert_eq!(view.lines[0].quantity, "2");
    assert_eq!(view.lines[0].unit_price, "1,500.00");
    assert_eq!(view.lines[0].total, "3,480.00");
    assert!(view.entry.len() >= 4);
    assert_eq!(view.entry_debits, view.entry_credits);

    let correction = correct(
        client,
        DraftKey::new(),
        &loaded,
        &view.cancel_date,
        &accounts,
    )
    .await
    .unwrap();
    assert_eq!(
        correction.cancellation.operation.header.cancels_id,
        Some(sold)
    );
    assert_eq!(books.status(sold).await, OperationStatus::Cancelled);
    let CorrectionDraft::Document(form) = correction.draft else {
        panic!("expected a sale form");
    };
    assert_eq!(form.kind, DocumentKind::Sale);
    assert_eq!(form.date, "2026-03-10");
    assert_eq!(form.memo, "Factura A-17");
    assert_eq!(form.contact_id, Some(customer));
    assert_eq!(form.lines[1].quantity, "1.5");
    assert_eq!(form.lines[1].unit_price, "99.99");
    assert_eq!(form.lines[1].tax, TaxChoice::Exempt);
    let again = form.to_sale(mxn(), &accounts).unwrap();
    assert_eq!(without_date(&again), without_date(&request));
    books.document(&form).await;

    let mut owed = document(
        DocumentKind::Sale,
        "2026-03-12",
        credit("2026-04-12"),
        vec![line(drill, "1", "1,500.00", IVA16)],
    );
    owed.contact_id = Some(customer);
    let request = owed.to_sale(mxn(), &accounts).unwrap();
    let on_credit = books.document(&owed).await;
    let loaded = books.loaded(on_credit).await;
    let correction = correct(client, DraftKey::new(), &loaded, "2026-03-12", &accounts)
        .await
        .unwrap();
    let CorrectionDraft::Document(form) = correction.draft else {
        panic!("expected a sale form");
    };
    assert_eq!(
        form.payment,
        PaymentForm::Credit {
            due_date: "2026-04-12".into()
        }
    );
    assert_eq!(
        without_date(form.to_sale(mxn(), &accounts).unwrap()),
        without_date(&request)
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn other_kinds_correct_into_their_forms() {
    let books = books().await;
    let client = &books.client;
    let till = account(client, "Caja", "MXN").await;
    let bank = account(client, "Banco", "MXN").await;
    let customer = contact(client, "Constructora Ruiz", ContactKind::Customer).await;
    let drill = drill(client).await;
    books
        .document(&document(
            DocumentKind::Purchase,
            "2026-03-01",
            credit(""),
            vec![line(drill, "10", "100.00", IVA16)],
        ))
        .await;
    let accounts = books.accounts().await;
    let today = chrono::Local::now().date_naive();

    let categories = client.categories().await.unwrap().categories;
    let rent = expense_categories(&categories)
        .into_iter()
        .find(|category| category.name == "Renta")
        .unwrap()
        .id;
    let expense = ExpenseForm {
        date: "2026-03-05".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: "Marzo".into(),
        payment: cash(bank),
        lines: vec![ExpenseLineForm {
            category_id: Some(rent),
            description: "Renta de marzo".into(),
            subtotal: "10,000.00".into(),
            tax: IVA16,
        }],
    };
    let request = expense.to_request(mxn(), &accounts).unwrap();
    let paid = post_expense(client, DraftKey::new(), &expense, mxn(), &accounts)
        .await
        .unwrap()
        .operation_id;
    let correction = correct(
        client,
        DraftKey::new(),
        &books.loaded(paid).await,
        "2026-03-05",
        &accounts,
    )
    .await
    .unwrap();
    let CorrectionDraft::Expense(form) = correction.draft else {
        panic!("expected an expense form");
    };
    assert_eq!(
        without_date(form.to_request(mxn(), &accounts).unwrap()),
        without_date(&request)
    );

    let mut sale = document(
        DocumentKind::Sale,
        "2026-03-10",
        credit(""),
        vec![line(drill, "1", "1,000.00", IVA16)],
    );
    sale.contact_id = Some(customer);
    books.document(&sale).await;
    let rows = open_item_rows(client, OpenItemKind::Receivable)
        .await
        .unwrap();
    let collection = SettlementForm {
        kind: OpenItemKind::Receivable,
        date: "2026-03-20".into(),
        money_account_id: Some(till),
        account_amount: String::new(),
        rate: String::new(),
        memo: "Abono".into(),
        allocations: vec![AllocationForm {
            open_item_id: rows[0].id,
            amount: "500.00".into(),
        }],
    };
    let request = collection.to_request(mxn(), &accounts, &rows).unwrap();
    let collected = post_settlement(
        client,
        DraftKey::new(),
        &collection,
        mxn(),
        &accounts,
        &rows,
    )
    .await
    .unwrap()
    .operation_id;
    let view = books.view(collected, today).await;
    assert_eq!(view.settlements.len(), 1);
    assert_eq!(view.settlements[0].amount, "500.00 MXN");
    let correction = correct(
        client,
        DraftKey::new(),
        &books.loaded(collected).await,
        "2026-03-20",
        &accounts,
    )
    .await
    .unwrap();
    let CorrectionDraft::Settlement(form) = correction.draft else {
        panic!("expected a collection form");
    };
    let rows = open_item_rows(client, OpenItemKind::Receivable)
        .await
        .unwrap();
    assert_eq!(rows[0].outstanding, 116_000);
    assert_eq!(
        without_date(form.to_request(mxn(), &accounts, &rows).unwrap()),
        without_date(&request)
    );

    let transfer = TransferForm {
        date: "2026-03-21".into(),
        from_account_id: Some(till),
        to_account_id: Some(bank),
        amount_sent: "250.00".into(),
        amount_received: String::new(),
        rate: String::new(),
        memo: "Depósito".into(),
    };
    let request = transfer.to_request(mxn(), &accounts).unwrap();
    let moved = post_transfer(client, DraftKey::new(), &transfer, mxn(), &accounts)
        .await
        .unwrap()
        .operation_id;
    let correction = correct(
        client,
        DraftKey::new(),
        &books.loaded(moved).await,
        "2026-03-21",
        &accounts,
    )
    .await
    .unwrap();
    let CorrectionDraft::Transfer(form) = correction.draft else {
        panic!("expected a transfer form");
    };
    assert_eq!(
        without_date(form.to_request(mxn(), &accounts).unwrap()),
        without_date(&request)
    );

    let withdrawal = OwnerMovementForm {
        direction: OwnerDirection::Withdrawal,
        date: "2026-03-22".into(),
        money_account_id: Some(bank),
        amount: "100.00".into(),
        rate: String::new(),
        memo: String::new(),
    };
    let request = withdrawal.to_request(mxn(), &accounts).unwrap();
    let taken = post_owner_movement(client, DraftKey::new(), &withdrawal, mxn(), &accounts)
        .await
        .unwrap()
        .operation_id;
    let correction = correct(
        client,
        DraftKey::new(),
        &books.loaded(taken).await,
        "2026-03-22",
        &accounts,
    )
    .await
    .unwrap();
    let CorrectionDraft::Owner(form) = correction.draft else {
        panic!("expected an owner movement form");
    };
    assert_eq!(form.direction, OwnerDirection::Withdrawal);
    assert_eq!(
        without_date(form.to_request(mxn(), &accounts).unwrap()),
        without_date(&request)
    );

    let laptop = AssetForm {
        date: "2026-03-25".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: credit("2026-04-25"),
        name: "Laptop".into(),
        category: AssetCategory::Computer,
        subtotal: "20,000.00".into(),
        tax: IVA16,
        annual_rate: "12.5".into(),
        in_service_date: "2026-03-26".into(),
    };
    let request = laptop.to_request(mxn(), &accounts).unwrap();
    let bought = post_asset(client, DraftKey::new(), &laptop, mxn(), &accounts)
        .await
        .unwrap()
        .operation_id;
    let correction = correct(
        client,
        DraftKey::new(),
        &books.loaded(bought).await,
        "2026-03-25",
        &accounts,
    )
    .await
    .unwrap();
    let CorrectionDraft::Asset(form) = correction.draft else {
        panic!("expected an asset form");
    };
    assert_eq!(form.annual_rate, "12.5");
    assert_eq!(
        without_date(form.to_request(mxn(), &accounts).unwrap()),
        without_date(&request)
    );

    let contributed = books.contribution(till, "2026-03-26").await;
    assert!(books.view(contributed, today).await.correctable);
    let reversal = books
        .view(correction.cancellation.operation.header.id, today)
        .await;
    assert!(!reversal.correctable);
    assert_eq!(reversal.blocked, Some("not_cancellable"));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn already_cancelled_is_explained() {
    let books = books().await;
    let client = &books.client;
    let till = account(client, "Caja", "MXN").await;
    let id = books.contribution(till, "2026-03-10").await;
    let posted = cancel(
        client,
        DraftKey::new(),
        id,
        OperationKind::OwnerContribution,
        "2026-03-10",
    )
    .await
    .unwrap();
    let today = chrono::Local::now().date_naive();

    let view = books.view(id, today).await;
    assert_eq!(view.status, OperationStatus::Cancelled);
    assert_eq!(view.blocked, Some("already_cancelled"));
    let errors = invalid(
        cancel(
            client,
            DraftKey::new(),
            id,
            OperationKind::OwnerContribution,
            "2026-03-10",
        )
        .await,
    );
    assert_eq!(errors.get("form"), Some("already_cancelled"));
    assert_eq!(
        errors.get("form_help"),
        Some(HelpTopic::CancelAndCorrect.key())
    );
    let accounts = books.accounts().await;
    let loaded = books.loaded(id).await;
    let errors = invalid(correct(client, DraftKey::new(), &loaded, "2026-03-10", &accounts).await);
    assert_eq!(errors.get("form"), Some("already_cancelled"));

    let reversal = posted.operation.header.id;
    let view = books.view(reversal, today).await;
    assert_eq!(view.kind, OperationKind::Cancellation);
    assert_eq!(view.cancels_id, Some(id));
    assert_eq!(view.blocked, Some("not_cancellable"));
    let errors = invalid(
        cancel(
            client,
            DraftKey::new(),
            reversal,
            OperationKind::Cancellation,
            "2026-03-10",
        )
        .await,
    );
    assert_eq!(errors.get("form"), Some("not_cancellable"));
    assert_eq!(
        errors.get("form_help"),
        Some(HelpTopic::CancelAndCorrect.key())
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn has_dependents_is_explained() {
    let books = books().await;
    let client = &books.client;
    let till = account(client, "Caja", "MXN").await;
    let customer = contact(client, "Constructora Ruiz", ContactKind::Customer).await;
    let drill = drill(client).await;
    books
        .document(&document(
            DocumentKind::Purchase,
            "2026-03-01",
            credit(""),
            vec![line(drill, "10", "100.00", IVA16)],
        ))
        .await;
    let mut sale = document(
        DocumentKind::Sale,
        "2026-03-10",
        credit(""),
        vec![line(drill, "1", "1,000.00", IVA16)],
    );
    sale.contact_id = Some(customer);
    let sold = books.document(&sale).await;
    let accounts = books.accounts().await;
    let rows = open_item_rows(client, OpenItemKind::Receivable)
        .await
        .unwrap();
    let collection = SettlementForm {
        kind: OpenItemKind::Receivable,
        date: "2026-03-20".into(),
        money_account_id: Some(till),
        account_amount: String::new(),
        rate: String::new(),
        memo: String::new(),
        allocations: vec![AllocationForm {
            open_item_id: rows[0].id,
            amount: "1,160.00".into(),
        }],
    };
    let collected = post_settlement(
        client,
        DraftKey::new(),
        &collection,
        mxn(),
        &accounts,
        &rows,
    )
    .await
    .unwrap()
    .operation_id;

    let errors = invalid(
        cancel(
            client,
            DraftKey::new(),
            sold,
            OperationKind::Sale,
            "2026-03-10",
        )
        .await,
    );
    assert_eq!(errors.get("form"), Some("has_dependents"));
    assert_eq!(
        errors.get("form_help"),
        Some(HelpTopic::CancelAndCorrect.key())
    );
    assert!(!errors.get("form_detail").unwrap_or_default().is_empty());
    let errors = invalid(
        correct(
            client,
            DraftKey::new(),
            &books.loaded(sold).await,
            "2026-03-10",
            &accounts,
        )
        .await,
    );
    assert_eq!(errors.get("form"), Some("has_dependents"));
    assert_eq!(books.status(sold).await, OperationStatus::Active);

    cancel(
        client,
        DraftKey::new(),
        collected,
        OperationKind::Collection,
        "2026-03-20",
    )
    .await
    .unwrap();
    cancel(
        client,
        DraftKey::new(),
        sold,
        OperationKind::Sale,
        "2026-03-10",
    )
    .await
    .unwrap();
    assert_eq!(books.status(sold).await, OperationStatus::Cancelled);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn foreign_currency_corrections_keep_rates_and_amounts() {
    let books = books().await;
    let client = &books.client;
    let till = account(client, "Caja", "MXN").await;
    let dollars = account(client, "Dólares", "USD").await;
    let customer = contact(client, "Constructora Ruiz", ContactKind::Customer).await;
    let drill = drill(client).await;
    books
        .document(&document(
            DocumentKind::Purchase,
            "2026-03-01",
            credit(""),
            vec![line(drill, "10", "100.00", IVA16)],
        ))
        .await;
    let accounts = books.accounts().await;

    let mut sale = document(
        DocumentKind::Sale,
        "2026-03-10",
        PaymentForm::Cash {
            money_account_id: Some(till),
            amount: "2,001.00".into(),
        },
        vec![line(drill, "1", "100.00", IVA16)],
    );
    sale.currency = "USD".into();
    sale.rate = "17.25".into();
    let request = sale.to_sale(mxn(), &accounts).unwrap();
    let sold = books.document(&sale).await;
    let correction = correct(
        client,
        DraftKey::new(),
        &books.loaded(sold).await,
        "2026-03-10",
        &accounts,
    )
    .await
    .unwrap();
    let CorrectionDraft::Document(form) = correction.draft else {
        panic!("expected a sale form");
    };
    assert_eq!(form.currency, "USD");
    assert_eq!(form.rate, "17.25");
    assert_eq!(
        form.payment,
        PaymentForm::Cash {
            money_account_id: Some(till),
            amount: "2,001.00".into(),
        }
    );
    assert_eq!(
        without_date(form.to_sale(mxn(), &accounts).unwrap()),
        without_date(&request)
    );

    let mut owed = document(
        DocumentKind::Sale,
        "2026-03-11",
        credit(""),
        vec![line(drill, "2", "100.00", IVA16)],
    );
    owed.contact_id = Some(customer);
    owed.currency = "USD".into();
    owed.rate = "17.00".into();
    books.document(&owed).await;
    let rows = open_item_rows(client, OpenItemKind::Receivable)
        .await
        .unwrap();
    for (date, money_account_id, account_amount, rate) in [
        ("2026-03-20", dollars, "", "17.5"),
        ("2026-03-21", till, "900.00", ""),
    ] {
        let collection = SettlementForm {
            kind: OpenItemKind::Receivable,
            date: date.into(),
            money_account_id: Some(money_account_id),
            account_amount: account_amount.into(),
            rate: rate.into(),
            memo: String::new(),
            allocations: vec![AllocationForm {
                open_item_id: rows[0].id,
                amount: "50.00".into(),
            }],
        };
        let rows = open_item_rows(client, OpenItemKind::Receivable)
            .await
            .unwrap();
        let request = collection.to_request(mxn(), &accounts, &rows).unwrap();
        let collected = post_settlement(
            client,
            DraftKey::new(),
            &collection,
            mxn(),
            &accounts,
            &rows,
        )
        .await
        .unwrap()
        .operation_id;
        let view = books
            .view(collected, chrono::Local::now().date_naive())
            .await;
        assert_eq!(view.settlements[0].amount, "50.00 USD");
        let correction = correct(
            client,
            DraftKey::new(),
            &books.loaded(collected).await,
            date,
            &accounts,
        )
        .await
        .unwrap();
        let CorrectionDraft::Settlement(form) = correction.draft else {
            panic!("expected a collection form");
        };
        assert_eq!(form.allocations[0].amount, "50.00");
        let rows = open_item_rows(client, OpenItemKind::Receivable)
            .await
            .unwrap();
        assert_eq!(
            without_date(form.to_request(mxn(), &accounts, &rows).unwrap()),
            without_date(&request)
        );
        if money_account_id == till {
            assert_eq!(form.account_amount, "900.00");
            assert_eq!(form.rate, "");
        } else {
            assert_eq!(form.rate, "17.5");
        }
    }

    let transfer = TransferForm {
        date: "2026-03-22".into(),
        from_account_id: Some(dollars),
        to_account_id: Some(till),
        amount_sent: "10.00".into(),
        amount_received: "175.00".into(),
        rate: String::new(),
        memo: String::new(),
    };
    let request = transfer.to_request(mxn(), &accounts).unwrap();
    let moved = post_transfer(client, DraftKey::new(), &transfer, mxn(), &accounts)
        .await
        .unwrap()
        .operation_id;
    let correction = correct(
        client,
        DraftKey::new(),
        &books.loaded(moved).await,
        "2026-03-22",
        &accounts,
    )
    .await
    .unwrap();
    let CorrectionDraft::Transfer(form) = correction.draft else {
        panic!("expected a transfer form");
    };
    assert_eq!(form.amount_sent, "10.00");
    assert_eq!(form.amount_received, "175.00");
    assert_eq!(
        without_date(form.to_request(mxn(), &accounts).unwrap()),
        without_date(&request)
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn asset_disposal_corrects_into_its_form() {
    let books = books().await;
    let client = &books.client;
    let till = account(client, "Caja", "MXN").await;
    let accounts = books.accounts().await;
    let laptop = AssetForm {
        date: "2026-01-10".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: cash(till),
        name: "Laptop".into(),
        category: AssetCategory::Computer,
        subtotal: "20,000.00".into(),
        tax: IVA16,
        annual_rate: "30".into(),
        in_service_date: "2026-01-10".into(),
    };
    post_asset(client, DraftKey::new(), &laptop, mxn(), &accounts)
        .await
        .unwrap();
    let asset_id = client.fixed_assets().await.unwrap().fixed_assets[0].id;
    for (date, sold) in [("2026-04-15", true), ("2026-05-20", false)] {
        let disposal = DisposalForm {
            asset_id: Some(asset_id),
            date: date.into(),
            memo: "Venta a empleado".into(),
            sold,
            money_account_id: if sold { Some(till) } else { None },
            price: if sold {
                "5,000.00".into()
            } else {
                String::new()
            },
            tax: if sold { IVA16 } else { TaxChoice::Exempt },
        };
        let (_, request) = disposal.to_request(mxn(), &accounts).unwrap();
        let disposed = post_disposal(client, DraftKey::new(), &disposal, mxn(), &accounts)
            .await
            .unwrap()
            .operation_id;
        let view = books
            .view(disposed, chrono::Local::now().date_naive())
            .await;
        assert!(view.correctable);
        let correction = correct(
            client,
            DraftKey::new(),
            &books.loaded(disposed).await,
            date,
            &accounts,
        )
        .await
        .unwrap();
        let CorrectionDraft::Disposal(form) = correction.draft else {
            panic!("expected a disposal form");
        };
        assert_eq!(form, disposal);
        let (asset, again) = form.to_request(mxn(), &accounts).unwrap();
        assert_eq!(asset, asset_id);
        assert_eq!(
            serde_json::to_value(&again).unwrap(),
            serde_json::to_value(&request).unwrap()
        );
        if sold {
            post_disposal(client, DraftKey::new(), &form, mxn(), &accounts)
                .await
                .unwrap();
            let redone = client.fixed_assets().await.unwrap().fixed_assets[0]
                .disposal_operation_id
                .unwrap();
            let correction = correct(
                client,
                DraftKey::new(),
                &books.loaded(redone).await,
                date,
                &accounts,
            )
            .await
            .unwrap();
            assert!(matches!(correction.draft, CorrectionDraft::Disposal(_)));
        }
    }

    books.close().await;
}

const PANTRY: [(&str, &str, &str, &str); 5] = [
    ("Harina", "kg", "25", "18.00"),
    ("Azúcar", "kg", "10", "26.00"),
    ("Huevo", "pza", "180", "3.00"),
    ("Mantequilla", "g", "2000", "0.22"),
    ("Leche", "L", "12", "28.00"),
];

async fn bake(client: &ApiClient) -> (Uuid, Vec<Uuid>, Uuid) {
    let goods = |name: &str, kind, unit: &str| ProductForm {
        name: name.into(),
        kind,
        unit: unit.into(),
        ..ProductForm::default()
    };
    let form = goods("Pastel de vainilla", ProductKind::FinishedGood, "pza");
    let cake = create_product(client, &form).await.unwrap();
    let mut pantry = Vec::new();
    let mut lines = Vec::new();
    for (name, unit, quantity, price) in PANTRY {
        let form = goods(name, ProductKind::RawMaterial, unit);
        let id = create_product(client, &form).await.unwrap();
        lines.push(line(id, quantity, price, TaxChoice::Exempt));
        pantry.push(id);
    }
    let purchase = document(DocumentKind::Purchase, "2026-01-04", credit(""), lines);
    let products = client.products().await.unwrap().products;
    post_document(client, DraftKey::new(), &purchase, mxn(), &products, &[])
        .await
        .unwrap();
    let used = [
        ("2500", "g"),
        ("2", "kg"),
        ("30", ""),
        ("1.25", "kg"),
        ("1250", "mL"),
    ];
    let order = ProductionForm {
        date: "2026-01-05".into(),
        product_id: Some(cake),
        quantity: "10".into(),
        memo: "Pedido de Ana".into(),
        inputs: pantry
            .iter()
            .zip(used)
            .map(|(id, (quantity, unit))| ProductionInputForm {
                product_id: Some(*id),
                quantity: quantity.into(),
                unit: unit.into(),
                ..ProductionInputForm::default()
            })
            .collect(),
        corrected: false,
    };
    let posted = post_production(client, DraftKey::new(), &order)
        .await
        .unwrap();
    (cake, pantry, posted.operation_id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn production_detail_lists_inputs_and_output() {
    let books = books().await;
    let (_, _, order) = bake(&books.client).await;
    let orders = OperationsFilter {
        kind: Some(OperationKind::Production),
        ..OperationsFilter::default()
    };
    let page = load_page(&books.client, &orders, None).await.unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].kind_key, "production");

    let view = books.view(order, day("2026-01-10")).await;
    assert!(view.correctable);
    let lines: Vec<_> = view
        .lines
        .iter()
        .map(|line| {
            (
                line.role_key,
                line.description.as_str(),
                line.quantity.as_str(),
                line.cost.as_str(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            ("output", "Pastel de vainilla", "10 pza", "497.00"),
            ("input", "Harina", "2.5 kg", "45.00"),
            ("input", "Azúcar", "2 kg", "52.00"),
            ("input", "Huevo", "30 pza", "90.00"),
            ("input", "Mantequilla", "1,250 g", "275.00"),
            ("input", "Leche", "1.25 L", "35.00"),
        ]
    );
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn correct_production_prefills_the_form() {
    let books = books().await;
    let client = &books.client;
    let (cake, pantry, order) = bake(client).await;
    client
        .close_period(&ClosePeriodRequest {
            through: day("2026-01-31"),
        })
        .await
        .unwrap();
    let loaded = books.loaded(order).await;
    let correction = correct(client, DraftKey::new(), &loaded, "2026-02-03", &[])
        .await
        .unwrap();
    assert_eq!(books.status(order).await, OperationStatus::Cancelled);
    assert_eq!(correction.draft.screen(), Screen::Production);
    let CorrectionDraft::Production(form) = correction.draft else {
        panic!("expected an order");
    };
    assert_eq!(form.date, "2026-02-03");
    assert_eq!(form.product_id, Some(cake));
    assert_eq!(form.quantity, "10");
    assert_eq!(form.memo, "Pedido de Ana");
    let inputs: Vec<_> = form
        .inputs
        .iter()
        .map(|input| {
            assert!(input.edited);
            (
                input.product_id.unwrap(),
                input.quantity.as_str(),
                input.unit.as_str(),
            )
        })
        .collect();
    assert_eq!(
        inputs,
        [
            (pantry[0], "2.5", "kg"),
            (pantry[1], "2", "kg"),
            (pantry[2], "30", "pza"),
            (pantry[3], "1250", "g"),
            (pantry[4], "1.25", "L"),
        ]
    );
    let posted = post_production(client, DraftKey::new(), &form)
        .await
        .unwrap();
    assert_eq!(posted.total_cost, 49_700);
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_after_sale_explains_layer_consumed() {
    let books = books().await;
    let client = &books.client;
    let (cake, _, order) = bake(client).await;
    let sale = document(
        DocumentKind::Sale,
        "2026-01-06",
        credit(""),
        vec![line(cake, "1", "250.00", IVA16)],
    );
    books.document(&sale).await;
    let loaded = books.loaded(order).await;
    let date = "2026-01-05";
    for errors in [
        invalid(
            cancel(
                client,
                DraftKey::new(),
                order,
                OperationKind::Production,
                date,
            )
            .await,
        ),
        invalid(correct(client, DraftKey::new(), &loaded, date, &[]).await),
    ] {
        assert_eq!(errors.get("form"), Some("cancel_production_consumed"));
        assert_eq!(
            errors.get("form_help"),
            Some(HelpTopic::CancelAndCorrect.key())
        );
    }
    assert_eq!(books.status(order).await, OperationStatus::Active);

    let purchases = OperationsFilter {
        kind: Some(OperationKind::Purchase),
        ..OperationsFilter::default()
    };
    let bought = load_page(client, &purchases, None).await.unwrap().rows[0].id;
    let refused = cancel(
        client,
        DraftKey::new(),
        bought,
        OperationKind::Purchase,
        "2026-01-04",
    )
    .await;
    assert_eq!(invalid(refused).get("form"), Some("cancel_layer_consumed"));
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn goods_back_only_later_are_explained_without_english() {
    let books = books().await;
    let client = &books.client;
    let tracked = ProductForm {
        name: "Laptop".into(),
        unit: "pza".into(),
        serial_tracked: true,
        ..ProductForm::default()
    };
    let laptop = create_product(client, &tracked).await.unwrap();
    let drill = drill(client).await;
    let unit = |price: &str| LineForm {
        serials: vec!["SN 1".into()],
        ..line(laptop, "1", price, IVA16)
    };
    let mut bought = Vec::new();
    let mut sold = Vec::new();
    for goods in [line(drill, "5", "100.00", IVA16), unit("900.00")] {
        let buy = document(
            DocumentKind::Purchase,
            "2026-03-01",
            credit(""),
            vec![goods],
        );
        bought.push(books.document(&buy).await);
    }
    for goods in [line(drill, "2", "150.00", IVA16), unit("950.00")] {
        let sell = document(DocumentKind::Sale, "2026-03-05", credit(""), vec![goods]);
        sold.push(books.document(&sell).await);
    }
    let through = day("2026-03-31");
    client
        .close_period(&ClosePeriodRequest { through })
        .await
        .unwrap();
    for sale in sold {
        cancel(
            client,
            DraftKey::new(),
            sale,
            OperationKind::Sale,
            "2026-05-10",
        )
        .await
        .unwrap();
    }

    let expected = [
        ("insufficient_stock_at_date", "Taladro · 2026-04-20 · 3"),
        ("serial_unavailable_at_date", "SN 1 · 2026-04-20"),
    ];
    for (purchase, (code, detail)) in bought.into_iter().zip(expected) {
        let refused = cancel(
            client,
            DraftKey::new(),
            purchase,
            OperationKind::Purchase,
            "2026-04-20",
        )
        .await;
        let errors = invalid(refused);
        assert_eq!(errors.get("form"), Some(code));
        assert_eq!(errors.get("form_detail"), Some(detail));
        assert_eq!(
            errors.get("form_help"),
            Some(HelpTopic::CancelAndCorrect.key())
        );
    }

    let products = client.products().await.unwrap().products;
    for (goods, (code, detail), field) in [
        (line(drill, "4", "150.00", IVA16), expected[0], "quantity"),
        (unit("950.00"), expected[1], "serials"),
    ] {
        let sell = document(DocumentKind::Sale, "2026-04-20", credit(""), vec![goods]);
        let errors =
            invalid(post_document(client, DraftKey::new(), &sell, mxn(), &products, &[]).await);
        assert_eq!(errors.get(&format!("lines[0].{field}")), Some(code));
        assert_eq!(errors.get("form"), Some(code));
        assert_eq!(errors.get("form_detail"), Some(detail));
        assert_eq!(
            errors.get("form_help"),
            Some(HelpTopic::CancelAndCorrect.key())
        );
    }
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_with_a_lost_answer_still_opens_the_corrected_form() {
    let books = books().await;
    let till = account(&books.client, "Caja", "MXN").await;
    let id = books.contribution(till, "2026-03-10").await;
    let loaded = books.loaded(id).await;
    let accounts = books.accounts().await;
    let (client, proxy) = Proxy::before(&books.client).await;
    let key = DraftKey::new();
    proxy.lose_next();
    let lost = correct(&client, key, &loaded, "2026-03-10", &accounts).await;
    assert!(matches!(lost, Err(PostError::Failed(_))), "{lost:?}");
    assert_eq!(books.status(id).await, OperationStatus::Cancelled);

    let correction = correct(&client, key, &loaded, "2026-03-10", &accounts).await;
    let correction = correction.unwrap();
    let cancellation = correction.cancellation.operation.header;
    assert_eq!(cancellation.kind, OperationKind::Cancellation);
    let CorrectionDraft::Owner(form) = correction.draft else {
        panic!("expected the owner movement form");
    };
    assert_eq!(
        (form.amount.as_str(), form.date.as_str()),
        ("10.00", "2026-03-10")
    );
    let posts = proxy.take_posts();
    assert_eq!((posts.len(), &posts[0].key), (2, &posts[1].key));
    assert!(posts[1].replayed);

    let other = correct(&client, DraftKey::new(), &loaded, "2026-03-10", &accounts).await;
    assert_eq!(invalid(other).get("form"), Some("already_cancelled"));
    books.close().await;
}
