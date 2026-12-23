//! The address a request comes from, also when it arrives through a reverse proxy.

use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::{Arc, Once};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::HeaderMap;
use axum::http::request::Parts;

use crate::AppState;
use crate::error::ApiError;

const X_FORWARDED_FOR: &str = "x-forwarded-for";

/// A range of addresses: those that share the first `prefix` bits of `network`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    network: IpAddr,
    prefix: u32,
}

impl Range {
    fn contains(&self, ip: IpAddr) -> bool {
        let (network, ip, width) = match (self.network, ip) {
            (IpAddr::V4(network), IpAddr::V4(ip)) => {
                (network.to_bits().into(), ip.to_bits().into(), 32)
            }
            (IpAddr::V6(network), IpAddr::V6(ip)) => (network.to_bits(), ip.to_bits(), 128),
            _ => return false,
        };
        let differing: u128 = network ^ ip;
        // A shift by the full width, for the prefix 0 of an IPv6 range, matches everything.
        differing.checked_shr(width - self.prefix).unwrap_or(0) == 0
    }
}

impl FromStr for Range {
    type Err = ();

    /// An address, or a range such as `10.0.0.0/8`. One written as IPv4-mapped IPv6 is the IPv4
    /// range it stands for.
    fn from_str(text: &str) -> Result<Range, ()> {
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let address: IpAddr = address.parse().map_err(|_| ())?;
        let width = if address.is_ipv4() { 32 } else { 128 };
        let prefix: u32 = match prefix {
            Some(prefix) => prefix.parse().map_err(|_| ())?,
            None => width,
        };
        if prefix > width {
            return Err(());
        }
        let network = address.to_canonical();
        if address.is_ipv6() && network.is_ipv4() {
            let prefix = prefix.checked_sub(96).ok_or(())?;
            return Ok(Range { network, prefix });
        }
        Ok(Range { network, prefix })
    }
}

/// The reverse proxies whose `X-Forwarded-For` is believed. None by default. Cheap to clone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedProxies(Arc<[Range]>);

impl TrustedProxies {
    /// Reads addresses and CIDR ranges separated by commas, such as `172.28.0.0/16, ::1`. The
    /// error is the first entry that is neither.
    pub fn parse(text: &str) -> Result<TrustedProxies, String> {
        text.split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(|entry| entry.parse().map_err(|()| entry.to_owned()))
            .collect::<Result<_, _>>()
            .map(TrustedProxies)
    }

    fn contains(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|range| range.contains(ip))
    }
}

/// The address of the client behind a request that arrived from `peer`.
///
/// Anybody can send `X-Forwarded-For`, so it counts only when `peer` is a trusted proxy, and only
/// from its right end, where each proxy appends the address it saw: the client is the first
/// address, reading leftwards, that is not a trusted proxy. Where the chain cannot be followed
/// (no entry left, or one that is not an address), the answer is the last proxy reached, never
/// what lies further left. IPv4-mapped IPv6 addresses come out as IPv4.
pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted: &TrustedProxies) -> IpAddr {
    let mut client = peer.to_canonical();
    // Bytes and not text: a client could put anything in its own part of the header, and that
    // must not hide what the proxy appended after it.
    let mut entries = headers
        .get_all(X_FORWARDED_FOR)
        .iter()
        .rev()
        .flat_map(|value| value.as_bytes().rsplit(|byte| *byte == b','))
        .map(<[u8]>::trim_ascii)
        .filter(|entry| !entry.is_empty());
    while trusted.contains(client) {
        let Some(address) = entries.next().and_then(forwarded_address) else {
            break;
        };
        client = address;
    }
    client
}

/// The address in one entry of the header, which some proxies write with a port or in brackets.
fn forwarded_address(entry: &[u8]) -> Option<IpAddr> {
    let text = str::from_utf8(entry).ok()?;
    let bracketed = text
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'));
    bracketed
        .unwrap_or(text)
        .parse()
        .ok()
        .or_else(|| text.parse::<SocketAddr>().ok().map(|address| address.ip()))
        .map(|address| address.to_canonical())
}

/// Whether the request says that it was forwarded, but by somebody who is not a trusted proxy.
fn forwarded_by_a_stranger(peer: IpAddr, headers: &HeaderMap, trusted: &TrustedProxies) -> bool {
    headers.contains_key(X_FORWARDED_FOR) && !trusted.contains(peer.to_canonical())
}

/// Says once, for as long as the process lives, that a proxy may be missing from the
/// configuration. What the header says is not logged: anybody can write anything in it.
fn warn_of_a_stranger(peer: IpAddr) {
    static WARNED: Once = Once::new();
    WARNED.call_once(|| {
        tracing::warn!(
            "{} sent an X-Forwarded-For header and is not in GRIDFLOW_TRUSTED_PROXIES; if it is \
             your reverse proxy, add it: until then everybody behind it shares its address in \
             the limit of failed sign-ins",
            peer.to_canonical()
        );
    });
}

/// The address the request comes from, by [`client_ip`].
#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub IpAddr);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let ConnectInfo(peer) = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .ok_or_else(|| ApiError::Backend("the server did not provide the peer".into()))?;
        let (peer, headers, trusted) = (peer.ip(), &parts.headers, &state.trusted_proxies);
        if forwarded_by_a_stranger(peer, headers, trusted) {
            warn_of_a_stranger(peer);
        }
        Ok(ClientIp(client_ip(peer, headers, trusted)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    /// The client address of a request from `peer` with these `X-Forwarded-For` headers, when
    /// `trusted` proxies are configured.
    fn client(peer: &str, forwarded: &[&str], trusted: &str) -> String {
        let mut headers = HeaderMap::new();
        for value in forwarded {
            headers.append(
                X_FORWARDED_FOR,
                HeaderValue::from_bytes(value.as_bytes()).unwrap(),
            );
        }
        let trusted = TrustedProxies::parse(trusted).unwrap();
        client_ip(peer.parse().unwrap(), &headers, &trusted).to_string()
    }

    #[test]
    fn an_untrusted_peer_cannot_forge_its_address() {
        assert_eq!(client("203.0.113.9", &["1.2.3.4"], ""), "203.0.113.9");
        assert_eq!(
            client("203.0.113.9", &["1.2.3.4"], "10.0.0.0/8"),
            "203.0.113.9"
        );
        assert_eq!(client("::ffff:203.0.113.9", &[], ""), "203.0.113.9");
    }

    #[test]
    fn a_trusted_proxy_names_the_client() {
        for forwarded in [
            "198.51.100.7",
            " 198.51.100.7 ",
            "198.51.100.7:51234",
            "::ffff:198.51.100.7",
            "[::ffff:198.51.100.7]:443",
            "1.2.3.4, 198.51.100.7",
            "10.0.0.1,198.51.100.7",
            "not an address, 198.51.100.7",
            "ñ,198.51.100.7",
            "198.51.100.7, ,",
        ] {
            assert_eq!(
                client("10.0.0.2", &[forwarded], "10.0.0.0/8"),
                "198.51.100.7",
                "{forwarded:?}"
            );
        }
        for forwarded in ["2001:db8::7", "[2001:db8::7]", "[2001:db8::7]:443"] {
            assert_eq!(client("::1", &[forwarded], "::1"), "2001:db8::7");
        }
    }

    #[test]
    fn a_chain_of_two_trusted_proxies_is_followed_to_the_client() {
        let trusted = "10.0.0.0/8, 192.0.2.10";
        let chain = "1.2.3.4, 198.51.100.7, 192.0.2.10";
        assert_eq!(client("10.0.0.2", &[chain], trusted), "198.51.100.7");
        assert_eq!(client("10.0.0.2", &[chain], "10.0.0.0/8"), "192.0.2.10");
        let headers = ["1.2.3.4", "198.51.100.7", "192.0.2.10"];
        assert_eq!(client("10.0.0.2", &headers, trusted), "198.51.100.7");
        assert_eq!(
            client("10.0.0.2", &["10.0.0.9, 10.0.0.8"], trusted),
            "10.0.0.9",
            "when everybody is trusted, the farthest"
        );
    }

    #[test]
    fn a_missing_or_malformed_header_leaves_the_last_known_address() {
        for forwarded in [
            &[][..],
            &[""],
            &["unknown"],
            &["1.2.3.4, unknown"],
            &["1.2.3.4", "999.1.1.1"],
            &["1.2.3.4, ñ"],
        ] {
            assert_eq!(
                client("10.0.0.2", forwarded, "10.0.0.0/8"),
                "10.0.0.2",
                "{forwarded:?}"
            );
        }
        assert_eq!(
            client("10.0.0.2", &["1.2.3.4, garbage, 10.0.0.3"], "10.0.0.0/8"),
            "10.0.0.3"
        );
    }

    #[test]
    fn ranges_match_by_prefix_and_mapped_addresses_as_ipv4() {
        let trusted = |ranges: &str, ip: &str| {
            TrustedProxies::parse(ranges)
                .unwrap()
                .contains(ip.parse().unwrap())
        };
        assert!(trusted("172.28.0.5/16", "172.28.255.1"));
        assert!(!trusted("172.28.0.0/16", "172.29.0.1"));
        assert!(trusted("192.0.2.1", "192.0.2.1"));
        assert!(!trusted("192.0.2.1", "192.0.2.2"));
        assert!(trusted("0.0.0.0/0", "192.0.2.2"));
        assert!(!trusted("0.0.0.0/0", "2001:db8::1"));
        assert!(trusted("::/0", "2001:db8::1"));
        assert!(!trusted("::/0", "192.0.2.2"));
        assert!(trusted("fd00::/8, ::1", "fd12::1"));
        assert!(!trusted("fd00::/8", "fe80::1"));
        assert!(trusted("::ffff:10.0.0.0/104", "10.9.9.9"));
        assert!(!trusted("::ffff:10.0.0.0/104", "11.0.0.1"));
        assert_eq!(
            client("::ffff:10.0.0.2", &["198.51.100.7"], "10.0.0.0/8"),
            "198.51.100.7"
        );
        assert_eq!(
            client("10.0.0.2", &["198.51.100.7"], "::ffff:10.0.0.2"),
            "198.51.100.7"
        );
    }

    #[test]
    fn a_wrong_entry_in_the_list_is_named() {
        assert_eq!(
            TrustedProxies::parse(" , ").unwrap(),
            TrustedProxies::default()
        );
        for wrong in [
            "caddy",
            "10.0.0.0/33",
            "::1/129",
            "10.0.0.0/",
            "10.0.0.0/-1",
            "10.0.0.1:80",
            "::ffff:10.0.0.0/64",
        ] {
            assert_eq!(
                TrustedProxies::parse(&format!("::1, {wrong}")),
                Err(wrong.to_owned())
            );
        }
    }
}
