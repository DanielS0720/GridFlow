//! Runtime configuration and the choice of storage backend.

use std::fmt;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use gridflow_store::{Store, StoreError};
use gridflow_store_postgres::PgStore;
use gridflow_store_sqlite::SqliteStore;
use thiserror::Error;

use crate::client_ip::TrustedProxies;
use crate::fx::DEFAULT_BANXICO_URL;
use crate::setup_code::SetupCode;

const DEFAULT_DATABASE_URL: &str = "sqlite://gridflow.db";
const DEFAULT_BIND: &str = "127.0.0.1:8080";

/// Why the configuration could not be built from the environment.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("GRIDFLOW_BIND must be a socket address such as 127.0.0.1:8080, got {value:?}")]
    InvalidBind { value: String },
    #[error("GRIDFLOW_BANXICO_URL must start with http:// or https://")]
    InvalidBanxicoUrl,
    #[error(
        "GRIDFLOW_TRUSTED_PROXIES must be addresses or ranges such as 172.28.0.0/16, separated by \
         commas, got {value:?}"
    )]
    InvalidTrustedProxies { value: String },
    /// It does not repeat the value, which is a secret.
    #[error(
        "GRIDFLOW_SETUP_CODE is too easy to guess or not a valid code: use 12 to 64 digits and \
         letters (no U), at least 5 of them different, or leave it empty and the server makes one"
    )]
    InvalidSetupCode,
}

/// What the server needs to start.
///
/// `Debug` hides the password inside `database_url` and the Banxico token, so a configuration
/// can be logged safely. The setup code hides itself.
#[derive(Clone, PartialEq, Eq)]
pub struct Config {
    pub database_url: String,
    pub bind: SocketAddr,
    /// The access token of Banxico's SIE API. `None` turns the exchange-rate suggestions off.
    pub banxico_token: Option<String>,
    /// Where Banxico's SIE API lives.
    pub banxico_url: String,
    /// The reverse proxies whose `X-Forwarded-For` is believed.
    pub trusted_proxies: TrustedProxies,
    /// The setup code chosen by the administrator. `None` lets the server make one.
    pub setup_code: Option<SetupCode>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("database_url", &redact_url_password(&self.database_url))
            .field("bind", &self.bind)
            .field(
                "banxico_token",
                &self.banxico_token.as_ref().map(|_| REDACTED),
            )
            .field("banxico_url", &redact_url_password(&self.banxico_url))
            .field("trusted_proxies", &self.trusted_proxies)
            .field("setup_code", &self.setup_code)
            .finish()
    }
}

const REDACTED: &str = "***";

/// Replaces the password of a database URL with `***`: the `:password` part of the userinfo
/// (`postgres://user:secret@host/db`) and the value of a `password` query parameter.
///
/// A URL whose password contains an unencoded `/` or `?` cannot be split reliably, because the
/// rest of the password then looks like a path or a query. Whenever an `@` is left outside the
/// userinfo of such a URL, the whole string is hidden instead. A string that is not a URL with a
/// scheme but still contains an `@` is hidden entirely too. `sqlite` URLs have no userinfo and
/// may contain `@` in their file path, so they are exempt.
pub(crate) fn redact_url_password(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return if url.contains('@') {
            REDACTED.to_owned()
        } else {
            url.to_owned()
        };
    };
    let (location, query) = match rest.split_once('?') {
        Some((location, query)) => (location, Some(query)),
        None => (rest, None),
    };
    let (authority, path) = match location.find('/') {
        Some(slash) => location.split_at(slash),
        None => (location, ""),
    };
    let at_outside_userinfo = path.contains('@') || query.is_some_and(|query| query.contains('@'));
    if at_outside_userinfo && !scheme.eq_ignore_ascii_case("sqlite") {
        return REDACTED.to_owned();
    }
    let authority = match authority.rsplit_once('@') {
        Some((userinfo, host)) => match userinfo.split_once(':') {
            Some((user, _)) => format!("{user}:{REDACTED}@{host}"),
            None => authority.to_owned(),
        },
        None => authority.to_owned(),
    };
    let mut redacted = format!("{scheme}://{authority}{path}");
    if let Some(query) = query {
        let pairs: Vec<String> = query
            .split('&')
            .map(|pair| match pair.split_once('=') {
                Some((key, _)) if key.eq_ignore_ascii_case("password") => {
                    format!("{key}={REDACTED}")
                }
                _ => pair.to_owned(),
            })
            .collect();
        redacted.push('?');
        redacted.push_str(&pairs.join("&"));
    }
    redacted
}

/// `GRIDFLOW_DATABASE_URL`, or `sqlite://gridflow.db` when it is not set.
fn database_url(lookup: &impl Fn(&str) -> Option<String>) -> String {
    lookup("GRIDFLOW_DATABASE_URL").unwrap_or_else(|| DEFAULT_DATABASE_URL.to_owned())
}

/// The database URL alone, read like [`Config::from_env`] reads it, for commands that need the
/// database but not the rest of the configuration.
pub fn database_url_from_env() -> String {
    database_url(&|name| std::env::var(name).ok())
}

/// `GRIDFLOW_BIND`, or `127.0.0.1:8080` when it is not set.
fn bind_address(lookup: &impl Fn(&str) -> Option<String>) -> Result<SocketAddr, ConfigError> {
    let bind = lookup("GRIDFLOW_BIND").unwrap_or_else(|| DEFAULT_BIND.to_owned());
    bind.parse()
        .map_err(|_| ConfigError::InvalidBind { value: bind })
}

/// The address alone, read like [`Config::from_env`] reads it, for the health check.
pub fn bind_from_env() -> Result<SocketAddr, ConfigError> {
    bind_address(&|name| std::env::var(name).ok())
}

impl Config {
    /// Reads `GRIDFLOW_DATABASE_URL` (default `sqlite://gridflow.db`), `GRIDFLOW_BIND`
    /// (default `127.0.0.1:8080`), `GRIDFLOW_BANXICO_TOKEN` (default none: exchange-rate
    /// suggestions are off; surrounding whitespace is dropped and an empty value counts as
    /// none), `GRIDFLOW_BANXICO_URL` (default Banxico's SIE API), `GRIDFLOW_TRUSTED_PROXIES`
    /// (addresses or CIDR ranges separated by commas; default none) and `GRIDFLOW_SETUP_CODE`
    /// (default none, also when empty; one that [`SetupCode::parse`] refuses is an error).
    pub fn from_env() -> Result<Config, ConfigError> {
        Config::from_lookup(|name| std::env::var(name).ok())
    }

    fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Config, ConfigError> {
        let database_url = database_url(&lookup);
        let bind = bind_address(&lookup)?;
        let banxico_token = lookup("GRIDFLOW_BANXICO_TOKEN")
            .map(|token| token.trim().to_owned())
            .filter(|token| !token.is_empty());
        let banxico_url = lookup("GRIDFLOW_BANXICO_URL")
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| DEFAULT_BANXICO_URL.to_owned());
        if !banxico_url.starts_with("https://") && !banxico_url.starts_with("http://") {
            return Err(ConfigError::InvalidBanxicoUrl);
        }
        let trusted_proxies =
            TrustedProxies::parse(&lookup("GRIDFLOW_TRUSTED_PROXIES").unwrap_or_default())
                .map_err(|value| ConfigError::InvalidTrustedProxies { value })?;
        let setup_code = lookup("GRIDFLOW_SETUP_CODE")
            .filter(|code| !code.trim().is_empty())
            .map(|code| SetupCode::parse(&code).ok_or(ConfigError::InvalidSetupCode))
            .transpose()?;
        Ok(Config {
            database_url,
            bind,
            banxico_token,
            banxico_url,
            trusted_proxies,
            setup_code,
        })
    }
}

/// Opens the store the URL points at: `sqlite:` for SQLite, `postgres:` or `postgresql:` for
/// PostgreSQL.
pub async fn open_store(url: &str) -> Result<Arc<dyn Store>, StoreError> {
    if url.starts_with("sqlite:") {
        Ok(Arc::new(SqliteStore::connect(url).await?))
    } else if url.starts_with("postgres:") || url.starts_with("postgresql:") {
        Ok(Arc::new(PgStore::connect(url).await?))
    } else {
        Err(StoreError::Backend(
            "unsupported database url scheme".into(),
        ))
    }
}

/// Opens an existing store as [`open_store`] does, but never creates a SQLite database file: a
/// missing file is [`StoreError::NotFound`]. PostgreSQL never creates databases anyway.
pub async fn open_existing_store(url: &str) -> Result<Arc<dyn Store>, StoreError> {
    if url.starts_with("sqlite:") {
        Ok(Arc::new(SqliteStore::connect_existing(url).await?))
    } else {
        open_store(url).await
    }
}

/// Opens (creating it if missing) the SQLite database file at `path`, as [`open_store`] does for
/// a `sqlite:` URL but without writing the path into a URL, so spaces and accents in it are
/// safe. A database from a newer GridFlow is refused with
/// [`StoreError::Conflict`]`("database_too_new")` and left untouched. For the desktop app's
/// embedded API.
pub async fn open_sqlite_file(path: &Path) -> Result<Arc<dyn Store>, StoreError> {
    Ok(Arc::new(SqliteStore::open_file(path).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn defaults_apply_when_the_environment_is_empty() {
        let config = Config::from_lookup(lookup(&[])).unwrap();
        assert_eq!(config.database_url, "sqlite://gridflow.db");
        assert_eq!(config.bind, "127.0.0.1:8080".parse().unwrap());
        assert_eq!(config.banxico_token, None);
        assert_eq!(
            config.banxico_url,
            "https://www.banxico.org.mx/SieAPIRest/service/v1"
        );
        assert_eq!(config.trusted_proxies, TrustedProxies::default());
    }

    #[test]
    fn the_database_url_alone_follows_the_same_rules() {
        assert_eq!(database_url(&lookup(&[])), "sqlite://gridflow.db");
        let url = database_url(&lookup(&[
            ("GRIDFLOW_DATABASE_URL", "postgres://u:p@db/gridflow"),
            ("GRIDFLOW_BIND", "not-an-address"),
        ]));
        assert_eq!(url, "postgres://u:p@db/gridflow");
    }

    #[test]
    fn environment_values_override_the_defaults() {
        let config = Config::from_lookup(lookup(&[
            ("GRIDFLOW_DATABASE_URL", "postgres://u:p@db/gridflow"),
            ("GRIDFLOW_BIND", "0.0.0.0:9000"),
            ("GRIDFLOW_BANXICO_TOKEN", " abc123 "),
            ("GRIDFLOW_BANXICO_URL", "http://127.0.0.1:9/v1"),
        ]))
        .unwrap();
        assert_eq!(config.database_url, "postgres://u:p@db/gridflow");
        assert_eq!(config.bind, "0.0.0.0:9000".parse().unwrap());
        assert_eq!(config.banxico_token.as_deref(), Some("abc123"));
        assert_eq!(config.banxico_url, "http://127.0.0.1:9/v1");
    }

    #[test]
    fn an_empty_banxico_token_or_url_counts_as_unset() {
        let config = Config::from_lookup(lookup(&[
            ("GRIDFLOW_BANXICO_TOKEN", "  "),
            ("GRIDFLOW_BANXICO_URL", ""),
        ]))
        .unwrap();
        assert_eq!(config.banxico_token, None);
        assert_eq!(config.banxico_url, DEFAULT_BANXICO_URL);
    }

    #[test]
    fn a_banxico_url_without_a_scheme_is_rejected() {
        let error =
            Config::from_lookup(lookup(&[("GRIDFLOW_BANXICO_URL", "banxico.org.mx")])).unwrap_err();
        assert!(matches!(error, ConfigError::InvalidBanxicoUrl), "{error:?}");
    }

    #[test]
    fn trusted_proxies_are_read_and_a_wrong_one_stops_the_start() {
        let config = Config::from_lookup(lookup(&[(
            "GRIDFLOW_TRUSTED_PROXIES",
            "172.28.0.0/16, ::1",
        )]))
        .unwrap();
        let expected = TrustedProxies::parse("172.28.0.0/16,::1").unwrap();
        assert_eq!(config.trusted_proxies, expected);
        let error =
            Config::from_lookup(lookup(&[("GRIDFLOW_TRUSTED_PROXIES", "::1,caddy")])).unwrap_err();
        assert!(error.to_string().contains("\"caddy\""), "{error}");
    }

    #[test]
    fn a_setup_code_is_read_and_an_empty_one_counts_as_unset() {
        let read = |value| Config::from_lookup(lookup(&[("GRIDFLOW_SETUP_CODE", value)]));
        let code = read(" 7kq0-m1xw-93tb ").unwrap().setup_code.unwrap();
        assert_eq!(code.reveal(), "7KQ0-M1XW-93TB");
        for empty in ["", "  "] {
            assert_eq!(read(empty).unwrap().setup_code, None);
        }
        assert_eq!(Config::from_lookup(lookup(&[])).unwrap().setup_code, None);
    }

    #[test]
    fn a_weak_setup_code_stops_the_start_without_being_shown() {
        for weak in ["hunter2", "XXXX-XXXX-XXXX", "a quick brown fox", "---"] {
            let error = Config::from_lookup(lookup(&[("GRIDFLOW_SETUP_CODE", weak)])).unwrap_err();
            assert!(matches!(error, ConfigError::InvalidSetupCode), "{error:?}");
            assert!(error.to_string().contains("GRIDFLOW_SETUP_CODE"));
            assert!(!format!("{error} {error:?}").contains(weak));
        }
    }

    #[test]
    fn config_debug_never_shows_the_setup_code() {
        let config =
            Config::from_lookup(lookup(&[("GRIDFLOW_SETUP_CODE", "7KQ0-M1XW-93TB")])).unwrap();
        let debug = format!("{config:?}");
        assert!(!debug.contains("7KQ0"), "{debug}");
        assert!(debug.contains("setup_code: Some(<redacted>)"), "{debug}");
    }

    #[test]
    fn config_debug_redacts_the_token() {
        let config = Config::from_lookup(lookup(&[
            ("GRIDFLOW_BANXICO_TOKEN", "s3cr3t-token"),
            (
                "GRIDFLOW_BANXICO_URL",
                "https://user:hunter2@example.test/v1",
            ),
        ]))
        .unwrap();
        for debug in [format!("{config:?}"), format!("{config:#?}")] {
            assert!(!debug.contains("s3cr3t-token"), "{debug}");
            assert!(!debug.contains("hunter2"), "{debug}");
            assert!(debug.contains("***"), "{debug}");
        }
        let none = Config::from_lookup(lookup(&[])).unwrap();
        assert!(format!("{none:?}").contains("banxico_token: None"));
    }

    #[test]
    fn an_invalid_bind_address_is_reported_with_its_value() {
        let error =
            Config::from_lookup(lookup(&[("GRIDFLOW_BIND", "not-an-address")])).unwrap_err();
        assert!(matches!(&error, ConfigError::InvalidBind { value } if value == "not-an-address"));
        assert!(error.to_string().contains("not-an-address"));
    }

    #[test]
    fn debug_output_hides_the_database_password() {
        let config = Config::from_lookup(lookup(&[(
            "GRIDFLOW_DATABASE_URL",
            "postgres://gridflow:hunter2@db.internal:5432/gridflow",
        )]))
        .unwrap();
        let debug = format!("{config:?}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(debug.contains("postgres://gridflow:***@db.internal:5432/gridflow"));
        assert!(debug.contains("127.0.0.1:8080"));
        assert!(!format!("{config:#?}").contains("hunter2"));
    }

    #[test]
    fn redaction_covers_every_place_a_password_can_hide() {
        let cases = [
            ("postgres://u:p@host/db", "postgres://u:***@host/db"),
            (
                "postgresql://u:p@host:5432/db",
                "postgresql://u:***@host:5432/db",
            ),
            ("postgres://u:p%40ss@host/db", "postgres://u:***@host/db"),
            ("postgres://u:p@ss:w@host/db", "postgres://u:***@host/db"),
            ("postgres://u:@host/db", "postgres://u:***@host/db"),
            ("postgres://:p@host/db", "postgres://:***@host/db"),
            ("postgres://u:p@host", "postgres://u:***@host"),
            (
                "postgres://u:p@host/db?sslmode=require",
                "postgres://u:***@host/db?sslmode=require",
            ),
            (
                "postgres://host/db?user=u&password=p&x=1",
                "postgres://host/db?user=u&password=***&x=1",
            ),
            (
                "postgres://host/db?PASSWORD=p",
                "postgres://host/db?PASSWORD=***",
            ),
            ("postgres://host:5432/db", "postgres://host:5432/db"),
            ("postgres://u@host/db", "postgres://u@host/db"),
            ("sqlite://gridflow.db", "sqlite://gridflow.db"),
            (
                "sqlite:///home/u@x/gridflow.db",
                "sqlite:///home/u@x/gridflow.db",
            ),
            ("sqlite:gridflow.db", "sqlite:gridflow.db"),
            ("user:secret@host/db", "***"),
            ("postgres://u:pa/ss@host/db", "***"),
            ("postgres://u:pa?ss@host/db", "***"),
            ("postgres://u:p@/ss@host/db", "***"),
            ("postgres://u:pa?ss#x@host/db?sslmode=require", "***"),
            ("postgres://host/db?options=a@b", "***"),
        ];
        for (url, expected) in cases {
            assert_eq!(redact_url_password(url), expected, "{url}");
        }
    }

    #[tokio::test]
    async fn an_unsupported_scheme_is_rejected() {
        let error = open_store("mysql://x").await.err();
        assert_eq!(
            error,
            Some(StoreError::Backend(
                "unsupported database url scheme".into()
            ))
        );
    }
}
