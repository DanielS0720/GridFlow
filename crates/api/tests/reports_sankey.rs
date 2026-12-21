mod common;

use chrono::NaiveDate;
use common::{TestApp, assert_error, category_id, created, engines_at, get, post, spawn_app_at};
use gridflow_core::sankey::{
    LayoutOptions, SankeyGroup, SankeyLink, SankeyModel, SankeyNode, SankeyNodeId, layout,
};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const MARCH: &str = "period=month&year=2027&month=3";

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 4, 15).unwrap()
}

struct Image {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Image {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).unwrap().to_str().unwrap()
    }

    fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

async fn fetch(app: &TestApp, path: &str, token: Option<&str>) -> Image {
    let mut request = app.client.get(app.url(&format!("/api/v1{path}")));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    Image {
        status: response.status().as_u16(),
        headers: response.headers().clone(),
        body: response.bytes().await.unwrap().to_vec(),
    }
}

async fn svg(app: &TestApp, token: &str, query: &str) -> Image {
    let image = fetch(
        app,
        &format!("/reports/income-statement/sankey.svg?{query}"),
        Some(token),
    )
    .await;
    assert_eq!(image.status, 200, "{} {query}", app.engine);
    image
}

async fn png(app: &TestApp, token: &str, query: &str) -> Image {
    let image = fetch(
        app,
        &format!("/reports/income-statement/sankey.png?{query}"),
        Some(token),
    )
    .await;
    assert_eq!(image.status, 200, "{} {query}", app.engine);
    image
}

fn texts(svg: &str) -> Vec<String> {
    svg.split("<text")
        .skip(1)
        .map(|text| {
            let start = text.find('>').unwrap() + 1;
            let end = text.find("</text>").unwrap();
            text[start..end].to_owned()
        })
        .collect()
}

fn dimensions(png: &[u8]) -> (u32, u32) {
    assert_eq!(png[..8], PNG_SIGNATURE);
    assert_eq!(&png[12..16], b"IHDR");
    let word = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    (word(16), word(20))
}

fn rgb(png: &[u8], x: u32, y: u32) -> [u8; 3] {
    let image = image::load_from_memory(png).unwrap().to_rgb8();
    image.get_pixel(x, y).0
}

fn near(actual: [u8; 3], expected: [u8; 3]) -> bool {
    actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 8)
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

async fn expense_in(app: &TestApp, token: &str, date: &str, category: &str, subtotal: i64) {
    let body = json!({
        "date": date,
        "currency": "MXN",
        "payment": { "type": "credit" },
        "lines": [{
            "category_id": category, "description": "Cost", "subtotal": subtotal,
            "tax": "exempt",
        }],
    });
    created(app, "/expenses", token, "operation", &body).await;
}

async fn rent(app: &TestApp, token: &str, date: &str, subtotal: i64) {
    let category = category_id(app, token, "operating_expenses", "Renta").await;
    expense_in(app, token, date, &category, subtotal).await;
}

async fn profit_month(app: &TestApp, token: &str) {
    let sales = category_id(app, token, "revenue", "Ventas").await;
    let repair = service(app, token, "Repair", &sales).await;
    sell(app, token, "2027-03-05", &repair, 12_000).await;
    rent(app, token, "2027-03-15", 3_000).await;
}

async fn loss_month(app: &TestApp, token: &str) {
    let sales = category_id(app, token, "revenue", "Ventas").await;
    let repair = service(app, token, "Repair", &sales).await;
    sell(app, token, "2027-03-05", &repair, 10_000).await;
    rent(app, token, "2027-03-15", 30_000).await;
}

fn model_of(report: &Value) -> SankeyModel {
    let nodes = report["sankey"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| {
            let id = SankeyNodeId::from_key(node["id"].as_str().unwrap()).unwrap();
            SankeyNode {
                id,
                kind: id.kind(),
                column: id.column(),
                value: node["value"].as_i64().unwrap(),
            }
        })
        .collect();
    let links = report["sankey"]["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|link| SankeyLink {
            source: link["source"].as_u64().unwrap() as usize,
            target: link["target"].as_u64().unwrap() as usize,
            value: link["value"].as_i64().unwrap(),
        })
        .collect();
    let groups = report["sankey"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| SankeyGroup {
            node: group["node"].as_u64().unwrap() as usize,
            members: group["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|member| {
                    let id = SankeyNodeId::from_key(member["id"].as_str().unwrap()).unwrap();
                    (id, member["value"].as_i64().unwrap())
                })
                .collect(),
        })
        .collect();
    SankeyModel {
        nodes,
        links,
        groups,
    }
}

async fn node_centre(app: &TestApp, token: &str, key: &str, scale: u32) -> (u32, u32) {
    let (status, report) = get(
        app,
        &format!("/reports/income-statement?{MARCH}&compare=none"),
        token,
    )
    .await;
    assert_eq!(status, 200, "{}: {report}", app.engine);
    let model = model_of(&report);
    let geometry = layout(&model, &LayoutOptions::default()).unwrap();
    let index = model
        .nodes
        .iter()
        .position(|node| node.id.key() == key)
        .unwrap();
    let node = &geometry.nodes[index];
    let to_pixel = |centi: i64| u32::try_from(centi * i64::from(scale) / 100).unwrap();
    (to_pixel(node.x + node.w / 2), to_pixel(node.y + node.h / 2))
}

async fn put_profile(app: &TestApp, token: &str, body: &Value) {
    let response = app
        .client
        .put(app.url("/api/v1/business-profile"))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "{}", app.engine);
}

#[tokio::test]
async fn sankey_svg_endpoint() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        profit_month(&app, &token).await;

        let image = svg(&app, &token, MARCH).await;
        assert_eq!(
            image.header("content-type"),
            "image/svg+xml; charset=utf-8",
            "{}",
            app.engine
        );
        assert_eq!(image.header("cache-control"), "no-store");
        assert_eq!(image.header("x-content-type-options"), "nosniff");
        assert_eq!(
            image.header("content-security-policy"),
            "default-src 'none'"
        );
        let text = image.text();
        assert!(text.starts_with("<svg"), "{text}");
        assert!(text.contains(">Ventas</text>"), "{text}");
        assert!(text.contains(">Utilidad neta</text>"));
        assert!(text.contains(">$90.00</text>"));
        assert!(text.contains("viewBox=\"0 0 1200 600\""));

        let again = svg(&app, &token, MARCH).await;
        assert_eq!(again.body, image.body, "{}", app.engine);

        let sized = svg(&app, &token, &format!("{MARCH}&width=800&height=400")).await;
        assert!(sized.text().contains("viewBox=\"0 0 800 400\""));
        let english = svg(&app, &token, &format!("{MARCH}&lang=en&compare=none")).await;
        assert!(english.text().contains(">Net profit</text>"));
        assert!(!english.text().contains("Utilidad neta"));
    }
}

#[tokio::test]
async fn sankey_png_endpoint() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        profit_month(&app, &token).await;

        let image = png(&app, &token, MARCH).await;
        assert_eq!(image.header("content-type"), "image/png", "{}", app.engine);
        assert_eq!(image.header("cache-control"), "no-store");
        assert_eq!(image.header("x-content-type-options"), "nosniff");
        assert_eq!(
            image.header("content-security-policy"),
            "default-src 'none'"
        );
        assert_eq!(image.body[..8], PNG_SIGNATURE);
        assert_eq!(dimensions(&image.body), (2400, 1200), "{}", app.engine);
        assert!(image::load_from_memory(&image.body).is_ok());

        let small = png(
            &app,
            &token,
            &format!("{MARCH}&scale=1&width=800&height=400"),
        )
        .await;
        assert_eq!(dimensions(&small.body), (800, 400));
        let large = png(
            &app,
            &token,
            &format!("{MARCH}&scale=3&width=400&height=300"),
        )
        .await;
        assert_eq!(dimensions(&large.body), (1200, 900));
        let wide = png(&app, &token, &format!("{MARCH}&width=1600&height=500")).await;
        assert_eq!(dimensions(&wide.body), (3200, 1000));
    }
}

#[tokio::test]
async fn png_profit_pixel_is_green() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        profit_month(&app, &token).await;
        let image = png(&app, &token, MARCH).await;

        let (x, y) = node_centre(&app, &token, "net_profit", 2).await;
        let pixel = rgb(&image.body, x, y);
        assert!(
            near(pixel, [0x2E, 0x7D, 0x32]),
            "{}: {pixel:?} at {x},{y}",
            app.engine
        );
        let (x, y) = node_centre(&app, &token, "revenue", 2).await;
        let pixel = rgb(&image.body, x, y);
        assert!(near(pixel, [0x54, 0x6E, 0x7A]), "{pixel:?}");
        assert_eq!(rgb(&image.body, 2, 2), [255, 255, 255]);

        let small = png(&app, &token, &format!("{MARCH}&scale=1")).await;
        let (x, y) = node_centre(&app, &token, "net_profit", 1).await;
        assert!(near(rgb(&small.body, x, y), [0x2E, 0x7D, 0x32]));
    }
}

#[tokio::test]
async fn loss_period_renders() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        loss_month(&app, &token).await;

        let (_, report) = get(
            &app,
            &format!("/reports/income-statement?{MARCH}&compare=none"),
            &token,
        )
        .await;
        assert_eq!(report["statement"]["net_profit"], -20_000, "{}", app.engine);
        assert_eq!(report["notes"], json!([]));

        let image = svg(&app, &token, MARCH).await;
        let text = image.text();
        assert!(text.contains(">Pérdida neta</text>"), "{text}");
        assert!(text.contains(">$200.00</text>"));
        assert!(!text.contains("Sin datos"));

        let picture = png(&app, &token, MARCH).await;
        assert_eq!(dimensions(&picture.body), (2400, 1200));
        let (x, y) = node_centre(&app, &token, "net_loss", 2).await;
        let pixel = rgb(&picture.body, x, y);
        assert!(near(pixel, [0xC6, 0x28, 0x28]), "{}: {pixel:?}", app.engine);
    }
}

#[tokio::test]
async fn empty_period_renders_no_data() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;

        let spanish = svg(&app, &token, MARCH).await.text();
        assert!(
            spanish.contains(">Sin datos para este periodo</text>"),
            "{}: {spanish}",
            app.engine
        );
        let english = svg(&app, &token, &format!("{MARCH}&lang=en")).await.text();
        assert!(english.contains(">No data for this period</text>"));

        let picture = png(&app, &token, MARCH).await;
        assert_eq!(dimensions(&picture.body), (2400, 1200));
        assert_eq!(rgb(&picture.body, 5, 5), [255, 255, 255]);
    }
}

const UNAVAILABLE_ES: &str =
    "El diagrama de flujo no está disponible para este periodo porque algún total es negativo.";
const UNAVAILABLE_EN: &str =
    "The flow diagram is not available for this period because a total is negative.";

const TOO_MANY_ES: &str =
    "El diagrama de flujo tiene demasiadas categorías para esta altura; aumenta la altura.";
const TOO_MANY_EN: &str =
    "The flow diagram has too many categories for this height; increase the height.";

#[tokio::test]
async fn negative_totals_say_why_the_sankey_is_unavailable() {
    for app in engines_at(today()).await {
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
        assert_eq!(status, 200, "{}: {closed}", app.engine);
        let path = format!("/operations/{}/cancel", id(&sale));
        let (status, cancelled) = post(&app, &path, &token, &json!({ "date": "2027-02-10" })).await;
        assert_eq!(status, 201, "{}: {cancelled}", app.engine);

        let february = "period=month&year=2027&month=2";
        let (_, report) = get(
            &app,
            &format!("/reports/income-statement?{february}"),
            &token,
        )
        .await;
        assert_eq!(report["notes"], json!(["sankey_unavailable"]));
        assert_eq!(
            report["sankey"],
            json!({ "nodes": [], "links": [], "groups": [] })
        );

        let text = svg(&app, &token, february).await.text();
        assert_eq!(texts(&text), vec![UNAVAILABLE_ES], "{}: {text}", app.engine);
        assert!(!text.contains("Sin datos"));
        let english = svg(&app, &token, &format!("{february}&lang=en"))
            .await
            .text();
        assert_eq!(texts(&english), vec![UNAVAILABLE_EN]);

        let narrow = svg(&app, &token, &format!("{february}&width=400"))
            .await
            .text();
        let lines = texts(&narrow);
        assert!(lines.len() >= 3, "{lines:?}");
        assert!(lines.iter().all(|line| line.chars().count() <= 40));
        assert_eq!(lines.join(" "), UNAVAILABLE_ES);

        let picture = png(&app, &token, february).await;
        assert_eq!(dimensions(&picture.body), (2400, 1200));
        assert_eq!(rgb(&picture.body, 5, 5), [255, 255, 255]);
    }
}

fn largest_column(report: &Value) -> usize {
    let mut counts = [0usize; 6];
    for node in report["sankey"]["nodes"].as_array().unwrap() {
        counts[node["column"].as_u64().unwrap() as usize] += 1;
    }
    counts.into_iter().max().unwrap()
}

async fn crowded_report(app: &TestApp, token: &str) -> Value {
    let (status, report) = get(
        app,
        &format!("/reports/income-statement?{MARCH}&compare=none"),
        token,
    )
    .await;
    assert_eq!(status, 200, "{}: {report}", app.engine);
    assert_eq!(report["notes"], json!([]), "{}", app.engine);
    report
}

async fn expense_category(app: &TestApp, token: &str, index: usize) {
    let body = json!({ "name": format!("Gasto {index}"), "level": "operating_expenses" });
    let category = id(&created(app, "/categories", token, "category", &body).await);
    expense_in(app, token, "2027-03-15", &category, 1_000).await;
}

#[tokio::test]
async fn a_crowded_month_folds_into_others_and_renders() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let repair = service(&app, &token, "Repair", &sales).await;
        sell(&app, &token, "2027-03-05", &repair, 500_000).await;
        for index in 0..38 {
            expense_category(&app, &token, index).await;
        }

        let report = crowded_report(&app, &token).await;
        assert_eq!(largest_column(&report), 2, "{}", app.engine);
        let drawn = svg(&app, &token, MARCH).await.text();
        assert!(drawn.contains(">Otros (38)</text>"), "{}", app.engine);
        assert!(!drawn.contains(">Gasto 37</text>"));
        assert!(!drawn.contains(TOO_MANY_ES) && !drawn.contains(UNAVAILABLE_ES));
        let english = svg(&app, &token, &format!("{MARCH}&lang=en")).await.text();
        assert!(english.contains(">Others (38)</text>"));
        assert!(!english.contains(TOO_MANY_EN));
        let short = svg(&app, &token, &format!("{MARCH}&height=300"))
            .await
            .text();
        assert!(short.contains(">Otros (38)</text>"));
        assert!(!short.contains(TOO_MANY_ES));
        let picture = png(&app, &token, MARCH).await;
        assert_eq!(dimensions(&picture.body), (2400, 1200));
        assert!(image::load_from_memory(&picture.body).is_ok());
    }
}

#[tokio::test]
async fn sankey_json_lists_group_members() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let sales = category_id(&app, &token, "revenue", "Ventas").await;
        let repair = service(&app, &token, "Repair", &sales).await;
        sell(&app, &token, "2027-03-05", &repair, 500_000).await;
        for index in 0..12 {
            expense_category(&app, &token, index).await;
        }
        let names: Vec<String> = (0..12).map(|index| format!("Gasto {index}")).collect();

        for (lang, label) in [("es", "Otros (12)"), ("en", "Others (12)")] {
            let (status, report) = get(
                &app,
                &format!("/reports/income-statement?{MARCH}&compare=none&lang={lang}"),
                &token,
            )
            .await;
            assert_eq!(status, 200, "{}: {report}", app.engine);
            let nodes = report["sankey"]["nodes"].as_array().unwrap();
            let others: Vec<usize> = nodes
                .iter()
                .enumerate()
                .filter(|(_, node)| node["id"].as_str().unwrap().ends_with(":others"))
                .map(|(index, _)| index)
                .collect();
            assert_eq!(others.len(), 1, "{}: {report}", app.engine);
            let node = &nodes[others[0]];
            assert_eq!(node["id"], "opex_category:others");
            assert_eq!(node["label"], label);
            assert_eq!(node["value"], 12_000);
            assert!(!nodes.iter().any(|n| n["label"] == "Gasto 0"));

            let groups = report["sankey"]["groups"].as_array().unwrap();
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0]["node"], others[0]);
            let members = groups[0]["members"].as_array().unwrap();
            let mut labels: Vec<String> = members
                .iter()
                .map(|m| m["label"].as_str().unwrap().to_owned())
                .collect();
            labels.sort();
            let mut expected = names.clone();
            expected.sort();
            assert_eq!(labels, expected, "{lang}");
            assert!(members.iter().all(|m| m["value"] == 1_000));
            assert!(members.iter().all(|m| {
                m["id"].as_str().unwrap().starts_with("opex_category:")
                    && SankeyNodeId::from_key(m["id"].as_str().unwrap()).is_some()
            }));

            let model = model_of(&report);
            assert_eq!(model.groups[0].members.len(), 12);
            layout(&model, &LayoutOptions::default()).unwrap();
        }

        let drawn = svg(&app, &token, MARCH).await.text();
        assert!(drawn.contains(">Otros (12)</text>"), "{}", app.engine);
        assert!(!drawn.contains(">Gasto 0</text>"));
        let english = svg(&app, &token, &format!("{MARCH}&lang=en")).await.text();
        assert!(english.contains(">Others (12)</text>"));
    }
}

#[tokio::test]
async fn hostile_names_render() {
    for app in engines_at(today()).await {
        let token = app.owner_token().await;
        let hostile = "<script>alert(\"x\")</script> & 'q' ]]> 🚀";
        let long = "Ñ".repeat(200);
        let mut products = Vec::new();
        for (index, name) in [hostile, long.as_str()].into_iter().enumerate() {
            let body = json!({ "name": name, "level": "revenue" });
            let category = id(&created(&app, "/categories", &token, "category", &body).await);
            products.push(service(&app, &token, &format!("Item {index}"), &category).await);
        }
        sell(&app, &token, "2027-03-05", &products[0], 8_000).await;
        sell(&app, &token, "2027-03-06", &products[1], 4_000).await;
        rent(&app, &token, "2027-03-15", 3_000).await;

        let wide = format!("{MARCH}&width=2400");
        let image = svg(&app, &token, &wide).await;
        let text = image.text();
        assert!(!text.contains("<script"), "{}: {text}", app.engine);
        assert!(text.contains(
            "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; &apos;q&apos; ]]&gt;"
        ));
        assert!(text.contains(&format!("{}…", "Ñ".repeat(39))));
        assert!(!text.contains(&"Ñ".repeat(41)));

        let picture = png(&app, &token, &format!("{wide}&scale=1")).await;
        assert_eq!(dimensions(&picture.body), (2400, 600));
        let picture = png(&app, &token, MARCH).await;
        assert_eq!(dimensions(&picture.body), (2400, 1200));
        let (x, y) = node_centre(&app, &token, "net_profit", 2).await;
        assert!(near(rgb(&picture.body, x, y), [0x2E, 0x7D, 0x32]));
    }
}

#[tokio::test]
async fn brand_colours_come_from_the_profile() {
    for app in engines_at(today()).await {
        let owner = app.owner_token().await;
        profit_month(&app, &owner).await;
        let before = svg(&app, &owner, MARCH).await.text();
        assert!(before.contains("fill=\"#1F2937\""), "{}", app.engine);
        assert!(before.contains("fill=\"#4B5563\""));

        let profile = json!({
            "brand_primary": "#0a1b2c",
            "brand_secondary": "#ABCDEF",
            "brand_accent": "#00ff7f",
        });
        put_profile(&app, &owner, &profile).await;
        let viewer = app.viewer_token().await;
        let after = svg(&app, &viewer, MARCH).await.text();
        assert!(
            after.contains("fill=\"#0A1B2C\""),
            "{}: {after}",
            app.engine
        );
        assert!(after.contains("fill=\"#ABCDEF\""));
        assert!(!after.contains("#1F2937"));
        assert!(after.contains("fill=\"#2E7D32\""));
    }
}

#[tokio::test]
async fn any_signed_in_role_can_read() {
    for app in engines_at(today()).await {
        let owner = app.owner_token().await;
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        for token in [&owner, &bookkeeper, &viewer] {
            svg(&app, token, MARCH).await;
            png(&app, token, &format!("{MARCH}&scale=1")).await;
        }
        for path in ["sankey.svg", "sankey.png"] {
            let image = fetch(
                &app,
                &format!("/reports/income-statement/{path}?{MARCH}"),
                None,
            )
            .await;
            assert_eq!(image.status, 401, "{}: {path}", app.engine);
            assert_eq!(image.json()["code"], "unauthenticated");
        }
    }
}

#[tokio::test]
async fn bad_size_422() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    let get_image = |path: &'static str, query: String| {
        let app = &app;
        let token = &token;
        async move {
            fetch(
                app,
                &format!("/reports/income-statement/{path}?{MARCH}&{query}"),
                Some(token),
            )
            .await
        }
    };
    for query in [
        "width=399",
        "width=4001",
        "width=0",
        "width=-1",
        "width=abc",
        "width=",
        "width=1200.5",
        "height=299",
        "height=3001",
        "height=0",
        "height=tall",
        "width=399&height=600",
        "width=400&height=299",
    ] {
        for path in ["sankey.svg", "sankey.png"] {
            let image = get_image(path, query.to_owned()).await;
            assert_eq!(image.status, 422, "{path}?{query}");
            assert_eq!(image.json()["code"], "validation_error", "{path}?{query}");
        }
    }
    for query in [
        "scale=0",
        "scale=4",
        "scale=-1",
        "scale=big",
        "scale=",
        "scale=1.5",
    ] {
        let image = get_image("sankey.png", query.to_owned()).await;
        assert_eq!(image.status, 422, "{query}");
        assert_eq!(image.json()["code"], "validation_error", "{query}");
    }
    let image = get_image("sankey.svg", "scale=2".to_owned()).await;
    assert_eq!(image.status, 422);
    assert_eq!(image.json()["code"], "validation_error");

    for query in [
        "width=4000&height=3000",
        "width=2400&height=2000&scale=2",
        "width=4000&height=1001&scale=2",
        "width=4000&height=3000&scale=3",
    ] {
        let image = get_image("sankey.png", query.to_owned()).await;
        assert_error(&app, (image.status, image.json()), 422, "validation_error");
        let message = image.json()["message"].as_str().unwrap().to_owned();
        assert!(message.contains("16000000"), "{query}: {message}");
    }
    let huge_svg = get_image("sankey.svg", "width=4000&height=3000".to_owned()).await;
    assert_eq!(huge_svg.status, 200);
    assert!(huge_svg.text().contains("viewBox=\"0 0 4000 3000\""));
}

#[tokio::test]
async fn report_query_errors_422() {
    let app = spawn_app_at(today()).await;
    let token = app.owner_token().await;
    for query in [
        "",
        "period=month&year=2027",
        "period=month&year=2027&month=13",
        "period=month&year=2027&month=3&as_of=2027-03-31",
        "period=month&year=2027&month=3&lang=fr",
        "period=month&year=2027&month=3&compare=sometimes",
        "period=month&year=2027&month=3&color=red",
    ] {
        for path in ["sankey.svg", "sankey.png"] {
            let image = fetch(
                &app,
                &format!("/reports/income-statement/{path}?{query}"),
                Some(&token),
            )
            .await;
            assert_eq!(image.status, 422, "{path}?{query}");
            assert_eq!(image.json()["code"], "validation_error");
        }
    }
}
