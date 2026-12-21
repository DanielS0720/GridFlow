//! Whether this app and a server can work together.

use gridflow_api::routes::health::HealthResponse;

/// The lowest database schema (migration number) this app understands.
pub const MIN_SCHEMA_VERSION: i64 = 11;

/// Whether this app can talk to a server, and which side must be updated if not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Compatibility {
    Compatible,
    /// The server is older than the app supports.
    UpdateServer {
        server: String,
        app: String,
    },
    /// The server is newer than the app understands.
    UpdateApp {
        server: String,
        app: String,
    },
}

/// Compares the app's version with the server's `/health` answer.
///
/// Before 1.0 every minor version may change the API, so the minor versions must be equal
/// (`0.3.x` works with `0.3.y`). From 1.0 the major versions must be equal and the server's
/// minor version at least the app's (a newer server only adds). A server whose schema is below
/// [`MIN_SCHEMA_VERSION`], or whose version cannot be read, must be updated.
pub fn check_compatibility(app_version: &str, health: &HealthResponse) -> Compatibility {
    let server = health.version.clone();
    let app = app_version.to_owned();
    let update_server = || Compatibility::UpdateServer {
        server: server.clone(),
        app: app.clone(),
    };
    let update_app = || Compatibility::UpdateApp {
        server: server.clone(),
        app: app.clone(),
    };
    if health.schema_version < MIN_SCHEMA_VERSION {
        return update_server();
    }
    let (Some(app_parts), Some(server_parts)) =
        (major_minor(app_version), major_minor(&health.version))
    else {
        return update_server();
    };
    let ((app_major, app_minor), (server_major, server_minor)) = (app_parts, server_parts);
    if server_major < app_major {
        return update_server();
    }
    if server_major > app_major {
        return update_app();
    }
    if server_minor < app_minor {
        update_server()
    } else if server_minor > app_minor && app_major == 0 {
        update_app()
    } else {
        Compatibility::Compatible
    }
}

/// The major and minor numbers of a `major.minor.patch` version (a pre-release suffix is
/// ignored).
fn major_minor(version: &str) -> Option<(u64, u64)> {
    let mut parts = version.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    parts.next()?;
    Some((major, minor))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health(version: &str, schema_version: i64) -> HealthResponse {
        HealthResponse {
            status: "ok".into(),
            initialized: true,
            version: version.into(),
            schema_version,
            capabilities: Some(Vec::new()),
        }
    }

    fn check(app: &str, server: &str) -> Compatibility {
        check_compatibility(app, &health(server, MIN_SCHEMA_VERSION))
    }

    fn update_server(server: &str, app: &str) -> Compatibility {
        Compatibility::UpdateServer {
            server: server.into(),
            app: app.into(),
        }
    }

    fn update_app(server: &str, app: &str) -> Compatibility {
        Compatibility::UpdateApp {
            server: server.into(),
            app: app.into(),
        }
    }

    #[test]
    fn compatibility_rules() {
        assert_eq!(check("0.3.0", "0.3.4"), Compatibility::Compatible);
        assert_eq!(check("0.3.0", "0.2.9"), update_server("0.2.9", "0.3.0"));
        assert_eq!(check("0.3.0", "0.4.0"), update_app("0.4.0", "0.3.0"));
        assert_eq!(
            check_compatibility("0.3.0", &health("0.3.4", 10)),
            update_server("0.3.4", "0.3.0")
        );
        assert_eq!(check("1.2.0", "1.5.0"), Compatibility::Compatible);
        assert_eq!(check("1.2.0", "1.1.0"), update_server("1.1.0", "1.2.0"));
        assert_eq!(check("1.2.0", "2.0.0"), update_app("2.0.0", "1.2.0"));
    }

    #[test]
    fn an_older_server_without_capabilities_still_parses() {
        let old = r#"{"status":"ok","initialized":true,"version":"0.3.0","schema_version":11}"#;
        let health: HealthResponse = serde_json::from_str(old).unwrap();
        assert_eq!(health.capabilities, None);
        assert_eq!(
            check_compatibility("0.3.1", &health),
            Compatibility::Compatible
        );
    }

    #[test]
    fn edge_versions() {
        assert_eq!(check("0.3.0", "1.0.0"), update_app("1.0.0", "0.3.0"));
        assert_eq!(check("1.0.0", "0.9.0"), update_server("0.9.0", "1.0.0"));
        assert_eq!(check("0.3.0", "0.3.1-beta.1"), Compatibility::Compatible);
        assert_eq!(
            check("0.3.0", "not a version"),
            update_server("not a version", "0.3.0")
        );
    }
}
