mod common;

use common::{TestApp, account, assert_error, created, engines, get, patch, post};
use serde_json::{Value, json};

const GHOST: &str = "00000000-0000-7000-8000-000000000000";

async fn balance(app: &TestApp, token: &str, account_id: &str) -> (i64, i64) {
    let (_, body) = get(app, "/money-accounts", token).await;
    let found = body["money_accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == account_id)
        .unwrap();
    (
        found["balance"].as_i64().unwrap(),
        found["balance_base"].as_i64().unwrap(),
    )
}

async fn snapshot(app: &TestApp, token: &str) -> Value {
    let (_, operations) = get(app, "/operations", token).await;
    let (_, accounts) = get(app, "/money-accounts", token).await;
    json!({ "operations": operations, "accounts": accounts })
}

fn leg(operation: &Value, account_id: &str) -> (i64, i64) {
    operation["entry"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|line| line["money_account_id"] == account_id)
        .fold((0, 0), |(debit, credit), line| {
            (
                debit + line["debit"].as_i64().unwrap(),
                credit + line["credit"].as_i64().unwrap(),
            )
        })
}

fn system_legs(operation: &Value) -> Vec<(String, i64, i64)> {
    operation["entry"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|line| line["account"] != "money")
        .map(|line| {
            (
                line["account"].as_str().unwrap().to_owned(),
                line["debit"].as_i64().unwrap(),
                line["credit"].as_i64().unwrap(),
            )
        })
        .collect()
}

fn movement(operation: &Value, account_id: &str) -> (i64, i64) {
    let found: Vec<&Value> = operation["movements"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|movement| movement["money_account_id"] == account_id)
        .collect();
    assert_eq!(found.len(), 1);
    (
        found[0]["amount"].as_i64().unwrap(),
        found[0]["amount_base"].as_i64().unwrap(),
    )
}

fn transfer(from: &str, to: &str, sent: i64, received: Option<i64>, rate: Option<&str>) -> Value {
    let mut body = json!({
        "date": "2027-03-01",
        "from_account_id": from,
        "to_account_id": to,
        "amount_sent": sent,
    });
    if let Some(received) = received {
        body["amount_received"] = json!(received);
    }
    if let Some(rate) = rate {
        body["rate"] = json!(rate);
    }
    body
}

fn owner(account_id: &str, amount: i64, rate: Option<&str>) -> Value {
    let mut body = json!({
        "date": "2027-03-02",
        "money_account_id": account_id,
        "amount": amount,
    });
    if let Some(rate) = rate {
        body["rate"] = json!(rate);
    }
    body
}

fn assert_message(app: &TestApp, response: (u16, Value), message: &str) {
    assert_eq!(response.0, 422, "{}: {}", app.engine, response.1);
    assert_eq!(response.1["code"], "validation_error", "{}", app.engine);
    assert_eq!(response.1["message"], message, "{}", app.engine);
}

#[tokio::test]
async fn mxn_transfer_moves_balance() {
    for app in engines().await {
        let token = app.bookkeeper_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let mut body = transfer(&cash, &bank, 100_000, None, None);
        body["memo"] = json!("  Deposito de la caja  ");
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            json!([{
                "code": "negative_balance",
                "message": "money account Caja is at -1000.00 MXN",
                "money_account_id": cash,
            }])
        );
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "transfer");
        assert_eq!(operation["status"], "active");
        assert_eq!(operation["date"], "2027-03-01");
        assert_eq!(operation["memo"], "Deposito de la caja");
        assert_eq!(operation["contact_id"], Value::Null);
        assert_eq!(operation["currency"], "MXN");
        assert_eq!(operation["rate"], Value::Null);
        assert_eq!(operation["lines"], json!([]));
        assert_eq!(operation["settlements"], json!([]));
        assert_eq!(operation["entry"]["lines"].as_array().unwrap().len(), 2);
        assert_eq!(leg(operation, &bank), (100_000, 0), "{}", app.engine);
        assert_eq!(leg(operation, &cash), (0, 100_000));
        assert_eq!(system_legs(operation), vec![]);
        assert_eq!(operation["movements"].as_array().unwrap().len(), 2);
        assert_eq!(movement(operation, &cash), (-100_000, -100_000));
        assert_eq!(movement(operation, &bank), (100_000, 100_000));
        assert_eq!(balance(&app, &token, &cash).await, (-100_000, -100_000));
        assert_eq!(balance(&app, &token, &bank).await, (100_000, 100_000));

        let back = transfer(&bank, &cash, 40_000, None, None);
        let second = created(&app, "/transfers", &token, "operation", &back).await;
        assert_eq!(movement(&second, &bank), (-40_000, -40_000));
        assert_eq!(movement(&second, &cash), (40_000, 40_000));
        assert_eq!(balance(&app, &token, &cash).await, (-60_000, -60_000));
        assert_eq!(balance(&app, &token, &bank).await, (60_000, 60_000));

        let (status, listed) = get(&app, "/operations?kind=transfer", &token).await;
        assert_eq!(status, 200, "{}: {listed}", app.engine);
        assert_eq!(listed["operations"].as_array().unwrap().len(), 2);
        let (status, fetched) = get(
            &app,
            &format!("/operations/{}", operation["id"].as_str().unwrap()),
            &token,
        )
        .await;
        assert_eq!(status, 200, "{}: {fetched}", app.engine);
        assert_eq!(fetched["operation"]["kind"], "transfer");
    }
}

#[tokio::test]
async fn usd_to_mxn_transfer_records_both_amounts() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let pesos = account(&app, &token, "Banco MXN", "MXN").await;
        let body = transfer(&dollars, &pesos, 100_000, Some(1_750_000), None);
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["kind"], "transfer");
        assert_eq!(operation["currency"], "USD");
        assert_eq!(operation["rate"], Value::Null);
        assert_eq!(leg(operation, &pesos), (1_750_000, 0), "{}", app.engine);
        assert_eq!(leg(operation, &dollars), (0, 1_750_000));
        assert_eq!(system_legs(operation), vec![]);
        assert_eq!(movement(operation, &dollars), (-100_000, -1_750_000));
        assert_eq!(movement(operation, &pesos), (1_750_000, 1_750_000));
        assert_eq!(
            balance(&app, &token, &dollars).await,
            (-100_000, -1_750_000)
        );
        assert_eq!(balance(&app, &token, &pesos).await, (1_750_000, 1_750_000));
    }
}

#[tokio::test]
async fn usd_to_mxn_transfer_is_worth_what_the_peso_account_receives() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let pesos = account(&app, &token, "Banco MXN", "MXN").await;
        let body = transfer(&dollars, &pesos, 40_000, Some(695_200), None);
        let operation = created(&app, "/transfers", &token, "operation", &body).await;
        assert_eq!(operation["rate"], Value::Null);
        assert_eq!(leg(&operation, &pesos), (695_200, 0), "{}", app.engine);
        assert_eq!(leg(&operation, &dollars), (0, 695_200));
        assert_eq!(system_legs(&operation), vec![]);
        assert_eq!(movement(&operation, &dollars), (-40_000, -695_200));
        assert_eq!(movement(&operation, &pesos), (695_200, 695_200));
        assert_eq!(balance(&app, &token, &pesos).await, (695_200, 695_200));
        assert_eq!(balance(&app, &token, &dollars).await, (-40_000, -695_200));

        let body = transfer(&dollars, &pesos, 60_000, Some(1_050_000), None);
        created(&app, "/transfers", &token, "operation", &body).await;
        let (peso_balance, peso_base) = balance(&app, &token, &pesos).await;
        assert_eq!(peso_balance, 1_745_200, "{}", app.engine);
        assert_eq!(peso_balance, peso_base);
        assert_eq!(
            balance(&app, &token, &dollars).await,
            (-100_000, -1_745_200)
        );
    }
}

#[tokio::test]
async fn mxn_to_usd_transfer_values_both_legs_in_base() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let pesos = account(&app, &token, "Banco MXN", "MXN").await;
        let body = transfer(&pesos, &dollars, 1_750_000, Some(100_000), None);
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["currency"], "MXN");
        assert_eq!(operation["rate"], Value::Null);
        assert_eq!(leg(operation, &dollars), (1_750_000, 0), "{}", app.engine);
        assert_eq!(leg(operation, &pesos), (0, 1_750_000));
        assert_eq!(system_legs(operation), vec![]);
        assert_eq!(movement(operation, &pesos), (-1_750_000, -1_750_000));
        assert_eq!(movement(operation, &dollars), (100_000, 1_750_000));
        assert_eq!(
            balance(&app, &token, &pesos).await,
            (-1_750_000, -1_750_000)
        );
        assert_eq!(balance(&app, &token, &dollars).await, (100_000, 1_750_000));
    }
}

#[tokio::test]
async fn usd_to_eur_transfer_uses_the_sending_rate() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let euros = account(&app, &token, "Banco EUR", "EUR").await;
        let body = transfer(&dollars, &euros, 50_000, Some(42_000), Some("17"));
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        let operation = &response["operation"];
        assert_eq!(operation["currency"], "USD");
        assert_eq!(operation["rate"], "17.000000");
        assert_eq!(leg(operation, &euros), (850_000, 0), "{}", app.engine);
        assert_eq!(leg(operation, &dollars), (0, 850_000));
        assert_eq!(movement(operation, &dollars), (-50_000, -850_000));
        assert_eq!(movement(operation, &euros), (42_000, 850_000));
        assert_eq!(balance(&app, &token, &euros).await, (42_000, 850_000));
    }
}

#[tokio::test]
async fn owner_contribution_and_withdrawal_hit_equity() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;

        let mut body = owner(&cash, 500_000, None);
        body["memo"] = json!("Capital inicial");
        let (status, response) = post(&app, "/owner-contributions", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]));
        let contribution = &response["operation"];
        assert_eq!(contribution["kind"], "owner_contribution");
        assert_eq!(contribution["date"], "2027-03-02");
        assert_eq!(contribution["memo"], "Capital inicial");
        assert_eq!(contribution["currency"], "MXN");
        assert_eq!(contribution["rate"], Value::Null);
        assert_eq!(contribution["lines"], json!([]));
        assert_eq!(contribution["settlements"], json!([]));
        assert_eq!(contribution["entry"]["lines"].as_array().unwrap().len(), 2);
        assert_eq!(leg(contribution, &cash), (500_000, 0), "{}", app.engine);
        assert_eq!(
            system_legs(contribution),
            vec![("owner_equity".to_owned(), 0, 500_000)]
        );
        assert_eq!(contribution["movements"].as_array().unwrap().len(), 1);
        assert_eq!(movement(contribution, &cash), (500_000, 500_000));
        assert_eq!(balance(&app, &token, &cash).await, (500_000, 500_000));

        let body = owner(&cash, 120_000, None);
        let withdrawal = created(&app, "/owner-withdrawals", &token, "operation", &body).await;
        assert_eq!(withdrawal["kind"], "owner_withdrawal");
        assert_eq!(leg(&withdrawal, &cash), (0, 120_000), "{}", app.engine);
        assert_eq!(
            system_legs(&withdrawal),
            vec![("owner_equity".to_owned(), 120_000, 0)]
        );
        assert_eq!(movement(&withdrawal, &cash), (-120_000, -120_000));
        assert_eq!(balance(&app, &token, &cash).await, (380_000, 380_000));

        let body = owner(&dollars, 10_000, Some("17.25"));
        let usd_in = created(&app, "/owner-contributions", &token, "operation", &body).await;
        assert_eq!(usd_in["currency"], "USD");
        assert_eq!(usd_in["rate"], "17.250000");
        assert_eq!(leg(&usd_in, &dollars), (172_500, 0), "{}", app.engine);
        assert_eq!(
            system_legs(&usd_in),
            vec![("owner_equity".to_owned(), 0, 172_500)]
        );
        assert_eq!(movement(&usd_in, &dollars), (10_000, 172_500));

        let body = owner(&dollars, 4_000, Some("18"));
        let usd_out = created(&app, "/owner-withdrawals", &token, "operation", &body).await;
        assert_eq!(usd_out["rate"], "18.000000");
        assert_eq!(leg(&usd_out, &dollars), (0, 72_000), "{}", app.engine);
        assert_eq!(
            system_legs(&usd_out),
            vec![("owner_equity".to_owned(), 72_000, 0)]
        );
        assert_eq!(movement(&usd_out, &dollars), (-4_000, -72_000));
        assert_eq!(balance(&app, &token, &dollars).await, (6_000, 100_500));

        let (_, contributions) = get(&app, "/operations?kind=owner_contribution", &token).await;
        assert_eq!(contributions["operations"].as_array().unwrap().len(), 2);
        let (_, withdrawals) = get(&app, "/operations?kind=owner_withdrawal", &token).await;
        assert_eq!(withdrawals["operations"].as_array().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn same_account_rejected() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let before = snapshot(&app, &token).await;
        let body = transfer(&cash, &cash, 1_000, None, None);
        assert_message(
            &app,
            post(&app, "/transfers", &token, &body).await,
            "from_account_id and to_account_id must be different accounts",
        );
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
    }
}

#[tokio::test]
async fn invalid_requests_write_nothing() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let euros = account(&app, &token, "Banco EUR", "EUR").await;
        let retired = account(&app, &token, "Vieja", "MXN").await;
        let (status, _) = patch(
            &app,
            &format!("/money-accounts/{retired}"),
            &token,
            &json!({ "active": false }),
        )
        .await;
        assert_eq!(status, 200, "{}", app.engine);
        let before = snapshot(&app, &token).await;

        let with = |mut body: Value, key: &str, value: Value| {
            body[key] = value;
            body
        };
        let peso_transfer = || transfer(&cash, &bank, 1_000, None, None);
        let transfers = [
            (
                transfer(&cash, &bank, 0, None, None),
                "amount_sent must be greater than zero",
            ),
            (
                transfer(&cash, &bank, -5, None, None),
                "amount_sent must be greater than zero",
            ),
            (
                transfer(&dollars, &cash, 1_000, Some(0), Some("17")),
                "amount_received must be greater than zero",
            ),
            (
                with(peso_transfer(), "memo", json!("x".repeat(501))),
                "memo must be at most 500 characters",
            ),
            (
                with(peso_transfer(), "memo", json!("bad\nmemo")),
                "memo must not contain control characters",
            ),
            (
                with(peso_transfer(), "rate", json!("abc")),
                "rate must be a positive decimal number with at most 6 decimals",
            ),
            (
                with(peso_transfer(), "rate", json!("17")),
                "rate must be left out when the money account is in the base currency",
            ),
            (
                transfer(&dollars, &euros, 1_000, Some(900), None),
                "rate is required when the money account is not in the base currency",
            ),
            (
                transfer(&dollars, &cash, 1_000, Some(17_000), Some("17")),
                "rate must be left out when the receiving account is in the base currency",
            ),
            (
                transfer(&cash, &dollars, 17_000, Some(1_000), Some("17")),
                "rate must be left out when the money account is in the base currency",
            ),
            (
                with(peso_transfer(), "from_account_id", json!(GHOST)),
                "from_account_id does not exist",
            ),
            (
                with(peso_transfer(), "to_account_id", json!(GHOST)),
                "to_account_id does not exist",
            ),
            (
                with(peso_transfer(), "from_account_id", json!(retired)),
                "from_account_id must be an active money account",
            ),
            (
                with(peso_transfer(), "to_account_id", json!(retired)),
                "to_account_id must be an active money account",
            ),
            (
                transfer(&cash, &dollars, 17_000, None, None),
                "amount_received is required when the accounts are in different currencies",
            ),
            (
                transfer(&cash, &bank, 1_000, Some(1_000), None),
                "amount_received must be left out when both accounts share a currency",
            ),
            (
                transfer(&dollars, &euros, 1, Some(1), Some("0.000001")),
                "the amount is worth less than one minor unit of the base currency",
            ),
            (
                transfer(&dollars, &euros, i64::MAX, Some(1), Some("17")),
                "amount out of range",
            ),
        ];
        for (body, message) in transfers {
            assert_message(&app, post(&app, "/transfers", &token, &body).await, message);
        }

        let peso_owner = || owner(&cash, 1_000, None);
        let owners = [
            (owner(&cash, 0, None), "amount must be greater than zero"),
            (owner(&cash, -5, None), "amount must be greater than zero"),
            (
                with(peso_owner(), "memo", json!("x".repeat(501))),
                "memo must be at most 500 characters",
            ),
            (
                with(peso_owner(), "rate", json!("abc")),
                "rate must be a positive decimal number with at most 6 decimals",
            ),
            (
                with(peso_owner(), "rate", json!("17")),
                "rate must be left out when the money account is in the base currency",
            ),
            (
                owner(&dollars, 1_000, None),
                "rate is required when the money account is not in the base currency",
            ),
            (
                with(peso_owner(), "money_account_id", json!(GHOST)),
                "money_account_id does not exist",
            ),
            (
                with(peso_owner(), "money_account_id", json!(retired)),
                "money_account_id must be an active money account",
            ),
            (
                owner(&dollars, 1, Some("0.000001")),
                "the amount is worth less than one minor unit of the base currency",
            ),
        ];
        for path in ["/owner-contributions", "/owner-withdrawals"] {
            for (body, message) in &owners {
                assert_message(&app, post(&app, path, &token, body).await, message);
            }
        }

        let mut unknown = peso_transfer();
        unknown["extra"] = json!(1);
        assert_error(
            &app,
            post(&app, "/transfers", &token, &unknown).await,
            422,
            "validation_error",
        );
        let mut unknown = peso_owner();
        unknown["extra"] = json!(1);
        let mut no_date = peso_owner();
        no_date.as_object_mut().unwrap().remove("date");
        let mut no_account = peso_transfer();
        no_account.as_object_mut().unwrap().remove("to_account_id");
        for (path, body) in [
            ("/owner-contributions", &unknown),
            ("/owner-withdrawals", &no_date),
            ("/transfers", &no_account),
        ] {
            assert_error(
                &app,
                post(&app, path, &token, body).await,
                422,
                "validation_error",
            );
        }
        assert_eq!(snapshot(&app, &token).await, before, "{}", app.engine);
    }
}

#[tokio::test]
async fn viewer_cannot_move_money() {
    for app in engines().await {
        let owner_token = app.owner_token().await;
        let cash = account(&app, &owner_token, "Caja", "MXN").await;
        let bank = account(&app, &owner_token, "Banco", "MXN").await;
        let viewer = app.viewer_token().await;
        let before = snapshot(&app, &owner_token).await;
        let transfer_body = transfer(&cash, &bank, 1_000, None, None);
        let owner_body = owner(&cash, 1_000, None);
        for (path, body) in [
            ("/transfers", &transfer_body),
            ("/owner-contributions", &owner_body),
            ("/owner-withdrawals", &owner_body),
        ] {
            assert_error(
                &app,
                post(&app, path, &viewer, body).await,
                403,
                "forbidden",
            );
            assert_error(
                &app,
                post(&app, path, &viewer, &json!({})).await,
                403,
                "forbidden",
            );
            let anonymous = app
                .client
                .post(app.url(&format!("/api/v1{path}")))
                .json(body)
                .send()
                .await
                .unwrap();
            assert_eq!(anonymous.status().as_u16(), 401, "{}", app.engine);
        }
        assert_eq!(snapshot(&app, &owner_token).await, before, "{}", app.engine);
    }
}

#[tokio::test]
async fn withdrawal_below_zero_warns() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        created(
            &app,
            "/owner-contributions",
            &token,
            "operation",
            &owner(&cash, 10_000, None),
        )
        .await;
        let (status, response) = post(
            &app,
            "/owner-withdrawals",
            &token,
            &owner(&cash, 15_000, None),
        )
        .await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            json!([{
                "code": "negative_balance",
                "message": "money account Caja is at -50.00 MXN",
                "money_account_id": cash,
            }]),
            "{}",
            app.engine
        );
        assert_eq!(balance(&app, &token, &cash).await, (-5_000, -5_000));
    }
}

#[tokio::test]
async fn transfer_below_zero_warns_only_for_the_source() {
    for app in engines().await {
        let token = app.owner_token().await;
        let cash = account(&app, &token, "Caja", "MXN").await;
        let bank = account(&app, &token, "Banco", "MXN").await;
        created(
            &app,
            "/owner-contributions",
            &token,
            "operation",
            &owner(&cash, 10_000, None),
        )
        .await;
        let (status, response) = post(
            &app,
            "/owner-withdrawals",
            &token,
            &owner(&bank, 50_000, None),
        )
        .await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"][0]["money_account_id"], bank);
        let body = transfer(&cash, &bank, 30_000, None, None);
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            json!([{
                "code": "negative_balance",
                "message": "money account Caja is at -200.00 MXN",
                "money_account_id": cash,
            }]),
            "{}",
            app.engine
        );
        assert_eq!(balance(&app, &token, &cash).await, (-20_000, -20_000));
        assert_eq!(balance(&app, &token, &bank).await, (-20_000, -20_000));
    }
}

fn dated(mut body: Value, date: &str) -> Value {
    body["date"] = json!(date);
    body
}

async fn fund(app: &TestApp, token: &str, account_id: &str, amount: i64, rate: Option<&str>) {
    let body = dated(owner(account_id, amount, rate), "2027-02-20");
    created(app, "/owner-contributions", token, "operation", &body).await;
}

fn rate_deviation(message: &str) -> Value {
    json!([{ "code": "rate_deviation", "message": message }])
}

const TYPO_WARNING: &str = "the rate 1.700000 differs 90.00% from the last recorded rate 17.000000";

#[tokio::test]
async fn cross_currency_transfer_warns() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let pesos = account(&app, &token, "Banco MXN", "MXN").await;
        fund(&app, &token, &dollars, 200_000, Some("17")).await;
        fund(&app, &token, &pesos, 500_000, None).await;

        let body = transfer(&dollars, &pesos, 100_000, Some(170_000), None);
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            rate_deviation(TYPO_WARNING),
            "{}",
            app.engine
        );
        assert_eq!(movement(&response["operation"], &pesos), (170_000, 170_000));

        let body = transfer(&pesos, &dollars, 170_000, Some(100_000), None);
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            rate_deviation(TYPO_WARNING),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn cross_currency_transfer_at_a_normal_rate_has_no_warning() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let pesos = account(&app, &token, "Banco MXN", "MXN").await;
        fund(&app, &token, &dollars, 200_000, Some("17")).await;
        fund(&app, &token, &pesos, 2_000_000, None).await;

        let body = transfer(&dollars, &pesos, 100_000, Some(1_750_000), None);
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]), "{}", app.engine);

        let body = transfer(&pesos, &dollars, 1_700_000, Some(100_000), None);
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]), "{}", app.engine);
    }
}

#[tokio::test]
async fn transfer_between_two_foreign_accounts_warns_on_the_sending_rate() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let euros = account(&app, &token, "Banco EUR", "EUR").await;
        fund(&app, &token, &dollars, 200_000, Some("17")).await;

        let body = transfer(&dollars, &euros, 50_000, Some(42_000), Some("1.7"));
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(
            response["warnings"],
            rate_deviation(TYPO_WARNING),
            "{}",
            app.engine
        );
        assert_eq!(response["operation"]["rate"], "1.700000");
    }
}

#[tokio::test]
async fn transfer_without_a_recorded_rate_has_no_warning() {
    for app in engines().await {
        let token = app.owner_token().await;
        let dollars = account(&app, &token, "Banco USD", "USD").await;
        let pesos = account(&app, &token, "Banco MXN", "MXN").await;
        fund(&app, &token, &pesos, 500_000, None).await;

        let body = transfer(&pesos, &dollars, 170_000, Some(100_000), None);
        let (status, response) = post(&app, "/transfers", &token, &body).await;
        assert_eq!(status, 201, "{}: {response}", app.engine);
        assert_eq!(response["warnings"], json!([]), "{}", app.engine);
    }
}
