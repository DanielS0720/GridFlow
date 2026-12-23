use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::Path as UrlPath;
use axum::routing::get;
use chrono::{Datelike, NaiveDate};
use gridflow_client::{ApiClient, Url};
use gridflow_core::{IsrBasis, TaxRegime};
use gridflow_desktop::controller::settings::{
    ClosePeriodForm, Probe, RegimeForm, SaveError, SettingsForm, TaxesForm, apply_banxico_token,
    changes, close_period, confirms_month, probe_rate, read_logo, save_settings, upload_logo,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::controller::{UiError, handle_error};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::{BANXICO_TOKEN_KEY, MemoryStore, SecretStore};
use tempfile::TempDir;
use tokio::net::TcpListener;

struct Books {
    dir: TempDir,
    backend: Option<Backend>,
    client: ApiClient,
}

impl Books {
    fn database(&self) -> PathBuf {
        self.dir.path().join("books.db")
    }

    async fn close(self) {
        if let Some(Backend::Local(api)) = self.backend {
            api.stop().await.unwrap();
        }
    }
}

async fn books(base_currency: &str) -> Books {
    let dir = TempDir::new().unwrap();
    let mode = Mode::Local {
        database: dir.path().join("books.db"),
    };
    let (backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
    let form = SetupForm {
        business_name: "Ferretería López".into(),
        base_currency: base_currency.into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: "correct horse battery".into(),
        password_again: "correct horse battery".into(),
        setup_code: None,
    };
    let session = setup(&client, &form).await.unwrap();
    Books {
        dir,
        backend,
        client: session.client,
    }
}

async fn form_of(client: &ApiClient) -> SettingsForm {
    let settings = client.settings().await.unwrap();
    let profile = client.business_profile().await.unwrap();
    SettingsForm::of(&settings, &profile)
}

async fn save(client: &ApiClient, form: &SettingsForm) -> Result<SettingsForm, SaveError> {
    let settings = client.settings().await.unwrap();
    let profile = client.business_profile().await.unwrap();
    let (settings, saved) = save_settings(client, form, &settings, &profile).await?;
    let profile = match saved {
        Some(profile) => profile,
        None => client.business_profile().await.unwrap(),
    };
    Ok(SettingsForm::of(&settings, &profile))
}

async fn banxico_stub() -> String {
    let router = Router::new().route(
        "/v1/series/SF43718/datos/{from}/{to}",
        get(|UrlPath((_, to)): UrlPath<(String, String)>| async move {
            let day = NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                .unwrap()
                .format("%d/%m/%Y")
                .to_string();
            axum::Json(serde_json::json!({
                "bmx": { "series": [{
                    "idSerie": "SF43718",
                    "titulo": "FIX",
                    "datos": [{ "fecha": day, "dato": "17.1234" }]
                }] }
            }))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    format!("http://{address}/v1")
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

fn code_of(error: UiError) -> String {
    match error {
        UiError::Message { code, .. } => code,
        UiError::SessionEnded => "session_ended".into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn profile_and_colours_round_trip() {
    let books = books("MXN").await;
    let client = &books.client;
    let mut form = form_of(client).await;
    assert_eq!(form.business.brand_primary, "#1F2937");

    let settings = client.settings().await.unwrap();
    let profile = client.business_profile().await.unwrap();
    assert!(changes(&form, &settings, &profile).unwrap().is_empty());

    form.business.business_name = "  Ferretería López Hermanos ".into();
    form.business.legal_name = "Ferretería López S.A. de C.V.".into();
    form.business.tax_id = "FLO010101AB1".into();
    form.business.website = "https://ferreteria.mx".into();
    form.business.brand_primary = " #c62828 ".into();
    form.business.brand_accent = "#2e7d32".into();
    let found = changes(&form, &settings, &profile).unwrap();
    let request = found.settings.clone().unwrap();
    assert_eq!(
        request.business_name.as_deref(),
        Some("Ferretería López Hermanos")
    );
    assert!(request.vat_rates_bp.is_none());
    assert!(request.tax_regime.is_none());
    assert!(request.serial_threshold.is_none());
    assert!(request.report_language.is_none());
    assert!(request.fiscal_year_start_month.is_none());
    assert!(found.profile.is_some());

    let saved = save(client, &form).await.unwrap();
    assert_eq!(saved.business.business_name, "Ferretería López Hermanos");
    assert_eq!(saved.business.legal_name, "Ferretería López S.A. de C.V.");
    assert_eq!(saved.business.tax_id, "FLO010101AB1");
    assert_eq!(saved.business.website, "https://ferreteria.mx");
    assert_eq!(saved.business.address, "");
    assert_eq!(saved.business.brand_primary, "#C62828");
    assert_eq!(saved.business.brand_secondary, "#4B5563");
    assert_eq!(saved.business.brand_accent, "#2E7D32");
    let profile = client.business_profile().await.unwrap();
    assert_eq!(profile.business_name, "Ferretería López Hermanos");
    assert_eq!(profile.brand_primary, "#C62828");

    let settings = client.settings().await.unwrap();
    assert!(changes(&saved, &settings, &profile).unwrap().is_empty());
    let mut name_only = saved.clone();
    name_only.business.business_name = "López".into();
    let found = changes(&name_only, &settings, &profile).unwrap();
    assert!(found.profile.is_none());
    assert_eq!(
        found.settings.unwrap().business_name.as_deref(),
        Some("López")
    );

    let mut general = saved.clone();
    general.general.serial_threshold = "5,000.00".into();
    general.general.fiscal_year_start_month = 4;
    general.general.report_language = "en".into();
    let saved = save(client, &general).await.unwrap();
    assert_eq!(saved.general.serial_threshold, "5,000.00");
    assert_eq!(saved.general.fiscal_year_start_month, 4);
    assert_eq!(saved.general.report_language, "en");
    let settings = client.settings().await.unwrap();
    assert_eq!(settings.serial_threshold, Some(500_000));

    let mut off = saved.clone();
    off.general.serial_threshold = " ".into();
    let saved = save(client, &off).await.unwrap();
    assert_eq!(saved.general.serial_threshold, "");
    assert_eq!(client.settings().await.unwrap().serial_threshold, None);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bad_colour_is_a_field_error() {
    let books = books("MXN").await;
    let client = &books.client;
    let mut form = form_of(client).await;
    form.business.brand_primary = "#12345".into();
    form.business.brand_secondary = "red".into();
    form.business.brand_accent = "#GGGGGG".into();
    form.business.business_name = " ".into();
    form.general.serial_threshold = "1,234.567".into();
    let settings = client.settings().await.unwrap();
    let profile = client.business_profile().await.unwrap();
    let errors = changes(&form, &settings, &profile).unwrap_err();
    assert_eq!(errors.get("brand_primary"), Some("invalid_colour"));
    assert_eq!(errors.get("brand_secondary"), Some("invalid_colour"));
    assert_eq!(errors.get("brand_accent"), Some("invalid_colour"));
    assert_eq!(errors.get("business_name"), Some("required"));
    assert_eq!(errors.get("serial_threshold"), Some("too_many_decimals"));
    assert_eq!(errors.get("form"), None);

    let Err(SaveError::Invalid(errors)) = save(client, &form).await else {
        panic!("the form is refused");
    };
    assert_eq!(errors.get("brand_primary"), Some("invalid_colour"));
    let profile = client.business_profile().await.unwrap();
    assert_eq!(profile.brand_primary, "#1F2937");
    assert_eq!(profile.business_name, "Ferretería López");

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversize_logo_refused_before_upload() {
    let books = books("MXN").await;
    let client = &books.client;
    let dir = TempDir::new().unwrap();
    let big = dir.path().join("logo grande.png");
    std::fs::write(&big, vec![0u8; gridflow_api::logo::MAX_BYTES + 1]).unwrap();
    let gif = dir.path().join("logo.gif");
    std::fs::write(&gif, b"GIF89a").unwrap();

    assert_eq!(read_logo(&big).unwrap_err(), "logo_too_large");
    assert_eq!(read_logo(&gif).unwrap_err(), "logo_type");
    let nowhere = ApiClient::new(Url::parse("http://127.0.0.1:9/").unwrap()).unwrap();
    assert_eq!(
        code_of(upload_logo(&nowhere, big.clone()).await.unwrap_err()),
        "logo_too_large"
    );
    assert_eq!(
        code_of(upload_logo(client, big).await.unwrap_err()),
        "logo_too_large"
    );
    assert!(client.logo().await.unwrap().is_none());

    let svg = dir.path().join("logo.svg");
    std::fs::write(
        &svg,
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#C62828"/></svg>"##,
    )
    .unwrap();
    upload_logo(client, svg).await.unwrap();
    let logo = client.logo().await.unwrap().unwrap();
    assert_eq!(logo.media_type, "image/svg+xml");
    assert!(client.business_profile().await.unwrap().has_logo);
    client.delete_logo().await.unwrap();
    assert!(client.logo().await.unwrap().is_none());

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vat_rates_from_percent_text() {
    let books = books("MXN").await;
    let client = &books.client;
    let rates = |texts: &[&str]| TaxesForm {
        vat_rates: texts.iter().map(|text| (*text).to_owned()).collect(),
    };
    assert_eq!(
        rates(&["16", "8", "0"]).to_bp().unwrap(),
        vec![1600, 800, 0]
    );
    assert_eq!(
        rates(&["16.555"]).to_bp().unwrap_err().get("vat_rates"),
        Some("invalid_percent")
    );
    assert_eq!(
        rates(&["16", "16.00"])
            .to_bp()
            .unwrap_err()
            .get("vat_rates"),
        Some("rate_repeated")
    );
    assert_eq!(
        rates(&["101"]).to_bp().unwrap_err().get("vat_rates"),
        Some("percent_range")
    );
    assert_eq!(
        rates(&[]).to_bp().unwrap_err().get("vat_rates"),
        Some("required")
    );
    assert_eq!(
        rates(&["16", ""]).to_bp().unwrap_err().get("vat_rates"),
        Some("required")
    );
    assert_eq!(
        TaxesForm::from_text(" 16, 8 %, 0 ").vat_rates,
        vec!["16", "8 %", "0"]
    );
    let comma = TaxesForm::from_text("16, 10,5, 0");
    assert_eq!(comma.vat_rates, vec!["16", "10,5", "0"]);
    assert_eq!(
        comma.to_bp().unwrap_err().get("vat_rates"),
        Some("decimal_comma")
    );
    assert_eq!(TaxesForm::from_text("16,8,0").vat_rates, vec!["16,8,0"]);
    assert_eq!(
        TaxesForm::from_text("16,8")
            .to_bp()
            .unwrap_err()
            .get("vat_rates"),
        Some("decimal_comma")
    );
    assert_eq!(
        TaxesForm::from_text("16 ,8").to_bp().unwrap(),
        vec![1600, 800]
    );

    let mut form = form_of(client).await;
    assert_eq!(form.taxes.vat_rates, vec!["16", "8", "0"]);
    form.taxes = TaxesForm::from_text("16, 10.5, 0");
    let settings = client.settings().await.unwrap();
    let profile = client.business_profile().await.unwrap();
    let found = changes(&form, &settings, &profile).unwrap();
    assert!(found.profile.is_none());
    let request = found.settings.unwrap();
    assert_eq!(request.vat_rates_bp, Some(vec![1600, 1050, 0]));
    assert!(request.business_name.is_none());
    assert!(request.tax_regime.is_none());
    let saved = save(client, &form).await.unwrap();
    assert_eq!(saved.taxes.vat_rates, vec!["16", "10.5", "0"]);
    assert_eq!(
        client.settings().await.unwrap().vat_rates_bp,
        vec![1600, 1050, 0]
    );

    form.taxes = TaxesForm::from_text("16.555, 8");
    let Err(SaveError::Invalid(errors)) = save(client, &form).await else {
        panic!("the rates are refused");
    };
    assert_eq!(errors.get("vat_rates"), Some("invalid_percent"));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resico_on_usd_business_shows_the_api_message() {
    let books = books("USD").await;
    let client = &books.client;
    let mut form = form_of(client).await;
    assert_eq!(form.regime.regime, TaxRegime::None);
    form.regime = RegimeForm {
        regime: TaxRegime::ResicoPf,
        rate: String::new(),
        basis: None,
    };
    let Err(SaveError::Invalid(errors)) = save(client, &form).await else {
        panic!("RESICO needs MXN");
    };
    assert_eq!(errors.get("form"), Some("validation_error"));
    assert_eq!(
        errors.get("form_detail"),
        Some("invalid tax regime: resico_pf requires MXN as the base currency")
    );
    assert_eq!(
        client.settings().await.unwrap().tax_regime.regime,
        TaxRegime::None
    );

    form.regime = RegimeForm {
        regime: TaxRegime::PersonaMoralGeneral,
        rate: String::new(),
        basis: None,
    };
    let saved = save(client, &form).await.unwrap();
    assert_eq!(saved.regime.regime, TaxRegime::PersonaMoralGeneral);
    assert_eq!(saved.regime.rate, "30");
    let settings = client.settings().await.unwrap();
    let profile = client.business_profile().await.unwrap();
    assert!(changes(&saved, &settings, &profile).unwrap().is_empty());

    form.regime = RegimeForm {
        regime: TaxRegime::Custom,
        rate: "2.5".into(),
        basis: Some(IsrBasis::Income),
    };
    let saved = save(client, &form).await.unwrap();
    assert_eq!(saved.regime.rate, "2.5");
    assert_eq!(saved.regime.basis, Some(IsrBasis::Income));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn banxico_token_restarts_the_embedded_api() {
    let mut books = books("MXN").await;
    let client = books.client.clone();
    let url = banxico_stub().await;
    assert_eq!(probe_rate(&client, today()).await.unwrap(), Probe::Disabled);
    let old_url = client.base_url();
    let stale = ApiClient::new(old_url.clone()).unwrap();
    stale.set_token(client.token());
    let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
    let database = books.database();

    let saved = apply_banxico_token(
        secrets.clone(),
        "  stub-token ",
        Some(url.clone()),
        &mut books.backend,
        &database,
        &client,
    )
    .await
    .unwrap();
    assert!(saved.enabled);
    assert!(saved.session_only);
    assert_ne!(client.base_url(), old_url);
    let Some(Backend::Local(api)) = &books.backend else {
        panic!("the embedded API runs");
    };
    assert_eq!(client.base_url(), api.base_url());
    assert_eq!(
        secrets.get(BANXICO_TOKEN_KEY).unwrap().as_deref(),
        Some("stub-token")
    );
    let day = today();
    let Probe::Rate { rate, date } = probe_rate(&client, day).await.unwrap() else {
        panic!("the stub answers");
    };
    assert_eq!(rate, "17.123400");
    assert_eq!(date, day);
    assert_eq!(client.me().await.unwrap().user.username, "daniel");
    let stale_error = stale.me().await.unwrap_err();
    assert_eq!(code_of(handle_error(&stale_error)), "network");

    let second_url = client.base_url();
    let saved = apply_banxico_token(
        secrets.clone(),
        "",
        Some(url),
        &mut books.backend,
        &database,
        &client,
    )
    .await
    .unwrap();
    assert!(!saved.enabled);
    assert_ne!(client.base_url(), second_url);
    assert_eq!(secrets.get(BANXICO_TOKEN_KEY).unwrap(), None);
    assert_eq!(probe_rate(&client, today()).await.unwrap(), Probe::Disabled);

    let mut remote = Some(Backend::Remote);
    assert_eq!(
        code_of(
            apply_banxico_token(secrets, "x", None, &mut remote, &database, &client)
                .await
                .unwrap_err()
        ),
        "local_server"
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn profile_failure_keeps_the_saved_settings() {
    let books = books("MXN").await;
    let client = &books.client;
    let mut form = form_of(client).await;
    form.taxes = TaxesForm::from_text("16, 9, 0");
    form.business.business_name = "López".into();
    form.business.legal_name = "x".repeat(300);
    let Err(SaveError::Partial { settings, error }) = save(client, &form).await else {
        panic!("the settings are saved, the profile is not");
    };
    assert_eq!(settings.vat_rates_bp, vec![1600, 900, 0]);
    assert_eq!(settings.business_name, "López");
    assert_eq!(error.code(), "validation_error");
    assert_eq!(
        client.settings().await.unwrap().vat_rates_bp,
        vec![1600, 900, 0]
    );
    let profile = client.business_profile().await.unwrap();
    assert_eq!(profile.legal_name, None);
    assert_eq!(profile.business_name, "López");

    let found = changes(&form, &settings, &profile).unwrap();
    assert!(found.settings.is_none());
    assert!(found.profile.is_some());
    form.business.legal_name = "López S.A.".into();
    let saved = save(client, &form).await.unwrap();
    assert_eq!(saved.business.legal_name, "López S.A.");

    books.close().await;
}

fn last_month() -> (String, NaiveDate) {
    let first = chrono::Utc::now().date_naive().with_day(1).unwrap();
    let end = first.pred_opt().unwrap();
    (end.format("%Y-%m").to_string(), end)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_period_needs_confirmation() {
    let books = books("MXN").await;
    let client = &books.client;
    assert_eq!(client.settings().await.unwrap().closed_through, None);

    let blank = ClosePeriodForm {
        through: " ".into(),
    };
    assert_eq!(
        blank.to_request().unwrap_err().get("through"),
        Some("required")
    );
    for text in ["2027-13", "03/2027", "2027-3-31", "marzo"] {
        let form = ClosePeriodForm {
            through: text.into(),
        };
        assert_eq!(
            form.to_request().unwrap_err().get("through"),
            Some("invalid_month"),
            "{text}"
        );
    }
    let february = ClosePeriodForm {
        through: " 2028-02 ".into(),
    };
    assert_eq!(
        february.to_request().unwrap().through,
        NaiveDate::from_ymd_opt(2028, 2, 29).unwrap()
    );
    assert_eq!(february.month(), Some(2));

    assert!(confirms_month(" MARZO ", "marzo"));
    assert!(confirms_month("márzo", "Marzo"));
    assert!(confirms_month("september", "September"));
    assert!(!confirms_month("", "marzo"));
    assert!(!confirms_month("mar", "marzo"));
    assert!(!confirms_month("March", "marzo"));

    let (month, end) = last_month();
    let form = ClosePeriodForm { through: month };
    let Err(SaveError::Invalid(errors)) = close_period(client, &form, "nope", "Nombre").await
    else {
        panic!("a close without its confirmation is refused");
    };
    assert_eq!(errors.get("confirmation"), Some("confirmation"));
    assert_eq!(client.settings().await.unwrap().closed_through, None);

    let closed = close_period(client, &form, "nombre", "Nombre")
        .await
        .unwrap();
    assert_eq!(closed.closed_through, end);
    assert_eq!(client.settings().await.unwrap().closed_through, Some(end));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn future_month_close_shows_the_api_message() {
    let books = books("MXN").await;
    let client = &books.client;
    let month = chrono::Utc::now()
        .date_naive()
        .checked_add_months(chrono::Months::new(1))
        .unwrap()
        .format("%Y-%m")
        .to_string();
    let form = ClosePeriodForm { through: month };
    let Err(SaveError::Invalid(errors)) = close_period(client, &form, "x", "x").await else {
        panic!("the API refuses a month that has not ended");
    };
    assert_eq!(errors.get("form"), Some("validation_error"));
    assert!(
        errors
            .get("form_detail")
            .unwrap()
            .contains("cannot be closed before its last day"),
        "{errors:?}"
    );
    assert_eq!(client.settings().await.unwrap().closed_through, None);

    books.close().await;
}
