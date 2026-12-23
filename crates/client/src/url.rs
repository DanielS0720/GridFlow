//! The rule for the server URL a user types.

use url::{Host, Url};

use crate::ClientError;

/// Reads the server URL a user typed.
///
/// Surrounding spaces are ignored and a URL without a scheme gets `https://`. `https` is accepted
/// for any host; plain `http` only for this computer (`localhost`, `127.0.0.1` or `::1`), because
/// the password and the token would otherwise cross the network unencrypted
/// ([`ClientError::InsecureUrl`]). Other schemes, a query, a fragment or a user name or password
/// in the URL are [`ClientError::InvalidUrl`]. The path is always `/`.
pub fn parse_server_url(text: &str) -> Result<Url, ClientError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ClientError::InvalidUrl("the URL is empty".into()));
    }
    let with_scheme = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    let mut url =
        Url::parse(&with_scheme).map_err(|error| ClientError::InvalidUrl(error.to_string()))?;
    match url.scheme() {
        "https" => {}
        "http" if is_this_computer(&url) => {}
        "http" => return Err(ClientError::InsecureUrl),
        other => {
            return Err(ClientError::InvalidUrl(format!(
                "the scheme must be https, not {other}"
            )));
        }
    }
    if url.host().is_none() {
        return Err(ClientError::InvalidUrl("the URL has no host".into()));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(ClientError::InvalidUrl(
            "the URL must not have a query or a fragment".into(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ClientError::InvalidUrl(
            "the URL must not contain a user name or password".into(),
        ));
    }
    url.set_path("/");
    Ok(url)
}

fn is_this_computer(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(address)) => address == std::net::Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(address)) => address == std::net::Ipv6Addr::LOCALHOST,
        None => false,
    }
}

/// Whether requests to `url` stay on this computer: `localhost`, all of `127.0.0.0/8` or `::1`.
pub(crate) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => domain
            .strip_suffix('.')
            .unwrap_or(domain)
            .eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.to_canonical().is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_is_this_computer_only() {
        let check = |text: &str| is_loopback(&Url::parse(text).unwrap());
        for this_computer in [
            "http://127.0.0.1:8080/",
            "http://127.0.0.2/",
            "http://127.255.255.254/",
            "http://[::1]:9/",
            "http://[::ffff:127.0.0.1]/",
            "https://LOCALHOST:8443/",
            "http://localhost./",
        ] {
            assert!(check(this_computer), "{this_computer}");
        }
        for remote in [
            "https://gridflow.example.com/",
            "https://localhost.evil.com/",
            "https://127.0.0.1.nip.io/",
            "http://128.0.0.1/",
            "http://192.168.1.10/",
            "http://0.0.0.0/",
            "http://[::2]/",
        ] {
            assert!(!check(remote), "{remote}");
        }
    }

    fn ok(text: &str) -> String {
        parse_server_url(text).unwrap().to_string()
    }

    #[test]
    fn server_url_rules() {
        assert_eq!(ok("gridflow.example.com"), "https://gridflow.example.com/");
        assert_eq!(
            ok("  https://gridflow.example.com:8443/some/path  "),
            "https://gridflow.example.com:8443/"
        );
        assert_eq!(
            parse_server_url("http://example.com"),
            Err(ClientError::InsecureUrl)
        );
        assert_eq!(ok("http://localhost:8080"), "http://localhost:8080/");
        assert_eq!(ok("HTTP://LOCALHOST:8080"), "http://localhost:8080/");
        assert_eq!(
            parse_server_url("http://localhost.evil.com"),
            Err(ClientError::InsecureUrl)
        );
        assert_eq!(
            parse_server_url("http://127.0.0.1.nip.io"),
            Err(ClientError::InsecureUrl)
        );
        assert_eq!(ok("http://127.0.0.1"), "http://127.0.0.1/");
        assert_eq!(ok("http://[::1]:9"), "http://[::1]:9/");
        assert_eq!(ok("localhost:8080"), "https://localhost:8080/");
        assert!(matches!(
            parse_server_url("ftp://x"),
            Err(ClientError::InvalidUrl(_))
        ));
        assert!(matches!(
            parse_server_url("https://example.com/?a=1"),
            Err(ClientError::InvalidUrl(_))
        ));
        assert!(matches!(
            parse_server_url("https://example.com/#top"),
            Err(ClientError::InvalidUrl(_))
        ));
        assert!(matches!(
            parse_server_url("https://user:pass@example.com"),
            Err(ClientError::InvalidUrl(_))
        ));
        assert!(matches!(
            parse_server_url("   "),
            Err(ClientError::InvalidUrl(_))
        ));
        assert!(matches!(
            parse_server_url("https://"),
            Err(ClientError::InvalidUrl(_))
        ));
    }
}
