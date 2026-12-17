//! Banxico's `FIX` exchange rate (series `SF43718`) through the SIE REST API.

use std::fmt;
use std::sync::Once;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{Days, NaiveDate};
use gridflow_core::ExchangeRate;
use reqwest::header::{ACCEPT, HeaderValue};
use reqwest::redirect::Policy;
use serde::Deserialize;

use super::{FxError, FxSource};
use crate::config::redact_url_password;

/// Where the SIE REST API lives.
pub const DEFAULT_BANXICO_URL: &str = "https://www.banxico.org.mx/SieAPIRest/service/v1";

/// The SIE series of the `FIX` rate: pesos per US dollar, published on business days.
const FIX_SERIES: &str = "SF43718";
/// How far back a request looks: long enough to cross any run of weekends and holidays.
const WINDOW_DAYS: u64 = 10;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The USD `FIX` rate from Banxico's SIE API, which needs a free token (`Bmx-Token`).
///
/// `Debug` hides the token and any password inside the URL.
pub struct BanxicoFix {
    client: reqwest::Client,
    base_url: String,
    token: HeaderValue,
}

impl fmt::Debug for BanxicoFix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BanxicoFix")
            .field("base_url", &redact_url_password(&self.base_url))
            .field("token", &"***")
            .finish()
    }
}

impl BanxicoFix {
    /// A client for the API at `base_url` (without a trailing slash, such as
    /// [`DEFAULT_BANXICO_URL`]) that sends `token`.
    ///
    /// Requests time out after 10 seconds and never follow a redirect, so the token cannot be
    /// sent to a host the configured URL did not name. TLS is rustls with the `ring` provider.
    pub fn new(base_url: impl Into<String>, token: &str) -> Result<BanxicoFix, FxError> {
        install_crypto_provider();
        let mut token = HeaderValue::from_str(token)
            .map_err(|_| FxError::Config("the token is not a valid HTTP header value"))?;
        token.set_sensitive(true);
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(Policy::none())
            .build()
            .map_err(|_| FxError::Config("the HTTP client cannot be built"))?;
        Ok(BanxicoFix {
            client,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            token,
        })
    }
}

/// Installs the TLS crypto provider every `reqwest::Client` of the process needs, once: reqwest
/// is built without a bundled one, and building a client panics when none is installed.
///
/// The provider is the `ring` one that `sqlx` already uses, which builds on every platform
/// without a C++ toolchain (unlike `aws-lc-rs`). A provider installed earlier is left in place.
/// [`BanxicoFix::new`] calls this; call it before building any other client.
#[allow(
    deprecated,
    reason = "rustls deprecates the ring provider only because it has no post-quantum key exchange, which the Banxico API does not need"
)]
pub fn install_crypto_provider() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[async_trait]
impl FxSource for BanxicoFix {
    async fn usd_fix(
        &self,
        on_or_before: NaiveDate,
    ) -> Result<Option<(NaiveDate, ExchangeRate)>, FxError> {
        let from = on_or_before
            .checked_sub_days(Days::new(WINDOW_DAYS))
            .unwrap_or(NaiveDate::MIN);
        let url = format!(
            "{}/series/{FIX_SERIES}/datos/{from}/{on_or_before}",
            self.base_url
        );
        let response = self
            .client
            .get(url)
            .header("Bmx-Token", self.token.clone())
            .header(ACCEPT, "application/json")
            .send()
            .await
            .map_err(transport_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(FxError::Status(status.as_u16()));
        }
        let reply: Reply = response.json().await.map_err(|error| {
            if error.is_decode() {
                FxError::Malformed
            } else {
                transport_error(error)
            }
        })?;
        latest_published(reply, on_or_before)
    }
}

/// Only the kind of failure is kept: reqwest's own text can carry the URL.
fn transport_error(error: reqwest::Error) -> FxError {
    FxError::Transport(if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connection"
    } else {
        "request"
    })
}

/// `{"bmx": {"series": [{"datos": [{"fecha": "14/01/2027", "dato": "17.1234"}]}]}}`
#[derive(Debug, Deserialize)]
struct Reply {
    bmx: Bmx,
}

#[derive(Debug, Deserialize)]
struct Bmx {
    series: Vec<Series>,
}

/// A window without a single published day comes without `datos`.
#[derive(Debug, Deserialize)]
struct Series {
    #[serde(default)]
    datos: Vec<Datum>,
}

#[derive(Debug, Deserialize)]
struct Datum {
    /// `dd/mm/yyyy`.
    fecha: String,
    /// A decimal such as `17.1234`, or text such as `N/E` on a day without a published rate.
    dato: String,
}

/// The rate of the latest day that is not after `on_or_before` and has a numeric `dato`.
fn latest_published(
    reply: Reply,
    on_or_before: NaiveDate,
) -> Result<Option<(NaiveDate, ExchangeRate)>, FxError> {
    let series = reply
        .bmx
        .series
        .into_iter()
        .next()
        .ok_or(FxError::Malformed)?;
    let mut latest: Option<(NaiveDate, ExchangeRate)> = None;
    for datum in series.datos {
        let date =
            NaiveDate::parse_from_str(&datum.fecha, "%d/%m/%Y").map_err(|_| FxError::Malformed)?;
        if date > on_or_before {
            continue;
        }
        let Ok(rate) = ExchangeRate::parse(&datum.dato) else {
            continue;
        };
        if latest.is_none_or(|(best, _)| date > best) {
            latest = Some((date, rate));
        }
    }
    Ok(latest)
}
