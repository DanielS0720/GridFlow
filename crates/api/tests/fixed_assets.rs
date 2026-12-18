mod common;

use chrono::NaiveDate;
use common::{
    TestApp, account, assert_error, created, engines, get, net, operations, patch, post, vat16,
};
use serde_json::{Value, json};

const GHOST: &str = "00000000-0000-7000-8000-000000000000";

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

async fn close_through(app: &TestApp, date: &str) {
    let mut tx = app.store().begin().await.unwrap();
    tx.lock_settings().await.unwrap();
    tx.set_closed_through(day(date)).await.unwrap();
    tx.commit().await.unwrap();
}

fn laptop(payment: Value) -> Value {
    json!({
        "date": "2027-01-10",
        "currency": "MXN",
        "payment": payment,
        "name": " Laptop ",
        "category": "computer",
        "subtotal": 2_000_000,
        "tax": vat16(),
        "in_service_date": "2027-01-10",
    })
}

fn credit() -> Value {
    json!({ "type": "credit" })
}

async fn buy(app: &TestApp, token: &str, body: &Value) -> Value {
    created(app, "/fixed-assets", token, "operation", body).await
}

async fn assets(app: &TestApp, token: &str) -> Vec<Value> {
    let (status, body) = get(app, "/fixed-assets", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["fixed_assets"].as_array().unwrap().clone()
}

async fn asset_of(app: &TestApp, token: &str, purchase: &Value) -> Value {
    assets(app, token)
        .await
        .into_iter()
        .find(|a| a["operation_id"] == purchase["id"])
        .unwrap()
}

async fn dispose(app: &TestApp, token: &str, asset: &Value, body: &Value) -> (u16, Value) {
    let id = asset["id"].as_str().unwrap();
    post(app, &format!("/fixed-assets/{id}/disposal"), token, body).await
}

async fn operation(app: &TestApp, token: &str, id: &Value) -> Value {
    let (status, body) = get(app, &format!("/operations/{}", id.as_str().unwrap()), token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["operation"].clone()
}

async fn cancel(app: &TestApp, token: &str, operation: &Value, date: &str) -> (u16, Value) {
    let id = operation["id"].as_str().unwrap();
    post(
        app,
        &format!("/operations/{id}/cancel"),
        token,
        &json!({ "date": date }),
    )
    .await
}

async fn balance(app: &TestApp, token: &str, account_id: &str) -> i64 {
    let (_, body) = get(app, "/money-accounts", token).await;
    body["money_accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == account_id)
        .unwrap()["balance"]
        .as_i64()
        .unwrap()
}

fn money(operation: &Value, account_id: &str) -> i64 {
    operation["entry"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["account"] == "money" && l["money_account_id"] == account_id)
        .map(|l| l["debit"].as_i64().unwrap() - l["credit"].as_i64().unwrap())
        .sum()
}

fn movements(operation: &Value) -> Vec<(String, i64, i64)> {
    operation["movements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["money_account_id"].as_str().unwrap().to_owned(),
                m["amount"].as_i64().unwrap(),
                m["amount_base"].as_i64().unwrap(),
            )
        })
        .collect()
}

fn summary(asset: &Value) -> (i64, i64, i64, Value, String) {
    (
        asset["cost_base"].as_i64().unwrap(),
        asset["accumulated_base"].as_i64().unwrap(),
        asset["book_value_base"].as_i64().unwrap(),
        asset["depreciated_through"].clone(),
        asset["status"].as_str().unwrap().to_owned(),
    )
}

async fn assert_depreciation(
    app: &TestApp,
    token: &str,
    ids: &Value,
    purchase: &Value,
    expected: &[(&str, i64)],
) {
    let ids = ids.as_array().unwrap();
    assert_eq!(ids.len(), expected.len(), "{}: {ids:?}", app.engine);
    for (id, (date, amount)) in ids.iter().zip(expected) {
        let op = operation(app, token, id).await;
        assert_eq!(op["kind"], "depreciation", "{}", app.engine);
        assert_eq!(op["date"], *date);
        assert_eq!(op["status"], "active");
        assert_eq!(op["currency"], "MXN");
        assert_eq!(op["related_id"], purchase["id"]);
        assert_eq!(op["entry"]["date"], *date);
        assert_eq!(op["entry"]["lines"].as_array().unwrap().len(), 2);
        assert_eq!(net(&op, "depreciation"), *amount);
        assert_eq!(net(&op, "accumulated_depreciation"), -*amount);
        assert_eq!(
            op["lines"][0]["fixed_asset_id"],
            purchase["lines"][0]["fixed_asset_id"]
        );
        assert_eq!(op["lines"][0]["subtotal_base"], *amount);
    }
}

#[tokio::test]
async fn buy_laptop_uses_lisr_rate() {
    for app in engines().await {
        let token = app.owner_token().await;
        let mut body = laptop(json!({ "type": "credit", "due_date": "2027-02-10" }));
        body["memo"] = json!(" Laptop de oficina ");
        let bought = buy(&app, &token, &body).await;
        assert_eq!(bought["kind"], "asset_purchase", "{}", app.engine);
        assert_eq!(bought["status"], "active");
        assert_eq!(bought["memo"], "Laptop de oficina");
        assert_eq!(bought["entry"]["lines"].as_array().unwrap().len(), 3);
        assert_eq!(net(&bought, "fixed_assets"), 2_000_000);
        assert_eq!(net(&bought, "vat_input_pending"), 320_000);
        assert_eq!(net(&bought, "accounts_payable"), -2_320_000);
        let asset = asset_of(&app, &token, &bought).await;
        let line = &bought["lines"][0];
        assert_eq!(line["fixed_asset_id"], asset["id"]);
        assert_eq!(line["description"], "Laptop");
        assert_eq!(line["subtotal"], 2_000_000);
        assert_eq!(line["tax"], 320_000);
        assert_eq!(line["total"], 2_320_000);
        assert_eq!(line["subtotal_base"], 2_000_000);
        assert_eq!(line["tax_base"], 320_000);
        assert_eq!(
            asset,
            json!({
                "id": asset["id"],
                "name": "Laptop",
                "category": "computer",
                "cost_base": 2_000_000,
                "annual_rate_bp": 3000,
                "in_service_date": "2027-01-10",
                "depreciated_through": null,
                "accumulated_base": 0,
                "book_value_base": 2_000_000,
                "status": "active",
                "operation_id": bought["id"],
                "disposal_operation_id": null,
            }),
            "{}",
            app.engine
        );
        let (_, payables) = get(&app, "/open-items?kind=payable", &token).await;
        let payable = &payables["open_items"][0];
        assert_eq!(payable["operation_id"], bought["id"]);
        assert_eq!(payable["original"], 2_320_000);
        assert_eq!(payable["vat_pending_base"], 320_000);
        assert_eq!(payable["due_date"], "2027-02-10");

        let (status, response) =
            dispose(&app, &token, &asset, &json!({ "date": "2027-03-01" })).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_depreciation(
            &app,
            &token,
            &response["depreciation_operation_ids"],
            &bought,
            &[("2027-02-28", 50_000)],
        )
        .await;

        let mut desk = laptop(credit());
        desk["name"] = json!("Escritorio");
        desk["category"] = json!("furniture");
        desk["annual_rate_bp"] = json!(1500);
        let desk = buy(&app, &token, &desk).await;
        let desk = asset_of(&app, &token, &desk).await;
        assert_eq!(desk["annual_rate_bp"], 1500, "{}", app.engine);
        assert_eq!(desk["category"], "furniture");
        let mut car = laptop(credit());
        car["category"] = json!("vehicle");
        let car = buy(&app, &token, &car).await;
        assert_eq!(asset_of(&app, &token, &car).await["annual_rate_bp"], 2500);
        assert_eq!(assets(&app, &token).await.len(), 3);
    }
}

#[tokio::test]
async fn disposal_posts_pending_depreciation_then_gain() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        for (price, gain) in [(1_900_000, 0), (2_000_000, 100_000)] {
            let bought = buy(&app, &token, &laptop(credit())).await;
            let asset = asset_of(&app, &token, &bought).await;
            let body = json!({
                "date": "2027-04-15",
                "memo": "Venta de laptop",
                "proceeds": { "money_account_id": bank, "subtotal": price, "tax": vat16() },
            });
            let (status, response) = dispose(&app, &token, &asset, &body).await;
            assert_eq!(status, 201, "{}: {response}", app.engine);
            assert_eq!(response["warnings"], json!([]));
            assert_depreciation(
                &app,
                &token,
                &response["depreciation_operation_ids"],
                &bought,
                &[("2027-02-28", 50_000), ("2027-03-31", 50_000)],
            )
            .await;
            let disposal = &response["operation"];
            let tax = price * 16 / 100;
            assert_eq!(disposal["kind"], "asset_disposal", "{}", app.engine);
            assert_eq!(disposal["date"], "2027-04-15");
            assert_eq!(disposal["memo"], "Venta de laptop");
            assert_eq!(disposal["related_id"], bought["id"]);
            assert_eq!(disposal["currency"], "MXN");
            assert_eq!(net(disposal, "accumulated_depreciation"), 100_000);
            assert_eq!(money(disposal, &bank), price + tax);
            assert_eq!(net(disposal, "fixed_assets"), -2_000_000);
            assert_eq!(net(disposal, "vat_output_collected"), -tax);
            assert_eq!(net(disposal, "other_income"), -gain);
            assert_eq!(net(disposal, "other_expenses"), 0);
            let lines = disposal["entry"]["lines"].as_array().unwrap().len();
            assert_eq!(lines, if gain == 0 { 4 } else { 5 });
            assert_eq!(
                movements(disposal),
                vec![(bank.clone(), price + tax, price + tax)]
            );
            assert_eq!(disposal["lines"][0]["fixed_asset_id"], asset["id"]);
            assert_eq!(disposal["lines"][0]["subtotal"], price);
            assert_eq!(disposal["lines"][0]["tax"], tax);
            let after = asset_of(&app, &token, &bought).await;
            assert_eq!(
                summary(&after),
                (
                    2_000_000,
                    100_000,
                    1_900_000,
                    json!("2027-03-31"),
                    "disposed".to_owned()
                ),
                "{}",
                app.engine
            );
            assert_eq!(after["disposal_operation_id"], disposal["id"]);
        }
        assert_eq!(balance(&app, &token, &bank).await, 2_204_000 + 2_320_000);
        assert_eq!(operations(&app, &token).await.len(), 8);
    }
}

#[tokio::test]
async fn write_off_without_proceeds_is_a_loss() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bought = buy(&app, &token, &laptop(credit())).await;
        let asset = asset_of(&app, &token, &bought).await;
        let (status, response) =
            dispose(&app, &token, &asset, &json!({ "date": "2027-04-15" })).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["depreciation_operation_ids"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let disposal = &response["operation"];
        assert_eq!(disposal["entry"]["lines"].as_array().unwrap().len(), 3);
        assert_eq!(
            net(disposal, "accumulated_depreciation"),
            100_000,
            "{}",
            app.engine
        );
        assert_eq!(net(disposal, "fixed_assets"), -2_000_000);
        assert_eq!(net(disposal, "other_expenses"), 1_900_000);
        assert_eq!(net(disposal, "other_income"), 0);
        assert_eq!(disposal["movements"], json!([]));
        assert_eq!(disposal["lines"][0]["subtotal"], 0);
        assert_eq!(disposal["lines"][0]["treatment"], "exempt");
        assert_eq!(
            summary(&asset_of(&app, &token, &bought).await),
            (
                2_000_000,
                100_000,
                1_900_000,
                json!("2027-03-31"),
                "disposed".to_owned()
            )
        );
    }
}

#[tokio::test]
async fn the_last_month_takes_only_what_is_left() {
    for app in engines().await {
        let token = app.owner_token().await;
        let mut body = laptop(credit());
        body["subtotal"] = json!(1_000);
        body["annual_rate_bp"] = json!(10_000);
        let bought = buy(&app, &token, &body).await;
        let asset = asset_of(&app, &token, &bought).await;
        let (status, response) =
            dispose(&app, &token, &asset, &json!({ "date": "2028-04-01" })).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let ids = response["depreciation_operation_ids"].as_array().unwrap();
        assert_eq!(ids.len(), 13, "{}", app.engine);
        let first = operation(&app, &token, &ids[0]).await;
        assert_eq!(first["date"], "2027-02-28");
        assert_eq!(net(&first, "depreciation"), 83);
        let last = operation(&app, &token, &ids[12]).await;
        assert_eq!(last["date"], "2028-02-29");
        assert_eq!(net(&last, "depreciation"), 4);
        let disposal = &response["operation"];
        assert_eq!(disposal["entry"]["lines"].as_array().unwrap().len(), 2);
        assert_eq!(net(disposal, "accumulated_depreciation"), 1_000);
        assert_eq!(net(disposal, "fixed_assets"), -1_000);
        assert_eq!(
            summary(&asset_of(&app, &token, &bought).await),
            (1_000, 1_000, 0, json!("2028-02-29"), "disposed".to_owned())
        );
    }
}

#[tokio::test]
async fn cash_and_foreign_asset_purchases() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let cash = laptop(json!({ "type": "cash", "money_account_id": bank }));
        let bought = buy(&app, &token, &cash).await;
        assert_eq!(net(&bought, "fixed_assets"), 2_000_000, "{}", app.engine);
        assert_eq!(net(&bought, "vat_input_pending"), 0);
        assert_eq!(net(&bought, "vat_input_paid"), 320_000);
        assert_eq!(net(&bought, "accounts_payable"), 0);
        assert_eq!(money(&bought, &bank), -2_320_000);
        assert_eq!(bought["settlements"].as_array().unwrap().len(), 1);
        assert_eq!(
            movements(&bought),
            vec![(bank.clone(), -2_320_000, -2_320_000)]
        );
        assert_eq!(balance(&app, &token, &bank).await, -2_320_000);

        let mut foreign = laptop(credit());
        foreign["currency"] = json!("USD");
        foreign["rate"] = json!("17.5");
        foreign["subtotal"] = json!(100_000);
        let bought = buy(&app, &token, &foreign).await;
        assert_eq!(bought["currency"], "USD", "{}", app.engine);
        assert_eq!(net(&bought, "fixed_assets"), 1_750_000);
        assert_eq!(net(&bought, "vat_input_pending"), 280_000);
        assert_eq!(net(&bought, "accounts_payable"), -2_030_000);
        let asset = asset_of(&app, &token, &bought).await;
        assert_eq!(asset["cost_base"], 1_750_000);
        assert_eq!(asset["book_value_base"], 1_750_000);
    }
}

#[tokio::test]
async fn asset_purchase_rejections_write_nothing() {
    for app in engines().await {
        let token = app.owner_token().await;
        let usd = account(&app, &token, "Dolares", "USD").await;
        let contact = created(
            &app,
            "/contacts",
            &token,
            "contact",
            &json!({ "name": "Proveedor", "kind": "supplier" }),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let (status, _) = patch(
            &app,
            &format!("/contacts/{contact}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        assert_eq!(status, 200);
        let cases: Vec<(&str, Value)> = vec![
            ("name", json!("   ")),
            ("name", json!("x".repeat(201))),
            ("subtotal", json!(0)),
            ("subtotal", json!(-1)),
            ("annual_rate_bp", json!(0)),
            ("annual_rate_bp", json!(10_001)),
            ("annual_rate_bp", json!(-5)),
            ("category", json!("truck")),
            ("in_service_date", json!("2027-01-09")),
            ("rate", json!("17.5")),
            ("currency", json!("XXZ")),
            ("contact_id", json!(GHOST)),
            ("contact_id", json!(contact)),
            (
                "payment",
                json!({ "type": "cash", "money_account_id": GHOST }),
            ),
            (
                "payment",
                json!({ "type": "cash", "money_account_id": usd }),
            ),
            (
                "payment",
                json!({ "type": "credit", "due_date": "2027-01-09" }),
            ),
            ("extra", json!(1)),
        ];
        for (field, value) in cases {
            let mut body = laptop(credit());
            body[field] = value.clone();
            let result = post(&app, "/fixed-assets", &token, &body).await;
            assert_eq!(
                result.0, 422,
                "{} {field}={value}: {}",
                app.engine, result.1
            );
            assert_eq!(result.1["code"], "validation_error");
        }
        let mut tiny = laptop(credit());
        tiny["currency"] = json!("USD");
        tiny["rate"] = json!("0.01");
        tiny["subtotal"] = json!(1);
        assert_error(
            &app,
            post(&app, "/fixed-assets", &token, &tiny).await,
            422,
            "validation_error",
        );
        close_through(&app, "2027-01-31").await;
        assert_error(
            &app,
            post(&app, "/fixed-assets", &token, &laptop(credit())).await,
            409,
            "period_closed",
        );
        assert_eq!(operations(&app, &token).await.len(), 0, "{}", app.engine);
        assert_eq!(assets(&app, &token).await.len(), 0);
        let (_, payables) = get(&app, "/open-items?kind=payable", &token).await;
        assert_eq!(payables["open_items"], json!([]));
    }
}

#[tokio::test]
async fn disposal_rejections_write_nothing() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let usd = account(&app, &token, "Dolares", "USD").await;
        let closed = account(&app, &token, "Cerrada", "MXN").await;
        let (status, _) = patch(
            &app,
            &format!("/money-accounts/{closed}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        assert_eq!(status, 200);
        let bought = buy(&app, &token, &laptop(credit())).await;
        let asset = asset_of(&app, &token, &bought).await;
        let sale = |account: &str, subtotal: i64| {
            json!({
                "date": "2027-04-15",
                "proceeds": { "money_account_id": account, "subtotal": subtotal, "tax": vat16() },
            })
        };
        assert_error(
            &app,
            post(
                &app,
                &format!("/fixed-assets/{GHOST}/disposal"),
                &token,
                &json!({ "date": "2027-04-15" }),
            )
            .await,
            404,
            "not_found",
        );
        for body in [
            sale(&usd, 100),
            sale(&closed, 100),
            sale(GHOST, 100),
            sale(&bank, -1),
            json!({ "date": "2027-01-09" }),
            json!({ "date": "2027-04-15", "memo": "x".repeat(501) }),
            json!({ "date": "2027-04-15", "extra": true }),
        ] {
            let result = dispose(&app, &token, &asset, &body).await;
            assert_eq!(result.0, 422, "{} {body}: {}", app.engine, result.1);
            assert_eq!(result.1["code"], "validation_error");
        }
        close_through(&app, "2027-02-28").await;
        assert_error(
            &app,
            dispose(&app, &token, &asset, &sale(&bank, 1_900_000)).await,
            409,
            "period_closed",
        );
        assert_error(
            &app,
            dispose(&app, &token, &asset, &json!({ "date": "2027-02-15" })).await,
            409,
            "period_closed",
        );
        assert_eq!(operations(&app, &token).await.len(), 1, "{}", app.engine);
        assert_eq!(asset_of(&app, &token, &bought).await, asset);
        assert_eq!(balance(&app, &token, &bank).await, 0);
    }
}

#[tokio::test]
async fn an_asset_is_disposed_once() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bought = buy(&app, &token, &laptop(credit())).await;
        let asset = asset_of(&app, &token, &bought).await;
        let (status, _) = dispose(&app, &token, &asset, &json!({ "date": "2027-04-15" })).await;
        assert_eq!(status, 201);
        assert_error(
            &app,
            dispose(&app, &token, &asset, &json!({ "date": "2027-05-15" })).await,
            409,
            "asset_not_active",
        );
        assert_eq!(operations(&app, &token).await.len(), 4, "{}", app.engine);
    }
}

#[tokio::test]
async fn cancel_asset_purchase_before_depreciation() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let bought = buy(
            &app,
            &token,
            &laptop(json!({ "type": "cash", "money_account_id": bank })),
        )
        .await;
        let asset = asset_of(&app, &token, &bought).await;
        let (status, response) = cancel(&app, &token, &bought, "2027-01-20").await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let cancellation = &response["operation"];
        assert_eq!(cancellation["kind"], "cancellation");
        assert_eq!(cancellation["cancels_id"], bought["id"]);
        assert_eq!(net(cancellation, "fixed_assets"), -2_000_000);
        assert_eq!(net(cancellation, "vat_input_paid"), -320_000);
        assert_eq!(money(cancellation, &bank), 2_320_000);
        assert_eq!(balance(&app, &token, &bank).await, 0);
        let after = asset_of(&app, &token, &bought).await;
        assert_eq!(after["status"], "cancelled", "{}", app.engine);
        assert_eq!(after["accumulated_base"], 0);
        let (_, payables) = get(&app, "/open-items?kind=payable", &token).await;
        assert_eq!(payables["open_items"][0]["active"], false);
        assert_eq!(
            operation(&app, &token, &bought["id"]).await["status"],
            "cancelled"
        );
        assert_error(
            &app,
            dispose(&app, &token, &asset, &json!({ "date": "2027-04-15" })).await,
            409,
            "asset_not_active",
        );
        assert_eq!(operations(&app, &token).await.len(), 2);
    }
}

#[tokio::test]
async fn cancel_asset_disposal_reactivates_the_asset() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let bought = buy(&app, &token, &laptop(credit())).await;
        let asset = asset_of(&app, &token, &bought).await;
        let sale = json!({
            "date": "2027-04-15",
            "proceeds": { "money_account_id": bank, "subtotal": 2_000_000, "tax": vat16() },
        });
        let (status, response) = dispose(&app, &token, &asset, &sale).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let disposal = response["operation"].clone();
        let first_depreciation =
            operation(&app, &token, &response["depreciation_operation_ids"][0]).await;
        assert_error(
            &app,
            cancel(&app, &token, &bought, "2027-04-20").await,
            409,
            "has_dependents",
        );

        let (status, response) = cancel(&app, &token, &disposal, "2027-04-20").await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let cancellation = &response["operation"];
        assert_eq!(cancellation["date"], "2027-04-15");
        assert_eq!(net(cancellation, "accumulated_depreciation"), -100_000);
        assert_eq!(net(cancellation, "fixed_assets"), 2_000_000);
        assert_eq!(net(cancellation, "other_income"), 100_000);
        assert_eq!(
            movements(cancellation),
            vec![(bank.clone(), -2_320_000, -2_320_000)]
        );
        assert_eq!(balance(&app, &token, &bank).await, 0);
        let after = asset_of(&app, &token, &bought).await;
        assert_eq!(
            summary(&after),
            (
                2_000_000,
                100_000,
                1_900_000,
                json!("2027-03-31"),
                "active".to_owned()
            ),
            "{}",
            app.engine
        );
        assert_eq!(after["disposal_operation_id"], Value::Null);
        assert_eq!(
            operation(&app, &token, &first_depreciation["id"]).await["status"],
            "active"
        );

        assert_error(
            &app,
            cancel(&app, &token, &bought, "2027-04-20").await,
            409,
            "has_dependents",
        );
        assert_error(
            &app,
            cancel(&app, &token, &first_depreciation, "2027-04-20").await,
            409,
            "not_cancellable",
        );
        let early = dispose(&app, &token, &asset, &json!({ "date": "2027-03-31" })).await;
        assert_error(&app, early, 422, "validation_error");
        assert_eq!(operations(&app, &token).await.len(), 5);

        let (status, response) =
            dispose(&app, &token, &asset, &json!({ "date": "2027-05-10" })).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_depreciation(
            &app,
            &token,
            &response["depreciation_operation_ids"],
            &bought,
            &[("2027-04-30", 50_000)],
        )
        .await;
        assert_eq!(net(&response["operation"], "other_expenses"), 1_850_000);
        assert_eq!(
            asset_of(&app, &token, &bought).await["accumulated_base"],
            150_000
        );
    }
}

#[tokio::test]
async fn a_disposal_cannot_reactivate_an_asset_into_a_closed_period() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bought = buy(&app, &token, &laptop(credit())).await;
        let asset = asset_of(&app, &token, &bought).await;
        let (status, first) = dispose(&app, &token, &asset, &json!({ "date": "2027-04-15" })).await;
        assert_eq!(status, 201, "{}: {first}", app.engine);
        close_through(&app, "2027-03-31").await;
        let (status, body) = cancel(&app, &token, &first["operation"], "2027-04-20").await;
        assert_eq!(status, 201, "{}: {body}", app.engine);
        let (status, second) =
            dispose(&app, &token, &asset, &json!({ "date": "2027-04-20" })).await;
        assert_eq!(status, 201, "{}: {second}", app.engine);
        assert_eq!(second["depreciation_operation_ids"], json!([]));
        close_through(&app, "2027-05-31").await;
        let before = asset_of(&app, &token, &bought).await;
        let count = operations(&app, &token).await.len();
        assert_error(
            &app,
            cancel(&app, &token, &second["operation"], "2027-06-05").await,
            409,
            "period_closed",
        );
        assert_eq!(
            asset_of(&app, &token, &bought).await,
            before,
            "{}",
            app.engine
        );
        assert_eq!(before["status"], "disposed");
        assert_eq!(operations(&app, &token).await.len(), count);
        assert_eq!(
            operation(&app, &token, &second["operation"]["id"]).await["status"],
            "active"
        );

        let mut small = laptop(credit());
        small["subtotal"] = json!(1_000);
        small["annual_rate_bp"] = json!(10_000);
        small["date"] = json!("2027-06-10");
        small["in_service_date"] = json!("2027-06-10");
        let bought = buy(&app, &token, &small).await;
        let asset = asset_of(&app, &token, &bought).await;
        let (status, response) =
            dispose(&app, &token, &asset, &json!({ "date": "2028-08-01" })).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        close_through(&app, "2028-09-30").await;
        let (status, body) = cancel(&app, &token, &response["operation"], "2028-10-05").await;
        assert_eq!(status, 201, "{}: {body}", app.engine);
        assert_eq!(body["operation"]["date"], "2028-10-05");
        let after = asset_of(&app, &token, &bought).await;
        assert_eq!(
            summary(&after),
            (1_000, 1_000, 0, json!("2028-07-31"), "active".to_owned()),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn viewer_reads_but_cannot_buy_or_dispose() {
    for app in engines().await {
        let token = app.owner_token().await;
        let bought = buy(&app, &token, &laptop(credit())).await;
        let asset = asset_of(&app, &token, &bought).await;
        let viewer = app.viewer_token().await;
        assert_error(
            &app,
            post(&app, "/fixed-assets", &viewer, &laptop(credit())).await,
            403,
            "forbidden",
        );
        assert_error(
            &app,
            dispose(&app, &viewer, &asset, &json!({ "date": "2027-04-15" })).await,
            403,
            "forbidden",
        );
        assert_eq!(
            assets(&app, &viewer).await,
            vec![asset.clone()],
            "{}",
            app.engine
        );
        let bookkeeper = app.bookkeeper_token().await;
        let (status, _) =
            dispose(&app, &bookkeeper, &asset, &json!({ "date": "2027-04-15" })).await;
        assert_eq!(status, 201);
        assert_error(
            &app,
            get(&app, "/fixed-assets", "nope").await,
            401,
            "unauthenticated",
        );
        assert_eq!(operations(&app, &token).await.len(), 4);
    }
}

#[tokio::test]
async fn the_openapi_document_describes_fixed_assets() {
    for app in engines().await {
        let document: Value = app
            .client
            .get(app.url("/api/v1/openapi.json"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let path = &document["paths"]["/api/v1/fixed-assets"];
        assert_eq!(
            path["get"]["tags"],
            json!(["fixed-assets"]),
            "{}",
            app.engine
        );
        assert_eq!(path["post"]["tags"], json!(["fixed-assets"]));
        assert_eq!(path["post"]["security"], json!([{ "bearer": [] }]));
        for status in ["201", "401", "403", "409", "422", "500"] {
            assert!(path["post"]["responses"][status].is_object(), "{status}");
        }
        let disposal = &document["paths"]["/api/v1/fixed-assets/{id}/disposal"]["post"];
        for status in ["201", "401", "403", "404", "409", "422", "500"] {
            assert!(disposal["responses"][status].is_object(), "{status}");
        }
        let conflicts = disposal["responses"]["409"]["description"]
            .as_str()
            .unwrap();
        assert!(conflicts.contains("asset_not_active"));
        assert!(conflicts.contains("period_closed"));
        let request = &document["components"]["schemas"]["AssetPurchaseRequest"];
        let mut fields: Vec<&str> = request["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        fields.sort_unstable();
        assert_eq!(
            fields,
            vec![
                "category",
                "currency",
                "date",
                "in_service_date",
                "name",
                "payment",
                "subtotal",
                "tax"
            ]
        );
        assert_eq!(
            document["components"]["schemas"]["DisposalRequest"]["required"],
            json!(["date"])
        );
        let tags = document["tags"].as_array().unwrap();
        assert!(tags.iter().any(|t| t["name"] == "fixed-assets"));
    }
}
