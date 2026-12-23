use chrono::NaiveDate;
use gridflow_client::ApiClient;
use gridflow_core::Currency;
use gridflow_desktop::controller::assets::{OpeningForm, OpeningStockForm, post_opening};
use gridflow_desktop::controller::catalogs::{ProductForm, create_product};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, LineForm, PaymentForm, PostError, TaxChoice,
    post_document,
};
use gridflow_desktop::controller::opening_cost::{OpeningCostForm, post_opening_cost};
use gridflow_desktop::controller::operations::{
    LoadedOperation, OperationDetailView, cancel, load_operation,
};
use gridflow_desktop::controller::startup::{Backend, FormErrors, SetupForm, connect, setup};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{OperationKind, ProductKind};
use tempfile::TempDir;
use uuid::Uuid;

struct Books {
    _dir: TempDir,
    backend: Option<Backend>,
    client: ApiClient,
    flour: Uuid,
    phone: Uuid,
    opening: Uuid,
}

fn mxn() -> Currency {
    Currency::parse("MXN").unwrap()
}

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, 20).unwrap()
}

async fn books(flour: (&str, &str)) -> Books {
    let dir = TempDir::new().unwrap();
    let mode = Mode::Local {
        database: dir.path().join("books.db"),
    };
    let (backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
    let form = SetupForm {
        business_name: "Panadería López".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: "correct horse battery".into(),
        password_again: "correct horse battery".into(),
        setup_code: None,
    };
    let client = setup(&client, &form).await.unwrap().client;
    let product = |name: &str, unit: &str, serial_tracked: bool| ProductForm {
        name: name.into(),
        unit: unit.into(),
        kind: ProductKind::Resale,
        serial_tracked,
        ..ProductForm::default()
    };
    let flour_id = create_product(&client, &product("Harina", "kg", false))
        .await
        .unwrap();
    let phone = create_product(&client, &product("Teléfono", "pza", true))
        .await
        .unwrap();
    let products = client.products().await.unwrap().products;
    let opening = OpeningForm {
        date: "2025-12-31".into(),
        memo: String::new(),
        money: Vec::new(),
        stock: vec![
            OpeningStockForm {
                product_id: Some(flour_id),
                quantity: flour.0.into(),
                cost: flour.1.into(),
                serials: Vec::new(),
            },
            OpeningStockForm {
                product_id: Some(phone),
                quantity: "2".into(),
                cost: "100.00".into(),
                serials: vec!["A".into(), "B".into()],
            },
        ],
        open_items: Vec::new(),
        assets: Vec::new(),
    };
    let posted = post_opening(&client, DraftKey::new(), &opening, mxn(), &[], &products)
        .await
        .unwrap();
    Books {
        _dir: dir,
        backend,
        client,
        flour: flour_id,
        phone,
        opening: posted.operation_id,
    }
}

impl Books {
    async fn close(self) {
        if let Some(Backend::Local(api)) = self.backend {
            api.stop().await.unwrap();
        }
    }

    async fn loaded(&self) -> LoadedOperation {
        load_operation(&self.client, self.opening).await.unwrap()
    }

    async fn form(&self) -> OpeningCostForm {
        OpeningCostForm::of(&self.loaded().await, today()).unwrap()
    }

    async fn view(&self) -> OperationDetailView {
        OperationDetailView::new(&self.loaded().await, &[], &[], &[], mxn(), today())
    }

    async fn sell(&self, date: &str, product: Uuid, quantity: &str, serials: &[&str]) -> Uuid {
        let form = DocumentForm {
            kind: DocumentKind::Sale,
            date: date.into(),
            contact_id: None,
            currency: "MXN".into(),
            rate: String::new(),
            memo: String::new(),
            payment: PaymentForm::Credit {
                due_date: String::new(),
            },
            lines: vec![LineForm {
                product_id: Some(product),
                quantity: quantity.into(),
                unit_price: "30.00".into(),
                tax: TaxChoice::Exempt,
                serials: serials.iter().map(|serial| (*serial).into()).collect(),
            }],
        };
        let products = self.client.products().await.unwrap().products;
        post_document(&self.client, DraftKey::new(), &form, mxn(), &products, &[])
            .await
            .unwrap()
            .operation_id
    }

    async fn correct(&self, form: &OpeningCostForm) -> Uuid {
        post_opening_cost(&self.client, DraftKey::new(), form, mxn())
            .await
            .unwrap()
            .operation
            .header
            .id
    }

    async fn refused(&self, form: &OpeningCostForm) -> FormErrors {
        invalid(post_opening_cost(&self.client, DraftKey::new(), form, mxn()).await)
    }

    async fn cancel_refused(&self, id: Uuid, kind: OperationKind, date: &str) -> FormErrors {
        invalid(cancel(&self.client, DraftKey::new(), id, kind, date).await)
    }
}

fn invalid<T>(result: Result<T, PostError>) -> FormErrors {
    match result {
        Err(PostError::Invalid(errors)) => errors,
        Err(PostError::Failed(error)) => panic!("expected form errors, got {error:?}"),
        Ok(_) => panic!("expected form errors, it was recorded"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shows_what_is_left_and_its_new_value() {
    let books = books(("10", "0")).await;
    books.sell("2026-01-10", books.flour, "4", &[]).await;
    books.sell("2026-01-10", books.phone, "1", &["A"]).await;
    let mut form = books.form().await;
    assert_eq!(form.date, "2026-01-20");
    assert_eq!(form.lines.len(), 2);
    let flour = &form.lines[0].stock;
    assert_eq!(flour.name(), "Harina");
    assert_eq!(
        (
            flour.loaded.to_string(),
            flour.loaded_base,
            flour.left.to_string(),
            flour.cost_base
        ),
        ("10".to_owned(), 0, "6".to_owned(), 0)
    );
    let unit = &form.lines[1].stock;
    assert_eq!(unit.name(), "Teléfono (B)");
    assert_eq!(unit.left.to_string(), "1");
    assert_eq!(unit.cost_base, 5_000);

    assert_eq!(form.value_left(), Some(5_000));
    assert_eq!(form.new_value_left(mxn()), Some(5_000));
    form.lines[0].cost = "180.00".into();
    assert_eq!(form.lines[0].new_value(mxn()), Ok(10_800));
    assert_eq!(form.new_value_left(mxn()), Some(15_800));
    form.lines[1].cost = "x".into();
    assert_eq!(form.lines[1].new_value(mxn()), Err("invalid_amount"));
    assert_eq!(form.new_value_left(mxn()), None);
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn records_the_correction() {
    let books = books(("10", "0")).await;
    books.sell("2026-01-10", books.flour, "1", &[]).await;
    let mut form = books.form().await;
    let errors = books.refused(&form).await;
    assert_eq!(errors.get("lines"), Some("nothing_entered"));
    form.lines[0].cost = "-1".into();
    let errors = books.refused(&form).await;
    assert_eq!(errors.get("lines[0].cost"), Some("negative"));
    assert_eq!(errors.get("form"), None);

    form.lines[0].cost = "0.05".into();
    form.lines[2].cost = "70.00".into();
    form.memo = "Precio real".into();
    let previews: Vec<i64> = form
        .lines
        .iter()
        .map(|line| line.new_value(mxn()).unwrap())
        .collect();
    assert_eq!(previews, [5, 5_000, 7_000]);
    let posted = books.correct(&form).await;
    let after = books.form().await;
    let recorded: Vec<i64> = after
        .lines
        .iter()
        .map(|line| line.stock.cost_base)
        .collect();
    assert_eq!(recorded, previews);
    assert_eq!(after.value_left(), form.new_value_left(mxn()));
    let detail = books.client.operation(posted).await.unwrap().operation;
    assert_eq!(detail.header.kind, OperationKind::CostCorrection);
    assert_eq!(detail.header.memo, "Precio real");
    assert_eq!(detail.lines.len(), 2);

    let errors = books.refused(&form).await;
    assert_eq!(errors.get("form"), Some("cost_unchanged"));

    books.sell("2026-01-21", books.flour, "2", &[]).await;
    let mut again = books.form().await;
    assert_eq!(again.lines[0].stock.left.to_string(), "7");
    again.date = "2026-01-21".into();
    again.lines[0].cost = "100.05".into();
    assert_eq!(again.lines[0].new_value(mxn()), Ok(7_004));
    books.correct(&again).await;
    let after = books.form().await;
    assert_eq!(after.lines[0].stock.cost_base, 7_004);
    assert_eq!(after.lines[0].stock.loaded_base, 0);
    assert_eq!(after.value_left(), again.new_value_left(mxn()));
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn used_up_line_is_disabled_with_a_reason() {
    let books = books(("10", "0")).await;
    let mut early = books.form().await;
    books.sell("2026-01-10", books.flour, "10", &[]).await;
    books
        .sell("2026-01-10", books.phone, "2", &["A", "B"])
        .await;
    let form = books.form().await;
    assert_eq!(form.lines.len(), 2);
    assert!(form.lines.iter().all(|line| line.stock.used_up()));
    assert_eq!(form.lines[1].stock.name(), "Teléfono");
    assert_eq!(form.lines[1].stock.loaded_base, 10_000);
    assert_eq!(form.new_value_left(mxn()), Some(0));

    early.lines[2].cost = "1.00".into();
    let errors = books.refused(&early).await;
    assert_eq!(errors.get("form"), Some("cost_nothing_left"));
    assert_eq!(errors.get("form_detail"), Some("Teléfono (B)"));
    assert_eq!(errors.get("lines[2].cost"), Some("nothing_left"));

    early.lines[2].cost.clear();
    early.lines[0].cost = "1.00".into();
    early.refresh(&books.loaded().await);
    assert_eq!(early.lines.len(), 2);
    assert_eq!(early.lines[0].cost, "");
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_an_opening_with_other_operations_warns() {
    let books = books(("10", "0")).await;
    let view = books.view().await;
    assert!(view.corrects_cost);
    assert!(!view.other_operations);
    let sale = books.sell("2026-01-10", books.flour, "1", &[]).await;
    assert!(books.view().await.other_operations);
    cancel(
        &books.client,
        DraftKey::new(),
        sale,
        OperationKind::Sale,
        "2026-01-10",
    )
    .await
    .unwrap();
    assert!(!books.view().await.other_operations);

    cancel(
        &books.client,
        DraftKey::new(),
        books.opening,
        OperationKind::Opening,
        "2025-12-31",
    )
    .await
    .unwrap();
    let view = books.view().await;
    assert!(!view.corrects_cost && !view.other_operations);
    assert!(OpeningCostForm::of(&books.loaded().await, today()).is_none());
    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refusals_say_what_to_do_next() {
    let books = books(("10", "0")).await;
    books.sell("2026-01-10", books.flour, "4", &[]).await;
    let mut form = books.form().await;
    form.lines[0].cost = "180.00".into();
    for (date, code) in [
        ("2026-01-09", "cost_moved_later"),
        ("2025-12-30", "validation_error"),
    ] {
        form.date = date.into();
        let errors = books.refused(&form).await;
        assert_eq!(errors.get("form"), Some(code));
        assert!(errors.get("date").is_some(), "{errors:?}");
    }
    form.date = "2026-01-15".into();
    let corrected = books.correct(&form).await;
    form.lines[0].cost = "200.00".into();
    form.date = "2026-01-14".into();
    let errors = books.refused(&form).await;
    assert_eq!(errors.get("form"), Some("cost_moved_later"));
    assert_eq!(errors.get("form_detail"), Some("Harina · 2026-01-14"));
    assert_eq!(errors.get("date"), Some("later_date"));

    let mut unit = books.form().await;
    unit.date = "2026-01-15".into();
    unit.lines[2].cost = "70.00".into();
    books.correct(&unit).await;
    unit.date = "2026-01-14".into();
    unit.lines[2].cost = "80.00".into();
    let errors = books.refused(&unit).await;
    assert_eq!(errors.get("form"), Some("cost_moved_later"));
    assert_eq!(errors.get("form_detail"), Some("Teléfono (B) · 2026-01-14"));

    let opening = OperationKind::Opening;
    let errors = books
        .cancel_refused(books.opening, opening, "2025-12-31")
        .await;
    assert_eq!(errors.get("form"), Some("opening_has_dependents"));
    books.sell("2026-01-16", books.flour, "1", &[]).await;
    let kind = OperationKind::CostCorrection;
    let errors = books.cancel_refused(corrected, kind, "2026-01-15").await;
    assert_eq!(errors.get("form"), Some("cancel_cost_changed"));
    assert_eq!(errors.get("form_help"), Some("opening_cost"));
    books.close().await;

    let books = self::books(("10", "0")).await;
    let mut form = books.form().await;
    form.lines[0].cost = "180.00".into();
    let sold = books.sell("2026-01-10", books.flour, "4", &[]).await;
    let errors = books
        .cancel_refused(books.opening, opening, "2025-12-31")
        .await;
    assert_eq!(errors.get("form"), Some("cancel_opening_consumed"));
    let sale = OperationKind::Sale;
    cancel(&books.client, DraftKey::new(), sold, sale, "2026-01-10")
        .await
        .unwrap();
    cancel(
        &books.client,
        DraftKey::new(),
        books.opening,
        opening,
        "2025-12-31",
    )
    .await
    .unwrap();
    let errors = books.refused(&form).await;
    assert_eq!(errors.get("form"), Some("no_opening"));
    books.close().await;
}
