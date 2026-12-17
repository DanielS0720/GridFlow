//! Runtime configuration and the choice of storage backend.

use std::net::SocketAddr;
use std::sync::Arc;

use gridflow_store::{Store, StoreError};
use gridflow_store_postgres::PgStore;
use gridflow_store_sqlite::SqliteStore;
use thiserror::Error;

const DEFAULT_DATABASE_URL: &str = "sqlite://gridflow.db";
const DEFAULT_BIND: &str = "127.0.0.1:8080";

/// Why the configuration could not be built from the environment.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("GRIDFLOW_BIND must be a socket address such as 127.0.0.1:8080, got {value:?}")]
    InvalidBind { value: String },
}

/// What the server needs to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub database_url: String,
    pub bind: SocketAddr,
}

impl Config {
    /// Reads `GRIDFLOW_DATABASE_URL` (default `sqlite://gridflow.db`) and `GRIDFLOW_BIND`
    /// (default `127.0.0.1:8080`).
    pub fn from_env() -> Result<Config, ConfigError> {
        Config::from_lookup(|name| std::env::var(name).ok())
    }

    fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Config, ConfigError> {
        let database_url =
            lookup("GRIDFLOW_DATABASE_URL").unwrap_or_else(|| DEFAULT_DATABASE_URL.to_owned());
        let bind = lookup("GRIDFLOW_BIND").unwrap_or_else(|| DEFAULT_BIND.to_owned());
        let bind = bind
            .parse()
            .map_err(|_| ConfigError::InvalidBind { value: bind })?;
        Ok(Config { database_url, bind })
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
    }

    #[test]
    fn environment_values_override_the_defaults() {
        let config = Config::from_lookup(lookup(&[
            ("GRIDFLOW_DATABASE_URL", "postgres://u:p@db/gridflow"),
            ("GRIDFLOW_BIND", "0.0.0.0:9000"),
        ]))
        .unwrap();
        assert_eq!(config.database_url, "postgres://u:p@db/gridflow");
        assert_eq!(config.bind, "0.0.0.0:9000".parse().unwrap());
    }

    #[test]
    fn an_invalid_bind_address_is_reported_with_its_value() {
        let error =
            Config::from_lookup(lookup(&[("GRIDFLOW_BIND", "not-an-address")])).unwrap_err();
        assert!(matches!(&error, ConfigError::InvalidBind { value } if value == "not-an-address"));
        assert!(error.to_string().contains("not-an-address"));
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
