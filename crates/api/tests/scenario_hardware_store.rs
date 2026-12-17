mod common;

use std::collections::BTreeMap;

use chrono::NaiveDate;
use common::{
    TestApp, account, assert_error, category_id, consumptions, created, engines, get, operations,
    post, serial_movements, serial_statuses, stock, vat16,
};
use gridflow_core::{AccountRef, SystemAccount};
use serde_json::{Value, json};
use uuid::Uuid;

const LEDGER_DATE: &str = "2025-01-31";

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn id(value: &Value) -> String {
    value["id"].as_str().unwrap().to_owned()
}

fn nets(operation: &Value) -> BTreeMap<String, i64> {
    let mut found = BTreeMap::new();
    for line in operation["entry"]["lines"].as_array().unwrap() {
        *found
            .entry(line["account"].as_str().unwrap().to_owned())
            .or_insert(0) += line["debit"].as_i64().unwrap() - line["credit"].as_i64().unwrap();
    }
    found.retain(|_, amount| *amount != 0);
    found
}

fn assert_nets(app: &TestApp, operation: &Value, expected: &[(&str, i64)]) {
    let expected: BTreeMap<String, i64> = expected
        .iter()
        .filter(|(_, amount)| *amount != 0)
        .map(|(account, amount)| ((*account).to_owned(), *amount))
        .collect();
    assert_eq!(nets(operation), expected, "{}", app.engine);
}

async fn create_named(app: &TestApp, token: &str, path: &str, key: &str, body: Value) -> String {
    id(&created(app, path, token, key, &body).await)
}

async fn open_items(app: &TestApp, token: &str, kind: &str, only_open: bool) -> Vec<Value> {
    let (status, body) = get(
        app,
        &format!("/open-items?kind={kind}&open={only_open}"),
        token,
    )
    .await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["open_items"].as_array().unwrap().clone()
}

async fn item_of(app: &TestApp, token: &str, kind: &str, operation: &Value) -> Value {
    open_items(app, token, kind, false)
        .await
        .into_iter()
        .find(|item| item["operation_id"] == operation["id"])
        .unwrap()
}

fn item_state(item: &Value) -> (i64, i64, i64) {
    (
        item["outstanding"].as_i64().unwrap(),
        item["outstanding_base"].as_i64().unwrap(),
        item["vat_pending_base"].as_i64().unwrap(),
    )
}

fn sum_of(items: &[Value], field: &str) -> i64 {
    items.iter().map(|item| item[field].as_i64().unwrap()).sum()
}

async fn money_balances(app: &TestApp, token: &str) -> BTreeMap<String, (i64, i64)> {
    let (status, body) = get(app, "/money-accounts", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body["money_accounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|found| {
            (
                id(found),
                (
                    found["balance"].as_i64().unwrap(),
                    found["balance_base"].as_i64().unwrap(),
                ),
            )
        })
        .collect()
}

async fn system_balance(app: &TestApp, account: SystemAccount) -> i64 {
    app.store()
        .account_balance(&AccountRef::System(account), day(LEDGER_DATE))
        .await
        .unwrap()
}

async fn money_balance(app: &TestApp, account_id: &str) -> i64 {
    app.store()
        .account_balance(
            &AccountRef::Money(Uuid::parse_str(account_id).unwrap()),
            day(LEDGER_DATE),
        )
        .await
        .unwrap()
}

async fn entry_sums(app: &TestApp, token: &str) -> (usize, BTreeMap<String, i64>) {
    let listed = operations(app, token).await;
    let mut sums: BTreeMap<String, i64> = BTreeMap::new();
    for header in &listed {
        let (status, body) = get(app, &format!("/operations/{}", id(header)), token).await;
        assert_eq!(status, 200, "{}: {body}", app.engine);
        let lines = body["operation"]["entry"]["lines"].as_array().unwrap();
        assert!(!lines.is_empty(), "{}: {}", app.engine, header["kind"]);
        let debits: i64 = lines.iter().map(|l| l["debit"].as_i64().unwrap()).sum();
        let credits: i64 = lines.iter().map(|l| l["credit"].as_i64().unwrap()).sum();
        assert_eq!(debits, credits, "{}: {}", app.engine, header["kind"]);
        assert!(debits > 0, "{}: {}", app.engine, header["kind"]);
        for line in lines {
            let key = match line["money_account_id"].as_str() {
                Some(account_id) => format!("money:{account_id}"),
                None => line["account"].as_str().unwrap().to_owned(),
            };
            *sums.entry(key).or_default() +=
                line["debit"].as_i64().unwrap() - line["credit"].as_i64().unwrap();
        }
    }
    (listed.len(), sums)
}

async fn snapshot(app: &TestApp, token: &str) -> Value {
    let (_, operations) = get(app, "/operations", token).await;
    let (_, accounts) = get(app, "/money-accounts", token).await;
    let (_, products) = get(app, "/products", token).await;
    let (_, receivables) = get(app, "/open-items?kind=receivable", token).await;
    let (_, payables) = get(app, "/open-items?kind=payable", token).await;
    let (_, assets) = get(app, "/fixed-assets", token).await;
    json!({
        "operations": operations,
        "accounts": accounts,
        "products": products,
        "receivables": receivables,
        "payables": payables,
        "assets": assets,
    })
}

#[tokio::test]
async fn hardware_store_books_agree_with_the_ledger() {
    for app in engines().await {
        let token = app.owner_token().await;

        let sales_category = create_named(
            &app,
            &token,
            "/categories",
            "category",
            json!({ "name": "Hardware sales", "level": "revenue" }),
        )
        .await;
        let rent = category_id(&app, &token, "operating_expenses", "Renta").await;
        let office = category_id(&app, &token, "operating_expenses", "Papelería y oficina").await;
        let laptop = create_named(
            &app,
            &token,
            "/products",
            "product",
            json!({
                "name": "Laptop", "kind": "resale", "unit": "pza", "serial_tracked": true,
                "revenue_category_id": sales_category,
            }),
        )
        .await;
        let cable = create_named(
            &app,
            &token,
            "/products",
            "product",
            json!({
                "name": "Copper cable", "kind": "resale", "unit": "m",
                "revenue_category_id": sales_category,
            }),
        )
        .await;
        let customer = create_named(
            &app,
            &token,
            "/contacts",
            "contact",
            json!({ "name": "Constructora Norte", "kind": "customer" }),
        )
        .await;
        let supplier = create_named(
            &app,
            &token,
            "/contacts",
            "contact",
            json!({ "name": "Cables USA", "kind": "supplier" }),
        )
        .await;
        let landlord = create_named(
            &app,
            &token,
            "/contacts",
            "contact",
            json!({ "name": "Arrendadora Centro", "kind": "supplier" }),
        )
        .await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let cash = create_named(
            &app,
            &token,
            "/money-accounts",
            "money_account",
            json!({ "name": "Caja", "kind": "cash", "currency": "MXN" }),
        )
        .await;

        let opening = created(
            &app,
            "/opening",
            &token,
            "operation",
            &json!({
                "date": "2024-12-31",
                "money": [
                    { "money_account_id": bank, "amount": 50_000_000 },
                    { "money_account_id": cash, "amount": 2_000_000 },
                ],
                "inventory": [
                    {
                        "product_id": laptop, "quantity": "2", "cost_base": 2_450_000,
                        "serials": [
                            { "serial": "LT-1001", "cost_base": 1_200_000 },
                            { "serial": "LT-1002", "cost_base": 1_250_000 },
                        ],
                    },
                    { "product_id": cable, "quantity": "100", "cost_base": 1_000_000 },
                ],
                "receivables": [{
                    "contact_id": customer, "currency": "MXN", "amount": 116_000,
                    "vat_pending_base": 16_000, "due_date": "2025-01-15",
                }],
                "payables": [{
                    "contact_id": supplier, "currency": "MXN", "amount": 232_000,
                    "vat_pending_base": 32_000, "due_date": "2025-02-15",
                }],
                "assets": [{
                    "name": "Delivery van", "category": "vehicle", "cost_base": 30_000_000,
                    "in_service_date": "2020-04-01", "accumulated_base": 7_500_000,
                }],
            }),
        )
        .await;
        assert_eq!(opening["kind"], "opening", "{}", app.engine);
        assert_nets(
            &app,
            &opening,
            &[
                ("money", 52_000_000),
                ("inventory", 3_450_000),
                ("accounts_receivable", 116_000),
                ("vat_output_pending", -16_000),
                ("vat_input_pending", 32_000),
                ("accounts_payable", -232_000),
                ("fixed_assets", 30_000_000),
                ("accumulated_depreciation", -7_500_000),
                ("opening_balance_equity", -77_850_000),
            ],
        );
        assert_eq!(
            stock(&app, &token, &laptop).await,
            ("2".to_owned(), 2_450_000)
        );
        assert_eq!(
            stock(&app, &token, &cable).await,
            ("100".to_owned(), 1_000_000)
        );

        let usd_purchase = created(
            &app,
            "/purchases",
            &token,
            "operation",
            &json!({
                "date": "2025-01-06",
                "contact_id": supplier,
                "currency": "USD",
                "rate": "18.5",
                "payment": { "type": "credit", "due_date": "2025-01-31" },
                "lines": [{
                    "product_id": cable, "quantity": "200", "unit_price": 150, "tax": vat16(),
                }],
            }),
        )
        .await;
        assert_eq!(usd_purchase["rate"], "18.500000", "{}", app.engine);
        assert_eq!(usd_purchase["lines"][0]["subtotal"], 30_000);
        assert_eq!(usd_purchase["lines"][0]["tax"], 4_800);
        assert_eq!(usd_purchase["lines"][0]["total"], 34_800);
        assert_eq!(usd_purchase["lines"][0]["subtotal_base"], 555_000);
        assert_eq!(usd_purchase["lines"][0]["tax_base"], 88_800);
        assert_nets(
            &app,
            &usd_purchase,
            &[
                ("inventory", 555_000),
                ("vat_input_pending", 88_800),
                ("accounts_payable", -643_800),
            ],
        );
        let usd_payable = item_of(&app, &token, "payable", &usd_purchase).await;
        assert_eq!(usd_payable["currency"], "USD");
        assert_eq!(usd_payable["original"], 34_800);
        assert_eq!(item_state(&usd_payable), (34_800, 643_800, 88_800));
        assert_eq!(
            stock(&app, &token, &cable).await,
            ("300".to_owned(), 1_555_000)
        );

        let payment = created(
            &app,
            "/payments",
            &token,
            "operation",
            &json!({
                "date": "2025-01-08",
                "money_account_id": bank,
                "amount": 650_760,
                "allocations": [{ "open_item_id": id(&usd_payable), "amount": 34_800 }],
            }),
        )
        .await;
        assert_eq!(payment["kind"], "payment", "{}", app.engine);
        assert_nets(
            &app,
            &payment,
            &[
                ("money", -650_760),
                ("accounts_payable", 643_800),
                ("fx_loss", 6_960),
                ("vat_input_pending", -88_800),
                ("vat_input_paid", 88_800),
            ],
        );
        let settled = &payment["settlements"][0];
        assert_eq!(settled["amount"], 34_800);
        assert_eq!(settled["carrying_base"], 643_800);
        assert_eq!(settled["paid_base"], 650_760);
        assert_eq!(settled["vat_base"], 88_800);
        assert_eq!(payment["movements"][0]["money_account_id"], bank);
        assert_eq!(payment["movements"][0]["amount"], -650_760);
        assert_eq!(payment["movements"][0]["amount_base"], -650_760);
        let paid = item_of(&app, &token, "payable", &usd_purchase).await;
        assert_eq!(item_state(&paid), (0, 0, 0));

        let sale = created(
            &app,
            "/sales",
            &token,
            "operation",
            &json!({
                "date": "2025-01-10",
                "contact_id": customer,
                "currency": "MXN",
                "payment": { "type": "credit", "due_date": "2025-02-10" },
                "lines": [
                    {
                        "product_id": laptop, "quantity": "1", "unit_price": 1_800_000,
                        "tax": vat16(), "serials": ["LT-1001"],
                    },
                    {
                        "product_id": cable, "quantity": "112.5", "unit_price": 8_000,
                        "tax": vat16(),
                    },
                ],
            }),
        )
        .await;
        assert_eq!(sale["lines"][0]["subtotal"], 1_800_000, "{}", app.engine);
        assert_eq!(sale["lines"][0]["tax"], 288_000);
        assert_eq!(sale["lines"][0]["cost_base"], 1_200_000);
        assert_eq!(sale["lines"][1]["quantity"], "112.5");
        assert_eq!(sale["lines"][1]["subtotal"], 900_000);
        assert_eq!(sale["lines"][1]["tax"], 144_000);
        assert_eq!(sale["lines"][1]["total"], 1_044_000);
        assert_eq!(sale["lines"][1]["cost_base"], 1_034_688);
        assert_nets(
            &app,
            &sale,
            &[
                ("accounts_receivable", 3_132_000),
                ("revenue", -2_700_000),
                ("vat_output_pending", -432_000),
                ("cost_of_sales", 2_234_688),
                ("inventory", -2_234_688),
            ],
        );
        assert_eq!(
            consumptions(&app, &sale).await,
            vec![
                (1, "100".to_owned(), 1_000_000),
                (1, "12.5".to_owned(), 34_688)
            ],
            "{}",
            app.engine
        );
        assert_eq!(
            serial_movements(&app, &sale).await,
            vec![(0, "out".to_owned(), 1_200_000)]
        );
        assert_eq!(
            stock(&app, &token, &laptop).await,
            ("1".to_owned(), 1_250_000)
        );
        assert_eq!(
            stock(&app, &token, &cable).await,
            ("187.5".to_owned(), 520_312)
        );
        let receivable = item_of(&app, &token, "receivable", &sale).await;
        assert_eq!(item_state(&receivable), (3_132_000, 3_132_000, 432_000));

        let collection = created(
            &app,
            "/collections",
            &token,
            "operation",
            &json!({
                "date": "2025-01-15",
                "money_account_id": bank,
                "amount": 870_000,
                "allocations": [{ "open_item_id": id(&receivable), "amount": 870_000 }],
            }),
        )
        .await;
        assert_eq!(collection["kind"], "collection", "{}", app.engine);
        assert_nets(
            &app,
            &collection,
            &[
                ("money", 870_000),
                ("accounts_receivable", -870_000),
                ("vat_output_pending", 120_000),
                ("vat_output_collected", -120_000),
            ],
        );
        assert_eq!(collection["settlements"][0]["carrying_base"], 870_000);
        assert_eq!(collection["settlements"][0]["paid_base"], 870_000);
        assert_eq!(collection["settlements"][0]["vat_base"], 120_000);
        let partly_collected = item_of(&app, &token, "receivable", &sale).await;
        assert_eq!(
            item_state(&partly_collected),
            (2_262_000, 2_262_000, 312_000)
        );

        let customer_return = created(
            &app,
            "/customer-returns",
            &token,
            "operation",
            &json!({
                "date": "2025-01-20",
                "sale_id": sale["id"],
                "lines": [{ "source_line_no": 0, "quantity": "1", "serials": ["LT-1001"] }],
            }),
        )
        .await;
        assert_eq!(customer_return["kind"], "customer_return", "{}", app.engine);
        assert_eq!(customer_return["related_id"], sale["id"]);
        assert_eq!(customer_return["lines"][0]["total"], 2_088_000);
        assert_eq!(customer_return["lines"][0]["cost_base"], 1_200_000);
        assert_nets(
            &app,
            &customer_return,
            &[
                ("revenue", 1_800_000),
                ("inventory", 1_200_000),
                ("cost_of_sales", -1_200_000),
                ("accounts_receivable", -2_088_000),
                ("vat_output_pending", 288_000),
            ],
        );
        assert_eq!(
            serial_movements(&app, &customer_return).await,
            vec![(0, "in".to_owned(), 1_200_000)]
        );
        let mut serials = serial_statuses(&app, &token, &laptop).await;
        serials.sort();
        assert_eq!(
            serials,
            vec![
                ("LT-1001".to_owned(), "in_stock".to_owned()),
                ("LT-1002".to_owned(), "in_stock".to_owned()),
            ],
            "{}",
            app.engine
        );
        assert_eq!(
            stock(&app, &token, &laptop).await,
            ("2".to_owned(), 2_450_000)
        );
        let after_return = item_of(&app, &token, "receivable", &sale).await;
        assert_eq!(item_state(&after_return), (174_000, 174_000, 24_000));

        let rent_expense = created(
            &app,
            "/expenses",
            &token,
            "operation",
            &json!({
                "date": "2025-01-25",
                "contact_id": landlord,
                "currency": "MXN",
                "payment": { "type": "credit", "due_date": "2025-02-10" },
                "lines": [{
                    "category_id": rent, "description": "January rent",
                    "subtotal": 1_000_000, "tax": vat16(),
                }],
            }),
        )
        .await;
        assert_nets(
            &app,
            &rent_expense,
            &[
                ("operating_expenses", 1_000_000),
                ("vat_input_pending", 160_000),
                ("accounts_payable", -1_160_000),
            ],
        );
        let rent_payable = item_of(&app, &token, "payable", &rent_expense).await;
        assert_eq!(item_state(&rent_payable), (1_160_000, 1_160_000, 160_000));

        let cash_expense = created(
            &app,
            "/expenses",
            &token,
            "operation",
            &json!({
                "date": "2025-01-25",
                "currency": "MXN",
                "payment": { "type": "cash", "money_account_id": cash },
                "lines": [{
                    "category_id": office, "description": "Printer paper",
                    "subtotal": 50_000, "tax": vat16(),
                }],
            }),
        )
        .await;
        assert_nets(
            &app,
            &cash_expense,
            &[
                ("operating_expenses", 50_000),
                ("vat_input_paid", 8_000),
                ("money", -58_000),
            ],
        );
        assert_eq!(cash_expense["movements"][0]["money_account_id"], cash);
        assert_eq!(cash_expense["movements"][0]["amount"], -58_000);
        let cash_payable = item_of(&app, &token, "payable", &cash_expense).await;
        assert_eq!(item_state(&cash_payable), (0, 0, 0));

        let asset_purchase = created(
            &app,
            "/fixed-assets",
            &token,
            "operation",
            &json!({
                "date": "2025-01-28",
                "contact_id": supplier,
                "currency": "MXN",
                "payment": { "type": "credit", "due_date": "2025-02-15" },
                "name": "POS computer",
                "category": "computer",
                "subtotal": 1_500_000,
                "tax": vat16(),
                "in_service_date": "2025-01-28",
            }),
        )
        .await;
        assert_eq!(asset_purchase["kind"], "asset_purchase", "{}", app.engine);
        assert_nets(
            &app,
            &asset_purchase,
            &[
                ("fixed_assets", 1_500_000),
                ("vat_input_pending", 240_000),
                ("accounts_payable", -1_740_000),
            ],
        );
        let asset_payable = item_of(&app, &token, "payable", &asset_purchase).await;
        assert_eq!(item_state(&asset_payable), (1_740_000, 1_740_000, 240_000));

        let (status, closed) = post(
            &app,
            "/periods/close",
            &token,
            &json!({ "through": "2025-01-31" }),
        )
        .await;
        assert_eq!(status, 200, "{}: {closed}", app.engine);
        assert_eq!(closed["closed_through"], "2025-01-31");
        let depreciation_ids = closed["depreciation_operations"].as_array().unwrap();
        assert_eq!(depreciation_ids.len(), 1, "{}", app.engine);
        let (status, body) = get(
            &app,
            &format!("/operations/{}", depreciation_ids[0].as_str().unwrap()),
            &token,
        )
        .await;
        assert_eq!(status, 200, "{}: {body}", app.engine);
        let depreciation = &body["operation"];
        assert_eq!(depreciation["kind"], "depreciation");
        assert_eq!(depreciation["date"], "2025-01-31");
        assert_eq!(depreciation["related_id"], opening["id"]);
        assert_nets(
            &app,
            depreciation,
            &[
                ("depreciation", 625_000),
                ("accumulated_depreciation", -625_000),
            ],
        );
        let (_, settings) = get(&app, "/settings", &token).await;
        assert_eq!(settings["closed_through"], "2025-01-31");
        let (_, assets) = get(&app, "/fixed-assets", &token).await;
        let assets = assets["fixed_assets"].as_array().unwrap().clone();
        assert_eq!(assets.len(), 2, "{}", app.engine);
        let van = assets.iter().find(|a| a["name"] == "Delivery van").unwrap();
        assert_eq!(van["accumulated_base"], 8_125_000);
        assert_eq!(van["book_value_base"], 21_875_000);
        assert_eq!(van["depreciated_through"], "2025-01-31");
        let pos = assets.iter().find(|a| a["name"] == "POS computer").unwrap();
        assert_eq!(pos["accumulated_base"], 0);
        assert_eq!(pos["book_value_base"], 1_500_000);
        assert_eq!(pos["depreciated_through"], Value::Null);

        let before_refusal = snapshot(&app, &token).await;
        for date in ["2025-01-20", "2025-01-31", "2025-01-02"] {
            let late_sale = json!({
                "date": date,
                "contact_id": customer,
                "currency": "MXN",
                "payment": { "type": "credit" },
                "lines": [{
                    "product_id": cable, "quantity": "1", "unit_price": 8_000, "tax": vat16(),
                }],
            });
            assert_error(
                &app,
                post(&app, "/sales", &token, &late_sale).await,
                409,
                "period_closed",
            );
        }
        assert_eq!(snapshot(&app, &token).await, before_refusal);

        let (count, sums) = entry_sums(&app, &token).await;
        assert_eq!(count, 10, "{}", app.engine);
        let kinds: Vec<String> = operations(&app, &token)
            .await
            .iter()
            .map(|operation| operation["kind"].as_str().unwrap().to_owned())
            .collect();
        for (kind, expected) in [
            ("opening", 1),
            ("purchase", 1),
            ("payment", 1),
            ("sale", 1),
            ("collection", 1),
            ("customer_return", 1),
            ("expense", 2),
            ("asset_purchase", 1),
            ("depreciation", 1),
        ] {
            assert_eq!(
                kinds.iter().filter(|found| *found == kind).count(),
                expected,
                "{} {kind}",
                app.engine
            );
        }

        let expected_ledger = [
            (SystemAccount::Inventory, 2_970_312),
            (SystemAccount::AccountsReceivable, 290_000),
            (SystemAccount::AccountsPayable, -3_132_000),
            (SystemAccount::VatOutputPending, -40_000),
            (SystemAccount::VatOutputCollected, -120_000),
            (SystemAccount::VatInputPending, 432_000),
            (SystemAccount::VatInputPaid, 96_800),
            (SystemAccount::FixedAssets, 31_500_000),
            (SystemAccount::AccumulatedDepreciation, -8_125_000),
            (SystemAccount::OwnerEquity, 0),
            (SystemAccount::OpeningBalanceEquity, -77_850_000),
            (SystemAccount::Revenue, -900_000),
            (SystemAccount::CostOfSales, 1_034_688),
            (SystemAccount::Shrinkage, 0),
            (SystemAccount::OperatingExpenses, 1_050_000),
            (SystemAccount::Depreciation, 625_000),
            (SystemAccount::OtherIncome, 0),
            (SystemAccount::OtherExpenses, 0),
            (SystemAccount::FxGain, 0),
            (SystemAccount::FxLoss, 6_960),
            (SystemAccount::IncomeTax, 0),
        ];
        assert_eq!(expected_ledger.len(), SystemAccount::ALL.len());
        let mut trial_balance = 0;
        for (account, expected) in expected_ledger {
            let balance = system_balance(&app, account).await;
            assert_eq!(balance, expected, "{} {account:?}", app.engine);
            assert_eq!(
                sums.get(account.key()).copied().unwrap_or(0),
                balance,
                "{} entries of {account:?}",
                app.engine
            );
            trial_balance += balance;
        }

        let money = money_balances(&app, &token).await;
        assert_eq!(money.len(), 2);
        for (account_id, expected) in [(&bank, 50_219_240), (&cash, 1_942_000)] {
            let ledger = money_balance(&app, account_id).await;
            assert_eq!(ledger, expected, "{} {account_id}", app.engine);
            assert_eq!(
                money[account_id],
                (expected, expected),
                "{} {account_id}",
                app.engine
            );
            assert_eq!(
                sums[&format!("money:{account_id}")],
                ledger,
                "{} entries of {account_id}",
                app.engine
            );
            trial_balance += ledger;
        }
        assert_eq!(trial_balance, 0, "{}", app.engine);

        let receivables = open_items(&app, &token, "receivable", true).await;
        assert_eq!(receivables.len(), 2, "{}", app.engine);
        let payables = open_items(&app, &token, "payable", true).await;
        assert_eq!(payables.len(), 3, "{}", app.engine);
        let all_receivables = open_items(&app, &token, "receivable", false).await;
        let all_payables = open_items(&app, &token, "payable", false).await;
        assert_eq!(sum_of(&receivables, "outstanding_base"), 290_000);
        assert_eq!(
            sum_of(&all_receivables, "outstanding_base"),
            sum_of(&receivables, "outstanding_base")
        );
        assert_eq!(sum_of(&payables, "outstanding_base"), 3_132_000);
        assert_eq!(
            sum_of(&all_payables, "outstanding_base"),
            sum_of(&payables, "outstanding_base")
        );
        assert_eq!(
            system_balance(&app, SystemAccount::AccountsReceivable).await,
            sum_of(&receivables, "outstanding_base"),
            "{}",
            app.engine
        );
        assert_eq!(
            system_balance(&app, SystemAccount::AccountsPayable).await,
            -sum_of(&payables, "outstanding_base"),
            "{}",
            app.engine
        );
        assert_eq!(
            system_balance(&app, SystemAccount::VatOutputPending).await,
            -sum_of(&receivables, "vat_pending_base"),
            "{}",
            app.engine
        );
        assert_eq!(
            system_balance(&app, SystemAccount::VatInputPending).await,
            sum_of(&payables, "vat_pending_base"),
            "{}",
            app.engine
        );

        let (_, products) = get(&app, "/products", &token).await;
        let products = products["products"].as_array().unwrap().clone();
        assert_eq!(
            system_balance(&app, SystemAccount::Inventory).await,
            sum_of(&products, "stock_value_base"),
            "{}",
            app.engine
        );
        assert_eq!(sum_of(&products, "stock_value_base"), 2_970_312);

        assert_eq!(
            system_balance(&app, SystemAccount::FixedAssets).await,
            sum_of(&assets, "cost_base"),
            "{}",
            app.engine
        );
        assert_eq!(
            -system_balance(&app, SystemAccount::AccumulatedDepreciation).await,
            sum_of(&assets, "accumulated_base"),
            "{}",
            app.engine
        );
    }
}
