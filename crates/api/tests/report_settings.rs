mod common;

use common::{TestApp, assert_error, engines, get, patch};
use serde_json::{Value, json};

async fn settings(app: &TestApp, token: &str) -> Value {
    let (status, body) = get(app, "/settings", token).await;
    assert_eq!(status, 200, "{}: {body}", app.engine);
    body
}

async fn change(app: &TestApp, token: &str, body: Value) -> Value {
    let (status, shown) = patch(app, "/settings", token, &body).await;
    assert_eq!(status, 200, "{} {body}: {shown}", app.engine);
    shown
}

fn regime(regime: &str, rate_bp: Value, basis: Value) -> Value {
    json!({ "regime": regime, "rate_bp": rate_bp, "basis": basis })
}

#[tokio::test]
async fn defaults_are_january_none_spanish() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let viewer = app.viewer_token().await;
        for token in [&owner, &viewer] {
            let shown = settings(&app, token).await;
            assert_eq!(shown["fiscal_year_start_month"], 1, "{}", app.engine);
            assert_eq!(
                shown["tax_regime"],
                regime("none", Value::Null, Value::Null),
                "{}",
                app.engine
            );
            assert_eq!(shown["report_language"], "es", "{}", app.engine);
        }
    }
}

#[tokio::test]
async fn set_resico_on_mxn_business() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let shown = change(
            &app,
            &owner,
            json!({ "tax_regime": { "regime": "resico_pf" } }),
        )
        .await;
        let expected = regime("resico_pf", Value::Null, Value::Null);
        assert_eq!(shown["tax_regime"], expected, "{}", app.engine);
        assert_eq!(
            settings(&app, &owner).await["tax_regime"],
            expected,
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn resico_on_usd_business_422() {
    for app in engines().await {
        let owner = app.owner_token_with_base("USD").await;
        let (status, body) = patch(
            &app,
            "/settings",
            &owner,
            &json!({ "tax_regime": { "regime": "resico_pf" } }),
        )
        .await;
        assert_eq!(status, 422, "{}: {body}", app.engine);
        assert_eq!(body["code"], "validation_error", "{}", app.engine);
        assert_eq!(
            body["message"], "invalid tax regime: resico_pf requires MXN as the base currency",
            "{}",
            app.engine
        );
        assert_eq!(
            settings(&app, &owner).await["tax_regime"]["regime"],
            "none",
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn actividad_empresarial_without_rate_422() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let (status, body) = patch(
            &app,
            "/settings",
            &owner,
            &json!({ "tax_regime": { "regime": "actividad_empresarial" } }),
        )
        .await;
        assert_eq!(status, 422, "{}: {body}", app.engine);
        assert_eq!(body["code"], "validation_error", "{}", app.engine);
        assert_eq!(
            body["message"], "invalid tax regime: actividad_empresarial requires a rate",
            "{}",
            app.engine
        );

        let shown = change(
            &app,
            &owner,
            json!({ "tax_regime": { "regime": "actividad_empresarial", "rate_bp": 3500 } }),
        )
        .await;
        assert_eq!(
            shown["tax_regime"],
            regime(
                "actividad_empresarial",
                json!(3500),
                json!("operating_profit")
            ),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn persona_moral_defaults_to_30_percent() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let shown = change(
            &app,
            &owner,
            json!({ "tax_regime": { "regime": "persona_moral_general" } }),
        )
        .await;
        let expected = regime(
            "persona_moral_general",
            json!(3000),
            json!("operating_profit"),
        );
        assert_eq!(shown["tax_regime"], expected, "{}", app.engine);
        assert_eq!(
            settings(&app, &owner).await["tax_regime"],
            expected,
            "{}",
            app.engine
        );

        let shown = change(
            &app,
            &owner,
            json!({ "tax_regime": { "regime": "persona_moral_general", "rate_bp": 2500 } }),
        )
        .await;
        assert_eq!(shown["tax_regime"]["rate_bp"], 2500, "{}", app.engine);

        let response = patch(
            &app,
            "/settings",
            &owner,
            &json!({ "tax_regime": { "regime": "persona_moral_general", "basis": "income" } }),
        )
        .await;
        assert_error(&app, response, 422, "validation_error");
    }
}

#[tokio::test]
async fn custom_needs_rate_and_basis() {
    for app in engines().await {
        let owner = app.owner_token().await;
        for body in [
            json!({ "regime": "custom" }),
            json!({ "regime": "custom", "rate_bp": 1500 }),
            json!({ "regime": "custom", "basis": "income" }),
            json!({ "regime": "custom", "rate_bp": 0, "basis": "income" }),
            json!({ "regime": "custom", "rate_bp": 10_001, "basis": "income" }),
        ] {
            let response = patch(&app, "/settings", &owner, &json!({ "tax_regime": body })).await;
            assert_error(&app, response, 422, "validation_error");
        }
        assert_eq!(
            settings(&app, &owner).await["tax_regime"]["regime"],
            "none",
            "{}",
            app.engine
        );

        let shown = change(
            &app,
            &owner,
            json!({ "tax_regime": { "regime": "custom", "rate_bp": 1500, "basis": "income" } }),
        )
        .await;
        assert_eq!(
            shown["tax_regime"],
            regime("custom", json!(1500), json!("income")),
            "{}",
            app.engine
        );
        let shown = change(
            &app,
            &owner,
            json!({ "tax_regime": { "regime": "custom", "rate_bp": 10_000, "basis": "operating_profit" } }),
        )
        .await;
        assert_eq!(
            shown["tax_regime"],
            regime("custom", json!(10_000), json!("operating_profit")),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn fiscal_start_13_422() {
    for app in engines().await {
        let owner = app.owner_token().await;
        for month in [json!(0), json!(13), json!(-1), json!(1.5), json!("4")] {
            let response = patch(
                &app,
                "/settings",
                &owner,
                &json!({ "fiscal_year_start_month": month }),
            )
            .await;
            assert_error(&app, response, 422, "validation_error");
        }
        assert_eq!(
            settings(&app, &owner).await["fiscal_year_start_month"],
            1,
            "{}",
            app.engine
        );
        for month in [1, 4, 12] {
            let shown = change(&app, &owner, json!({ "fiscal_year_start_month": month })).await;
            assert_eq!(shown["fiscal_year_start_month"], month, "{}", app.engine);
        }
    }
}

#[tokio::test]
async fn bookkeeper_cannot_change_regime_403() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        let before = settings(&app, &owner).await;
        for token in [&bookkeeper, &viewer] {
            for body in [
                json!({ "tax_regime": { "regime": "resico_pf" } }),
                json!({ "fiscal_year_start_month": 4 }),
                json!({ "report_language": "en" }),
            ] {
                let response = patch(&app, "/settings", token, &body).await;
                assert_error(&app, response, 403, "forbidden");
            }
        }
        assert_eq!(settings(&app, &owner).await, before, "{}", app.engine);
    }
}

#[tokio::test]
async fn report_language_is_es_or_en() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let shown = change(&app, &owner, json!({ "report_language": "en" })).await;
        assert_eq!(shown["report_language"], "en", "{}", app.engine);
        assert_eq!(
            settings(&app, &owner).await["report_language"],
            "en",
            "{}",
            app.engine
        );
        for language in [json!("fr"), json!("EN"), json!(" en"), json!(""), json!(1)] {
            let response = patch(
                &app,
                "/settings",
                &owner,
                &json!({ "report_language": language }),
            )
            .await;
            assert_error(&app, response, 422, "validation_error");
        }
        let shown = change(&app, &owner, json!({ "report_language": "es" })).await;
        assert_eq!(shown["report_language"], "es", "{}", app.engine);
    }
}

#[tokio::test]
async fn unknown_regimes_and_stray_fields_422() {
    for app in engines().await {
        let owner = app.owner_token().await;
        for body in [
            json!({ "tax_regime": { "regime": "resico" } }),
            json!({ "tax_regime": { "regime": "none", "rate_bp": 100 } }),
            json!({ "tax_regime": { "regime": "none", "basis": "income" } }),
            json!({ "tax_regime": { "regime": "resico_pf", "rate_bp": 100 } }),
            json!({ "tax_regime": { "regime": "custom", "rate_bp": 100, "basis": "revenue" } }),
            json!({ "tax_regime": { "regime": "none", "extra": true } }),
            json!({ "tax_regime": { "rate_bp": 100 } }),
            json!({ "tax_regime": "none" }),
            json!({ "tax_regime": { "regime": "custom", "rate_bp": -5, "basis": "income" } }),
            json!({ "tax_regime": { "regime": "custom", "rate_bp": 5_000_000_000_i64, "basis": "income" } }),
        ] {
            let response = patch(&app, "/settings", &owner, &body).await;
            assert_error(&app, response, 422, "validation_error");
        }
        assert_eq!(
            settings(&app, &owner).await["tax_regime"],
            regime("none", Value::Null, Value::Null),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn a_regime_can_be_read_and_sent_back() {
    for app in engines().await {
        let owner = app.owner_token().await;
        for sent in [
            json!({ "regime": "resico_pf" }),
            json!({ "regime": "actividad_empresarial", "rate_bp": 3000 }),
            json!({ "regime": "persona_moral_general" }),
            json!({ "regime": "custom", "rate_bp": 1234, "basis": "income" }),
            json!({ "regime": "none" }),
        ] {
            let stored = change(&app, &owner, json!({ "tax_regime": sent })).await;
            let echoed = change(
                &app,
                &owner,
                json!({ "tax_regime": stored["tax_regime"].clone() }),
            )
            .await;
            assert_eq!(echoed, stored, "{} {sent}", app.engine);
            assert_eq!(settings(&app, &owner).await, stored, "{}", app.engine);
        }

        let whole = settings(&app, &owner).await;
        let mut resent = whole.clone();
        let object = resent.as_object_mut().unwrap();
        for key in ["base_currency", "closed_through", "business_name"] {
            object.remove(key);
        }
        let again = change(&app, &owner, resent).await;
        assert_eq!(again, whole, "{}", app.engine);
    }
}

#[tokio::test]
async fn switching_back_to_none_clears_the_rate_and_basis() {
    for app in engines().await {
        let owner = app.owner_token().await;
        change(
            &app,
            &owner,
            json!({ "tax_regime": { "regime": "custom", "rate_bp": 1500, "basis": "income" } }),
        )
        .await;
        let shown = change(&app, &owner, json!({ "tax_regime": { "regime": "none" } })).await;
        assert_eq!(
            shown["tax_regime"],
            regime("none", Value::Null, Value::Null),
            "{}",
            app.engine
        );
        assert_eq!(settings(&app, &owner).await, shown, "{}", app.engine);
    }
}

#[tokio::test]
async fn other_changes_keep_the_report_settings() {
    for app in engines().await {
        let owner = app.owner_token().await;
        change(
            &app,
            &owner,
            json!({
                "fiscal_year_start_month": 4,
                "tax_regime": { "regime": "persona_moral_general", "rate_bp": 2800 },
                "report_language": "en",
            }),
        )
        .await;
        let renamed = change(&app, &owner, json!({ "business_name": "Renamed" })).await;
        assert_eq!(renamed["fiscal_year_start_month"], 4, "{}", app.engine);
        assert_eq!(
            renamed["tax_regime"],
            regime(
                "persona_moral_general",
                json!(2800),
                json!("operating_profit")
            ),
            "{}",
            app.engine
        );
        assert_eq!(renamed["report_language"], "en", "{}", app.engine);

        let months = change(&app, &owner, json!({ "fiscal_year_start_month": 7 })).await;
        assert_eq!(
            months["tax_regime"], renamed["tax_regime"],
            "{}",
            app.engine
        );
        assert_eq!(months["report_language"], "en", "{}", app.engine);
        assert_eq!(months["business_name"], "Renamed", "{}", app.engine);

        let closed = change(&app, &owner, json!({})).await;
        assert_eq!(closed, months, "{}", app.engine);
    }
}

#[tokio::test]
async fn the_base_currency_cannot_be_changed_under_a_regime() {
    for app in engines().await {
        let owner = app.owner_token().await;
        change(
            &app,
            &owner,
            json!({ "tax_regime": { "regime": "resico_pf" } }),
        )
        .await;
        let response = patch(
            &app,
            "/settings",
            &owner,
            &json!({ "base_currency": "USD" }),
        )
        .await;
        assert_error(&app, response, 422, "validation_error");
        let shown = settings(&app, &owner).await;
        assert_eq!(shown["base_currency"], "MXN", "{}", app.engine);
        assert_eq!(shown["tax_regime"]["regime"], "resico_pf", "{}", app.engine);
    }
}

#[tokio::test]
async fn a_usd_business_takes_the_other_regimes() {
    for app in engines().await {
        let owner = app.owner_token_with_base("USD").await;
        let shown = change(
            &app,
            &owner,
            json!({ "tax_regime": { "regime": "persona_moral_general" } }),
        )
        .await;
        assert_eq!(shown["base_currency"], "USD", "{}", app.engine);
        assert_eq!(shown["tax_regime"]["rate_bp"], 3000, "{}", app.engine);
    }
}

#[tokio::test]
async fn default_vat_rates_are_16_8_0() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let viewer = app.viewer_token().await;
        for token in [&owner, &viewer] {
            let shown = settings(&app, token).await;
            assert_eq!(
                shown["vat_rates_bp"],
                json!([1600, 800, 0]),
                "{}",
                app.engine
            );
        }
    }
}

#[tokio::test]
async fn owner_sets_vat_rates() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let shown = change(&app, &owner, json!({ "vat_rates_bp": [800, 1600] })).await;
        assert_eq!(shown["vat_rates_bp"], json!([800, 1600]), "{}", app.engine);
        let stored = settings(&app, &owner).await;
        assert_eq!(stored["vat_rates_bp"], json!([800, 1600]), "{}", app.engine);
        assert_eq!(stored["report_language"], "es", "{}", app.engine);
        for rates in [
            json!([0]),
            json!([10000, 0]),
            json!([1600, 1500, 1100, 1000, 800, 400, 100, 0]),
        ] {
            let shown = change(&app, &owner, json!({ "vat_rates_bp": rates })).await;
            assert_eq!(shown["vat_rates_bp"], rates, "{}", app.engine);
        }
        let renamed = change(&app, &owner, json!({ "business_name": "Renamed" })).await;
        assert_eq!(
            renamed["vat_rates_bp"],
            json!([1600, 1500, 1100, 1000, 800, 400, 100, 0]),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn vat_rates_validation_422() {
    for app in engines().await {
        let owner = app.owner_token().await;
        for rates in [
            json!([]),
            json!([1600, 1500, 1100, 1000, 800, 400, 100, 50, 0]),
            json!([1600, 800, 1600]),
            json!([10001]),
        ] {
            let (status, body) =
                patch(&app, "/settings", &owner, &json!({ "vat_rates_bp": rates })).await;
            assert_eq!(status, 422, "{} {rates}: {body}", app.engine);
            assert_eq!(body["code"], "validation_error", "{}", app.engine);
            assert_eq!(
                body["message"], "vat_rates_bp must hold 1 to 8 distinct rates between 0 and 10000",
                "{}",
                app.engine
            );
        }
        for rates in [json!(1600), json!([-1]), json!([16.5]), json!(["1600"])] {
            let response =
                patch(&app, "/settings", &owner, &json!({ "vat_rates_bp": rates })).await;
            assert_error(&app, response, 422, "validation_error");
        }
        assert_eq!(
            settings(&app, &owner).await["vat_rates_bp"],
            json!([1600, 800, 0]),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn bookkeeper_cannot_change_vat_rates_403() {
    for app in engines().await {
        let owner = app.owner_token().await;
        let bookkeeper = app.bookkeeper_token().await;
        let viewer = app.viewer_token().await;
        for token in [&bookkeeper, &viewer] {
            let response = patch(&app, "/settings", token, &json!({ "vat_rates_bp": [800] })).await;
            assert_error(&app, response, 403, "forbidden");
        }
        assert_eq!(
            settings(&app, &owner).await["vat_rates_bp"],
            json!([1600, 800, 0]),
            "{}",
            app.engine
        );
    }
}

#[tokio::test]
async fn the_openapi_document_describes_vat_rates() {
    let app = common::spawn_app().await;
    let owner = app.owner_token().await;
    let (status, spec) = get(&app, "/openapi.json", &owner).await;
    assert_eq!(status, 200);
    let shown = &spec["components"]["schemas"]["SettingsDto"]["properties"]["vat_rates_bp"];
    assert_eq!(shown["type"], "array");
    assert!(
        spec["components"]["schemas"]["SettingsDto"]["required"]
            .as_array()
            .unwrap()
            .contains(&json!("vat_rates_bp"))
    );
    let request =
        &spec["components"]["schemas"]["UpdateSettingsRequest"]["properties"]["vat_rates_bp"];
    assert_eq!(request["minItems"], 1);
    assert_eq!(request["maxItems"], 8);
}
