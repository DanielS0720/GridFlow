//! Settings I (spec §7.2, §7.3, §8.4, §18 item 10): the business profile and brand colours with
//! a live preview of the header, the logo, the base currency (read-only), the serial-number
//! threshold, the VAT rates, the tax regime, the fiscal year start, the report language and the
//! exchange-rate source. Owners only, as the API's `PATCH /settings`, `PUT /business-profile`
//! and the logo routes are.
//!
//! A save sends only what changed: `PATCH /settings` with the changed fields, and the whole
//! profile (`PUT /business-profile` replaces it) only when one of its fields changed.
//!
//! In local mode the Banxico token is kept in the secret store (agent decision 8) and saving it
//! restarts the embedded API on the same database with the new setting; the client follows the
//! new port. In remote mode the server owns the source and the screen only probes it.
//!
//! Settings II adds the period close (spec §7.7): an owner closes every month through the one
//! chosen, after typing that month's name in the language on screen. A close cannot be undone.

use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Datelike, Months, NaiveDate};
use gridflow_api::logo::{JPEG, MAX_BYTES, PNG, SVG};
use gridflow_api::routes::business_profile::{BusinessProfileDto, UpdateBusinessProfileRequest};
use gridflow_api::routes::exchange_rates::SuggestedRateQuery;
use gridflow_api::routes::periods::{ClosePeriodRequest, ClosePeriodResponse};
use gridflow_api::routes::settings::{SettingsDto, TaxRegimeDto, UpdateSettingsRequest};
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{
    AmountError, Currency, IsrBasis, Sign, TaxRegime, format_amount, format_percent_bp,
    parse_percent_bp,
};
use slint::{Color, ComponentHandle};

use super::startup::{Backend, FormErrors};
use super::{Controller, Screen, UiError, can_administer, parse_brand_color, resolve_error};
use crate::embedded::{BanxicoConfig, EmbedError, EmbeddedApi};
use crate::prefs::Mode;
use crate::secrets::{BANXICO_TOKEN_KEY, SecretStore};
use crate::{AppWindow, Settings, SettingsErrors};

/// The report languages, in the order of the screen's list.
const REPORT_LANGUAGES: [&str; 2] = ["es", "en"];

/// The business identity and brand colours, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BusinessForm {
    pub business_name: String,
    pub legal_name: String,
    pub tax_id: String,
    pub address: String,
    pub phone: String,
    pub email: String,
    pub website: String,
    /// `#RRGGBB`.
    pub brand_primary: String,
    pub brand_secondary: String,
    pub brand_accent: String,
}

/// The serial-number threshold (an amount in the base currency; blank turns it off), the fiscal
/// year start month (1 to 12) and the report language (`es` or `en`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeneralForm {
    pub serial_threshold: String,
    pub fiscal_year_start_month: u32,
    pub report_language: String,
}

/// The VAT rates as percentages, in the order they are offered; the first is the default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaxesForm {
    pub vat_rates: Vec<String>,
}

/// The tax regime behind the estimated ISR (§18 item 10). `rate` is a percentage; `basis` is
/// read only for `custom`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegimeForm {
    pub regime: TaxRegime,
    pub rate: String,
    pub basis: Option<IsrBasis>,
}

impl Default for RegimeForm {
    fn default() -> Self {
        RegimeForm {
            regime: TaxRegime::None,
            rate: String::new(),
            basis: None,
        }
    }
}

/// Everything the screen saves with "Save changes".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsForm {
    pub business: BusinessForm,
    pub general: GeneralForm,
    pub taxes: TaxesForm,
    pub regime: RegimeForm,
}

/// Whether `regime` takes a rate, and whether that rate may be left out (the API then uses the
/// regime's legal rate).
pub fn regime_rate(regime: TaxRegime) -> (bool, bool) {
    match regime {
        TaxRegime::None | TaxRegime::ResicoPf => (false, false),
        TaxRegime::ActividadEmpresarial | TaxRegime::Custom => (true, false),
        TaxRegime::PersonaMoralGeneral => (true, true),
    }
}

/// Whether `regime` lets the user choose the amount the rate applies to.
pub fn regime_takes_basis(regime: TaxRegime) -> bool {
    regime == TaxRegime::Custom
}

impl SettingsForm {
    /// The form showing what the API holds.
    pub fn of(settings: &SettingsDto, profile: &BusinessProfileDto) -> SettingsForm {
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        SettingsForm {
            business: BusinessForm {
                business_name: settings.business_name.clone(),
                legal_name: text(&profile.legal_name),
                tax_id: text(&profile.tax_id),
                address: text(&profile.address),
                phone: text(&profile.phone),
                email: text(&profile.email),
                website: text(&profile.website),
                brand_primary: profile.brand_primary.clone(),
                brand_secondary: profile.brand_secondary.clone(),
                brand_accent: profile.brand_accent.clone(),
            },
            general: GeneralForm {
                serial_threshold: settings
                    .serial_threshold
                    .map(|minor| format_amount(minor, settings.base_currency))
                    .unwrap_or_default(),
                fiscal_year_start_month: settings.fiscal_year_start_month,
                report_language: settings.report_language.clone(),
            },
            taxes: TaxesForm {
                vat_rates: settings
                    .vat_rates_bp
                    .iter()
                    .map(|bp| format_percent_bp(*bp))
                    .collect(),
            },
            regime: RegimeForm {
                regime: settings.tax_regime.regime,
                rate: settings
                    .tax_regime
                    .rate_bp
                    .map(format_percent_bp)
                    .unwrap_or_default(),
                basis: settings.tax_regime.basis,
            },
        }
    }
}

fn optional(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// A `#RRGGBB` colour in upper case, or the `invalid_colour` error under `field`.
fn colour(errors: &mut FormErrors, field: &str, text: &str) -> String {
    if parse_brand_color(text).is_some() {
        text.trim().to_ascii_uppercase()
    } else {
        errors.add(field, "invalid_colour");
        String::new()
    }
}

/// A percentage in basis points, or its `Messages.field-error` code.
fn percent(text: &str) -> Result<u32, &'static str> {
    parse_percent_bp(text).map_err(|error| match error {
        AmountError::Empty => "required",
        AmountError::Negative | AmountError::TooLarge => "percent_range",
        _ => "invalid_percent",
    })
}

impl BusinessForm {
    /// The business name and the whole profile request, or the fields to fix. The API checks the
    /// lengths; the app checks what it can say better under the field.
    pub fn to_requests(&self) -> Result<(String, UpdateBusinessProfileRequest), FormErrors> {
        let mut errors = FormErrors::default();
        let name = self.business_name.trim().to_owned();
        if name.is_empty() {
            errors.add("business_name", "required");
        }
        let request = UpdateBusinessProfileRequest {
            legal_name: optional(&self.legal_name),
            tax_id: optional(&self.tax_id),
            address: optional(&self.address),
            phone: optional(&self.phone),
            email: optional(&self.email),
            website: optional(&self.website),
            brand_primary: colour(&mut errors, "brand_primary", &self.brand_primary),
            brand_secondary: colour(&mut errors, "brand_secondary", &self.brand_secondary),
            brand_accent: colour(&mut errors, "brand_accent", &self.brand_accent),
        };
        if errors.is_empty() {
            Ok((name, request))
        } else {
            Err(errors)
        }
    }
}

impl TaxesForm {
    /// The rates in basis points (`"16"` is 1600), or one error under `vat_rates`: a rate that
    /// is not a percentage with up to two decimals, more than 100 %, or repeated.
    pub fn to_bp(&self) -> Result<Vec<u32>, FormErrors> {
        let mut errors = FormErrors::default();
        let mut rates = Vec::with_capacity(self.vat_rates.len());
        if self.vat_rates.iter().all(|rate| rate.trim().is_empty()) {
            errors.add("vat_rates", "required");
        }
        for text in &self.vat_rates {
            if text.contains(',') {
                errors.add("vat_rates", "decimal_comma");
                continue;
            }
            match percent(text) {
                Ok(bp) if rates.contains(&bp) => errors.add("vat_rates", "rate_repeated"),
                Ok(bp) => rates.push(bp),
                Err(code) => errors.add("vat_rates", code),
            }
        }
        if errors.is_empty() {
            Ok(rates)
        } else {
            Err(errors)
        }
    }

    /// The rates of one text field, separated by commas (`"16, 8, 0"`). A comma between two
    /// digits (`"10,5"`, `"16,8"`) does not separate: it may be a decimal comma, so the entry
    /// keeps it and [`TaxesForm::to_bp`] refuses it (`decimal_comma`) instead of reading two
    /// rates.
    pub fn from_text(text: &str) -> TaxesForm {
        if text.trim().is_empty() {
            return TaxesForm::default();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut vat_rates = Vec::new();
        let mut current = String::new();
        for (index, ch) in chars.iter().enumerate() {
            let between_digits = index > 0
                && chars[index - 1].is_ascii_digit()
                && chars.get(index + 1).is_some_and(char::is_ascii_digit);
            if *ch == ',' && !between_digits {
                vat_rates.push(current.trim().to_owned());
                current.clear();
            } else {
                current.push(*ch);
            }
        }
        vat_rates.push(current.trim().to_owned());
        TaxesForm { vat_rates }
    }
}

impl RegimeForm {
    /// The regime as the API takes it. The rules of each regime (and the default rate of the
    /// general regime for companies) are the API's: a rate left out is sent as left out.
    pub fn to_dto(&self) -> Result<TaxRegimeDto, FormErrors> {
        let mut errors = FormErrors::default();
        let (takes_rate, optional_rate) = regime_rate(self.regime);
        let rate_bp = if !takes_rate || (optional_rate && self.rate.trim().is_empty()) {
            None
        } else {
            match percent(&self.rate) {
                Ok(0) | Err("percent_range") => {
                    errors.add("regime_rate", "rate_range");
                    None
                }
                Ok(bp) => Some(bp),
                Err(code) => {
                    errors.add("regime_rate", code);
                    None
                }
            }
        };
        let basis = if regime_takes_basis(self.regime) {
            if self.basis.is_none() {
                errors.add("regime_basis", "required");
            }
            self.basis
        } else {
            None
        };
        if errors.is_empty() {
            Ok(TaxRegimeDto {
                regime: self.regime,
                rate_bp,
                basis,
            })
        } else {
            Err(errors)
        }
    }
}

/// Whether `new` asks for another regime setting than `old`. The basis counts only where the
/// user chooses it: the other rate-based regimes always use the operating profit.
fn regime_changed(new: &TaxRegimeDto, old: &TaxRegimeDto) -> bool {
    new.regime != old.regime
        || new.rate_bp != old.rate_bp
        || (regime_takes_basis(new.regime) && new.basis != old.basis)
}

/// What a save sends: each request only when something in it changed.
#[derive(Debug, Clone)]
pub struct Changes {
    /// `PATCH /settings` with only the changed fields.
    pub settings: Option<UpdateSettingsRequest>,
    /// `PUT /business-profile`, which replaces the whole profile.
    pub profile: Option<UpdateBusinessProfileRequest>,
}

impl Changes {
    /// Nothing changed: a save sends nothing.
    pub fn is_empty(&self) -> bool {
        self.settings.is_none() && self.profile.is_none()
    }
}

fn same_profile(request: &UpdateBusinessProfileRequest, profile: &BusinessProfileDto) -> bool {
    request.legal_name == profile.legal_name
        && request.tax_id == profile.tax_id
        && request.address == profile.address
        && request.phone == profile.phone
        && request.email == profile.email
        && request.website == profile.website
        && request.brand_primary == profile.brand_primary
        && request.brand_secondary == profile.brand_secondary
        && request.brand_accent == profile.brand_accent
}

/// Checks the whole form and finds what changed against what the API holds. A form with errors
/// sends nothing.
pub fn changes(
    form: &SettingsForm,
    settings: &SettingsDto,
    profile: &BusinessProfileDto,
) -> Result<Changes, FormErrors> {
    let mut errors = FormErrors::default();
    let business = form
        .business
        .to_requests()
        .map_err(|found| errors.merge(found))
        .ok();
    let threshold = if form.general.serial_threshold.trim().is_empty() {
        Some(None)
    } else {
        match super::parse_money(
            &form.general.serial_threshold,
            settings.base_currency,
            Sign::Positive,
        ) {
            Ok(minor) => Some(Some(minor)),
            Err(code) => {
                errors.add("serial_threshold", code);
                None
            }
        }
    };
    let rates = form.taxes.to_bp().map_err(|found| errors.merge(found)).ok();
    let regime = form
        .regime
        .to_dto()
        .map_err(|found| errors.merge(found))
        .ok();
    let month = form.general.fiscal_year_start_month;
    if !(1..=12).contains(&month) {
        errors.add("fiscal_year_start_month", "out_of_range");
    }
    let language = form.general.report_language.as_str();
    if !REPORT_LANGUAGES.contains(&language) {
        errors.add("report_language", "invalid");
    }
    let (Some((name, profile_request)), Some(threshold), Some(rates), Some(regime)) =
        (business, threshold, rates, regime)
    else {
        return Err(errors);
    };
    if !errors.is_empty() {
        return Err(errors);
    }
    let request = UpdateSettingsRequest {
        business_name: (name != settings.business_name).then_some(name),
        serial_threshold: (threshold != settings.serial_threshold).then_some(threshold),
        fiscal_year_start_month: (month != settings.fiscal_year_start_month).then_some(month),
        tax_regime: regime_changed(&regime, &settings.tax_regime).then_some(regime),
        report_language: (language != settings.report_language).then(|| language.to_owned()),
        vat_rates_bp: (rates != settings.vat_rates_bp).then_some(rates),
    };
    let settings_changed = request.business_name.is_some()
        || request.serial_threshold.is_some()
        || request.fiscal_year_start_month.is_some()
        || request.tax_regime.is_some()
        || request.report_language.is_some()
        || request.vat_rates_bp.is_some();
    Ok(Changes {
        settings: settings_changed.then_some(request),
        profile: (!same_profile(&profile_request, profile)).then_some(profile_request),
    })
}

/// Why a save did not go through.
#[derive(Debug)]
pub enum SaveError {
    /// Fields to fix, or what the API refused as invalid (`validation_error`, under `form` with
    /// the API's message under `form_detail`).
    Invalid(FormErrors),
    /// Any other failure; show it through [`super::handle_error`].
    Failed(ClientError),
    /// The settings were saved (`settings` is what the API holds now), but the business profile
    /// was not: `error` says why.
    Partial {
        settings: Box<SettingsDto>,
        error: ClientError,
    },
}

impl From<ClientError> for SaveError {
    fn from(error: ClientError) -> SaveError {
        if error.code() == "validation_error" {
            SaveError::Invalid(FormErrors::from_client(&error))
        } else {
            SaveError::Failed(error)
        }
    }
}

/// Sends `changes`: the settings first (the API checks the regime against the base currency
/// there), then the profile. Gives what the API holds now: the settings, and the profile when it
/// was sent (`None`: unchanged, apart from the business name, which comes from the settings).
/// When the settings went through but the profile did not, the error is [`SaveError::Partial`]
/// with the saved settings, so they are not lost on screen.
pub async fn save_changes(
    client: &ApiClient,
    changes: Changes,
) -> Result<(SettingsDto, Option<BusinessProfileDto>), SaveError> {
    let saved = match &changes.settings {
        Some(request) => Some(client.update_settings(request).await?),
        None => None,
    };
    let profile = match &changes.profile {
        Some(request) => match client.update_business_profile(request).await {
            Ok(profile) => Some(profile),
            Err(error) => {
                return Err(match saved {
                    Some(settings) => SaveError::Partial {
                        settings: Box::new(settings),
                        error,
                    },
                    None => error.into(),
                });
            }
        },
        None => None,
    };
    let settings = match saved {
        Some(settings) => settings,
        None => client.settings().await?,
    };
    Ok((settings, profile))
}

/// Checks `form`, then sends what changed against `settings` and `profile`.
pub async fn save_settings(
    client: &ApiClient,
    form: &SettingsForm,
    settings: &SettingsDto,
    profile: &BusinessProfileDto,
) -> Result<(SettingsDto, Option<BusinessProfileDto>), SaveError> {
    let changes = changes(form, settings, profile).map_err(SaveError::Invalid)?;
    save_changes(client, changes).await
}

/// The media type of a logo file by its extension: PNG, JPEG or SVG.
pub fn logo_media_type(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some(PNG),
        "jpg" | "jpeg" => Some(JPEG),
        "svg" => Some(SVG),
        _ => None,
    }
}

/// Reads a logo file, refusing one the API would refuse for its size
/// ([`gridflow_api::logo::MAX_BYTES`]) before anything is sent. Gives a `Messages.error-text`
/// code otherwise: `logo_type`, `logo_too_large` or `file`.
pub fn read_logo(path: &Path) -> Result<(&'static str, Vec<u8>), &'static str> {
    let media_type = logo_media_type(path).ok_or("logo_type")?;
    let file = std::fs::File::open(path).map_err(|_| "file")?;
    let length = file.metadata().map_err(|_| "file")?.len();
    if length > MAX_BYTES as u64 {
        return Err("logo_too_large");
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "file")?;
    if bytes.len() > MAX_BYTES {
        return Err("logo_too_large");
    }
    Ok((media_type, bytes))
}

/// Reads the logo at `path` off the async workers and uploads it.
pub async fn upload_logo(client: &ApiClient, path: PathBuf) -> Result<(), UiError> {
    let read = tokio::task::spawn_blocking(move || read_logo(&path))
        .await
        .unwrap_or(Err("file"));
    let (media_type, bytes) = read.map_err(|code| UiError::Message {
        code: code.to_owned(),
        fallback: String::new(),
    })?;
    client
        .put_logo(media_type, bytes)
        .await
        .map_err(|error| super::handle_error(&error))
}

/// What the exchange-rate source answered for USD today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// The suggested rate (6 decimals) and the day it was published for.
    Rate { rate: String, date: NaiveDate },
    /// No source is configured (`fx_source_disabled`).
    Disabled,
}

/// Asks the API for the suggested USD rate of `today`, as an operation would.
pub async fn probe_rate(client: &ApiClient, today: NaiveDate) -> Result<Probe, ClientError> {
    let query = SuggestedRateQuery {
        currency: "USD".to_owned(),
        date: today,
    };
    match client.suggested_rate(&query).await {
        Ok(suggested) => Ok(Probe::Rate {
            rate: suggested.rate,
            date: suggested.date,
        }),
        Err(error) if error.code() == "fx_source_disabled" => Ok(Probe::Disabled),
        Err(error) => Err(error),
    }
}

/// What saving the Banxico token did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenSaved {
    /// A token is set: suggestions are on.
    pub enabled: bool,
    /// The secret store does not outlive the app (D3-B): the token lasts for this session only.
    pub session_only: bool,
}

fn banxico_config(token: String, url: Option<String>) -> BanxicoConfig {
    match url {
        Some(url) => BanxicoConfig { token, url },
        None => BanxicoConfig::new(token),
    }
}

/// Keeps `token` in the secret store (a blank one deletes it), off the async workers, then
/// restarts the embedded API in `backend` on `database` with the new setting and points `client`
/// (and its clones) at it. `banxico_url` is Banxico's own URL when `None`; only tests pass
/// another.
///
/// Requests still running against the old server end with a network error. When the new server
/// does not start, the previous setting is started again (`restart_failed`); when that fails too,
/// the error is `local_server`. A store that refuses the token restarts nothing
/// (`secret_store`). The token is never logged.
pub async fn apply_banxico_token(
    secrets: Arc<dyn SecretStore>,
    token: &str,
    banxico_url: Option<String>,
    backend: &mut Option<Backend>,
    database: &Path,
    client: &ApiClient,
) -> Result<TokenSaved, UiError> {
    if !matches!(backend, Some(Backend::Local(_))) {
        return Err(UiError::Message {
            code: "local_server".to_owned(),
            fallback: String::new(),
        });
    }
    let previous = super::read_banxico_token(secrets.clone(), banxico_url.clone()).await;
    let token = token.trim().to_owned();
    let store = secrets.clone();
    let stored = tokio::task::spawn_blocking(move || {
        if token.is_empty() {
            store.delete(BANXICO_TOKEN_KEY).map(|()| None)
        } else {
            store.set(BANXICO_TOKEN_KEY, &token).map(|()| Some(token))
        }
    })
    .await;
    let token = match stored {
        Ok(Ok(token)) => token,
        Ok(Err(error)) => {
            tracing::warn!(%error, "the Banxico token could not be saved");
            return Err(UiError::Message {
                code: "secret_store".to_owned(),
                fallback: error.to_string(),
            });
        }
        Err(error) => {
            tracing::warn!(%error, "the Banxico token could not be saved");
            return Err(UiError::Message {
                code: "secret_store".to_owned(),
                fallback: String::new(),
            });
        }
    };
    let enabled = token.is_some();
    let wanted = token.map(|token| banxico_config(token, banxico_url));
    restart_embedded(
        backend,
        |config| EmbeddedApi::start(database, config),
        wanted,
        previous,
        client,
    )
    .await?;
    Ok(TokenSaved {
        enabled,
        session_only: !secrets.persistent(),
    })
}

/// Stops the server in `backend`, then starts one with `wanted` through `start`; when that fails,
/// starts one with `previous` again, so the app is not left without an API. `client` follows
/// whichever server runs.
async fn restart_embedded<S, F>(
    backend: &mut Option<Backend>,
    start: S,
    wanted: Option<BanxicoConfig>,
    previous: Option<BanxicoConfig>,
    client: &ApiClient,
) -> Result<(), UiError>
where
    S: Fn(Option<BanxicoConfig>) -> F,
    F: Future<Output = Result<EmbeddedApi, EmbedError>>,
{
    super::stop_backend(backend.take()).await;
    let failed = match start(wanted).await {
        Ok(api) => {
            client.set_base_url(api.base_url());
            *backend = Some(Backend::Local(api));
            return Ok(());
        }
        Err(error) => error,
    };
    tracing::error!(error = %failed, "the local server did not start with the new exchange-rate setting");
    match start(previous).await {
        Ok(api) => {
            client.set_base_url(api.base_url());
            *backend = Some(Backend::Local(api));
            Err(UiError::Message {
                code: "restart_failed".to_owned(),
                fallback: failed.to_string(),
            })
        }
        Err(error) => {
            tracing::error!(%error, "the local server did not start again");
            Err(UiError::Message {
                code: "local_server".to_owned(),
                fallback: error.to_string(),
            })
        }
    }
}

/// The month to close, as typed: `YYYY-MM`. Closing it closes every earlier month too.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClosePeriodForm {
    pub through: String,
}

impl ClosePeriodForm {
    /// The first day of the month typed, if it is a `YYYY-MM` month.
    fn first_day(&self) -> Option<NaiveDate> {
        let (year, month) = self.through.trim().split_once('-')?;
        if year.len() != 4 || month.len() != 2 {
            return None;
        }
        if !year
            .bytes()
            .chain(month.bytes())
            .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, 1)
    }

    /// The month typed (1 to 12), if it is a `YYYY-MM` month.
    pub fn month(&self) -> Option<u32> {
        self.first_day().map(|day| day.month())
    }

    /// The request that closes through the last day of the month typed, or the `through` error:
    /// `required` or `invalid_month`. Whether the month has ended is the API's to say.
    pub fn to_request(&self) -> Result<ClosePeriodRequest, FormErrors> {
        let mut errors = FormErrors::default();
        if self.through.trim().is_empty() {
            errors.add("through", "required");
            return Err(errors);
        }
        let last_day = self
            .first_day()
            .and_then(|first| first.checked_add_months(Months::new(1)))
            .and_then(|next| next.pred_opt());
        match last_day {
            Some(through) => Ok(ClosePeriodRequest { through }),
            None => {
                errors.add("through", "invalid_month");
                Err(errors)
            }
        }
    }
}

/// Lower case without accents or surrounding spaces, to compare a typed month name.
fn fold(text: &str) -> String {
    text.trim()
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            other => other,
        })
        .collect()
}

/// Whether `typed` confirms closing the month named `month_name` (its name in the language on
/// screen). Case, accents and surrounding spaces are ignored; anything else must match.
pub fn confirms_month(typed: &str, month_name: &str) -> bool {
    let typed = fold(typed);
    !typed.is_empty() && typed == fold(month_name)
}

/// Closes every period through the month of `form`, once `typed` confirms `month_name`. A form
/// with errors or without its confirmation (`confirmation`) sends nothing. What the API refuses
/// as invalid (a month that has not ended, one already closed) comes back as
/// [`SaveError::Invalid`] with the API's message under `form_detail`.
pub async fn close_period(
    client: &ApiClient,
    form: &ClosePeriodForm,
    typed: &str,
    month_name: &str,
) -> Result<ClosePeriodResponse, SaveError> {
    let request = form.to_request().map_err(SaveError::Invalid)?;
    if !confirms_month(typed, month_name) {
        let mut errors = FormErrors::default();
        errors.add("confirmation", "confirmation");
        return Err(SaveError::Invalid(errors));
    }
    Ok(client.close_period(&request).await?)
}

/// What the settings screen keeps.
#[derive(Debug, Default)]
pub(super) struct SettingsData {
    /// Counts loads, saves and probes: an older answer is dropped.
    generation: u64,
    /// The embedded API is restarting: navigation and other actions wait.
    restarting: bool,
}

fn settings_errors(errors: &FormErrors) -> SettingsErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    SettingsErrors {
        business_name: get("business_name"),
        legal_name: get("legal_name"),
        tax_id: get("tax_id"),
        address: get("address"),
        phone: get("phone"),
        email: get("email"),
        website: get("website"),
        brand_primary: get("brand_primary"),
        brand_secondary: get("brand_secondary"),
        brand_accent: get("brand_accent"),
        serial_threshold: get("serial_threshold"),
        vat_rates: get("vat_rates"),
        regime_rate: get("regime_rate"),
        regime_basis: get("regime_basis"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}

/// The form as the screen holds it.
fn read_form(app: &AppWindow) -> SettingsForm {
    let screen = app.global::<Settings>();
    let index = |value: i32| usize::try_from(value).ok();
    SettingsForm {
        business: BusinessForm {
            business_name: screen.get_business_name().into(),
            legal_name: screen.get_legal_name().into(),
            tax_id: screen.get_tax_id().into(),
            address: screen.get_address().into(),
            phone: screen.get_phone().into(),
            email: screen.get_email().into(),
            website: screen.get_website().into(),
            brand_primary: screen.get_brand_primary().into(),
            brand_secondary: screen.get_brand_secondary().into(),
            brand_accent: screen.get_brand_accent().into(),
        },
        general: GeneralForm {
            serial_threshold: screen.get_serial_threshold().into(),
            fiscal_year_start_month: u32::try_from(screen.get_fiscal_month_index() + 1)
                .unwrap_or(0),
            report_language: index(screen.get_report_language_index())
                .and_then(|i| REPORT_LANGUAGES.get(i))
                .copied()
                .unwrap_or_default()
                .to_owned(),
        },
        taxes: TaxesForm::from_text(&screen.get_vat_rates()),
        regime: RegimeForm {
            regime: index(screen.get_regime_index())
                .and_then(|i| TaxRegime::ALL.get(i))
                .copied()
                .unwrap_or(TaxRegime::None),
            rate: screen.get_regime_rate().into(),
            basis: index(screen.get_basis_index())
                .and_then(|i| IsrBasis::ALL.get(i))
                .copied(),
        },
    }
}

/// Puts `form` on screen.
fn fill_form(app: &AppWindow, form: &SettingsForm, base: Currency) {
    let screen = app.global::<Settings>();
    let business = &form.business;
    screen.set_legal_name(business.legal_name.as_str().into());
    screen.set_tax_id(business.tax_id.as_str().into());
    screen.set_address(business.address.as_str().into());
    screen.set_phone(business.phone.as_str().into());
    screen.set_email(business.email.as_str().into());
    screen.set_website(business.website.as_str().into());
    screen.set_brand_primary(business.brand_primary.as_str().into());
    screen.set_brand_secondary(business.brand_secondary.as_str().into());
    screen.set_brand_accent(business.brand_accent.as_str().into());
    fill_settings_part(app, form, base);
}

/// Puts on screen the part of `form` that `PATCH /settings` saves (the business name and
/// everything but the profile); the profile fields keep what was typed.
fn fill_settings_part(app: &AppWindow, form: &SettingsForm, base: Currency) {
    let screen = app.global::<Settings>();
    screen.set_business_name(form.business.business_name.as_str().into());
    screen.set_base_currency(base.code().into());
    screen.set_minor_units(i32::try_from(base.minor_units()).unwrap_or(2));
    screen.set_serial_threshold(form.general.serial_threshold.as_str().into());
    screen.set_fiscal_month_index(
        i32::try_from(form.general.fiscal_year_start_month.max(1)).unwrap_or(1) - 1,
    );
    let language = REPORT_LANGUAGES
        .iter()
        .position(|code| *code == form.general.report_language)
        .unwrap_or(0);
    screen.set_report_language_index(i32::try_from(language).unwrap_or(0));
    screen.set_vat_rates(form.taxes.vat_rates.join(", ").into());
    let regime = TaxRegime::ALL
        .iter()
        .position(|regime| *regime == form.regime.regime)
        .unwrap_or(0);
    screen.set_regime_index(i32::try_from(regime).unwrap_or(0));
    screen.set_regime_rate(form.regime.rate.as_str().into());
    let basis = form
        .regime
        .basis
        .and_then(|basis| IsrBasis::ALL.iter().position(|b| *b == basis))
        .unwrap_or(IsrBasis::ALL.len() - 1);
    screen.set_basis_index(i32::try_from(basis).unwrap_or(0));
    screen.set_errors(SettingsErrors::default());
}

/// What a save on screen ended with, besides success.
enum Saving {
    Invalid(FormErrors),
    Failed(UiError),
    Partial(SettingsDto, UiError),
}

/// Keeps what the API holds now in `session`; without a new profile, the session's keeps its
/// fields and takes the new business name.
fn keep_saved(
    session: &mut super::startup::Session,
    settings: SettingsDto,
    profile: Option<BusinessProfileDto>,
) {
    match profile {
        Some(profile) => session.profile = profile,
        None => session.profile.business_name = settings.business_name.clone(),
    }
    session.settings = settings;
}

impl Controller {
    pub(super) fn wire_settings(&self, app: &AppWindow) {
        let screen = app.global::<Settings>();
        let this = self.clone();
        screen.on_colour_edited(move || this.with_window(preview_brand));
        let this = self.clone();
        screen.on_regime_changed(move || this.with_window(show_regime));
        let this = self.clone();
        screen.on_save(move || this.save_settings_screen());
        let this = self.clone();
        screen.on_choose_logo(move || this.choose_logo());
        let this = self.clone();
        screen.on_remove_logo(move || this.remove_logo());
        let this = self.clone();
        screen.on_save_token(move || this.save_token());
        let this = self.clone();
        screen.on_probe(move || this.probe());
        let this = self.clone();
        screen.on_close_month_edited(move || this.with_window(show_close_month));
        let this = self.clone();
        screen.on_close_period(move || this.close_period_screen());
        app.global::<crate::Messages>()
            .set_max_logo_mb(i32::try_from(MAX_BYTES / (1024 * 1024)).unwrap_or(1));
    }

    /// The shell opened the screen `key`: the settings are read again (an owner only).
    pub(super) fn open_settings(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::Settings) {
            return;
        }
        let allowed = self
            .lock()
            .session
            .as_ref()
            .is_some_and(|session| can_administer(session.user.role));
        if allowed {
            self.load_settings();
            self.open_maintenance();
        }
    }

    /// Another screen opened: an answer still running is dropped, and a Banxico token typed
    /// but not saved is forgotten.
    pub(super) fn leave_settings(&self) {
        self.lock().settings.generation += 1;
        self.with_window(|app| app.global::<Settings>().set_token("".into()));
        self.leave_maintenance();
    }

    /// Empties the screen: after a sign-out.
    pub(super) fn reset_settings(&self, app: &AppWindow) {
        self.lock().settings.generation += 1;
        let screen = app.global::<Settings>();
        fill_form(
            app,
            &SettingsForm::default(),
            Currency::parse("MXN").expect("MXN"),
        );
        screen.set_loaded(false);
        screen.set_status("".into());
        screen.set_logo_error("".into());
        screen.set_logo_error_detail("".into());
        screen.set_token("".into());
        screen.set_token_saved(false);
        screen.set_session_only(false);
        clear_probe(app);
        screen.set_closed_through("".into());
        screen.set_close_month("".into());
        clear_close(app);
    }

    fn settings_generation(&self) -> u64 {
        let mut inner = self.lock();
        inner.settings.generation += 1;
        inner.settings.generation
    }

    fn settings_current(&self, shell: u64, generation: u64) -> bool {
        self.is_current(shell) && self.lock().settings.generation == generation
    }

    fn load_settings(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = self.settings_generation();
        let secrets = self.secrets();
        let used_token = client.token();
        let local = matches!(mode, Mode::Local { .. });
        let this = self.clone();
        self.with_window(|app| {
            let screen = app.global::<Settings>();
            screen.set_local_mode(local);
            screen.set_status("".into());
            screen.set_logo_error("".into());
            clear_probe(app);
        });
        self.bridge.spawn_ui(
            async move {
                let loaded = tokio::try_join!(client.settings(), client.business_profile());
                let loaded = loaded.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                });
                let token = if local {
                    let store = secrets.clone();
                    tokio::task::spawn_blocking(move || store.get(BANXICO_TOKEN_KEY))
                        .await
                        .ok()
                        .and_then(|read| {
                            read.map_err(|error| {
                                tracing::warn!(%error, "the Banxico token could not be read");
                            })
                            .ok()
                        })
                        .flatten()
                        .is_some_and(|token| !token.trim().is_empty())
                } else {
                    false
                };
                (loaded, token, !secrets.persistent())
            },
            move |(loaded, token_saved, session_only)| {
                if !this.settings_current(shell, generation) {
                    return;
                }
                match loaded {
                    Ok((settings, profile)) => {
                        this.with_window(|app| {
                            let screen = app.global::<Settings>();
                            screen.set_token_saved(token_saved);
                            screen.set_session_only(session_only);
                        });
                        this.show_saved(settings, Some(profile));
                        if !local {
                            this.probe();
                        }
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Keeps what the API holds in the session (`profile`: `None` keeps the session's, with the
    /// new business name), puts it on screen and paints the header with it.
    fn show_saved(&self, settings: SettingsDto, profile: Option<BusinessProfileDto>) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let form = {
            let mut inner = self.lock();
            let Some(session) = inner.session.as_mut() else {
                return;
            };
            keep_saved(session, settings, profile);
            super::apply_brand(&app, Some(&session.profile));
            SettingsForm::of(&session.settings, &session.profile)
        };
        let Some(base) = self.base_currency() else {
            return;
        };
        let closed = self
            .lock()
            .session
            .as_ref()
            .and_then(|session| session.settings.closed_through);
        app.set_business_name(form.business.business_name.as_str().into());
        fill_form(&app, &form, base);
        app.global::<Settings>().set_loaded(true);
        preview_brand(&app);
        show_regime(&app);
        show_closed(&app, closed, super::dashboard::today_date());
    }

    /// The settings were saved but the profile was not: the session, the header and the
    /// settings part of the screen take the saved settings; the profile fields keep what was
    /// typed, so a second save sends only the profile.
    fn show_partial(&self, settings: SettingsDto) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let form = {
            let mut inner = self.lock();
            let Some(session) = inner.session.as_mut() else {
                return;
            };
            keep_saved(session, settings, None);
            SettingsForm::of(&session.settings, &session.profile)
        };
        let Some(base) = self.base_currency() else {
            return;
        };
        app.set_business_name(form.business.business_name.as_str().into());
        fill_settings_part(&app, &form, base);
        show_regime(&app);
    }

    /// Sends what changed. `busy` is set first and checked, so a second click sends nothing.
    fn save_settings_screen(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_administer() || self.lock().settings.restarting {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let screen = app.global::<Settings>();
        let form = read_form(&app);
        let found = {
            let inner = self.lock();
            let Some(session) = inner.session.as_ref() else {
                return;
            };
            changes(&form, &session.settings, &session.profile)
        };
        let changes = match found {
            Ok(changes) => changes,
            Err(errors) => {
                screen.set_errors(settings_errors(&errors));
                screen.set_status("".into());
                return;
            }
        };
        screen.set_errors(SettingsErrors::default());
        if changes.is_empty() {
            screen.set_status("unchanged".into());
            return;
        }
        screen.set_status("".into());
        app.set_busy(true);
        let generation = self.settings_generation();
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match save_changes(&client, changes).await {
                    Ok(saved) => Ok(saved),
                    Err(SaveError::Invalid(errors)) => Err(Saving::Invalid(errors)),
                    Err(SaveError::Failed(error)) => Err(Saving::Failed(resolve_error(
                        &error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    ))),
                    Err(SaveError::Partial { settings, error }) => Err(Saving::Partial(
                        *settings,
                        resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode),
                    )),
                }
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                let current = this.lock().settings.generation == generation;
                match result {
                    Ok((settings, profile)) => {
                        if current {
                            this.show_saved(settings, profile);
                            this.with_window(|app| {
                                app.global::<Settings>().set_status("saved".into());
                            });
                        } else if let Some(session) = this.lock().session.as_mut() {
                            keep_saved(session, settings, profile);
                        }
                    }
                    Err(Saving::Invalid(errors)) if current => this.with_window(|app| {
                        app.global::<Settings>()
                            .set_errors(settings_errors(&errors));
                    }),
                    Err(Saving::Invalid(errors)) => this.fail(UiError::Message {
                        code: errors.get("form").unwrap_or_default().to_owned(),
                        fallback: errors.get("form_detail").unwrap_or_default().to_owned(),
                    }),
                    Err(Saving::Failed(error)) => this.fail(error),
                    Err(Saving::Partial(settings, error)) => {
                        let UiError::Message { fallback, .. } = error else {
                            if let Some(session) = this.lock().session.as_mut() {
                                keep_saved(session, settings, None);
                            }
                            this.end_session();
                            return;
                        };
                        if current {
                            this.show_partial(settings);
                            this.with_window(|app| {
                                let screen = app.global::<Settings>();
                                screen.set_errors(SettingsErrors {
                                    form: "profile_not_saved".into(),
                                    form_detail: fallback.into(),
                                    ..SettingsErrors::default()
                                });
                            });
                        } else {
                            if let Some(session) = this.lock().session.as_mut() {
                                keep_saved(session, settings, None);
                            }
                            this.with_window(|app| {
                                let name = this
                                    .lock()
                                    .session
                                    .as_ref()
                                    .map(|s| s.settings.business_name.clone())
                                    .unwrap_or_default();
                                app.set_business_name(name.into());
                            });
                            this.fail(UiError::Message {
                                code: "profile_not_saved".into(),
                                fallback,
                            });
                        }
                    }
                }
            },
        );
    }

    /// Asks for a logo file (off the UI thread), refuses one that is too large before sending it,
    /// and uploads it; the header shows it at once.
    fn choose_logo(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_administer() || self.lock().settings.restarting {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let picker = self.lock().picker.clone();
        let screen = app.global::<Settings>();
        screen.set_logo_error("".into());
        screen.set_logo_error_detail("".into());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let worker = client.clone();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                let path = tokio::task::spawn_blocking(move || picker.open_image())
                    .await
                    .ok()
                    .flatten();
                let Some(path) = path else {
                    return Ok(false);
                };
                let uploaded = upload_logo(&worker, path).await;
                if uploaded == Err(UiError::SessionEnded)
                    && let Some(token) = used_token
                {
                    super::startup::forget_session(secrets.as_ref(), &mode, &token);
                }
                uploaded.map(|()| true)
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                this.logo_changed(shell, client, result);
            },
        );
    }

    /// Removes the logo; the header shows the name alone.
    fn remove_logo(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_administer() || self.lock().settings.restarting {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let screen = app.global::<Settings>();
        screen.set_logo_error("".into());
        screen.set_logo_error_detail("".into());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let worker = client.clone();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                worker.delete_logo().await.map(|()| true).map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                this.logo_changed(shell, client, result);
            },
        );
    }

    fn logo_changed(&self, shell: u64, client: ApiClient, result: Result<bool, UiError>) {
        match result {
            Ok(false) => {}
            Ok(true) => {
                self.with_window(|app| app.global::<Settings>().set_status("logo".into()));
                self.load_logo(shell, client);
            }
            Err(UiError::SessionEnded) => self.end_session(),
            Err(UiError::Message { code, fallback }) => self.with_window(|app| {
                let screen = app.global::<Settings>();
                screen.set_logo_error(code.into());
                screen.set_logo_error_detail(fallback.into());
            }),
        }
    }

    /// Saves the Banxico token (local mode) and restarts the embedded API with it. Until the
    /// restart ends, `busy` and `restarting` keep the other actions and the navigation waiting.
    /// The field is emptied at once, even when nothing is saved: the token stays on screen no
    /// longer than needed.
    fn save_token(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let screen = app.global::<Settings>();
        let token: String = screen.get_token().into();
        screen.set_token("".into());
        if app.get_busy() || !app.get_can_administer() {
            return;
        }
        let Some((client, _, shell)) = self.signed_in() else {
            return;
        };
        let (database, backend, generation, banxico_url) = {
            let mut inner = self.lock();
            let Some(Mode::Local { database }) = inner.mode.clone() else {
                return;
            };
            if inner.closing
                || inner.settings.restarting
                || !matches!(inner.backend, Some(Backend::Local(_)))
            {
                return;
            }
            inner.settings.restarting = true;
            (
                database,
                inner.backend.take(),
                inner.generation,
                inner.banxico_url.clone(),
            )
        };
        screen.set_status("".into());
        clear_probe(&app);
        app.set_busy(true);
        app.set_restarting(true);
        let secrets = self.secrets();
        let worker = self.clone();
        let this = self.clone();
        let handle = self.bridge.spawn_ui(
            async move {
                let mut backend = backend;
                let saved = apply_banxico_token(
                    secrets.clone(),
                    &token,
                    banxico_url,
                    &mut backend,
                    &database,
                    &client,
                )
                .await;
                let running = backend.is_some();
                worker.store_backend(generation, backend, client).await;
                (saved, running, token_in_store(secrets).await)
            },
            move |(saved, running, stored)| {
                this.lock().settings.restarting = false;
                this.with_window(|app| {
                    app.set_busy(false);
                    this.restart_ended(app);
                });
                if !this.is_current(shell) {
                    return;
                }
                if !running {
                    this.server_lost();
                    return;
                }
                this.with_window(|app| {
                    let screen = app.global::<Settings>();
                    screen.set_token_saved(stored);
                    if let Ok(saved) = &saved {
                        screen.set_session_only(saved.session_only);
                        screen.set_status(if saved.enabled { "token" } else { "no_token" }.into());
                    }
                });
                match saved {
                    Ok(_) => this.probe(),
                    Err(error) => this.fail(error),
                }
            },
        );
        let mut inner = self.lock();
        inner.connecting.retain(|running| !running.is_finished());
        inner.connecting.push(handle);
    }

    /// Closes the periods through the month typed, once its name is typed to confirm. The name
    /// is the one on screen, in the language of the UI.
    fn close_period_screen(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_administer() || self.lock().settings.restarting {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let screen = app.global::<Settings>();
        let form = ClosePeriodForm {
            through: screen.get_close_month().into(),
        };
        let typed: String = screen.get_close_confirmation().into();
        let month_name: String = form
            .month()
            .and_then(|month| i32::try_from(month).ok())
            .map(|month| screen.invoke_month_name(month).into())
            .unwrap_or_default();
        clear_close(&app);
        screen.set_status("".into());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match close_period(&client, &form, &typed, &month_name).await {
                    Ok(closed) => Ok(closed.closed_through),
                    Err(SaveError::Invalid(errors)) => Err(Saving::Invalid(errors)),
                    Err(SaveError::Failed(error) | SaveError::Partial { error, .. }) => {
                        Err(Saving::Failed(resolve_error(
                            &error,
                            used_token.as_deref(),
                            secrets.as_ref(),
                            &mode,
                        )))
                    }
                }
            },
            move |result| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                match result {
                    Ok(through) => {
                        if let Some(session) = this.lock().session.as_mut() {
                            session.settings.closed_through = Some(through);
                        }
                        this.with_window(|app| {
                            let screen = app.global::<Settings>();
                            screen.set_close_confirmation("".into());
                            show_closed(app, Some(through), super::dashboard::today_date());
                            screen.set_status("closed".into());
                        });
                    }
                    Err(Saving::Invalid(errors)) => this.with_window(|app| {
                        let screen = app.global::<Settings>();
                        let get = |field: &str| errors.get(field).unwrap_or_default().into();
                        screen.set_close_error_through(get("through"));
                        screen.set_close_error_confirmation(get("confirmation"));
                        screen.set_close_error(get("form"));
                        screen.set_close_error_detail(get("form_detail"));
                    }),
                    Err(Saving::Failed(error) | Saving::Partial(_, error)) => this.fail(error),
                }
            },
        );
    }

    /// The embedded API could not start again: the session cannot go on. The shell closes and
    /// the startup screen offers Retry (which starts the server again from the saved setting) or
    /// another mode.
    pub(super) fn server_lost(&self) {
        let mode = {
            let mut inner = self.lock();
            inner.shell_generation += 1;
            inner.session = None;
            inner.client = None;
            inner.mode.clone()
        };
        self.with_window(|app| {
            app.set_busy(false);
            self.clear_shell(app);
        });
        if mode.is_some() {
            self.show(super::startup::StartupState::Unreachable {
                message_code: "local_server".to_owned(),
            });
        } else {
            self.show_mode_picker();
        }
    }

    /// Asks the exchange-rate source for today's USD rate and shows the answer.
    fn probe(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if self.lock().settings.restarting {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let generation = self.lock().settings.generation;
        let screen = app.global::<Settings>();
        clear_probe(&app);
        screen.set_probe_status("testing".into());
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                probe_rate(&client, super::dashboard::today_date())
                    .await
                    .map_err(|error| {
                        resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                    })
            },
            move |probed| {
                if !this.settings_current(shell, generation) {
                    return;
                }
                this.with_window(|app| {
                    let screen = app.global::<Settings>();
                    match &probed {
                        Ok(Probe::Rate { rate, date }) => {
                            screen.set_probe_status("ok".into());
                            screen.set_probe_rate(rate.as_str().into());
                            screen.set_probe_date(date.format("%Y-%m-%d").to_string().into());
                        }
                        Ok(Probe::Disabled) => screen.set_probe_status("disabled".into()),
                        Err(UiError::Message { code, fallback }) => {
                            screen.set_probe_status("error".into());
                            screen.set_probe_error(code.as_str().into());
                            screen.set_probe_error_detail(fallback.as_str().into());
                        }
                        Err(UiError::SessionEnded) => screen.set_probe_status("".into()),
                    }
                });
                if let Err(UiError::SessionEnded) = probed {
                    this.end_session();
                }
            },
        );
    }
}

/// Whether the secret store holds a Banxico token, read off the async workers.
async fn token_in_store(secrets: Arc<dyn SecretStore>) -> bool {
    tokio::task::spawn_blocking(move || secrets.get(BANXICO_TOKEN_KEY))
        .await
        .ok()
        .and_then(|read| {
            read.map_err(|error| {
                tracing::warn!(%error, "the Banxico token could not be read");
            })
            .ok()
        })
        .flatten()
        .is_some_and(|token| !token.trim().is_empty())
}

/// Shows the last closed day and suggests the month to close next: the last month that has
/// ended, unless it is already closed.
fn show_closed(app: &AppWindow, closed: Option<NaiveDate>, today: NaiveDate) {
    let screen = app.global::<Settings>();
    screen.set_closed_through(
        closed
            .map(|day| day.format("%Y-%m-%d").to_string())
            .unwrap_or_default()
            .into(),
    );
    let last_ended = today.with_day(1).and_then(|first| first.pred_opt());
    let suggested = last_ended
        .filter(|end| closed.is_none_or(|closed| *end > closed))
        .map(|end| end.format("%Y-%m").to_string())
        .unwrap_or_default();
    screen.set_close_month(suggested.into());
    screen.set_close_confirmation("".into());
    clear_close(app);
    show_close_month(app);
}

/// Shows which month's name confirms the close (0: the month typed is not a month).
fn show_close_month(app: &AppWindow) {
    let screen = app.global::<Settings>();
    let form = ClosePeriodForm {
        through: screen.get_close_month().into(),
    };
    let through = form.to_request().ok().map(|request| request.through);
    let number = |value: Option<u32>| value.and_then(|v| i32::try_from(v).ok()).unwrap_or(0);
    screen.set_close_month_number(number(through.map(|day| day.month())));
    screen.set_close_through_day(number(through.map(|day| day.day())));
    screen.set_close_through_year(through.map(|day| day.year()).unwrap_or(0));
}

fn clear_close(app: &AppWindow) {
    let screen = app.global::<Settings>();
    screen.set_close_error_through("".into());
    screen.set_close_error_confirmation("".into());
    screen.set_close_error("".into());
    screen.set_close_error_detail("".into());
}

fn clear_probe(app: &AppWindow) {
    let screen = app.global::<Settings>();
    screen.set_probe_status("".into());
    screen.set_probe_rate("".into());
    screen.set_probe_date("".into());
    screen.set_probe_error("".into());
    screen.set_probe_error_detail("".into());
}

/// Paints the preview of the header with the colours being typed; a colour that does not parse
/// shows its field error and keeps the default in the preview.
fn preview_brand(app: &AppWindow) {
    let screen = app.global::<Settings>();
    let mut errors = screen.get_errors();
    let pick =
        |text: &str, error: &mut slint::SharedString, default: Color| match parse_brand_color(text)
        {
            Some(color) => {
                if error.as_str() == "invalid_colour" {
                    *error = "".into();
                }
                color
            }
            None => {
                *error = "invalid_colour".into();
                default
            }
        };
    let primary = pick(
        &screen.get_brand_primary(),
        &mut errors.brand_primary,
        super::DEFAULT_PRIMARY,
    );
    let secondary = pick(
        &screen.get_brand_secondary(),
        &mut errors.brand_secondary,
        super::DEFAULT_SECONDARY,
    );
    let accent = pick(
        &screen.get_brand_accent(),
        &mut errors.brand_accent,
        super::DEFAULT_ACCENT,
    );
    screen.set_errors(errors);
    screen.set_preview_primary(primary);
    screen.set_preview_on_primary(super::text_on(primary));
    screen.set_preview_secondary(secondary);
    screen.set_preview_accent(accent);
}

/// Shows the rate and basis fields the chosen regime takes.
fn show_regime(app: &AppWindow) {
    let screen = app.global::<Settings>();
    let regime = usize::try_from(screen.get_regime_index())
        .ok()
        .and_then(|i| TaxRegime::ALL.get(i))
        .copied()
        .unwrap_or(TaxRegime::None);
    let (takes_rate, optional_rate) = regime_rate(regime);
    screen.set_takes_rate(takes_rate);
    screen.set_rate_optional(optional_rate);
    screen.set_takes_basis(regime_takes_basis(regime));
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn failed_restart_starts_the_previous_setting_again() {
        let dir = tempfile::TempDir::new().unwrap();
        let database = dir.path().join("books.db");
        let old = EmbeddedApi::start(&database, None).await.unwrap();
        let client = ApiClient::new(old.base_url()).unwrap();
        let old_url = client.base_url();
        let mut backend = Some(Backend::Local(old));
        let calls = AtomicUsize::new(0);
        let seen = std::sync::Mutex::new(Vec::new());
        let result = restart_embedded(
            &mut backend,
            |config: Option<BanxicoConfig>| {
                let call = calls.fetch_add(1, Ordering::SeqCst);
                seen.lock().unwrap().push(config.clone());
                let database = database.clone();
                async move {
                    if call == 0 {
                        Err(EmbedError::Bind("refused".into()))
                    } else {
                        EmbeddedApi::start(&database, config).await
                    }
                }
            },
            Some(BanxicoConfig::new("new")),
            None,
            &client,
        )
        .await;
        assert_eq!(
            result,
            Err(UiError::Message {
                code: "restart_failed".into(),
                fallback: "the local server could not listen on 127.0.0.1: refused".into(),
            })
        );
        assert_eq!(
            *seen.lock().unwrap(),
            vec![Some(BanxicoConfig::new("new")), None]
        );
        assert_ne!(client.base_url(), old_url);
        assert!(client.health().await.is_ok());
        let Some(Backend::Local(api)) = backend else {
            panic!("the previous setting runs again");
        };
        assert_eq!(client.base_url(), api.base_url());
        api.stop().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn restart_that_fails_twice_says_the_server_is_down() {
        let dir = tempfile::TempDir::new().unwrap();
        let database = dir.path().join("books.db");
        let old = EmbeddedApi::start(&database, None).await.unwrap();
        let client = ApiClient::new(old.base_url()).unwrap();
        let mut backend = Some(Backend::Local(old));
        let result = restart_embedded(
            &mut backend,
            |_: Option<BanxicoConfig>| async { Err(EmbedError::Bind("refused".into())) },
            None,
            None,
            &client,
        )
        .await;
        assert!(matches!(
            result,
            Err(UiError::Message { ref code, .. }) if code == "local_server"
        ));
        assert!(backend.is_none());
        assert_eq!(handle(&client).await, "network");
    }

    async fn handle(client: &ApiClient) -> String {
        match super::super::handle_error(&client.health().await.unwrap_err()) {
            UiError::Message { code, .. } => code,
            UiError::SessionEnded => "session_ended".into(),
        }
    }

    #[test]
    fn logo_types_follow_the_extension() {
        assert_eq!(logo_media_type(Path::new("logo.PNG")), Some(PNG));
        assert_eq!(logo_media_type(Path::new("logo.jpeg")), Some(JPEG));
        assert_eq!(logo_media_type(Path::new("logo.jpg")), Some(JPEG));
        assert_eq!(logo_media_type(Path::new("logo.svg")), Some(SVG));
        assert_eq!(logo_media_type(Path::new("logo.gif")), None);
        assert_eq!(logo_media_type(Path::new("logo")), None);
    }

    #[test]
    fn regimes_take_what_the_api_expects() {
        let form = |regime, rate: &str, basis| RegimeForm {
            regime,
            rate: rate.into(),
            basis,
        };
        let dto = form(TaxRegime::ResicoPf, "12", Some(IsrBasis::Income))
            .to_dto()
            .unwrap();
        assert_eq!((dto.rate_bp, dto.basis), (None, None));
        let dto = form(TaxRegime::PersonaMoralGeneral, "", None)
            .to_dto()
            .unwrap();
        assert_eq!((dto.rate_bp, dto.basis), (None, None));
        let dto = form(
            TaxRegime::ActividadEmpresarial,
            "25",
            Some(IsrBasis::Income),
        )
        .to_dto()
        .unwrap();
        assert_eq!((dto.rate_bp, dto.basis), (Some(2500), None));
        let errors = form(TaxRegime::ActividadEmpresarial, "", None)
            .to_dto()
            .unwrap_err();
        assert_eq!(errors.get("regime_rate"), Some("required"));
        let errors = form(TaxRegime::Custom, "0", None).to_dto().unwrap_err();
        assert_eq!(errors.get("regime_rate"), Some("rate_range"));
        assert_eq!(errors.get("regime_basis"), Some("required"));
        let dto = form(TaxRegime::Custom, "1.5", Some(IsrBasis::Income))
            .to_dto()
            .unwrap();
        assert_eq!(
            (dto.rate_bp, dto.basis),
            (Some(150), Some(IsrBasis::Income))
        );
    }
}
