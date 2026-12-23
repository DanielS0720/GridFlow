//! `POST /api/v1/setup`.

use std::fmt;
use std::net::IpAddr;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use gridflow_core::{CategoryLevel, Currency};
use gridflow_store::{BusinessSettings, NewCategory, NewUser, Role};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::SetupGate;
use crate::auth::password::{hash_password_blocking, validate_password};
use crate::client_ip::ClientIp;
use crate::dto::{REDACTED, UserDto};
use crate::error::{ApiError, ErrorBody};
use crate::extract::ApiJson;
use crate::validate;

/// The language of the starting categories.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    /// Spanish names, for a business in Mexico. The default.
    #[default]
    Es,
    /// English names.
    En,
}

/// The categories every new business starts with, in the language of `locale`.
fn seed_categories(locale: Locale) -> Vec<NewCategory> {
    use CategoryLevel::{
        CostOfSales, IncomeTax, OperatingExpenses, OtherExpenses, OtherIncome, Revenue,
    };
    let names: [(CategoryLevel, &str); 12] = match locale {
        Locale::Es => [
            (Revenue, "Ventas"),
            (Revenue, "Servicios"),
            (CostOfSales, "Fletes de compra"),
            (OperatingExpenses, "Renta"),
            (OperatingExpenses, "Luz, agua e internet"),
            (OperatingExpenses, "Sueldos"),
            (OperatingExpenses, "Publicidad"),
            (OperatingExpenses, "Papelería y oficina"),
            (OperatingExpenses, "Comisiones bancarias"),
            (OtherIncome, "Intereses ganados"),
            (OtherExpenses, "Intereses pagados"),
            (IncomeTax, "ISR"),
        ],
        Locale::En => [
            (Revenue, "Sales"),
            (Revenue, "Services"),
            (CostOfSales, "Freight-in"),
            (OperatingExpenses, "Rent"),
            (OperatingExpenses, "Utilities"),
            (OperatingExpenses, "Wages"),
            (OperatingExpenses, "Advertising"),
            (OperatingExpenses, "Office supplies"),
            (OperatingExpenses, "Bank fees"),
            (OtherIncome, "Interest earned"),
            (OtherExpenses, "Interest paid"),
            (IncomeTax, "Income tax"),
        ],
    };
    names
        .into_iter()
        .map(|(level, name)| NewCategory {
            name: name.to_owned(),
            level,
        })
        .collect()
}

/// What the first-run setup needs: the business and its owner.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct SetupRequest {
    /// The business name, 1 to 200 characters after trimming.
    #[schema(example = "Acme Supplies")]
    pub business_name: String,
    /// The ISO 4217 code of the currency the books are kept in, such as `MXN`.
    #[schema(example = "MXN")]
    pub base_currency: String,
    /// The owner's login name: 3 to 32 characters of `a-z`, `0-9`, `.`, `_` and `-`, compared
    /// without regard to case or surrounding spaces.
    #[schema(example = "daniel")]
    pub username: String,
    /// The owner's display name, 1 to 100 characters after trimming.
    #[schema(example = "Daniel Suarez")]
    pub display_name: String,
    /// The owner's password, 10 to 128 characters.
    #[schema(
        format = Password,
        write_only,
        min_length = 10,
        max_length = 128,
        example = "correct horse battery"
    )]
    pub password: String,
    /// The language of the starting categories: `es` (the default) or `en`.
    #[serde(default)]
    pub locale: Locale,
    /// The code the server wrote in its log when it started without a business: any case, with or
    /// without dashes. Needed when `/health` lists `setup_code`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // The example is a code that the server refuses, so nobody protects a server with it.
    #[schema(write_only, example = "XXXX-XXXX-XXXX")]
    pub setup_code: Option<String>,
}

/// Shows the password and the setup code as `<redacted>`, so a request can be logged safely.
impl fmt::Debug for SetupRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetupRequest")
            .field("business_name", &self.business_name)
            .field("base_currency", &self.base_currency)
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("password", &REDACTED)
            .field("locale", &self.locale)
            .field("setup_code", &self.setup_code.as_ref().map(|_| REDACTED))
            .finish()
    }
}

/// The created owner.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SetupResponse {
    pub user: UserDto,
}

struct ValidSetup {
    settings: BusinessSettings,
    username: String,
    display_name: String,
    password: String,
    categories: Vec<NewCategory>,
}

impl SetupRequest {
    fn validate(self) -> Result<ValidSetup, ApiError> {
        let business_name = validate::business_name(&self.business_name)?;
        let base_currency = Currency::parse(self.base_currency.trim()).map_err(|_| {
            ApiError::Validation("base_currency is not a supported ISO 4217 currency code".into())
        })?;
        let username = validate::username(&self.username)?;
        let display_name = validate::display_name(&self.display_name)?;
        validate_password(&self.password)?;
        Ok(ValidSetup {
            settings: BusinessSettings::new(business_name, base_currency),
            username,
            display_name,
            password: self.password,
            categories: seed_categories(self.locale),
        })
    }
}

/// Checks the setup code typed from `ip`. A wrong one counts against the address; a missing one
/// is no guess and does not.
///
/// It is not `async`: the limiter reserves nothing, so nothing may be awaited between its check
/// and the count.
fn check_setup_code(state: &AppState, ip: IpAddr, typed: Option<&str>) -> Result<(), ApiError> {
    if state.setup == SetupGate::Open {
        return Ok(());
    }
    let typed = typed
        .filter(|code| !code.trim().is_empty())
        .ok_or(ApiError::SetupCodeRequired)?;
    let now = state.login.now();
    state
        .login
        .check_address(ip, now)
        .map_err(|retry_after| ApiError::TooManyAttempts { retry_after })?;
    if state.setup.accepts(typed) {
        return Ok(());
    }
    state.login.record_address_failure(ip, now);
    Err(ApiError::SetupCodeRequired)
}

/// Creates the business settings, its first user (the owner) and the starting categories. Works
/// exactly once. A server that lists `setup_code` in `/health` needs the code it wrote in its
/// log.
#[utoipa::path(
    post,
    path = "/setup",
    tag = "setup",
    request_body = SetupRequest,
    responses(
        (status = 201, description = "The business was set up and the owner created", body = SetupResponse),
        (status = 403, description = "The setup code is missing or wrong (`setup_code_required`)", body = ErrorBody),
        (status = 409, description = "The business is already set up (`already_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 429, description = "Too many wrong setup codes from this address (`too_many_attempts`); `Retry-After` says how many seconds to wait", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn setup(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(request): ApiJson<SetupRequest>,
) -> Result<(StatusCode, Json<SetupResponse>), ApiError> {
    let setup_code = request.setup_code.clone();
    let ValidSetup {
        settings,
        username,
        display_name,
        password,
        categories,
    } = request.validate()?;
    if state.store.is_initialized().await? {
        return Err(ApiError::AlreadyInitialized);
    }
    check_setup_code(&state, ip, setup_code.as_deref())?;
    let password_hash = hash_password_blocking(password).await?;
    let owner = NewUser {
        username,
        display_name,
        password_hash,
        role: Role::Owner,
    };
    let user = state.store.initialize(settings, owner, categories).await?;
    Ok((
        StatusCode::CREATED,
        Json(SetupResponse { user: user.into() }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> SetupRequest {
        SetupRequest {
            business_name: " Acme ".into(),
            base_currency: " mxn ".into(),
            username: " Daniel ".into(),
            display_name: " Daniel Suarez ".into(),
            password: "correct horse battery".into(),
            locale: Locale::default(),
            setup_code: Some("7KQ0-M1XW-93TB".into()),
        }
    }

    #[test]
    fn debug_hides_the_password() {
        let shown = format!("{:?}", request());
        assert!(!shown.contains("correct horse battery"), "{shown}");
        assert!(
            shown.contains("Daniel") && shown.contains(REDACTED),
            "{shown}"
        );
    }

    #[test]
    fn debug_hides_the_setup_code() {
        let shown = format!("{:?}", request());
        assert!(!shown.contains("7KQ0"), "{shown}");
        assert!(shown.contains("setup_code: Some"), "{shown}");
    }

    #[test]
    fn a_valid_request_is_normalized() {
        let valid = request().validate().unwrap();
        assert_eq!(valid.settings.business_name, "Acme");
        assert_eq!(valid.settings.base_currency.code(), "MXN");
        assert_eq!(valid.settings.serial_threshold, Some(5_000_000));
        assert_eq!(valid.settings.closed_through, None);
        assert_eq!(valid.username, "daniel");
        assert_eq!(valid.display_name, "Daniel Suarez");
        assert_eq!(valid.password, "correct horse battery");
    }

    #[test]
    fn the_locale_defaults_to_spanish_and_rejects_unknown_values() {
        let body = |locale: &str| {
            format!(
                r#"{{"business_name":"A","base_currency":"MXN","username":"abc","display_name":"A","password":"correct horse battery"{locale}}}"#
            )
        };
        let parse = |json: String| serde_json::from_str::<SetupRequest>(&json);
        assert_eq!(parse(body("")).unwrap().locale, Locale::Es);
        assert_eq!(parse(body(r#","locale":"es""#)).unwrap().locale, Locale::Es);
        assert_eq!(parse(body(r#","locale":"en""#)).unwrap().locale, Locale::En);
        assert!(parse(body(r#","locale":"fr""#)).is_err());
        assert!(parse(body(r#","locale":"EN""#)).is_err());
    }

    #[test]
    fn both_languages_seed_the_same_twelve_categories_by_level() {
        let levels = |locale| -> Vec<CategoryLevel> {
            seed_categories(locale).iter().map(|c| c.level).collect()
        };
        let spanish = seed_categories(Locale::Es);
        let english = seed_categories(Locale::En);
        assert_eq!(spanish.len(), 12);
        assert_eq!(levels(Locale::Es), levels(Locale::En));
        for seeds in [&spanish, &english] {
            let distinct: std::collections::HashSet<_> =
                seeds.iter().map(|c| (c.level, c.name.clone())).collect();
            assert_eq!(distinct.len(), seeds.len(), "no repeated (level, name)");
            for level in CategoryLevel::ALL {
                assert!(seeds.iter().any(|c| c.level == *level), "{level:?}");
            }
        }
        assert!(spanish.iter().any(|c| c.name == "Renta"));
        assert!(english.iter().any(|c| c.name == "Rent"));
    }

    #[test]
    fn a_valid_request_carries_its_seeds() {
        let mut english = request();
        english.locale = Locale::En;
        assert_eq!(
            english.validate().unwrap().categories,
            seed_categories(Locale::En)
        );
        assert_eq!(
            request().validate().unwrap().categories,
            seed_categories(Locale::Es)
        );
    }

    #[test]
    fn every_invalid_field_is_a_validation_error() {
        let mutations: [fn(&mut SetupRequest); 7] = [
            |r| r.business_name = "  ".into(),
            |r| r.business_name = "x".repeat(201),
            |r| r.base_currency = "XXX".into(),
            |r| r.username = "ab".into(),
            |r| r.display_name = String::new(),
            |r| r.display_name = "x".repeat(101),
            |r| r.password = "short".into(),
        ];
        for mutate in mutations {
            let mut invalid = request();
            mutate(&mut invalid);
            assert!(matches!(invalid.validate(), Err(ApiError::Validation(_))));
        }
    }
}
