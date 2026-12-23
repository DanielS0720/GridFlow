use gridflow_api::ops::adjustment::{AdjustmentDirection, AdjustmentKind};
use gridflow_api::routes::fixed_assets::FixedAssetDto;
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::open_items::OpenItemsQuery;
use gridflow_api::routes::products::ProductDto;
use gridflow_client::ApiClient;
use gridflow_core::{AssetCategory, Currency};
use gridflow_desktop::controller::assets::{
    AdjustmentForm, AdjustmentLineForm, AssetForm, DisposalForm, OpeningAssetForm, OpeningForm,
    OpeningItemForm, OpeningMoneyForm, OpeningStockForm, PostedAdjustment, post_adjustment,
    post_asset, post_disposal, post_opening, suggested_rate,
};
use gridflow_desktop::controller::catalogs::{
    ContactForm, MoneyAccountForm, ProductForm, create_contact, create_money_account,
    create_product,
};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, LineForm, PaymentForm, PostError, PostedDocument,
    TaxChoice, post_document,
};
use gridflow_desktop::controller::startup::{Backend, FormErrors, SetupForm, connect, setup};
use gridflow_desktop::help::HelpTopic;
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{AssetStatus, ContactKind, MoneyAccountKind, OpenItemKind};
use tempfile::TempDir;
use uuid::Uuid;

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

    async fn products(&self) -> Vec<ProductDto> {
        self.client.products().await.unwrap().products
    }

    async fn product(&self, id: Uuid) -> ProductDto {
        self.products()
            .await
            .into_iter()
            .find(|product| product.id == id)
            .unwrap()
    }

    async fn assets(&self) -> Vec<FixedAssetDto> {
        self.client.fixed_assets().await.unwrap().fixed_assets
    }

    async fn balance(&self, id: Uuid) -> i64 {
        self.accounts()
            .await
            .into_iter()
            .find(|account| account.id == id)
            .unwrap()
            .balance
    }

    async fn outstanding(&self, kind: OpenItemKind) -> Vec<i64> {
        self.client
            .open_items(&OpenItemsQuery { kind, open: true })
            .await
            .unwrap()
            .open_items
            .into_iter()
            .map(|item| item.outstanding)
            .collect()
    }

    async fn buy(&self, product_id: Uuid, date: &str, quantity: &str, unit_price: &str) {
        let form = DocumentForm {
            kind: DocumentKind::Purchase,
            date: date.into(),
            contact_id: None,
            currency: "MXN".into(),
            rate: String::new(),
            memo: String::new(),
            payment: PaymentForm::Credit {
                due_date: String::new(),
            },
            lines: vec![LineForm {
                product_id: Some(product_id),
                quantity: quantity.into(),
                unit_price: unit_price.into(),
                tax: TaxChoice::Rate(1600),
                serials: Vec::new(),
            }],
        };
        let products = self.products().await;
        post_document(&self.client, DraftKey::new(), &form, mxn(), &products, &[])
            .await
            .unwrap();
    }

    async fn adjust(&self, form: &AdjustmentForm) -> Result<PostedAdjustment, PostError> {
        let products = self.products().await;
        post_adjustment(&self.client, DraftKey::new(), form, mxn(), &products).await
    }

    async fn open(&self, form: &OpeningForm) -> Result<PostedDocument, PostError> {
        let accounts = self.accounts().await;
        let products = self.products().await;
        post_opening(
            &self.client,
            DraftKey::new(),
            form,
            mxn(),
            &accounts,
            &products,
        )
        .await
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

async fn account(client: &ApiClient, name: &str, currency: &str) -> Uuid {
    let form = MoneyAccountForm {
        name: name.into(),
        kind: MoneyAccountKind::Bank,
        currency: currency.into(),
        active: true,
    };
    create_money_account(client, &form).await.unwrap()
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

async fn contact(client: &ApiClient, name: &str, kind: ContactKind) -> Uuid {
    let form = ContactForm {
        name: name.into(),
        kind,
        ..ContactForm::default()
    };
    create_contact(client, &form).await.unwrap()
}

fn invalid<T: std::fmt::Debug>(result: Result<T, PostError>) -> FormErrors {
    match result {
        Err(PostError::Invalid(errors)) => errors,
        Err(PostError::Failed(error)) => panic!("expected form errors, got {error:?}"),
        Ok(posted) => panic!("expected form errors, it was posted: {posted:?}"),
    }
}

fn shrinkage(product_id: Uuid, quantity: &str) -> AdjustmentForm {
    AdjustmentForm {
        date: "2026-03-10".into(),
        kind: AdjustmentKind::Shrinkage,
        direction: AdjustmentDirection::In,
        memo: "Se mojaron".into(),
        lines: vec![AdjustmentLineForm {
            product_id: Some(product_id),
            quantity: quantity.into(),
            value: String::new(),
            serials: Vec::new(),
        }],
    }
}

fn asset(name: &str, category: AssetCategory, subtotal: &str) -> AssetForm {
    AssetForm {
        date: "2026-01-10".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: PaymentForm::Credit {
            due_date: String::new(),
        },
        name: name.into(),
        category,
        subtotal: subtotal.into(),
        tax: TaxChoice::Rate(1600),
        annual_rate: suggested_rate(category),
        in_service_date: "2026-01-10".into(),
    }
}

fn money_only(money_account_id: Uuid, amount: &str) -> OpeningForm {
    OpeningForm {
        date: "2025-12-31".into(),
        memo: String::new(),
        money: vec![OpeningMoneyForm {
            money_account_id: Some(money_account_id),
            amount: amount.into(),
            rate: String::new(),
        }],
        stock: Vec::new(),
        open_items: Vec::new(),
        assets: Vec::new(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shrinkage_takes_fifo_cost() {
    let books = books().await;
    let drill = product(&books.client, "Taladro", false).await;
    books.buy(drill, "2026-03-01", "10", "100.00").await;
    books.buy(drill, "2026-03-02", "10", "120.00").await;

    let form = shrinkage(drill, "12");
    let request = form.to_request(mxn(), &books.products().await).unwrap();
    assert_eq!(request.lines[0].direction, AdjustmentDirection::Out);
    assert_eq!(request.lines[0].value_base, None);

    let posted = books.adjust(&form).await.unwrap();
    assert_eq!(posted.cost_base, 124_000);
    assert_eq!(posted.value_base, 0);
    let left = books.product(drill).await;
    assert_eq!(left.on_hand.to_string(), "8");
    assert_eq!(left.stock_value_base, 96_000);

    let errors = invalid(books.adjust(&shrinkage(drill, "9")).await);
    assert_eq!(errors.get("lines[0].quantity"), Some("insufficient_stock"));
    assert_eq!(errors.get("form"), Some("insufficient_stock"));

    let mut surplus = shrinkage(drill, "2");
    surplus.kind = AdjustmentKind::Count;
    surplus.direction = AdjustmentDirection::In;
    let errors = surplus
        .to_request(mxn(), &books.products().await)
        .unwrap_err();
    assert_eq!(errors.get("lines[0].value"), Some("required"));
    surplus.lines[0].value = "250.00".into();
    let posted = books.adjust(&surplus).await.unwrap();
    assert_eq!(posted.value_base, 25_000);
    assert_eq!(posted.cost_base, 0);
    assert_eq!(books.product(drill).await.on_hand.to_string(), "10");

    let mut blank = shrinkage(drill, "0");
    blank.lines[0].product_id = None;
    let errors = blank
        .to_request(mxn(), &books.products().await)
        .unwrap_err();
    assert_eq!(errors.get("lines[0].product_id"), Some("required"));
    assert_eq!(errors.get("lines[0].quantity"), Some("zero"));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn asset_with_suggested_rate() {
    let books = books().await;
    assert_eq!(suggested_rate(AssetCategory::Computer), "30");
    assert_eq!(suggested_rate(AssetCategory::Vehicle), "25");
    assert_eq!(suggested_rate(AssetCategory::Furniture), "10");

    let laptop = asset("Laptop", AssetCategory::Computer, "20,000.00");
    let posted = post_asset(&books.client, DraftKey::new(), &laptop, mxn(), &[])
        .await
        .unwrap();
    assert_eq!(posted.totals.subtotal, 2_000_000);
    assert_eq!(posted.totals.total, 2_320_000);

    let mut desk = asset("Escritorio", AssetCategory::Furniture, "5,000.00");
    desk.annual_rate = "12.5".into();
    post_asset(&books.client, DraftKey::new(), &desk, mxn(), &[])
        .await
        .unwrap();

    let assets = books.assets().await;
    assert_eq!(assets.len(), 2);
    assert_eq!(assets[0].name, "Laptop");
    assert_eq!(assets[0].annual_rate_bp, 3000);
    assert_eq!(assets[0].cost_base, 2_000_000);
    assert_eq!(assets[1].annual_rate_bp, 1250);
    assert_eq!(books.outstanding(OpenItemKind::Payable).await.len(), 2);

    let mut wrong = asset("", AssetCategory::Other, "0");
    wrong.annual_rate = "0".into();
    wrong.in_service_date = "2026-01-09".into();
    let errors = wrong.to_request(mxn(), &[]).unwrap_err();
    assert_eq!(errors.get("name"), Some("required"));
    assert_eq!(errors.get("subtotal"), Some("zero"));
    assert_eq!(errors.get("annual_rate"), Some("rate_range"));
    assert_eq!(
        errors.get("in_service_date"),
        Some("in_service_before_date")
    );
    wrong.annual_rate = "diez".into();
    let errors = wrong.to_request(mxn(), &[]).unwrap_err();
    assert_eq!(errors.get("annual_rate"), Some("invalid_percent"));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dispose_sold_asset_shows_gain_or_loss() {
    let books = books().await;
    let till = account(&books.client, "Caja", "MXN").await;
    let dollars = account(&books.client, "Cuenta USD", "USD").await;
    post_asset(
        &books.client,
        DraftKey::new(),
        &asset("Laptop", AssetCategory::Computer, "20,000.00"),
        mxn(),
        &[],
    )
    .await
    .unwrap();
    post_asset(
        &books.client,
        DraftKey::new(),
        &asset("Escritorio", AssetCategory::Furniture, "5,000.00"),
        mxn(),
        &[],
    )
    .await
    .unwrap();
    let assets = books.assets().await;
    let accounts = books.accounts().await;

    let mut sale = DisposalForm {
        asset_id: Some(assets[0].id),
        date: "2026-04-15".into(),
        memo: String::new(),
        sold: true,
        money_account_id: Some(dollars),
        price: "19,500.00".into(),
        tax: TaxChoice::Rate(1600),
    };
    let errors = sale.to_request(mxn(), &accounts).unwrap_err();
    assert_eq!(errors.get("money_account_id"), Some("base_account"));
    sale.money_account_id = Some(till);
    let sold = post_disposal(&books.client, DraftKey::new(), &sale, mxn(), &accounts)
        .await
        .unwrap();
    assert_eq!(sold.gain_or_loss, 50_000);
    assert_eq!(sold.depreciation_months, 2);
    assert_eq!(books.balance(till).await, 2_262_000);

    let again = post_disposal(&books.client, DraftKey::new(), &sale, mxn(), &accounts).await;
    assert_eq!(invalid(again).get("form"), Some("asset_not_active"));

    let write_off = DisposalForm {
        asset_id: Some(assets[1].id),
        date: "2026-04-15".into(),
        memo: "Se rompió".into(),
        sold: false,
        money_account_id: None,
        price: String::new(),
        tax: TaxChoice::Exempt,
    };
    let written = post_disposal(&books.client, DraftKey::new(), &write_off, mxn(), &accounts)
        .await
        .unwrap();
    let assets = books.assets().await;
    assert_eq!(assets[1].status, AssetStatus::Disposed);
    assert_eq!(written.gain_or_loss, -assets[1].book_value_base);
    assert!(written.gain_or_loss < 0);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_with_all_four_parts() {
    let books = books().await;
    let till = account(&books.client, "Caja", "MXN").await;
    let dollars = account(&books.client, "Cuenta USD", "USD").await;
    let drill = product(&books.client, "Taladro", false).await;
    let phone = product(&books.client, "Celular", true).await;
    let customer = contact(&books.client, "Ana Pérez", ContactKind::Customer).await;
    let supplier = contact(&books.client, "Aceros del Norte", ContactKind::Supplier).await;

    let mut form = OpeningForm {
        date: "2025-12-31".into(),
        memo: "Saldos al cierre de 2025".into(),
        money: vec![
            OpeningMoneyForm {
                money_account_id: Some(till),
                amount: "15,000.00".into(),
                rate: String::new(),
            },
            OpeningMoneyForm {
                money_account_id: Some(dollars),
                amount: "100.00".into(),
                rate: "17.50".into(),
            },
            OpeningMoneyForm::default(),
        ],
        stock: vec![
            OpeningStockForm {
                product_id: Some(drill),
                quantity: "10".into(),
                cost: "2,500.00".into(),
                serials: Vec::new(),
            },
            OpeningStockForm {
                product_id: Some(phone),
                quantity: "2".into(),
                cost: "3,000.01".into(),
                serials: vec!["A1".into(), "A2".into()],
            },
        ],
        open_items: vec![
            OpeningItemForm {
                kind: OpenItemKind::Receivable,
                contact_id: Some(customer),
                currency: "MXN".into(),
                amount: "1,160.00".into(),
                rate: String::new(),
                vat_pending: "160.00".into(),
                due_date: "2026-01-15".into(),
            },
            OpeningItemForm {
                kind: OpenItemKind::Payable,
                contact_id: Some(supplier),
                currency: "MXN".into(),
                amount: "580.00".into(),
                rate: String::new(),
                vat_pending: "80.00".into(),
                due_date: String::new(),
            },
            OpeningItemForm {
                kind: OpenItemKind::Receivable,
                contact_id: Some(customer),
                currency: "USD".into(),
                amount: "100.00".into(),
                rate: "17.50".into(),
                vat_pending: "1,750.01".into(),
                due_date: String::new(),
            },
        ],
        assets: vec![OpeningAssetForm {
            name: "Camioneta".into(),
            category: AssetCategory::Vehicle,
            cost: "300,000.00".into(),
            annual_rate: suggested_rate(AssetCategory::Vehicle),
            in_service_date: "2024-01-01".into(),
            accumulated: "300,000.01".into(),
        }],
    };
    let accounts = books.accounts().await;
    let products = books.products().await;
    let errors = form.to_request(mxn(), &accounts, &products).unwrap_err();
    assert_eq!(errors.get("assets[0].accumulated"), Some("exceeds_cost"));
    assert_eq!(
        errors.get("open_items[2].vat_pending"),
        Some("vat_above_amount")
    );
    form.open_items[2].vat_pending = "241.38".into();
    form.assets[0].accumulated = "75,000.00".into();
    form.stock[1].serials.pop();
    let errors = form.to_request(mxn(), &accounts, &products).unwrap_err();
    assert_eq!(errors.get("stock[1].serials"), Some("serial_count"));
    form.stock[1].serials.push("A2".into());

    let request = form.to_request(mxn(), &accounts, &products).unwrap();
    assert_eq!(request.money.len(), 2);
    assert_eq!(request.receivables.len(), 2);
    assert_eq!(request.receivables[1].currency, "USD");
    assert_eq!(request.receivables[1].amount, 10_000);
    assert_eq!(request.receivables[1].rate.as_deref(), Some("17.50"));
    assert_eq!(request.receivables[1].vat_pending_base, 24_138);
    assert_eq!(request.payables.len(), 1);
    let serials = request.inventory[1].serials.as_ref().unwrap();
    assert_eq!(serials[0].cost_base + serials[1].cost_base, 300_001);

    books.open(&form).await.unwrap();
    assert_eq!(books.balance(till).await, 1_500_000);
    assert_eq!(books.balance(dollars).await, 10_000);
    let stocked = books.product(drill).await;
    assert_eq!(stocked.on_hand.to_string(), "10");
    assert_eq!(stocked.stock_value_base, 250_000);
    assert_eq!(books.product(phone).await.stock_value_base, 300_001);
    let mut receivables = books
        .client
        .open_items(&OpenItemsQuery {
            kind: OpenItemKind::Receivable,
            open: true,
        })
        .await
        .unwrap()
        .open_items
        .into_iter()
        .map(|item| (item.currency, item.outstanding, item.outstanding_base))
        .collect::<Vec<_>>();
    receivables.sort();
    assert_eq!(
        receivables,
        vec![
            ("MXN".to_string(), 116_000, 116_000),
            ("USD".to_string(), 10_000, 175_000),
        ]
    );
    assert_eq!(books.outstanding(OpenItemKind::Payable).await, vec![58_000]);
    let assets = books.assets().await;
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0].cost_base, 30_000_000);
    assert_eq!(assets[0].accumulated_base, 7_500_000);
    assert_eq!(assets[0].annual_rate_bp, 2500);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn second_opening_shows_opening_exists() {
    let books = books().await;
    let till = account(&books.client, "Caja", "MXN").await;
    books.open(&money_only(till, "1,000.00")).await.unwrap();

    let errors = invalid(books.open(&money_only(till, "2,000.00")).await);
    assert_eq!(errors.get("form"), Some("opening_exists"));
    assert_eq!(errors.get("form_help"), Some(HelpTopic::Opening.key()));
    assert_eq!(books.balance(till).await, 100_000);

    let empty = OpeningForm {
        money: Vec::new(),
        ..money_only(till, "")
    };
    let accounts = books.accounts().await;
    let errors = empty.to_request(mxn(), &accounts, &[]).unwrap_err();
    assert_eq!(errors.get("opening"), Some("no_balances"));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_serial_error_lands_on_its_stock_line() {
    let books = books().await;
    let phone = product(&books.client, "Celular", true).await;
    let mut stale = books.products().await;
    stale[0].serial_tracked = false;
    let form = OpeningForm {
        stock: vec![
            OpeningStockForm::default(),
            OpeningStockForm {
                product_id: Some(phone),
                quantity: "1".into(),
                cost: "3,000.00".into(),
                serials: Vec::new(),
            },
        ],
        money: Vec::new(),
        ..money_only(phone, "")
    };
    let errors =
        invalid(post_opening(&books.client, DraftKey::new(), &form, mxn(), &[], &stale).await);
    assert_eq!(errors.get("stock[1].serials"), Some("validation_error"));
    assert_eq!(errors.get("lines[0].serials"), None);

    books.close().await;
}
