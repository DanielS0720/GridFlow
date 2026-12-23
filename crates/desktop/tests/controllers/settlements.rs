use chrono::{NaiveDate, Utc};
use gridflow_api::routes::money_accounts::MoneyAccountDto;
use gridflow_api::routes::open_items::OpenItemsQuery;
use gridflow_client::ApiClient;
use gridflow_core::{AccountRef, Currency, JournalEntry, JournalLine, SystemAccount};
use gridflow_desktop::controller::catalogs::{
    ContactForm, MoneyAccountForm, ProductForm, create_contact, create_money_account,
    create_product,
};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, LineForm, PaymentForm, PostError, PostedDocument,
    TaxChoice, post_document, warning_notes,
};
use gridflow_desktop::controller::settlements::{
    AllocationForm, OpenItemRow, OwnerDirection, OwnerMovementForm, SettlementForm, TransferForm,
    open_item_rows, post_owner_movement, post_settlement, post_transfer,
};
use gridflow_desktop::controller::startup::{Backend, FormErrors, SetupForm, connect, setup};
use gridflow_desktop::help::HelpTopic;
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{
    ContactKind, MoneyAccountKind, OpenItemKind, Operation, OperationKind, OperationStatus, Store,
};
use gridflow_store_sqlite::SqliteStore;
use tempfile::TempDir;
use uuid::Uuid;

struct Books {
    _dir: TempDir,
    backend: Option<Backend>,
    client: ApiClient,
}

impl Books {
    async fn record_contributions(&self, account_id: Uuid, date: &str, count: usize) {
        let store = SqliteStore::open_file(&self._dir.path().join("books.db"))
            .await
            .unwrap();
        let owner = store.list_users().await.unwrap()[0].id;
        let mut tx = store.begin().await.unwrap();
        for _ in 0..count {
            let line = |account, debit, credit| JournalLine {
                account,
                debit,
                credit,
                category_id: None,
            };
            let entry = JournalEntry::new(
                day(date),
                String::new(),
                vec![
                    line(AccountRef::Money(account_id), 100, 0),
                    line(AccountRef::System(SystemAccount::OwnerEquity), 0, 100),
                ],
            )
            .unwrap();
            tx.post_journal_entry(&entry).await.unwrap();
            tx.insert_operation(&Operation {
                id: Uuid::now_v7(),
                kind: OperationKind::OwnerContribution,
                date: day(date),
                contact_id: None,
                currency: mxn(),
                rate: None,
                memo: String::new(),
                status: OperationStatus::Active,
                related_id: None,
                cancels_id: None,
                journal_entry_id: entry.id,
                created_by: owner,
                created_at: Utc::now(),
            })
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        store.close().await;
    }

    async fn close(self) {
        if let Some(Backend::Local(api)) = self.backend {
            api.stop().await.unwrap();
        }
    }

    async fn accounts(&self) -> Vec<MoneyAccountDto> {
        self.client.money_accounts().await.unwrap().money_accounts
    }

    async fn balance(&self, id: Uuid) -> i64 {
        self.accounts()
            .await
            .into_iter()
            .find(|account| account.id == id)
            .unwrap()
            .balance
    }

    async fn document(&self, form: &DocumentForm) -> PostedDocument {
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
    }

    async fn settle(
        &self,
        form: &SettlementForm,
        rows: &[OpenItemRow],
    ) -> Result<PostedDocument, PostError> {
        let accounts = self.accounts().await;
        post_settlement(&self.client, DraftKey::new(), form, mxn(), &accounts, rows).await
    }

    async fn outstanding(&self, kind: OpenItemKind) -> Vec<i64> {
        let mut items = self
            .client
            .open_items(&OpenItemsQuery { kind, open: true })
            .await
            .unwrap()
            .open_items;
        items.sort_by_key(|item| item.operation_id);
        items.into_iter().map(|item| item.outstanding).collect()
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
        kind: MoneyAccountKind::Bank,
        currency: currency.into(),
        active: true,
    };
    create_money_account(client, &form).await.unwrap()
}

async fn product(client: &ApiClient, name: &str) -> Uuid {
    let form = ProductForm {
        name: name.into(),
        unit: "pza".into(),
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

fn on_credit(
    kind: DocumentKind,
    date: &str,
    contact_id: Option<Uuid>,
    product_id: Uuid,
    quantity: &str,
    unit_price: &str,
) -> DocumentForm {
    DocumentForm {
        kind,
        date: date.into(),
        contact_id,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: PaymentForm::Credit {
            due_date: "2026-04-30".into(),
        },
        lines: vec![LineForm {
            product_id: Some(product_id),
            quantity: quantity.into(),
            unit_price: unit_price.into(),
            tax: TaxChoice::Rate(1600),
            serials: Vec::new(),
        }],
    }
}

fn settlement(kind: OpenItemKind, date: &str, money_account_id: Uuid) -> SettlementForm {
    SettlementForm {
        kind,
        date: date.into(),
        money_account_id: Some(money_account_id),
        account_amount: String::new(),
        rate: String::new(),
        memo: String::new(),
        allocations: Vec::new(),
    }
}

fn allocate(rows: &[OpenItemRow], amounts: &[&str]) -> Vec<AllocationForm> {
    rows.iter()
        .zip(amounts)
        .map(|(row, amount)| AllocationForm {
            open_item_id: row.id,
            amount: (*amount).into(),
        })
        .collect()
}

fn invalid(result: Result<PostedDocument, PostError>) -> FormErrors {
    match result {
        Err(PostError::Invalid(errors)) => errors,
        Err(PostError::Failed(error)) => panic!("expected form errors, got {error:?}"),
        Ok(_) => panic!("expected form errors, it was posted"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn collect_two_invoices_partially() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro").await;
    let bank = account(client, "Banco", "MXN").await;
    let customer = contact(client, "Constructora Ruiz", ContactKind::Customer).await;
    books
        .document(&on_credit(
            DocumentKind::Purchase,
            "2026-03-01",
            None,
            drill,
            "5",
            "500.00",
        ))
        .await;
    books
        .document(&on_credit(
            DocumentKind::Sale,
            "2026-03-10",
            Some(customer),
            drill,
            "1",
            "1,000.00",
        ))
        .await;
    books
        .document(&on_credit(
            DocumentKind::Sale,
            "2026-03-12",
            Some(customer),
            drill,
            "2",
            "1,000.00",
        ))
        .await;

    let mut rows = open_item_rows(client, OpenItemKind::Receivable)
        .await
        .unwrap();
    rows.sort_by_key(|row| row.document_date);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].document_date, day("2026-03-10"));
    assert_eq!(rows[1].document_date, day("2026-03-12"));
    assert_eq!(rows[0].contact, "Constructora Ruiz");
    assert_eq!(rows[0].currency, mxn());
    assert_eq!(rows[0].outstanding, 116_000);
    assert_eq!(rows[1].outstanding, 232_000);
    assert_eq!(rows[0].due_date, Some(day("2026-04-30")));

    let dollars = account(client, "Cuenta USD", "USD").await;
    let accounts = books.accounts().await;
    let mut from_dollars = settlement(OpenItemKind::Receivable, "2026-03-20", dollars);
    from_dollars.allocations = allocate(&rows, &["100.00", ""]);
    from_dollars.account_amount = "5.00".into();
    let errors = from_dollars
        .to_request(mxn(), &accounts, &rows)
        .unwrap_err();
    assert_eq!(errors.get("money_account_id"), Some("account_currency"));

    let mut form = settlement(OpenItemKind::Receivable, "2026-03-20", bank);
    form.allocations = allocate(&rows, &["", ""]);
    let errors = form.to_request(mxn(), &accounts, &rows).unwrap_err();
    assert_eq!(errors.get("allocations"), Some("no_allocations"));

    form.pay_in_full(&rows);
    assert_eq!(form.allocations[0].amount, "1,160.00");
    assert_eq!(form.allocations[1].amount, "2,320.00");
    let request = form.to_request(mxn(), &accounts, &rows).unwrap();
    assert_eq!(request.amount, 348_000);

    form.allocations = allocate(&rows, &["1,160.01", "300.005"]);
    let errors = form.to_request(mxn(), &accounts, &rows).unwrap_err();
    assert_eq!(
        errors.get("allocations[0].amount"),
        Some("exceeds_outstanding")
    );
    assert_eq!(
        errors.get("allocations[1].amount"),
        Some("too_many_decimals")
    );

    form.allocations = allocate(&rows, &["500.00", "300.00"]);
    form.account_amount = "900.00".into();
    let errors = form.to_request(mxn(), &accounts, &rows).unwrap_err();
    assert_eq!(errors.get("account_amount"), Some("amount_mismatch"));

    form.account_amount = String::new();
    form.rate = "17.50".into();
    form.memo = "Transferencia 4411".into();
    let request = form.to_request(mxn(), &accounts, &rows).unwrap();
    assert_eq!(request.amount, 80_000);
    assert_eq!(request.rate, None);
    assert_eq!(request.date, day("2026-03-20"));
    assert_eq!(request.memo.as_deref(), Some("Transferencia 4411"));
    assert_eq!(
        request
            .allocations
            .iter()
            .map(|allocation| (allocation.open_item_id, allocation.amount))
            .collect::<Vec<_>>(),
        vec![(rows[0].id, 50_000), (rows[1].id, 30_000)]
    );

    let posted = books.settle(&form, &rows).await.unwrap();
    assert!(posted.warnings.is_empty());
    assert_eq!(
        books.outstanding(OpenItemKind::Receivable).await,
        vec![66_000, 202_000]
    );
    assert_eq!(books.balance(bank).await, 80_000);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_items_show_document_dates_beyond_two_pages() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro").await;
    let bank = account(client, "Banco", "MXN").await;
    books
        .document(&on_credit(
            DocumentKind::Purchase,
            "2026-03-01",
            None,
            drill,
            "1",
            "100.00",
        ))
        .await;
    books.record_contributions(bank, "2026-03-02", 1_000).await;

    let rows = open_item_rows(client, OpenItemKind::Payable).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outstanding, 11_600);
    assert_eq!(rows[0].document_date, day("2026-03-01"));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usd_payment_from_mxn_account_shows_rate_deviation_on_typo() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro").await;
    let bank = account(client, "Banco", "MXN").await;
    let dollars = account(client, "Cuenta USD", "USD").await;
    let mut purchase = on_credit(
        DocumentKind::Purchase,
        "2026-03-10",
        None,
        drill,
        "1",
        "100.00",
    );
    purchase.currency = "USD".into();
    purchase.rate = "17".into();
    books.document(&purchase).await;
    let rows = open_item_rows(client, OpenItemKind::Payable).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].currency.code(), "USD");
    assert_eq!(rows[0].outstanding, 11_600);
    let accounts = books.accounts().await;

    let mut from_dollars = settlement(OpenItemKind::Payable, "2026-03-15", dollars);
    from_dollars.allocations = allocate(&rows, &["116.00"]);
    let errors = from_dollars
        .to_request(mxn(), &accounts, &rows)
        .unwrap_err();
    assert_eq!(errors.get("rate"), Some("required"));
    from_dollars.rate = "17.25".into();
    let request = from_dollars.to_request(mxn(), &accounts, &rows).unwrap();
    assert_eq!(request.amount, 11_600);
    assert_eq!(request.rate.as_deref(), Some("17.25"));

    let mut form = settlement(OpenItemKind::Payable, "2026-03-15", bank);
    form.allocations = allocate(&rows, &["116.00"]);
    let errors = form.to_request(mxn(), &accounts, &rows).unwrap_err();
    assert_eq!(errors.get("account_amount"), Some("required"));
    form.account_amount = "19,720.00".into();
    form.rate = "17.00".into();
    let request = form.to_request(mxn(), &accounts, &rows).unwrap();
    assert_eq!(request.amount, 1_972_000);
    assert_eq!(request.rate, None);
    assert_eq!(request.allocations[0].amount, 11_600);

    let posted = books.settle(&form, &rows).await.unwrap();
    let codes: Vec<&str> = posted
        .warnings
        .iter()
        .map(|warning| warning.code.as_str())
        .collect();
    assert_eq!(codes, vec!["rate_deviation", "negative_balance"]);
    let notes = warning_notes(&posted.warnings, &[], &accounts);
    assert_eq!(notes[0].help_topic, HelpTopic::FixRate.key());
    assert_eq!(notes[1].detail, "Banco");
    assert!(books.outstanding(OpenItemKind::Payable).await.is_empty());

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn payment_before_invoice_date_422_on_date() {
    let books = books().await;
    let client = &books.client;
    let drill = product(client, "Taladro").await;
    let bank = account(client, "Banco", "MXN").await;
    books
        .document(&on_credit(
            DocumentKind::Purchase,
            "2026-03-10",
            None,
            drill,
            "2",
            "1,000.00",
        ))
        .await;
    let rows = open_item_rows(client, OpenItemKind::Payable).await.unwrap();
    assert_eq!(rows[0].document_date, day("2026-03-10"));
    let mut form = settlement(OpenItemKind::Payable, "2026-03-01", bank);
    form.allocations = allocate(&rows, &["1,000.00"]);

    let errors = invalid(books.settle(&form, &rows).await);
    assert_eq!(errors.get("date"), Some("before_source_date"));
    assert_eq!(errors.get("form"), Some("before_source_date"));
    assert_eq!(
        errors.get("form_detail"),
        Some("date must not be before the date of the document it settles")
    );
    assert_eq!(
        books.outstanding(OpenItemKind::Payable).await,
        vec![232_000]
    );

    form.date = "2026-03-11".into();
    books.settle(&form, &rows).await.unwrap();
    assert_eq!(
        books.outstanding(OpenItemKind::Payable).await,
        vec![132_000]
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transfer_between_currencies() {
    let books = books().await;
    let client = &books.client;
    let bank = account(client, "Banco", "MXN").await;
    let dollars = account(client, "Cuenta USD", "USD").await;
    let euros = account(client, "Cuenta EUR", "EUR").await;
    let accounts = books.accounts().await;
    let contribution = OwnerMovementForm {
        direction: OwnerDirection::Contribution,
        date: "2026-03-01".into(),
        money_account_id: Some(bank),
        amount: "20,000.00".into(),
        rate: String::new(),
        memo: String::new(),
    };
    post_owner_movement(client, DraftKey::new(), &contribution, mxn(), &accounts)
        .await
        .unwrap();

    let mut form = TransferForm {
        date: "2026-03-05".into(),
        from_account_id: Some(bank),
        to_account_id: Some(bank),
        amount_sent: "17,500.00".into(),
        amount_received: String::new(),
        rate: String::new(),
        memo: String::new(),
    };
    let errors = form.to_request(mxn(), &accounts).unwrap_err();
    assert_eq!(errors.get("to_account_id"), Some("same_account"));

    form.to_account_id = Some(dollars);
    let errors = form.to_request(mxn(), &accounts).unwrap_err();
    assert_eq!(errors.get("amount_received"), Some("required"));

    form.amount_received = "1,000.00".into();
    form.rate = "17.50".into();
    let request = form.to_request(mxn(), &accounts).unwrap();
    assert_eq!(request.amount_sent, 1_750_000);
    assert_eq!(request.amount_received, Some(100_000));
    assert_eq!(request.rate, None);

    let posted = post_transfer(client, DraftKey::new(), &form, mxn(), &accounts)
        .await
        .unwrap();
    assert!(posted.warnings.is_empty());
    assert_eq!(books.balance(bank).await, 250_000);
    assert_eq!(books.balance(dollars).await, 100_000);

    let mut onward = TransferForm {
        date: "2026-03-06".into(),
        from_account_id: Some(dollars),
        to_account_id: Some(euros),
        amount_sent: "100.00".into(),
        amount_received: "92.00".into(),
        rate: String::new(),
        memo: String::new(),
    };
    let errors = onward.to_request(mxn(), &accounts).unwrap_err();
    assert_eq!(errors.get("rate"), Some("required"));
    onward.rate = "17.5".into();
    let request = onward.to_request(mxn(), &accounts).unwrap();
    assert_eq!(request.rate.as_deref(), Some("17.5"));
    assert_eq!(request.amount_received, Some(9_200));

    let dollars_in = OwnerMovementForm {
        direction: OwnerDirection::Contribution,
        date: "2026-03-06".into(),
        money_account_id: Some(dollars),
        amount: "10.00".into(),
        rate: "17.50".into(),
        memo: String::new(),
    };
    post_owner_movement(client, DraftKey::new(), &dollars_in, mxn(), &accounts)
        .await
        .unwrap();
    let mut typo = TransferForm {
        date: "2026-03-07".into(),
        from_account_id: Some(bank),
        to_account_id: Some(dollars),
        amount_sent: "1,750.00".into(),
        amount_received: "1,000.00".into(),
        rate: String::new(),
        memo: String::new(),
    };
    typo.memo = "Compra de dólares".into();
    let posted = post_transfer(client, DraftKey::new(), &typo, mxn(), &accounts)
        .await
        .unwrap();
    assert_eq!(posted.warnings[0].code, "rate_deviation");

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owner_withdrawal_below_zero_warns() {
    let books = books().await;
    let client = &books.client;
    let till = account(client, "Caja", "MXN").await;
    let dollars = account(client, "Cuenta USD", "USD").await;
    let accounts = books.accounts().await;

    let mut form = OwnerMovementForm {
        direction: OwnerDirection::Withdrawal,
        date: "2026-03-10".into(),
        money_account_id: None,
        amount: "-5".into(),
        rate: String::new(),
        memo: String::new(),
    };
    let errors = form.to_request(mxn(), &accounts).unwrap_err();
    assert_eq!(errors.get("money_account_id"), Some("required"));
    form.money_account_id = Some(till);
    let errors = form.to_request(mxn(), &accounts).unwrap_err();
    assert_eq!(errors.get("amount"), Some("negative"));

    form.amount = "500.00".into();
    form.rate = "17".into();
    let request = form.to_request(mxn(), &accounts).unwrap();
    assert_eq!(request.amount, 50_000);
    assert_eq!(request.rate, None);
    let posted = post_owner_movement(client, DraftKey::new(), &form, mxn(), &accounts)
        .await
        .unwrap();
    let notes = warning_notes(&posted.warnings, &[], &accounts);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].code, "negative_balance");
    assert_eq!(notes[0].detail, "Caja");
    assert_eq!(books.balance(till).await, -50_000);

    let mut dollars_in = OwnerMovementForm {
        direction: OwnerDirection::Contribution,
        date: "2026-03-10".into(),
        money_account_id: Some(dollars),
        amount: "100.00".into(),
        rate: String::new(),
        memo: String::new(),
    };
    let errors = dollars_in.to_request(mxn(), &accounts).unwrap_err();
    assert_eq!(errors.get("rate"), Some("required"));
    dollars_in.rate = "17.50".into();
    let posted = post_owner_movement(client, DraftKey::new(), &dollars_in, mxn(), &accounts)
        .await
        .unwrap();
    assert!(posted.warnings.is_empty());
    assert_eq!(books.balance(dollars).await, 10_000);

    books.close().await;
}
