//! The client address behind trusted reverse proxies.
//!
//! Every proxy appends the address it received the request from to `X-Forwarded-For`, so the
//! list reads left to right from the client towards this daemon. Only hops added by proxies we
//! trust can be believed: walking from the right, the first address that is not a trusted proxy
//! is the client. Anything to its left was written by that client and may be made up.

use std::net::{IpAddr, SocketAddr};

use axum::http::HeaderMap;
use ipnet::IpNet;

const FORWARDED_FOR: &str = "x-forwarded-for";

/// Parses one `--trusted-proxy` value: an address (`10.0.0.2`) or a network (`10.0.0.0/8`).
///
/// # Errors
/// When the text is neither.
pub fn parse_trusted_proxy(text: &str) -> Result<IpNet, String> {
    let text = text.trim();
    let net = text
        .parse::<IpNet>()
        .or_else(|_| text.parse::<IpAddr>().map(IpNet::from))
        .map_err(|_| format!("`{text}` is not an IP address or a network such as 10.0.0.0/8"))?;
    if net.prefix_len() == 0 {
        return Err(format!(
            "`{text}` trusts every address, so any caller could pick the address it is counted as; name the proxy's own address instead"
        ));
    }
    Ok(net)
}

/// The address rate limits count against. `peer` is the TCP peer; `X-Forwarded-For` is only
/// read when that peer is in `trusted`.
pub(crate) fn client_address(peer: IpAddr, headers: &HeaderMap, trusted: &[IpNet]) -> IpAddr {
    let is_trusted = |ip: IpAddr| trusted.iter().any(|net| net.contains(&ip));
    let mut client = peer.to_canonical();
    if !is_trusted(client) {
        return client;
    }
    // Several headers count as one list joined in order (RFC 9110, section 5.3). Split on raw
    // bytes: a client can put non-ASCII bytes in its own part, and decoding the whole value would
    // throw away the hops the proxies added after it.
    let hops: Vec<&[u8]> = headers
        .get_all(FORWARDED_FOR)
        .iter()
        .flat_map(|v| v.as_bytes().split(|b| *b == b','))
        .collect();
    for hop in hops.into_iter().rev() {
        // A trusted proxy wrote this hop; if it isn't an address, the last good one is all we know.
        let Some(ip) = std::str::from_utf8(hop).ok().and_then(parse_hop) else {
            return client;
        };
        client = ip;
        if !is_trusted(ip) {
            return ip;
        }
    }
    client
}

/// Proxies write a bare address, but some add a port (`192.0.2.1:4711`, `[2001:db8::1]:4711`).
fn parse_hop(hop: &str) -> Option<IpAddr> {
    let hop = hop.trim();
    hop.parse::<IpAddr>()
        .ok()
        .or_else(|| hop.parse::<SocketAddr>().ok().map(|s| s.ip()))
        .map(|ip| ip.to_canonical())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(values: &[&str]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for value in values {
            map.append(FORWARDED_FOR, value.parse().unwrap());
        }
        map
    }

    fn nets(list: &[&str]) -> Vec<IpNet> {
        list.iter()
            .map(|s| parse_trusted_proxy(s).unwrap())
            .collect()
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn untrusted_peers_are_taken_at_their_word_only_for_their_own_address() {
        let forged = headers(&["203.0.113.9"]);
        assert_eq!(
            client_address(ip("192.0.2.1"), &forged, &[]),
            ip("192.0.2.1")
        );
        assert_eq!(
            client_address(ip("192.0.2.1"), &forged, &nets(&["10.0.0.0/8"])),
            ip("192.0.2.1")
        );
    }

    #[test]
    fn the_right_most_untrusted_hop_is_the_client() {
        let trusted = nets(&["10.0.0.2", "10.1.0.0/16"]);
        let forwarded = headers(&["1.1.1.1, 203.0.113.9", "10.1.4.4"]);
        assert_eq!(
            client_address(ip("10.0.0.2"), &forwarded, &trusted),
            ip("203.0.113.9"),
            "1.1.1.1 was written by the client and is ignored"
        );
    }

    #[test]
    fn a_trusted_peer_without_the_header_is_the_client() {
        let trusted = nets(&["10.0.0.2"]);
        assert_eq!(
            client_address(ip("10.0.0.2"), &HeaderMap::new(), &trusted),
            ip("10.0.0.2")
        );
    }

    #[test]
    fn ports_brackets_and_mapped_addresses_are_understood() {
        let trusted = nets(&["::1", "10.0.0.0/8"]);
        assert_eq!(
            client_address(ip("::1"), &headers(&["[2001:db8::7]:4711"]), &trusted),
            ip("2001:db8::7")
        );
        assert_eq!(
            client_address(ip("::ffff:10.0.0.2"), &headers(&["192.0.2.5:80"]), &trusted),
            ip("192.0.2.5"),
            "an IPv4 peer on a dual-stack socket matches IPv4 networks"
        );
    }

    #[test]
    fn garbage_from_a_trusted_proxy_stops_the_walk() {
        let trusted = nets(&["10.0.0.0/8"]);
        assert_eq!(
            client_address(
                ip("10.0.0.2"),
                &headers(&["192.0.2.5, unknown, 10.0.0.3"]),
                &trusted
            ),
            ip("10.0.0.3")
        );
    }

    #[test]
    fn a_non_ascii_hop_left_of_a_valid_one_does_not_hide_the_client() {
        let trusted = nets(&["10.0.0.0/8"]);
        let mut map = HeaderMap::new();
        map.append(
            FORWARDED_FOR,
            axum::http::HeaderValue::from_bytes(b"caf\xe9, 203.0.113.9").unwrap(),
        );
        assert_eq!(
            client_address(ip("10.0.0.2"), &map, &trusted),
            ip("203.0.113.9")
        );
    }

    #[test]
    fn proxy_list_entries_parse_as_addresses_or_networks() {
        assert_eq!(parse_trusted_proxy("10.0.0.2").unwrap().prefix_len(), 32);
        assert_eq!(parse_trusted_proxy("fd00::/8").unwrap().prefix_len(), 8);
        assert!(parse_trusted_proxy("proxy.lan").is_err());
        for everyone in ["0.0.0.0/0", "::/0"] {
            assert!(
                parse_trusted_proxy(everyone).is_err(),
                "{everyone} would let every caller pick its own address"
            );
        }
    }
}
