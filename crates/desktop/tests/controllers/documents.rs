use axum::Router;
use axum::routing::get;
use chrono::NaiveDate;
use gridflow_api::ops::{PaymentTerms, Warning};
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::open_items::OpenItemsQuery;
use gridflow_api::routes::operations::OperationsQuery;
use gridflow_api::routes::products::ProductDto;
use gridflow_client::ApiClient;
use gridflow_core::{Currency, ExchangeRate, Quantity, TaxTreatment};
use gridflow_desktop::controller::catalogs::{
    ContactForm, MoneyAccountForm, ProductForm, create_contact, create_money_account,
    create_product,
};
use gridflow_desktop::controller::documents::{
    DiscountForm, DocumentForm, DocumentKind, DocumentTotals, DraftKey, ExpenseForm,
    ExpenseLineForm, LineForm, PaymentForm, PostError, PostedDocument, RateGuard, ReturnForm,
    TaxChoice, WarningNote, error_help, expense_categories, may_be_recorded, operation_rows,
    post_discount, post_document, post_expense, post_return, prefill_discount, prefill_return,
    recent_documents, suggest_rate, warning_notes,
};
use gridflow_desktop::controller::production_orders::{
    ProductionForm, ProductionInputForm, post_production,
};
use gridflow_desktop::controller::settlements::{
    AllocationForm, SettlementForm, open_item_rows, post_settlement,
};
use gridflow_desktop::controller::startup::{Backend, FormErrors, SetupForm, connect, setup};
use gridflow_desktop::embedded::BanxicoConfig;
use gridflow_desktop::help::HelpTopic;
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{ContactKind, MoneyAccountKind, OpenItemKind, OperationKind, ProductKind};
use tempfile::TempDir;
use tokio::net::TcpListener;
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

    async fn products(&self) -> Vec<ProductDto> {
        self.client.products().await.unwrap().products
    }

    async fn accounts(&self) -> Vec<MoneyAccountDto> {
        self.client.money_accounts().await.unwrap().money_accounts
    }

    async fn post(&self, form: &DocumentForm) -> Result<PostedDocument, PostError> {
        let products = self.products().await;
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
    }

    async fn post_return(&self, form: &ReturnForm) -> Result<PostedDocument, PostError> {
        post_return(&self.client, DraftKey::new(), form).await
    }
}

async fn books() -> Books {
    books_with(None).await
}

async fn books_with(banxico: Option<BanxicoConfig>) -> Books {
    let dir = TempDir::new().unwrap();
    let mode = Mode::Local {
        database: dir.path().join("books.db"),
    };
    let store = MemoryStore::new();
    let (backend, client, _) = connect(&mode, &store, banxico).await;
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

async fn product(client: &ApiClient, name: &str, serial_tracked: bool) -> Uuid {
    let form = ProductForm {
        name: name.into(),
        unit: "pza".into(),
        serial_tracked,
        ..ProductForm::default()
    };
    create_product(client, &form).await.unwrap()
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

fn line(product_id: Uuid, quantity: &str, unit_price: &str, tax: TaxChoice) -> LineForm {
    LineForm {
        product_id: Some(product_id),
        quantity: quantity.into(),
        unit_price: unit_price.into(),
        tax,
        serials: Vec::new(),
    }
}

fn document(kind: DocumentKind, payment: PaymentForm, lines: Vec<LineForm>) -> DocumentForm {
    DocumentForm {
        kind,
        date: "2026-03-10".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment,
        lines,
    }
}

fn cash(money_account_id: Uuid) -> PaymentForm {
    PaymentForm::Cash {
        money_account_id: Some(money_account_id),
        amount: String::new(),
    }
}

fn credit() -> PaymentForm {
    PaymentForm::Credit {
        due_date: String::new(),
    }
}

fn cash_terms(payment: &PaymentTerms) -> (Uuid, Option<i64>) {
    match payment {
        PaymentTerms::Cash {
            money_account_id,
            amount,
        } => (*money_account_id, *amount),
        PaymentTerms::Credit { .. } => panic!("expected a cash payment"),
    }
}

fn invalid(result: Result<PostedDocument, PostError>) -> FormErrors {
    match result {
        Err(PostError::Invalid(errors)) => errors,
        Err(PostError::Failed(error)) => panic!("expected form errors, got {error:?}"),
        Ok(_) => panic!("expected form errors, the document was posted"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cash_sale_posts_exact_cents() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro", false).await;
    let till = account(client, "Caja", "MXN").await;
    let customer = create_contact(
        client,
        &ContactForm {
            name: "Constructora Ruiz".into(),
            kind: ContactKind::Customer,
            ..ContactForm::default()
        },
    )
    .await
    .unwrap();
    let purchase = document(
        DocumentKind::Purchase,
        credit(),
        vec![line(drill, "5", "1,000.00", IVA16)],
    );
    books.post(&purchase).await.unwrap();

    let mut sale = document(
        DocumentKind::Sale,
        cash(till),
        vec![line(drill, "2", "1,500.00", IVA16)],
    );
    sale.contact_id = Some(customer);
    let expected = DocumentTotals {
        subtotal: 300_000,
        tax: 48_000,
        total: 348_000,
    };
    assert_eq!(sale.totals().unwrap(), expected);
    let request = sale.to_sale(mxn(), &[]).unwrap();
    assert_eq!(request.lines[0].unit_price, 150_000);
    assert_eq!(request.lines[0].quantity, Quantity::from_milli(2_000));
    assert_eq!(request.rate, None);

    let posted = books.post(&sale).await.unwrap();
    assert_eq!(posted.totals, expected);
    let detail = client
        .operation(posted.operation_id)
        .await
        .unwrap()
        .operation;
    let api = DocumentTotals {
        subtotal: detail.lines.iter().map(|l| l.subtotal).sum(),
        tax: detail.lines.iter().map(|l| l.tax).sum(),
        total: detail.lines.iter().map(|l| l.total).sum(),
    };
    assert_eq!(api, expected);
    let accounts = client.money_accounts().await.unwrap().money_accounts;
    assert_eq!(
        accounts.iter().find(|a| a.id == till).unwrap().balance,
        348_000
    );

    let sales = recent_documents(client, DocumentKind::Sale).await.unwrap();
    let contacts = client.contacts().await.unwrap().contacts;
    let rows = operation_rows(&sales, &contacts);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, posted.operation_id);
    assert_eq!(rows[0].date, "2026-03-10");
    assert_eq!(rows[0].contact, "Constructora Ruiz");
    assert_eq!(rows[0].currency, "MXN");
    assert_eq!(rows[0].status_key, "active");
    assert_eq!(
        recent_documents(client, DocumentKind::Purchase)
            .await
            .unwrap()
            .len(),
        1
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usd_purchase_needs_a_rate() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro", false).await;
    let mut purchase = document(
        DocumentKind::Purchase,
        credit(),
        vec![line(drill, "2", "100.00", IVA16)],
    );
    purchase.currency = " usd ".into();

    let errors = purchase.to_purchase(mxn(), &[]).unwrap_err();
    assert_eq!(errors.get("rate"), Some("required"));
    purchase.rate = "17,50".into();
    let errors = purchase.to_purchase(mxn(), &[]).unwrap_err();
    assert_eq!(errors.get("rate"), Some("invalid_rate"));
    purchase.rate = " 17.5 ".into();
    let request = purchase.to_purchase(mxn(), &[]).unwrap();
    assert_eq!(request.currency, "USD");
    assert_eq!(request.rate.as_deref(), Some("17.5"));

    let mut in_base = purchase.clone();
    in_base.currency = "MXN".into();
    assert_eq!(in_base.to_purchase(mxn(), &[]).unwrap().rate, None);

    let date = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
    assert_eq!(suggest_rate(client, "USD", date).await, None);

    let posted = books.post(&purchase).await.unwrap();
    let detail = client
        .operation(posted.operation_id)
        .await
        .unwrap()
        .operation;
    assert_eq!(detail.header.rate.as_deref(), Some("17.500000"));
    assert_eq!(detail.lines[0].subtotal_base, 350_000);

    let mut bad = document(
        DocumentKind::Purchase,
        credit(),
        vec![
            line(drill, "1", "10.00", IVA16),
            line(drill, "1", "10.00", IVA16),
            line(drill, "1", "1.234", IVA16),
        ],
    );
    bad.lines[1].product_id = None;
    bad.lines[0].quantity = "0".into();
    let errors = bad.to_purchase(mxn(), &[]).unwrap_err();
    assert_eq!(errors.get("lines[2].unit_price"), Some("too_many_decimals"));
    assert_eq!(errors.get("lines[1].product_id"), Some("required"));
    assert_eq!(errors.get("lines[0].quantity"), Some("zero"));
    assert_eq!(errors.get("rate"), None);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serial_product_needs_one_serial_per_unit() {
    let books = books().await;
    let client = &books.client;
    let laptop = product(client, "Laptop", true).await;
    let mut purchase = document(
        DocumentKind::Purchase,
        credit(),
        vec![line(laptop, "2", "9,000.00", IVA16)],
    );
    purchase.lines[0].serials = vec!["SN-1".into()];

    let errors = invalid(books.post(&purchase).await);
    assert_eq!(errors.get("lines[0].serials"), Some("serial_count"));
    purchase.lines[0].quantity = "1.5".into();
    let errors = invalid(books.post(&purchase).await);
    assert_eq!(errors.get("lines[0].quantity"), Some("whole_quantity"));
    assert!(
        recent_documents(client, DocumentKind::Purchase)
            .await
            .unwrap()
            .is_empty()
    );

    purchase.lines[0].quantity = "2".into();
    purchase.lines[0].serials = vec![" SN-1 ".into(), "SN-2".into()];
    books.post(&purchase).await.unwrap();
    let products = books.products().await;
    assert_eq!(products[0].on_hand, Quantity::from_milli(2_000));

    let plain = product(client, "Martillo", false).await;
    let mut wrong = document(
        DocumentKind::Purchase,
        credit(),
        vec![line(plain, "1", "100.00", IVA16)],
    );
    wrong.lines[0].serials = vec!["X-1".into()];
    let errors = invalid(books.post(&wrong).await);
    assert_eq!(errors.get("lines[0].serials"), Some("no_serials"));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn insufficient_stock_shows_the_api_message() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro", false).await;
    let saw = product(client, "Sierra", false).await;
    let purchase = document(
        DocumentKind::Purchase,
        credit(),
        vec![
            line(drill, "5", "1,000.00", IVA16),
            line(saw, "1", "500.00", IVA16),
        ],
    );
    books.post(&purchase).await.unwrap();

    let sale = document(
        DocumentKind::Sale,
        credit(),
        vec![
            line(drill, "2", "1,500.00", IVA16),
            line(saw, "3", "800.00", IVA16),
        ],
    );
    let errors = invalid(books.post(&sale).await);
    assert_eq!(errors.get("lines[1].quantity"), Some("insufficient_stock"));
    assert_eq!(errors.get("lines[0].quantity"), None);
    assert_eq!(errors.get("form"), Some("insufficient_stock"));
    assert_eq!(
        errors.get("form_detail"),
        Some("insufficient stock for Sierra: 1 available")
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rate_deviation_warning_is_shown() {
    let books = books().await;
    let client = &books.client;
    let generator = product(client, "Generador", false).await;
    let till = account(client, "Caja", "MXN").await;
    let purchase = document(
        DocumentKind::Purchase,
        cash(till),
        vec![line(generator, "1", "60,000.00", IVA16)],
    );
    let posted = books.post(&purchase).await.unwrap();
    let products = books.products().await;
    let accounts = client.money_accounts().await.unwrap().money_accounts;
    let mut notes = warning_notes(&posted.warnings, &products, &accounts);
    notes.sort_by(|a, b| a.code.cmp(&b.code));
    assert_eq!(
        notes,
        vec![
            WarningNote {
                code: "negative_balance".into(),
                detail: "Caja".into(),
                help_topic: "",
            },
            WarningNote {
                code: "serial_suggested".into(),
                detail: "Generador".into(),
                help_topic: "serial_threshold",
            },
        ]
    );

    let deviation = Warning::rate_deviation(
        ExchangeRate::parse("20").unwrap(),
        ExchangeRate::parse("17.5").unwrap(),
        1429,
    );
    assert_eq!(
        warning_notes(&[deviation], &products, &accounts),
        vec![WarningNote {
            code: "rate_deviation".into(),
            detail: String::new(),
            help_topic: "fix_rate",
        }]
    );
    let unknown = Warning {
        code: "something_new".into(),
        message: "a new warning".into(),
        product_id: None,
        money_account_id: None,
    };
    assert_eq!(
        warning_notes(&[unknown], &products, &accounts)[0].detail,
        "a new warning"
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exempt_line_has_no_tax() {
    assert_eq!(
        TaxChoice::choices(&[1600, 800, 0]),
        vec![
            TaxChoice::Rate(1600),
            TaxChoice::Rate(800),
            TaxChoice::Rate(0),
            TaxChoice::Exempt
        ]
    );
    let books = books().await;
    let client = &books.client;
    let seeds = product(client, "Semillas", false).await;
    let purchase = document(
        DocumentKind::Purchase,
        credit(),
        vec![line(seeds, "3", "99.99", TaxChoice::Exempt)],
    );
    let expected = DocumentTotals {
        subtotal: 29_997,
        tax: 0,
        total: 29_997,
    };
    assert_eq!(purchase.totals().unwrap(), expected);
    let request = purchase.to_purchase(mxn(), &[]).unwrap();
    assert_eq!(request.lines[0].tax, TaxTreatment::Exempt);

    let posted = books.post(&purchase).await.unwrap();
    assert_eq!(posted.totals, expected);
    let detail = client
        .operation(posted.operation_id)
        .await
        .unwrap()
        .operation;
    assert_eq!(detail.lines[0].treatment, TaxTreatment::Exempt);
    assert_eq!(detail.lines[0].tax, 0);

    let mut zero = purchase.clone();
    zero.lines[0].tax = TaxChoice::Rate(0);
    assert_eq!(zero.totals().unwrap(), expected);
    assert_eq!(
        zero.to_purchase(mxn(), &[]).unwrap().lines[0].tax,
        TaxTreatment::Rate { basis_points: 0 }
    );

    books.close().await;
}

async fn category(client: &ApiClient, name: &str) -> Uuid {
    client
        .categories()
        .await
        .unwrap()
        .categories
        .into_iter()
        .find(|category| category.name == name)
        .unwrap()
        .id
}

fn expense_line(
    category_id: Uuid,
    description: &str,
    subtotal: &str,
    tax: TaxChoice,
) -> ExpenseLineForm {
    ExpenseLineForm {
        category_id: Some(category_id),
        description: description.into(),
        subtotal: subtotal.into(),
        tax,
    }
}

fn expense(payment: PaymentForm, lines: Vec<ExpenseLineForm>) -> ExpenseForm {
    ExpenseForm {
        date: "2026-03-10".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment,
        lines,
    }
}

async fn stock(books: &Books, name: &str, quantity: &str) -> Uuid {
    let id = product(&books.client, name, false).await;
    let purchase = document(
        DocumentKind::Purchase,
        credit(),
        vec![line(id, quantity, "1,000.00", IVA16)],
    );
    books.post(&purchase).await.unwrap();
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expense_on_credit_creates_a_payable() {
    let books = books().await;
    let client = &books.client;
    let categories = client.categories().await.unwrap().categories;
    let offered: Vec<&str> = expense_categories(&categories)
        .iter()
        .map(|category| category.name.as_str())
        .collect();
    assert!(offered.contains(&"Renta"));
    assert!(offered.contains(&"ISR"));
    assert!(!offered.contains(&"Ventas"));
    assert!(!offered.contains(&"Intereses ganados"));
    let rent = category(client, "Renta").await;
    let isr = category(client, "ISR").await;

    let mut form = expense(
        credit(),
        vec![
            expense_line(rent, " Renta de marzo ", "10,000.00", IVA16),
            expense_line(isr, "ISR de febrero", "2,500.00", TaxChoice::Exempt),
        ],
    );
    let expected = DocumentTotals {
        subtotal: 1_250_000,
        tax: 160_000,
        total: 1_410_000,
    };
    assert_eq!(form.totals().unwrap(), expected);
    let request = form.to_request(mxn(), &[]).unwrap();
    assert_eq!(request.lines[0].description, "Renta de marzo");
    assert_eq!(request.lines[0].subtotal, 1_000_000);
    assert_eq!(request.lines[1].category_id, isr);

    let mut bad = form.clone();
    bad.lines[0].category_id = None;
    bad.lines[1].description = "  ".into();
    bad.lines[1].subtotal = "0".into();
    let errors = bad.to_request(mxn(), &[]).unwrap_err();
    assert_eq!(errors.get("lines[0].category_id"), Some("required"));
    assert_eq!(errors.get("lines[1].description"), Some("required"));
    assert_eq!(errors.get("lines[1].subtotal"), Some("zero"));

    form.payment = PaymentForm::Credit {
        due_date: "2026-04-10".into(),
    };
    let posted = post_expense(
        client,
        DraftKey::new(),
        &form,
        mxn(),
        &books.accounts().await,
    )
    .await
    .unwrap();
    assert_eq!(posted.totals, expected);
    let payables = client
        .open_items(&OpenItemsQuery {
            kind: OpenItemKind::Payable,
            open: true,
        })
        .await
        .unwrap()
        .open_items;
    assert_eq!(payables.len(), 1);
    assert_eq!(payables[0].operation_id, posted.operation_id);
    assert_eq!(payables[0].outstanding, 1_410_000);
    assert_eq!(
        payables[0].due_date,
        Some(NaiveDate::from_ymd_opt(2026, 4, 10).unwrap())
    );
    let expenses = recent_documents(client, DocumentKind::Expense)
        .await
        .unwrap();
    assert_eq!(expenses.len(), 1);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn customer_return_prefills_from_the_sale() {
    let books = books().await;
    let client = &books.client;
    let drill = stock(&books, "Taladro", "5").await;
    let saw = stock(&books, "Sierra", "2").await;
    let sale = document(
        DocumentKind::Sale,
        credit(),
        vec![
            line(drill, "3", "1,500.00", IVA16),
            line(saw, "1", "800.00", IVA16),
        ],
    );
    let sold = books.post(&sale).await.unwrap();
    let products = books.products().await;

    let mut first = prefill_return(client, sold.operation_id, &products, "2026-03-12")
        .await
        .unwrap();
    assert_eq!(first.source_kind, DocumentKind::Sale);
    assert_eq!(first.source_operation_id, sold.operation_id);
    assert_eq!(first.date, "2026-03-12");
    assert_eq!(first.lines.len(), 2);
    assert_eq!(first.lines[0].description, "Taladro");
    assert_eq!(first.lines[0].returnable, Quantity::from_milli(3_000));
    assert_eq!(first.lines[0].quantity, "3");
    assert_eq!(first.lines[1].returnable, Quantity::from_milli(1_000));
    first.lines[0].quantity = "1".into();
    first.lines[1].quantity = String::new();
    let request = first.to_customer_return().unwrap();
    assert_eq!(request.sale_id, sold.operation_id);
    assert_eq!(request.lines.len(), 1);
    assert_eq!(
        request.lines[0].source_line_no,
        first.lines[0].source_line_no
    );
    assert_eq!(request.lines[0].quantity, Quantity::from_milli(1_000));
    let returned = books.post_return(&first).await.unwrap();
    assert_eq!(returned.totals.total, 174_000);

    let mut second = prefill_return(client, sold.operation_id, &products, "2026-03-13")
        .await
        .unwrap();
    assert_eq!(second.lines[0].returnable, Quantity::from_milli(2_000));
    assert_eq!(second.lines[0].quantity, "2");
    second.lines[0].quantity = "2.5".into();
    let errors = invalid(books.post_return(&second).await);
    assert_eq!(errors.get("lines[0].quantity"), Some("exceeds_returnable"));
    second.lines[0].quantity = "2".into();
    second.lines[1].quantity = String::new();
    books.post_return(&second).await.unwrap();

    let third = prefill_return(client, sold.operation_id, &products, "2026-03-14")
        .await
        .unwrap();
    assert_eq!(third.lines.len(), 1);
    assert_eq!(third.lines[0].description, "Sierra");
    let mut nothing = third.clone();
    nothing.lines[0].quantity = " ".into();
    let errors = nothing.to_customer_return().unwrap_err();
    assert_eq!(errors.get("lines"), Some("nothing_entered"));
    let on_hand = books
        .products()
        .await
        .into_iter()
        .find(|product| product.id == drill)
        .unwrap()
        .on_hand;
    assert_eq!(on_hand, Quantity::from_milli(5_000));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn return_dated_before_the_sale_is_refused() {
    let books = books().await;
    let client = &books.client;
    let drill = stock(&books, "Taladro", "5").await;
    let sale = document(
        DocumentKind::Sale,
        credit(),
        vec![line(drill, "2", "1,500.00", IVA16)],
    );
    let sold = books.post(&sale).await.unwrap();
    let products = books.products().await;
    let form = prefill_return(client, sold.operation_id, &products, "2026-03-01")
        .await
        .unwrap();

    let errors = invalid(books.post_return(&form).await);
    assert_eq!(errors.get("date"), Some("before_source_date"));
    assert_eq!(errors.get("form"), Some("before_source_date"));
    assert_eq!(
        errors.get("form_detail"),
        Some("date must not be before the date of the sale")
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn purchase_discount_posts() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro", false).await;
    let purchase = document(
        DocumentKind::Purchase,
        credit(),
        vec![line(drill, "2", "1,000.00", IVA16)],
    );
    let bought = books.post(&purchase).await.unwrap();

    let mut form = prefill_discount(client, bought.operation_id, "2026-03-15")
        .await
        .unwrap();
    assert_eq!(form.source_kind, DocumentKind::Purchase);
    assert_eq!(form.lines.len(), 1);
    assert_eq!(form.lines[0].description, "Taladro");
    assert_eq!(form.lines[0].source_subtotal, 200_000);
    let errors = form.to_request().unwrap_err();
    assert_eq!(errors.get("lines"), Some("nothing_entered"));
    form.lines[0].subtotal = "100.001".into();
    let errors = form.to_request().unwrap_err();
    assert_eq!(errors.get("lines[0].subtotal"), Some("too_many_decimals"));
    form.lines[0].subtotal = "100.00".into();
    form.memo = "Nota de crédito 17".into();
    let request = form.to_request().unwrap();
    assert_eq!(request.lines[0].subtotal, 10_000);
    assert_eq!(request.memo.as_deref(), Some("Nota de crédito 17"));

    let posted = post_discount(client, DraftKey::new(), &form).await.unwrap();
    assert_eq!(
        posted.totals,
        DocumentTotals {
            subtotal: 10_000,
            tax: 1_600,
            total: 11_600,
        }
    );
    let payables = client
        .open_items(&OpenItemsQuery {
            kind: OpenItemKind::Payable,
            open: true,
        })
        .await
        .unwrap()
        .open_items;
    assert_eq!(payables[0].outstanding, 232_000 - 11_600);

    let mut late: DiscountForm = form.clone();
    late.date = "2026-03-01".into();
    let errors = match post_discount(client, DraftKey::new(), &late).await {
        Err(PostError::Invalid(errors)) => errors,
        other => panic!("expected form errors, got {other:?}"),
    };
    assert_eq!(errors.get("date"), Some("before_source_date"));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn layer_consumed_supplier_return_explains_adjustment() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro", false).await;
    let purchase = document(
        DocumentKind::Purchase,
        credit(),
        vec![line(drill, "5", "1,000.00", IVA16)],
    );
    let bought = books.post(&purchase).await.unwrap();
    let sale = document(
        DocumentKind::Sale,
        credit(),
        vec![line(drill, "5", "1,500.00", IVA16)],
    );
    books.post(&sale).await.unwrap();
    let products = books.products().await;

    let mut form = prefill_return(client, bought.operation_id, &products, "2026-03-12")
        .await
        .unwrap();
    assert_eq!(form.source_kind, DocumentKind::Purchase);
    assert_eq!(form.lines[0].returnable, Quantity::from_milli(5_000));
    form.lines[0].quantity = "1".into();
    assert_eq!(
        form.to_supplier_return().unwrap().purchase_id,
        bought.operation_id
    );

    let errors = invalid(books.post_return(&form).await);
    assert_eq!(errors.get("form"), Some("layer_consumed"));
    assert_eq!(errors.get("form_help"), Some("inventory_adjustment"));
    assert_eq!(
        error_help("layer_consumed"),
        Some(HelpTopic::InventoryAdjustment)
    );
    assert_eq!(error_help("insufficient_stock"), None);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cash_amount_is_read_in_the_account_currency() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro", false).await;
    let pesos = account(client, "Caja", "MXN").await;
    let dollars = account(client, "Caja USD", "USD").await;
    let euros = account(client, "Caja EUR", "EUR").await;
    let accounts = books.accounts().await;
    let mut purchase = document(
        DocumentKind::Purchase,
        cash(pesos),
        vec![line(drill, "2", "100.00", IVA16)],
    );
    purchase.currency = "USD".into();
    purchase.rate = "17.5".into();

    let errors = purchase.to_purchase(mxn(), &accounts).unwrap_err();
    assert_eq!(errors.get("payment.amount"), Some("required"));
    let errors = invalid(books.post(&purchase).await);
    assert_eq!(errors.get("payment.amount"), Some("required"));
    assert_eq!(errors.get("form"), None);

    purchase.payment = PaymentForm::Cash {
        money_account_id: Some(pesos),
        amount: "4,060.00".into(),
    };
    let request = purchase.to_purchase(mxn(), &accounts).unwrap();
    assert_eq!(cash_terms(&request.payment), (pesos, Some(406_000)));

    purchase.payment = PaymentForm::Cash {
        money_account_id: Some(dollars),
        amount: "4,060.00".into(),
    };
    let request = purchase.to_purchase(mxn(), &accounts).unwrap();
    assert_eq!(cash_terms(&request.payment), (dollars, None));

    purchase.payment = cash(euros);
    let errors = purchase.to_purchase(mxn(), &accounts).unwrap_err();
    assert_eq!(
        errors.get("payment.money_account_id"),
        Some("account_currency")
    );

    purchase.payment = PaymentForm::Cash {
        money_account_id: Some(pesos),
        amount: "4,060.00".into(),
    };
    books.post(&purchase).await.unwrap();
    let balance = books
        .accounts()
        .await
        .into_iter()
        .find(|account| account.id == pesos)
        .unwrap()
        .balance;
    assert_eq!(balance, -406_000);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_suggested_rate_never_overwrites_input() {
    let router = Router::new().route(
        "/v1/series/SF43718/datos/{from}/{to}",
        get(|| async {
            axum::Json(serde_json::json!({
                "bmx": { "series": [{
                    "idSerie": "SF43718",
                    "titulo": "FIX",
                    "datos": [{ "fecha": "09/03/2026", "dato": "17.1234" }]
                }] }
            }))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let books = books_with(Some(BanxicoConfig {
        url: format!("http://{address}/v1"),
        token: "stub-token".into(),
    }))
    .await;
    let date = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
    let mut guard = RateGuard::default();

    let typed = guard.ask();
    assert!(!typed.clear_suggestion);
    let rate = suggest_rate(&books.client, "USD", date).await.unwrap();
    assert_eq!(rate, "17.123400");
    guard.typed();
    assert!(!guard.accept(typed.ticket, "18.00"));
    assert!(!guard.accept(typed.ticket, ""));

    let before_change = guard.ask();
    let after_change = guard.ask();
    let rate = suggest_rate(&books.client, "USD", date).await.unwrap();
    assert!(!guard.accept(before_change.ticket, ""));
    assert!(!guard.accept(after_change.ticket, "18.00"));
    assert!(guard.accept(after_change.ticket, ""));
    assert_eq!(rate, "17.123400");

    let next = guard.ask();
    assert!(next.clear_suggestion);
    guard.invalidate();
    assert!(!guard.accept(next.ticket, ""));
    assert!(!guard.ask().clear_suggestion);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stock_error_lands_on_the_line_from_details() {
    let books = books().await;
    let drill = stock(&books, "Taladro", "3").await;
    let sale = document(
        DocumentKind::Sale,
        credit(),
        vec![
            line(drill, "2", "1,500.00", IVA16),
            line(drill, "5", "1,500.00", IVA16),
        ],
    );
    let errors = invalid(books.post(&sale).await);
    assert_eq!(errors.get("lines[1].quantity"), Some("insufficient_stock"));
    assert_eq!(errors.get("lines[0].quantity"), None);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn return_error_line_counts_the_blank_lines() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro", false).await;
    let saw = product(client, "Sierra", false).await;
    let purchase = document(
        DocumentKind::Purchase,
        credit(),
        vec![
            line(drill, "1", "1,000.00", IVA16),
            line(saw, "1", "500.00", IVA16),
        ],
    );
    let bought = books.post(&purchase).await.unwrap();
    let sale = document(
        DocumentKind::Sale,
        credit(),
        vec![line(saw, "1", "800.00", IVA16)],
    );
    books.post(&sale).await.unwrap();
    let products = books.products().await;
    let mut form = prefill_return(client, bought.operation_id, &products, "2026-03-12")
        .await
        .unwrap();
    form.lines[0].quantity = String::new();

    let errors = invalid(books.post_return(&form).await);
    assert_eq!(errors.get("lines[1].quantity"), Some("layer_consumed"));
    assert_eq!(errors.get("lines[0].quantity"), None);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn before_source_date_lands_on_the_date() {
    let books = books().await;
    let client = &books.client;
    let drill = stock(&books, "Taladro", "5").await;
    let sale = document(
        DocumentKind::Sale,
        credit(),
        vec![line(drill, "2", "1,500.00", IVA16)],
    );
    let sold = books.post(&sale).await.unwrap();
    let mut form = prefill_discount(client, sold.operation_id, "2026-03-01")
        .await
        .unwrap();
    form.lines[0].subtotal = "100.00".into();

    let errors = match post_discount(client, DraftKey::new(), &form).await {
        Err(PostError::Invalid(errors)) => errors,
        other => panic!("expected form errors, got {other:?}"),
    };
    assert_eq!(errors.get("date"), Some("before_source_date"));
    assert_eq!(errors.get("form"), Some("before_source_date"));

    books.close().await;
}

fn unanswered<T>(result: Result<T, PostError>) {
    match result {
        Err(PostError::Failed(error)) => assert!(may_be_recorded(&error), "{error:?}"),
        Err(PostError::Invalid(errors)) => panic!("expected a lost answer, got {errors:?}"),
        Ok(_) => panic!("expected a lost answer"),
    }
}

async fn recorded(client: &ApiClient, kind: OperationKind) -> usize {
    let query: OperationsQuery = serde_json::from_str("{}").unwrap();
    let operations = client.operations(&query).await.unwrap();
    let of_kind = operations
        .operations
        .iter()
        .filter(|item| item.kind == kind);
    of_kind.count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_answer_then_retry_records_once() {
    let books = books().await;
    let (client, proxy) = Proxy::before(&books.client).await;
    let base = mxn();
    let drill = product(&client, "Taladro", false).await;
    let till = account(&client, "Caja", "MXN").await;
    let flour = ProductForm {
        name: "Harina".into(),
        unit: "kg".into(),
        kind: ProductKind::RawMaterial,
        ..ProductForm::default()
    };
    let flour = create_product(&client, &flour).await.unwrap();
    let bread = ProductForm {
        name: "Pan".into(),
        unit: "pza".into(),
        kind: ProductKind::FinishedGood,
        ..ProductForm::default()
    };
    let bread = create_product(&client, &bread).await.unwrap();
    let bought = vec![
        line(drill, "5", "1,000.00", IVA16),
        line(flour, "9", "20.00", IVA16),
    ];
    let purchase = document(DocumentKind::Purchase, credit(), bought);
    books.post(&purchase).await.unwrap();
    let (products, accounts) = (books.products().await, books.accounts().await);

    let sale = document(
        DocumentKind::Sale,
        credit(),
        vec![line(drill, "1", "1,800.00", IVA16)],
    );
    let key = DraftKey::new();
    proxy.lose_next();
    unanswered(post_document(&client, key, &sale, base, &products, &accounts).await);
    let sold = post_document(&client, key, &sale, base, &products, &accounts).await;
    assert_eq!(sold.unwrap().totals.total, 208_800);
    assert_eq!(recorded(&client, OperationKind::Sale).await, 1);

    let categories = client.categories().await.unwrap().categories;
    let expense = ExpenseForm {
        date: "2026-03-11".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: "Renta".into(),
        payment: cash(till),
        lines: vec![ExpenseLineForm {
            category_id: Some(expense_categories(&categories)[0].id),
            description: "Renta de marzo".into(),
            subtotal: "500.00".into(),
            tax: IVA16,
        }],
    };
    let key = DraftKey::new();
    proxy.lose_next();
    unanswered(post_expense(&client, key, &expense, base, &accounts).await);
    let spent = post_expense(&client, key, &expense, base, &accounts).await;
    spent.unwrap();
    assert_eq!(recorded(&client, OperationKind::Expense).await, 1);

    let rows = open_item_rows(&client, OpenItemKind::Receivable).await;
    let rows = rows.unwrap();
    let collection = SettlementForm {
        kind: OpenItemKind::Receivable,
        date: "2026-03-12".into(),
        money_account_id: Some(till),
        account_amount: String::new(),
        rate: String::new(),
        memo: String::new(),
        allocations: vec![AllocationForm {
            open_item_id: rows[0].id,
            amount: "2,088.00".into(),
        }],
    };
    let key = DraftKey::new();
    proxy.lose_next();
    unanswered(post_settlement(&client, key, &collection, base, &accounts, &rows).await);
    let collected = post_settlement(&client, key, &collection, base, &accounts, &rows).await;
    collected.unwrap();
    assert_eq!(recorded(&client, OperationKind::Collection).await, 1);

    let order = ProductionForm {
        date: "2026-03-13".into(),
        product_id: Some(bread),
        quantity: "10".into(),
        inputs: vec![ProductionInputForm {
            product_id: Some(flour),
            quantity: "2".into(),
            ..ProductionInputForm::default()
        }],
        ..ProductionForm::default()
    };
    let key = DraftKey::new();
    proxy.lose_next();
    unanswered(post_production(&client, key, &order).await);
    let made = post_production(&client, key, &order).await.unwrap();
    assert_eq!(made.total_cost, 4_000);
    assert_eq!(recorded(&client, OperationKind::Production).await, 1);

    let mut posts = proxy.take_posts();
    posts.retain(|post| !post.key.is_empty());
    assert_eq!(posts.len(), 8);
    for pair in posts.chunks(2) {
        assert_eq!((&pair[0].path, &pair[0].key), (&pair[1].path, &pair[1].key));
        assert_eq!((pair[0].replayed, pair[1].replayed), (false, true));
    }
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn edited_after_a_lost_answer_is_explained() {
    let books = books().await;
    let (client, proxy) = Proxy::before(&books.client).await;
    let service = ProductForm {
        name: "Afilado".into(),
        unit: "pza".into(),
        kind: ProductKind::Service,
        ..ProductForm::default()
    };
    let service = create_product(&client, &service).await.unwrap();
    let products = books.products().await;
    let lines = vec![line(service, "1", "1,800.00", IVA16)];
    let mut sale = document(DocumentKind::Sale, credit(), lines);
    let key = DraftKey::new();
    proxy.lose_next();
    unanswered(post_document(&client, key, &sale, mxn(), &products, &[]).await);
    sale.lines[0].unit_price = "1,900.00".into();
    for _ in 0..2 {
        let errors = invalid(post_document(&client, key, &sale, mxn(), &products, &[]).await);
        assert_eq!(errors.get("form"), Some("idempotency_key_reused"));
    }
    assert_eq!(recorded(&client, OperationKind::Sale).await, 1);
    books.close().await;
}
