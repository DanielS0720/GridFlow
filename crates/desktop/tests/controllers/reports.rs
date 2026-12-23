use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use chrono::NaiveDate;
use gridflow_api::clock::SystemClock;
use gridflow_api::reports::i18n::Lang;
use gridflow_api::reports::pdf::{DataTable, RowKind, Template};
use gridflow_api::reports::query::{Compare, PeriodKind, ReportKind};
use gridflow_api::routes::reports::pdf_document;
use gridflow_api::routes::settings::SettingsDto;
use gridflow_api::{
    AppState, BackupLimiter, LoginLimiter, RenderLimiter, SetupGate, TrustedProxies,
    open_sqlite_file,
};
use gridflow_client::{ApiClient, ReportFile, Url};
use gridflow_core::{CategoryLevel, Currency};
use gridflow_desktop::controller::UiError;
use gridflow_desktop::controller::catalogs::{
    CategoryForm, ProductForm, create_category, create_product,
};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, ExpenseForm, ExpenseLineForm, LineForm, PaymentForm,
    TaxChoice, post_document, post_expense,
};
use gridflow_desktop::controller::reports::{
    PeriodForm, Report, ReportView, download, download_sankey_png, load_report,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::files::{FakePicker, FilePicker};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::{BusinessSettings, ProductKind};
use serde_json::{Value, json};
use tempfile::TempDir;
use uuid::Uuid;

const SMALL: [(&str, &str); 3] = [("Papelería", "100"), ("Limpieza", "120"), ("Café", "90")];

struct Books {
    _dir: TempDir,
    backend: Option<Backend>,
    client: ApiClient,
    settings: SettingsDto,
}

impl Books {
    fn database(&self) -> PathBuf {
        self._dir.path().join("books.db")
    }

    async fn close(self) {
        if let Some(Backend::Local(api)) = self.backend {
            api.stop().await.unwrap();
        }
    }
}

async fn books() -> Books {
    let dir = TempDir::new().unwrap();
    let mode = Mode::Local {
        database: dir.path().join("books.db"),
    };
    let (backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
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
    let client = session.client;
    let services = client
        .categories()
        .await
        .unwrap()
        .categories
        .into_iter()
        .find(|category| category.name == "Servicios")
        .unwrap()
        .id;
    let service = create_product(
        &client,
        &ProductForm {
            name: "Asesoría".into(),
            kind: ProductKind::Service,
            unit: "servicio".into(),
            revenue_category_id: Some(services),
            ..ProductForm::default()
        },
    )
    .await
    .unwrap();
    let sale = DocumentForm {
        kind: DocumentKind::Sale,
        date: "2026-03-10".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: credit(),
        lines: vec![LineForm {
            product_id: Some(service),
            quantity: "1".into(),
            unit_price: "10,000.00".into(),
            tax: TaxChoice::Exempt,
            serials: Vec::new(),
        }],
    };
    let products = client.products().await.unwrap().products;
    post_document(&client, DraftKey::new(), &sale, mxn(), &products, &[])
        .await
        .unwrap();
    let rent = client
        .categories()
        .await
        .unwrap()
        .categories
        .into_iter()
        .find(|category| category.name == "Renta")
        .unwrap()
        .id;
    let mut lines: Vec<(Uuid, &str)> = vec![(rent, "2,000")];
    for (name, amount) in SMALL {
        let form = CategoryForm {
            name: name.into(),
            level: CategoryLevel::OperatingExpenses,
            active: true,
        };
        lines.push((create_category(&client, &form).await.unwrap(), amount));
    }
    let expense = ExpenseForm {
        date: "2026-03-12".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: credit(),
        lines: lines
            .into_iter()
            .map(|(category, amount)| ExpenseLineForm {
                category_id: Some(category),
                description: "Gasto".into(),
                subtotal: amount.into(),
                tax: TaxChoice::Exempt,
            })
            .collect(),
    };
    post_expense(&client, DraftKey::new(), &expense, mxn(), &[])
        .await
        .unwrap();
    Books {
        _dir: dir,
        backend,
        settings: session.settings,
        client,
    }
}

fn credit() -> PaymentForm {
    PaymentForm::Credit {
        due_date: String::new(),
    }
}

fn mxn() -> Currency {
    Currency::parse("MXN").unwrap()
}

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn today() -> NaiveDate {
    day("2026-04-15")
}

fn settings() -> SettingsDto {
    SettingsDto::from(BusinessSettings::new("Ferretería".into(), mxn()))
}

fn march(lang: Lang) -> PeriodForm {
    PeriodForm {
        lang: Some(lang),
        ..PeriodForm::month_of(day("2026-03-01"))
    }
}

fn cells(table: &DataTable) -> Vec<String> {
    table
        .rows
        .iter()
        .flat_map(|row| row.cells.iter().cloned())
        .collect()
}

fn all_cells(view: &ReportView) -> Vec<String> {
    view.tables.iter().flat_map(cells).collect()
}

fn error_of(form: &PeriodForm, kind: ReportKind, field: &str) -> Option<String> {
    form.to_query(&settings(), today(), kind)
        .unwrap_err()
        .get(field)
        .map(str::to_owned)
}

#[test]
fn period_form_rules() {
    let quarter = PeriodForm {
        kind: PeriodKind::Quarter,
        quarter: "5".into(),
        ..march(Lang::En)
    };
    assert_eq!(
        error_of(&quarter, ReportKind::Flow, "quarter").as_deref(),
        Some("out_of_range")
    );

    let no_year = PeriodForm {
        year: " ".into(),
        ..march(Lang::En)
    };
    assert_eq!(
        error_of(&no_year, ReportKind::Flow, "year").as_deref(),
        Some("required")
    );

    let custom = |from: &str, to: &str| PeriodForm {
        kind: PeriodKind::Custom,
        from: from.into(),
        to: to.into(),
        ..march(Lang::En)
    };
    assert_eq!(
        error_of(&custom("2020-01-01", "2025-01-01"), ReportKind::Flow, "to").as_deref(),
        Some("period_too_long")
    );
    assert!(
        custom("2020-01-01", "2024-12-31")
            .to_query(&settings(), today(), ReportKind::Flow)
            .is_ok()
    );
    assert_eq!(
        error_of(&custom("2026-03-10", "2026-03-01"), ReportKind::Flow, "to").as_deref(),
        Some("date_range")
    );
    assert_eq!(
        error_of(
            &custom("0000-12-31", "2026-03-01"),
            ReportKind::Flow,
            "from"
        )
        .as_deref(),
        Some("out_of_range")
    );
    let late = custom("9999-12-01", "+10000-01-01");
    assert_eq!(
        error_of(&late, ReportKind::Flow, "to").as_deref(),
        Some("out_of_range")
    );
    assert_eq!(error_of(&late, ReportKind::Flow, "from"), None);
    assert_eq!(
        error_of(&custom("2026-02-30", ""), ReportKind::Flow, "from").as_deref(),
        Some("invalid_date")
    );
    assert_eq!(
        error_of(&custom("2026-03-01", ""), ReportKind::Flow, "to").as_deref(),
        Some("required")
    );

    let words = PeriodForm {
        year: "dos mil".into(),
        ..march(Lang::En)
    };
    assert_eq!(
        error_of(&words, ReportKind::Flow, "year").as_deref(),
        Some("invalid_number")
    );
    let month = PeriodForm {
        month: "13".into(),
        ..march(Lang::En)
    };
    assert_eq!(
        error_of(&month, ReportKind::Flow, "month").as_deref(),
        Some("out_of_range")
    );

    let outside = PeriodForm {
        as_of: "2026-04-01".into(),
        ..march(Lang::En)
    };
    assert_eq!(
        error_of(&outside, ReportKind::PointInTime, "as_of").as_deref(),
        Some("as_of_outside")
    );
    let flow = outside
        .to_query(&settings(), today(), ReportKind::Flow)
        .unwrap();
    assert_eq!(flow.as_of, None);

    let query = PeriodForm {
        compare: Compare::Previous,
        as_of: "2026-03-20".into(),
        ..march(Lang::Es)
    }
    .to_query(&settings(), today(), ReportKind::PointInTime)
    .unwrap();
    assert_eq!(query.period, Some(PeriodKind::Month));
    assert_eq!(
        (query.year, query.month, query.quarter),
        (Some(2026), Some(3), None)
    );
    assert_eq!(query.compare, Some(Compare::Previous));
    assert_eq!(query.lang, Some(Lang::Es));
    assert_eq!(query.as_of, Some(day("2026-03-20")));

    let mut fiscal = settings();
    fiscal.fiscal_year_start_month = 4;
    let year = PeriodForm {
        kind: PeriodKind::Year,
        ..march(Lang::En)
    }
    .to_query(&fiscal, today(), ReportKind::Flow)
    .unwrap();
    assert_eq!((year.year, year.month), (Some(2026), None));
}

#[tokio::test(flavor = "multi_thread")]
async fn each_report_view_builds() {
    let books = books().await;
    let form = march(Lang::En);
    let mut titles = Vec::new();
    for report in Report::ALL {
        let query = form
            .to_query(&books.settings, today(), report.kind())
            .unwrap();
        let view = load_report(&books.client, report, &query).await.unwrap();
        assert_eq!(view.report, report);
        assert!(!view.tables.is_empty(), "{report:?}");
        assert!(!view.period.is_empty(), "{report:?}");
        for table in &view.tables {
            assert!(!table.rows.is_empty(), "{report:?} {}", table.title);
            for row in &table.rows {
                assert_eq!(row.cells.len(), table.columns.len(), "{report:?}");
            }
        }
        titles.push(view.title.clone());

        match report {
            Report::IncomeStatement => {
                assert_eq!(view.period, "March 2026");
                assert_eq!(view.kpis[0].label, "Revenue");
                assert_eq!(view.kpis[0].amount, "$10,000.00");
                assert_eq!(view.kpis[0].changes.len(), 2);
                assert_eq!(view.tables[0].columns.len(), 5);
                let income = view.income.as_ref().unwrap();
                assert!(!income.sankey.groups.is_empty());
                let listed = all_cells(&view);
                for (name, amount) in SMALL {
                    assert!(listed.iter().any(|cell| cell == name), "{name}");
                    assert!(listed.iter().any(|cell| *cell == format!("${amount}.00")));
                }
                let total = view.tables[0].rows.last().unwrap();
                assert_eq!(total.kind, RowKind::Total);
                assert_eq!(total.cells[1], "$7,690.00");
            }
            Report::Expenses => {
                assert!(all_cells(&view).iter().any(|cell| cell == "Renta"));
                assert_eq!(view.kpis[0].amount, "$2,310.00");
            }
            Report::Sales => {
                assert!(all_cells(&view).iter().any(|cell| cell == "Servicios"));
                assert!(all_cells(&view).iter().any(|cell| cell == "Asesoría"));
            }
            Report::Receivables | Report::Payables => {
                assert_eq!(view.period, "As of March 31, 2026");
                let owed = if report == Report::Receivables {
                    "$10,000.00"
                } else {
                    "$2,310.00"
                };
                assert_eq!(view.kpis[0].amount, owed);
            }
            Report::Inventory => {
                assert_eq!(view.period, "March 2026");
                assert_eq!(view.tables[0].title, "Stock as of March 31, 2026");
            }
            Report::Vat => {
                assert_eq!(view.tables[1].title, "Pending as of March 31, 2026");
                assert!(
                    view.tables[0]
                        .rows
                        .iter()
                        .all(|row| row.kind != RowKind::Informative)
                );
            }
            Report::FixedAssets | Report::MoneyAccounts => {
                assert_eq!(view.period, "March 2026");
            }
        }
    }
    titles.sort();
    titles.dedup();
    assert_eq!(titles.len(), Report::ALL.len());
    books.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn inventory_table_shows_units_and_subtotals() {
    let books = books().await;
    let mut lines = Vec::new();
    for (name, kind, unit, quantity, price) in [
        ("Harina", ProductKind::RawMaterial, "kg", "22.5", "18.00"),
        ("Pastel", ProductKind::FinishedGood, "pza", "10", "49.70"),
        ("Azúcar", ProductKind::RawMaterial, "kg", "8", "26.00"),
    ] {
        let form = ProductForm {
            name: name.into(),
            kind,
            unit: unit.into(),
            ..ProductForm::default()
        };
        lines.push(LineForm {
            product_id: Some(create_product(&books.client, &form).await.unwrap()),
            quantity: quantity.into(),
            unit_price: price.into(),
            tax: TaxChoice::Exempt,
            serials: Vec::new(),
        });
    }
    let purchase = DocumentForm {
        kind: DocumentKind::Purchase,
        date: "2026-03-05".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: credit(),
        lines,
    };
    let products = books.client.products().await.unwrap().products;
    post_document(
        &books.client,
        DraftKey::new(),
        &purchase,
        mxn(),
        &products,
        &[],
    )
    .await
    .unwrap();

    let query = march(Lang::Es)
        .to_query(&books.settings, today(), Report::Inventory.kind())
        .unwrap();
    let view = load_report(&books.client, Report::Inventory, &query)
        .await
        .unwrap();
    let shown: Vec<(RowKind, &str, &str, &str)> = view.tables[0]
        .rows
        .iter()
        .map(|row| {
            (
                row.kind,
                row.cells[0].as_str(),
                row.cells[2].as_str(),
                row.cells[4].as_str(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (RowKind::Item, "Azúcar", "8 kg", "$208.00"),
            (RowKind::Item, "Harina", "22.5 kg", "$405.00"),
            (RowKind::Subtotal, "Materias primas", "", "$613.00"),
            (RowKind::Item, "Pastel", "10 pza", "$497.00"),
            (RowKind::Subtotal, "Productos terminados", "", "$497.00"),
            (RowKind::Total, "Totales", "", "$1,110.00"),
        ]
    );
    books.close().await;
}

fn template(report: Report) -> Template {
    match report {
        Report::IncomeStatement => Template::IncomeStatement,
        Report::Expenses => Template::Expenses,
        Report::Sales => Template::Sales,
        Report::Vat => Template::Vat,
        Report::Inventory => Template::Inventory,
        Report::Receivables => Template::Receivables,
        Report::Payables => Template::Payables,
        Report::MoneyAccounts => Template::MoneyAccounts,
        Report::FixedAssets => Template::FixedAssets,
    }
}

fn pdf_tables(report: Report, data: &Value) -> Value {
    let keys: &[&str] = match report {
        Report::IncomeStatement => &[],
        Report::Expenses => &["levels"],
        Report::Sales => &["by_category", "by_product"],
        Report::Vat => &["months", "pending"],
        Report::Inventory => &["stock", "shrinkage", "unclassified"],
        Report::Receivables | Report::Payables => &["buckets", "contacts", "items"],
        Report::MoneyAccounts => &["balances", "movements"],
        Report::FixedAssets => &["assets"],
    };
    let mut tables = Vec::new();
    for key in keys {
        match &data[*key] {
            Value::Null => {}
            Value::Array(more) => tables.extend(more.iter().cloned()),
            table => tables.push(table.clone()),
        }
    }
    Value::Array(tables)
}

fn statement_as_table(view: &ReportView, data: &Value) {
    let table = &view.tables[0];
    let header: Vec<&str> = table.columns.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(json!(header), data["table"]["header"]);
    let rows: Vec<Value> = table
        .rows
        .iter()
        .map(|row| json!({ "kind": row.kind, "label": row.cells[0], "values": row.cells[1..] }))
        .collect();
    assert_eq!(json!(rows), data["table"]["rows"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn app_tables_are_the_pdf_tables() {
    let books = books().await;
    let store = open_sqlite_file(&books.database()).await.unwrap();
    let state = AppState {
        store,
        fx: None,
        clock: Arc::new(SystemClock),
        render: RenderLimiter::default(),
        backup: BackupLimiter::default(),
        login: LoginLimiter::default(),
        trusted_proxies: TrustedProxies::default(),
        setup: SetupGate::Open,
    };
    for form in [PeriodForm::month_of(day("2026-03-01")), march(Lang::En)] {
        for report in Report::ALL {
            let query = form
                .to_query(&books.settings, today(), report.kind())
                .unwrap();
            let view = load_report(&books.client, report, &query).await.unwrap();
            let data = pdf_document(&state, template(report), query.clone())
                .await
                .unwrap()
                .data;
            let lang = if form.lang.is_none() { "es" } else { "en" };
            assert_eq!(data["lang"], lang, "{report:?}");
            assert_eq!(data["title"], view.title.as_str(), "{report:?}");
            assert_eq!(data["period"], view.period.as_str(), "{report:?}");
            let kpis = data.get("kpis").cloned().unwrap_or(json!([]));
            assert_eq!(json!(view.kpis), kpis, "{report:?}");
            let notes = data.get("notes").cloned().unwrap_or(json!([]));
            assert_eq!(json!(view.notes), notes, "{report:?}");
            if report == Report::IncomeStatement {
                statement_as_table(&view, &data);
            } else {
                assert_eq!(json!(view.tables), pdf_tables(report, &data), "{report:?}");
            }
        }
    }
    books.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pdf_saved_where_the_user_chose() {
    let books = books().await;
    let saved = TempDir::new().unwrap();
    let path = saved.path().join("mi reporte.pdf");
    let picker = Arc::new(FakePicker::new(Some(path.clone()), None));
    let query = march(Lang::Es)
        .to_query(&books.settings, today(), ReportKind::Flow)
        .unwrap();
    let written = download(
        &books.client,
        picker.clone(),
        ReportFile::IncomeStatement,
        &query,
    )
    .await
    .unwrap();
    assert_eq!(written, Some(path.clone()));
    assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"));
    assert_eq!(picker.offered(), vec!["estado-de-resultados-2026-03.pdf"]);

    let png = saved.path().join("flujo.png");
    let picker = Arc::new(FakePicker::new(Some(png.clone()), None));
    let written = download_sankey_png(&books.client, picker.clone(), &query)
        .await
        .unwrap();
    assert_eq!(written, Some(png.clone()));
    assert!(
        std::fs::read(&png)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
    books.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_pdf_the_api_offers_downloads() {
    let books = books().await;
    let saved = TempDir::new().unwrap();
    let files = [
        ReportFile::IncomeStatement,
        ReportFile::Expenses,
        ReportFile::Sales,
        ReportFile::Inventory,
        ReportFile::Vat,
        ReportFile::Receivables,
        ReportFile::Payables,
        ReportFile::MoneyAccounts,
        ReportFile::FixedAssets,
        ReportFile::Package,
    ];
    let started = Instant::now();
    for (index, file) in files.into_iter().enumerate() {
        let kind = Report::ALL
            .into_iter()
            .find(|report| report.file() == file)
            .map_or(ReportKind::Flow, Report::kind);
        let query = march(Lang::En)
            .to_query(&books.settings, today(), kind)
            .unwrap();
        let path = saved.path().join(format!("{index}.pdf"));
        let picker: Arc<dyn FilePicker> = Arc::new(FakePicker::new(Some(path.clone()), None));
        let written = download(&books.client, picker, file, &query).await.unwrap();
        assert_eq!(written, Some(path.clone()), "{file:?}");
        assert!(
            std::fs::read(&path).unwrap().starts_with(b"%PDF"),
            "{file:?}"
        );
    }
    eprintln!("10 report PDFs downloaded in {:?}", started.elapsed());
    books.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelled_save_writes_nothing() {
    let books = books().await;
    let picker = Arc::new(FakePicker::new(None, None));
    let query = march(Lang::En)
        .to_query(&books.settings, today(), ReportKind::Flow)
        .unwrap();
    let written = download(&books.client, picker.clone(), ReportFile::Vat, &query)
        .await
        .unwrap();
    assert_eq!(written, None);
    assert_eq!(picker.offered(), vec!["vat-2026-03.pdf"]);
    books.close().await;
}

async fn busy() -> impl IntoResponse {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (header::RETRY_AFTER, HeaderValue::from_static("5")),
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            ),
        ],
        r#"{"code":"server_busy","message":"the server is busy rendering other reports"}"#,
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn busy_server_shows_retry() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(busy))
            .await
            .unwrap();
    });
    let client = ApiClient::new(Url::parse(&format!("http://{address}/")).unwrap()).unwrap();
    client.set_token(Some("token".into()));
    let dir = TempDir::new().unwrap();
    let path: PathBuf = dir.path().join("vat.pdf");
    let picker = Arc::new(FakePicker::new(Some(path.clone()), None));
    let query = march(Lang::En)
        .to_query(&settings(), today(), ReportKind::Flow)
        .unwrap();
    let error = download(&client, picker.clone(), ReportFile::Vat, &query)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, UiError::Message { code, .. } if code == "server_busy"),
        "{error:?}"
    );
    let error = download_sankey_png(&client, picker.clone(), &query)
        .await
        .unwrap_err();
    assert!(matches!(&error, UiError::Message { code, .. } if code == "server_busy"));
    assert!(picker.offered().is_empty());
    assert!(!path.exists());
    server.abort();
}
