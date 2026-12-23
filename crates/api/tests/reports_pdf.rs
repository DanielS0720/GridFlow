mod common;

use std::io::Cursor;
use std::sync::Arc;

use chrono::{NaiveDate, Utc};
use common::bakery::bakery;
use common::{TestApp, account, category_id, created, patch, post, spawn_app_at, vat16};
use gridflow_api::clock::FixedClock;
use gridflow_api::reports::pdf::{DocumentSummary, PdfDocument, Template};
use gridflow_api::reports::query::ReportQuery;
use gridflow_api::routes::reports::{income_statement_pdf_document, pdf_document};
use gridflow_api::{
    AppState, BackupLimiter, LoginLimiter, RenderLimiter, SetupGate, TrustedProxies,
};
use gridflow_core::sankey::LayoutOptions;
use gridflow_store::Logo;
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

const MARCH: &str = "period=month&year=2027&month=3";
const UNAVAILABLE_ES: &str =
    "El diagrama de flujo no está disponible para este periodo porque algún total es negativo.";
const TOO_MANY_ES: &str = "El diagrama de flujo no se incluye porque tiene demasiadas categorías para caber en la página.";

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 4, 15).unwrap()
}

struct Download {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Download {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).unwrap().to_str().unwrap()
    }
}

async fn fetch(app: &TestApp, query: &str, token: Option<&str>) -> Download {
    fetch_report(app, "income-statement", query, token).await
}

async fn fetch_report(app: &TestApp, path: &str, query: &str, token: Option<&str>) -> Download {
    let mut request = app
        .client
        .get(app.url(&format!("/api/v1/reports/{path}/pdf?{query}")));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    Download {
        status: response.status().as_u16(),
        headers: response.headers().clone(),
        body: response.bytes().await.unwrap().to_vec(),
    }
}

async fn pdf(app: &TestApp, token: &str, query: &str) -> Download {
    report_pdf(app, token, "income-statement", query).await
}

async fn report_pdf(app: &TestApp, token: &str, path: &str, query: &str) -> Download {
    let download = fetch_report(app, path, query, Some(token)).await;
    assert_eq!(
        download.status,
        200,
        "{query}: {}",
        String::from_utf8_lossy(&download.body)
    );
    assert!(download.body.starts_with(b"%PDF-"));
    download
}

fn state(app: &TestApp) -> AppState {
    AppState {
        store: app.store().clone(),
        fx: None,
        clock: Arc::new(FixedClock(today())),
        render: RenderLimiter::default(),
        backup: BackupLimiter::default(),
        login: LoginLimiter::default(),
        trusted_proxies: TrustedProxies::default(),
        setup: SetupGate::Open,
    }
}

async fn document(app: &TestApp, query: &str) -> PdfDocument {
    let request: ReportQuery = serde_urlencoded::from_str(query).unwrap();
    income_statement_pdf_document(&state(app), request)
        .await
        .unwrap()
}

async fn report_document(app: &TestApp, template: Template, query: &str) -> PdfDocument {
    let request: ReportQuery = serde_urlencoded::from_str(query).unwrap();
    pdf_document(&state(app), template, request).await.unwrap()
}

async fn summary(app: &TestApp, query: &str) -> DocumentSummary {
    document(app, query).await.inspect().unwrap()
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn id(value: &Value) -> String {
    value["id"].as_str().unwrap().to_owned()
}

async fn service(app: &TestApp, token: &str, name: &str, revenue_category: &str) -> String {
    let body = json!({
        "name": name, "kind": "service", "unit": "hr", "revenue_category_id": revenue_category,
    });
    id(&created(app, "/products", token, "product", &body).await)
}

async fn sell(app: &TestApp, token: &str, date: &str, product: &str, price: i64) -> Value {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "product_id": product, "quantity": "1", "unit_price": price, "tax": "exempt",
        }],
    });
    created(app, "/sales", token, "operation", &body).await
}

async fn expense_in(app: &TestApp, token: &str, category: &str, subtotal: i64) {
    let body = json!({
        "date": "2027-03-15",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "category_id": category, "description": "Cost", "subtotal": subtotal,
            "tax": "exempt",
        }],
    });
    created(app, "/expenses", token, "operation", &body).await;
}

async fn revenue_category(app: &TestApp, token: &str, name: &str) -> String {
    let body = json!({ "name": name, "level": "revenue" });
    id(&created(app, "/categories", token, "category", &body).await)
}

async fn profit_month(app: &TestApp, token: &str) {
    let sales = category_id(app, token, "revenue", "Ventas").await;
    let repair = service(app, token, "Repair", &sales).await;
    sell(app, token, "2027-03-05", &repair, 12_000).await;
    let rent = category_id(app, token, "operating_expenses", "Renta").await;
    expense_in(app, token, &rent, 3_000).await;
}

async fn put_logo(app: &TestApp, token: &str, media_type: &str, bytes: Vec<u8>) {
    let response = app
        .client
        .put(app.url("/api/v1/business-profile/logo"))
        .bearer_auth(token)
        .header("content-type", media_type)
        .body(bytes)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);
}

fn png_logo() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(60, 30, image::Rgba([0x15, 0x65, 0xC0, 255]));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

#[tokio::test]
async fn pdf_starts_with_magic() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    profit_month(&app, &token).await;

    let spanish = pdf(&app, &token, MARCH).await;
    assert_eq!(spanish.header("content-type"), "application/pdf");
    assert_eq!(
        spanish.header("content-disposition"),
        "attachment; filename=\"estado-de-resultados-2027-03.pdf\""
    );
    assert_eq!(spanish.header("cache-control"), "no-store");
    assert_eq!(spanish.header("x-content-type-options"), "nosniff");
    assert!(spanish.body.len() > 1_000);
    assert!(spanish.body.trim_ascii_end().ends_with(b"%%EOF"));

    let english = pdf(&app, &token, &format!("{MARCH}&lang=en&compare=none")).await;
    assert_eq!(
        english.header("content-disposition"),
        "attachment; filename=\"income-statement-2027-03.pdf\""
    );

    let quarter = document(&app, "period=quarter&year=2027&quarter=1").await;
    assert_eq!(quarter.filename, "estado-de-resultados-2027-t1.pdf");
    let year = document(&app, "period=year&year=2027&lang=en").await;
    assert_eq!(year.filename, "income-statement-2027.pdf");
    let custom = document(&app, "period=custom&from=2027-01-01&to=2027-06-30").await;
    assert_eq!(
        custom.filename,
        "estado-de-resultados-2027-01-01_2027-06-30.pdf"
    );

    let anonymous = fetch(&app, MARCH, None).await;
    assert_eq!(anonymous.status, 401);
    let viewer = app.viewer_token().await;
    for query in [
        "period=month&year=2027",
        "period=month&year=2027&month=3&as_of=2027-03-31",
    ] {
        let refused = fetch(&app, query, Some(&viewer)).await;
        assert_eq!(refused.status, 422, "{query}");
        let body: Value = serde_json::from_slice(&refused.body).unwrap();
        assert_eq!(body["code"], "validation_error");
    }
}

#[tokio::test]
async fn pdf_text_has_title_business_and_kpis() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let (status, body) = patch(
        &app,
        "/settings",
        &token,
        &json!({ "tax_regime": { "regime": "resico_pf" } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let profile = json!({
        "legal_name": "Acme Supplies S.A. de C.V.",
        "tax_id": "ASU010101AB1",
        "brand_primary": "#0A1B2C",
        "brand_secondary": "#4B5563",
        "brand_accent": "#1565C0",
    });
    let response = app
        .client
        .put(app.url("/api/v1/business-profile"))
        .bearer_auth(&token)
        .json(&profile)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    profit_month(&app, &token).await;
    let isr = category_id(&app, &token, "income_tax", "ISR").await;
    expense_in(&app, &token, &isr, 500).await;

    let spanish = summary(&app, MARCH).await;
    let text = &spanish.text;
    for expected in [
        "Estado de resultados",
        "Acme Supplies",
        "Acme Supplies S.A. de C.V.",
        "RFC: ASU010101AB1",
        "marzo de 2027",
        "Indicadores clave",
        "Ingresos",
        "$120.00",
        "Utilidad bruta",
        "Utilidad neta",
        "Margen ",
        "vs. periodo anterior",
        "vs. mismo periodo del año anterior",
        "— vs. mismo periodo del año anterior",
        "ISR estimado (RESICO personas físicas)*",
        "* El ISR estimado es una aproximación informativa",
        "ISR registrado en el periodo†",
        "† Con el ISR estimado activo",
        "Ventas",
        "Renta",
        "Generado por GridFlow · página 1 de ",
        "Generado el 15 de abril de 2027",
    ] {
        assert!(text.contains(expected), "{expected:?} not in {text}");
    }
    assert!(spanish.pages_mm.iter().all(|page| *page == (210, 297)));
    assert!(!text.contains("▲ —") && !text.contains("▼ —"));
    assert_eq!(spanish.images, 1);

    let english = summary(&app, &format!("{MARCH}&lang=en")).await;
    for expected in [
        "Income statement",
        "Acme Supplies",
        "March 2027",
        "Key figures",
        "Revenue",
        "Net profit",
        "Estimated income tax (RESICO for individuals)*",
        "vs. previous period",
        "Generated by GridFlow · page 1 of ",
    ] {
        assert!(
            english.text.contains(expected),
            "{expected:?} not in {}",
            english.text
        );
    }
    assert!(!english.text.contains("Estado de resultados"));

    let (status, body) = patch(
        &app,
        "/settings",
        &token,
        &json!({ "tax_regime": { "regime": "none" } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let untaxed = summary(&app, &format!("{MARCH}&compare=none")).await;
    assert!(!untaxed.text.contains("ISR estimado"));
    assert!(untaxed.text.contains("ISR registrado en el periodo$5.00"));
    assert!(!untaxed.text.contains('†'));
    assert!(!untaxed.text.contains("vs. periodo anterior"));
}

#[tokio::test]
async fn hostile_names_render_literally() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let business = "#set page(width: 1pt)";
    let (status, body) = patch(
        &app,
        "/settings",
        &token,
        &json!({ "business_name": business }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let legal = "<b>&\"x\"</b> #[y] \\ // @ref";
    let response = app
        .client
        .put(app.url("/api/v1/business-profile"))
        .bearer_auth(&token)
        .json(&json!({
            "legal_name": legal,
            "brand_primary": "#1F2937",
            "brand_secondary": "#4B5563",
            "brand_accent": "#1565C0",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);

    let markup = "$x$ [y]";
    let cake = "Pastelería 🍰";
    let long: String = "Distribuidora del Norte "
        .repeat(9)
        .chars()
        .take(200)
        .collect();
    assert_eq!(long.chars().count(), 200);
    let mut price = 9_000;
    for (index, name) in [markup, cake, long.trim_end()].into_iter().enumerate() {
        let category = revenue_category(&app, &token, name).await;
        let product = service(&app, &token, &format!("Item {index}"), &category).await;
        sell(&app, &token, "2027-03-05", &product, price).await;
        price -= 2_000;
    }

    let download = pdf(&app, &token, MARCH).await;
    assert!(download.body.len() > 1_000);
    let inspected = summary(&app, MARCH).await;
    let text = &inspected.text;
    assert!(text.contains(business), "{text}");
    assert!(text.contains(legal), "{text}");
    assert!(text.contains(markup), "{text}");
    assert!(text.contains(cake), "{text}");
    assert!(compact(text).contains(&compact(&long)), "{text}");
    assert!(!inspected.pages_mm.is_empty());
    assert!(inspected.pages_mm.iter().all(|page| *page == (210, 297)));
}

#[tokio::test]
async fn svg_logo_and_png_logo_render() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    profit_month(&app, &token).await;
    assert_eq!(summary(&app, MARCH).await.images, 1);

    put_logo(&app, &token, "image/png", png_logo()).await;
    pdf(&app, &token, MARCH).await;
    let with_png = document(&app, MARCH).await;
    assert_eq!(with_png.logo.as_ref().unwrap().media_type, "image/png");
    assert_eq!(with_png.inspect().unwrap().images, 2);

    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"80\" height=\"40\" viewBox=\"0 0 80 40\">\
        <rect width=\"80\" height=\"40\" fill=\"#1565C0\"/><circle cx=\"40\" cy=\"20\" r=\"12\" fill=\"#FFFFFF\"/></svg>";
    put_logo(&app, &token, "image/svg+xml", svg.as_bytes().to_vec()).await;
    pdf(&app, &token, MARCH).await;
    let with_svg = document(&app, MARCH).await;
    assert_eq!(with_svg.logo.as_ref().unwrap().media_type, "image/svg+xml");
    assert_eq!(with_svg.inspect().unwrap().images, 2);
}

#[tokio::test]
async fn a_stored_logo_that_cannot_be_drawn_is_left_out() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    profit_month(&app, &token).await;
    for (media_type, bytes) in [
        ("image/png", b"\x89PNG\r\n\x1a\nnot really a png".to_vec()),
        ("image/jpeg", b"\xFF\xD8\xFF broken".to_vec()),
        (
            "image/svg+xml",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect".to_vec(),
        ),
    ] {
        app.store()
            .set_logo(Some(Logo {
                media_type: media_type.to_owned(),
                bytes,
                sha256: [0; 32],
                updated_at: Utc::now(),
            }))
            .await
            .unwrap();
        pdf(&app, &token, MARCH).await;
        let inspected = summary(&app, MARCH).await;
        assert_eq!(inspected.images, 1, "{media_type}");
        assert!(inspected.text.contains("Estado de resultados"));
    }
}

#[tokio::test]
async fn empty_period_pdf_renders() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;

    pdf(&app, &token, MARCH).await;
    let empty = document(&app, MARCH).await;
    assert!(
        empty
            .sankey_svg
            .as_deref()
            .unwrap()
            .contains(">Sin datos para este periodo</text>")
    );
    let inspected = empty.inspect().unwrap();
    assert_eq!(inspected.images, 1);
    assert!(inspected.text.contains("Estado de resultados"));
    assert!(inspected.text.contains("$0.00"));
    assert!(inspected.text.contains("Utilidad neta"));
    assert!(inspected.pages_mm.iter().all(|page| *page == (210, 297)));
}

#[tokio::test]
async fn an_unavailable_sankey_is_explained_in_the_pdf() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let sales = category_id(&app, &token, "revenue", "Ventas").await;
    let repair = service(&app, &token, "Repair", &sales).await;
    let sale = sell(&app, &token, "2027-01-15", &repair, 12_000).await;
    let (status, closed) = post(
        &app,
        "/periods/close",
        &token,
        &json!({ "through": "2027-01-31" }),
    )
    .await;
    assert_eq!(status, 200, "{closed}");
    let path = format!("/operations/{}/cancel", id(&sale));
    let (status, cancelled) = post(&app, &path, &token, &json!({ "date": "2027-02-10" })).await;
    assert_eq!(status, 201, "{cancelled}");

    let february = "period=month&year=2027&month=2";
    pdf(&app, &token, february).await;
    let negative = document(&app, february).await;
    assert!(negative.sankey_svg.is_none());
    let inspected = negative.inspect().unwrap();
    assert_eq!(inspected.images, 0);
    assert_eq!(inspected.text.matches(UNAVAILABLE_ES).count(), 1);

    sell(&app, &token, "2027-03-05", &repair, 500_000).await;
    let room = LayoutOptions {
        width: 90_000,
        height: 50_000,
        ..LayoutOptions::default()
    }
    .max_column_nodes();
    for index in 0..=room {
        let body = json!({ "name": format!("Gasto {index}"), "level": "operating_expenses" });
        let category = id(&created(&app, "/categories", &token, "category", &body).await);
        expense_in(&app, &token, &category, 1_000).await;
    }
    pdf(&app, &token, MARCH).await;
    let crowded = document(&app, MARCH).await;
    let drawn = crowded.sankey_svg.as_deref().unwrap();
    assert!(
        drawn.contains(&format!(">Otros ({})</text>", room + 1)),
        "{drawn}"
    );
    let inspected = crowded.inspect().unwrap();
    assert_eq!(inspected.images, 1);
    assert!(!inspected.text.contains(TOO_MANY_ES), "{}", inspected.text);
    assert!(inspected.text.contains("Gasto 0"));
    assert!(inspected.text.contains(&format!("Gasto {room}")));
    assert!(!inspected.text.contains(UNAVAILABLE_ES));
}

struct Report {
    template: Template,
    path: &'static str,
    es: &'static str,
    en: &'static str,
    es_file: &'static str,
    en_file: &'static str,
    sample: &'static str,
}

const REPORTS: [Report; 9] = [
    Report {
        template: Template::IncomeStatement,
        path: "income-statement",
        es: "Estado de resultados",
        en: "Income statement",
        es_file: "estado-de-resultados",
        en_file: "income-statement",
        sample: "Ventas",
    },
    Report {
        template: Template::Expenses,
        path: "expenses",
        es: "Desglose de gastos",
        en: "Expense breakdown",
        es_file: "desglose-de-gastos",
        en_file: "expense-breakdown",
        sample: "Renta",
    },
    Report {
        template: Template::Sales,
        path: "sales",
        es: "Ventas por categoría y producto",
        en: "Sales by category and product",
        es_file: "ventas",
        en_file: "sales",
        sample: "Repair",
    },
    Report {
        template: Template::Inventory,
        path: "inventory",
        es: "Inventario",
        en: "Inventory",
        es_file: "inventario",
        en_file: "inventory",
        sample: "CableCAB-17 pza$10.00$70.00",
    },
    Report {
        template: Template::Vat,
        path: "vat",
        es: "IVA en flujo de efectivo",
        en: "VAT, cash basis",
        es_file: "iva",
        en_file: "vat",
        sample: "$8.00",
    },
    Report {
        template: Template::Receivables,
        path: "receivables",
        es: "Cuentas por cobrar",
        en: "Receivables",
        es_file: "cuentas-por-cobrar",
        en_file: "receivables",
        sample: "$120.00",
    },
    Report {
        template: Template::Payables,
        path: "payables",
        es: "Cuentas por pagar",
        en: "Payables",
        es_file: "cuentas-por-pagar",
        en_file: "payables",
        sample: "$30.00",
    },
    Report {
        template: Template::MoneyAccounts,
        path: "money-accounts",
        es: "Cuentas de dinero",
        en: "Money accounts",
        es_file: "cuentas-de-dinero",
        en_file: "money-accounts",
        sample: "Banco",
    },
    Report {
        template: Template::FixedAssets,
        path: "fixed-assets",
        es: "Activos fijos",
        en: "Fixed assets",
        es_file: "activos-fijos",
        en_file: "fixed-assets",
        sample: "Escritorio",
    },
];

async fn full_month(app: &TestApp, token: &str) {
    profit_month(app, token).await;
    let bank = account(app, token, "Banco", "MXN").await;
    let cable = id(&created(
        app,
        "/products",
        token,
        "product",
        &json!({ "name": "Cable", "sku": "CAB-1", "kind": "resale", "unit": "pza" }),
    )
    .await);
    let purchase = json!({
        "date": "2027-03-02",
        "currency": "MXN",
        "payment": { "type": "credit", "due_date": "2027-03-20" },
        "lines": [{ "product_id": cable, "quantity": "10", "unit_price": 1_000, "tax": vat16() }],
    });
    created(app, "/purchases", token, "operation", &purchase).await;
    let sale = json!({
        "date": "2027-03-10",
        "currency": "MXN",
        "payment": { "type": "cash", "money_account_id": bank },
        "lines": [{ "product_id": cable, "quantity": "2", "unit_price": 2_500, "tax": vat16() }],
    });
    created(app, "/sales", token, "operation", &sale).await;
    let shrinkage = json!({
        "date": "2027-03-12",
        "lines": [{ "product_id": cable, "kind": "shrinkage", "direction": "out", "quantity": "1" }],
    });
    created(
        app,
        "/inventory-adjustments",
        token,
        "operation",
        &shrinkage,
    )
    .await;
    let desk = json!({
        "date": "2027-03-01",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "name": "Escritorio",
        "category": "furniture",
        "subtotal": 9_999_400_000_i64,
        "tax": "exempt",
        "in_service_date": "2027-03-01",
    });
    created(app, "/fixed-assets", token, "operation", &desk).await;
    let laptop = json!({
        "date": "2027-03-01",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "name": "Laptop",
        "category": "computer",
        "subtotal": 500_000,
        "tax": "exempt",
        "in_service_date": "2027-03-01",
    });
    created(app, "/fixed-assets", token, "operation", &laptop).await;
    let (_, assets) = common::get(app, "/fixed-assets", token).await;
    let laptop = assets["fixed_assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["name"] == "Laptop")
        .unwrap();
    let path = format!("/fixed-assets/{}/disposal", id(laptop));
    let (status, disposal) = post(app, &path, token, &json!({ "date": "2027-03-20" })).await;
    assert_eq!(status, 201, "{disposal}");
}

#[tokio::test]
async fn each_report_pdf_renders_in_both_languages() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    full_month(&app, &token).await;

    for report in &REPORTS {
        let download = report_pdf(&app, &token, report.path, MARCH).await;
        assert_eq!(
            download.header("content-disposition"),
            format!("attachment; filename=\"{}-2027-03.pdf\"", report.es_file)
        );
        assert_eq!(download.header("cache-control"), "no-store");
        for (lang, title, file) in [
            ("es", report.es, report.es_file),
            ("en", report.en, report.en_file),
        ] {
            let query = format!("{MARCH}&lang={lang}");
            let document = report_document(&app, report.template, &query).await;
            assert_eq!(document.filename, format!("{file}-2027-03.pdf"));
            let inspected = document.inspect().unwrap();
            let text = &inspected.text;
            assert!(text.contains(title), "{title:?} not in {text}");
            assert!(text.contains("Acme Supplies"), "{text}");
            assert!(
                text.contains(report.sample),
                "{:?} not in {text}",
                report.sample
            );
            assert!(inspected.pages_mm.iter().all(|page| *page == (210, 297)));
            assert!(inspected.overlaps.is_empty(), "{:?}", inspected.overlaps);
        }
    }

    let anonymous = fetch_report(&app, "vat", MARCH, None).await;
    assert_eq!(anonymous.status, 401);
    let refused = fetch_report(&app, "sales", "period=month&year=2027", Some(&token)).await;
    assert_eq!(refused.status, 422);
    let assets = report_document(&app, Template::FixedAssets, MARCH).await;
    let text = assets.inspect().unwrap().text;
    for expected in [
        "Costo total$99,994,000.00",
        "Valor en libros$99,994,000.00",
        "LaptopEquipo de cómputo2027-03-01$5,000.00$0.00—",
        "Totales$99,994,000.00$0.00$99,994,000.00",
    ] {
        assert!(text.contains(expected), "{expected:?} not in {text}");
    }
    let inventory = report_document(&app, Template::Inventory, "as_of=2027-03-31").await;
    assert_eq!(inventory.filename, "inventario-2027-03.pdf");
}

#[tokio::test]
async fn package_has_all_sections_in_order() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    full_month(&app, &token).await;
    put_logo(&app, &token, "image/png", png_logo()).await;

    let download = report_pdf(&app, &token, "package", MARCH).await;
    assert_eq!(
        download.header("content-disposition"),
        "attachment; filename=\"paquete-de-reportes-2027-03.pdf\""
    );
    let package = report_document(&app, Template::Package, MARCH).await;
    let inspected = package.inspect().unwrap();
    let pages = &inspected.page_texts;
    assert_eq!(pages.len(), inspected.pages_mm.len());
    for expected in ["Paquete de reportes", "Acme Supplies", "marzo de 2027"] {
        assert!(
            pages[0].contains(expected),
            "{expected:?} not in {}",
            pages[0]
        );
    }
    let mut previous = 0;
    for report in &REPORTS {
        let page = pages
            .iter()
            .position(|text| text.contains(report.es))
            .unwrap_or_else(|| panic!("{} is missing", report.es));
        assert!(page > previous, "{} on page {page}", report.es);
        assert!(pages[page].contains(report.sample), "{}", pages[page]);
        previous = page;
    }
    assert!(inspected.images >= 11, "{}", inspected.images);
    assert!(inspected.overlaps.is_empty(), "{:?}", inspected.overlaps);

    let english = report_document(&app, Template::Package, &format!("{MARCH}&lang=en")).await;
    assert_eq!(english.filename, "report-package-2027-03.pdf");
    let refused = fetch_report(
        &app,
        "package",
        "period=month&year=2027&month=3&as_of=2027-03-31",
        Some(&token),
    )
    .await;
    assert_eq!(refused.status, 422);
}

#[tokio::test]
async fn long_tables_break_across_pages() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let sales = category_id(&app, &token, "revenue", "Ventas").await;
    let mut lines = Vec::new();
    for index in 0..60 {
        let product = service(&app, &token, &format!("Servicio {index:02}"), &sales).await;
        lines.push(json!({
            "product_id": product, "quantity": "1", "unit_price": 1_000 + index, "tax": "exempt",
        }));
    }
    let body = json!({
        "date": "2027-03-05",
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": lines,
    });
    created(&app, "/sales", &token, "operation", &body).await;

    let document = report_document(&app, Template::Sales, &format!("{MARCH}&compare=none")).await;
    let inspected = document.inspect().unwrap();
    let pages = &inspected.page_texts;
    assert!(pages.len() > 1, "{} pages", pages.len());
    let header = "ProductoCantidadIngresosCostoUtilidadbrutaMargen";
    assert!(compact(&pages[0]).contains(header), "{}", pages[0]);
    let last = compact(pages.last().unwrap());
    assert!(last.contains(header), "{last}");
    for index in 0..60 {
        assert!(
            inspected.text.contains(&format!("Servicio {index:02}")),
            "{index}"
        );
    }
}

#[tokio::test]
async fn nine_digit_amounts_stay_inside_cards_columns_and_margins() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let sales = category_id(&app, &token, "revenue", "Ventas").await;
    let bank = account(&app, &token, "Banco", "MXN").await;
    let machine = id(&created(
        &app,
        "/products",
        &token,
        "product",
        &json!({ "name": "Machine", "kind": "resale", "unit": "pza", "revenue_category_id": sales }),
    )
    .await);
    let purchase = json!({
        "date": "2027-03-02",
        "currency": "MXN",
        "payment": { "type": "cash", "money_account_id": bank },
        "lines": [{ "product_id": machine, "quantity": "1", "unit_price": 50_000_000_000i64, "tax": "exempt" }],
    });
    created(&app, "/purchases", &token, "operation", &purchase).await;
    sell(&app, &token, "2027-03-05", &machine, 99_999_999_999).await;
    let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
    expense_in(&app, &token, &rent, 51_234_567_889).await;

    for lang in ["es", "en"] {
        let query = format!("{MARCH}&lang={lang}");
        let inspected = summary(&app, &query).await;
        assert!(
            inspected.text.contains("$999,999,999.99"),
            "{}",
            inspected.text
        );
        assert!(
            inspected.text.contains("$499,999,999.99"),
            "{}",
            inspected.text
        );
        assert!(
            inspected.text.contains("-$12,345,678.90"),
            "{}",
            inspected.text
        );
        assert!(
            inspected.overlaps.is_empty(),
            "{lang}: {:?}",
            inspected.overlaps
        );
        let package = report_document(&app, Template::Package, &query)
            .await
            .inspect()
            .unwrap();
        assert!(
            package.overlaps.is_empty(),
            "{lang}: {:?}",
            package.overlaps
        );
    }
}

#[tokio::test]
async fn inventory_pdf_shows_units() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let b = bakery(&app, &token).await;
    let order = json!({ "date": "2027-01-05", "product_id": b.cake, "quantity": "10" });
    created(&app, "/production-orders", &token, "operation", &order).await;

    let january = "period=month&year=2027&month=1&compare=none";
    let document = report_document(&app, Template::Inventory, january).await;
    let text = document.inspect().unwrap().text;
    for expected in [
        "22.5 kg",
        "750 g",
        "10 pza",
        "Materias primas$1,529.00",
        "Productos terminados$497.00",
        "Totales$2,026.00",
    ] {
        assert!(text.contains(expected), "{expected:?} not in {text}");
    }
    assert!(!text.contains("Mercancía de reventa"), "{text}");
}

#[tokio::test]
async fn long_units_stay_inside_their_column() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let mut lines = Vec::new();
    let mut lost = Vec::new();
    for (index, unit) in ["caja veinticuatr", "WWWWWWWWWWWW", "WWWWWWWWWWWWWWWW"]
        .into_iter()
        .enumerate()
    {
        let body = json!({
            "name": format!("Harina de trigo integral {index}"),
            "sku": format!("HARINA-TRIGO- INTEGRAL-{index}00"),
            "kind": "raw_material",
            "unit": unit,
        });
        let product = id(&created(&app, "/products", &token, "product", &body).await);
        lines.push(json!({
            "product_id": product, "quantity": "12345.678", "unit_price": 100, "tax": "exempt",
        }));
        lost.push(json!({
            "product_id": product, "kind": "shrinkage", "direction": "out", "quantity": "1234.567",
        }));
    }
    let purchase = json!({
        "date": "2027-03-02", "currency": "MXN", "payment": { "type": "credit" }, "lines": lines,
    });
    created(&app, "/purchases", &token, "operation", &purchase).await;
    let shrinkage = json!({ "date": "2027-03-03", "lines": lost });
    created(
        &app,
        "/inventory-adjustments",
        &token,
        "operation",
        &shrinkage,
    )
    .await;

    for template in [Template::Inventory, Template::Package] {
        let inspected = report_document(&app, template, MARCH)
            .await
            .inspect()
            .unwrap();
        for unit in ["caja veinticuatr", "WWWWWWWWWWWW", "WWWWWWWWWWWWWWWW"] {
            assert!(
                compact(&inspected.text).contains(&compact(&format!("11111.111 {unit}"))),
                "{}",
                inspected.text
            );
        }
        assert!(inspected.overlaps.is_empty(), "{:?}", inspected.overlaps);
    }
}
