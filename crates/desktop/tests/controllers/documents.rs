use chrono::NaiveDate;
use gridflow_api::ops::Warning;
use gridflow_api::routes::products::ProductDto;
use gridflow_client::ApiClient;
use gridflow_core::{Currency, ExchangeRate, Quantity, TaxTreatment};
use gridflow_desktop::controller::catalogs::{
    ContactForm, MoneyAccountForm, ProductForm, create_contact, create_money_account,
    create_product,
};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DocumentTotals, LineForm, PaymentForm, PostError, PostedDocument,
    TaxChoice, WarningNote, operation_rows, post_document, recent_documents, suggest_rate,
    warning_notes,
};
use gridflow_desktop::controller::startup::{Backend, FormErrors, SetupForm, connect, setup};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{ContactKind, MoneyAccountKind};
use tempfile::TempDir;
use uuid::Uuid;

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

    async fn post(&self, form: &DocumentForm) -> Result<PostedDocument, PostError> {
        post_document(&self.client, form, mxn(), &self.products().await).await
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
    let request = sale.to_sale(mxn()).unwrap();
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

    let errors = purchase.to_purchase(mxn()).unwrap_err();
    assert_eq!(errors.get("rate"), Some("required"));
    purchase.rate = "17,50".into();
    let errors = purchase.to_purchase(mxn()).unwrap_err();
    assert_eq!(errors.get("rate"), Some("invalid_rate"));
    purchase.rate = " 17.5 ".into();
    let request = purchase.to_purchase(mxn()).unwrap();
    assert_eq!(request.currency, "USD");
    assert_eq!(request.rate.as_deref(), Some("17.5"));

    let mut in_base = purchase.clone();
    in_base.currency = "MXN".into();
    assert_eq!(in_base.to_purchase(mxn()).unwrap().rate, None);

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
    let errors = bad.to_purchase(mxn()).unwrap_err();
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
    let request = purchase.to_purchase(mxn()).unwrap();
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
        zero.to_purchase(mxn()).unwrap().lines[0].tax,
        TaxTreatment::Rate { basis_points: 0 }
    );

    books.close().await;
}
