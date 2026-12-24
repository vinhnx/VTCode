//! Destination checks that keep untrusted content away from this machine and
//! its network.
//!
//! This is the single home for the "is this address public?" decision used by
//! `web_fetch`, `@<url>` image fetches, the external-link prompt and the desktop
//! browser. A host name that passes [`is_non_public_host`] can still resolve to
//! a private address, so a caller that resolves names itself must also check
//! every answer with [`is_public_ip`] and connect to the address it checked.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Special-use suffixes that never name a public host: mDNS, private split DNS,
/// loopback, testing (RFC 6761) and home networking (RFC 8375).
const SPECIAL_USE_SUFFIXES: &[&str] = &[".local", ".internal", ".localhost", ".test", ".invalid", ".home.arpa"];

/// Whether a URL host is known, without a DNS lookup, not to be public.
///
/// Accepts names and IP literals, with or without IPv6 brackets. A trailing
/// root dot is ignored, so `localhost.` is treated like `localhost`.
#[must_use]
pub fn is_non_public_host(host: &str) -> bool {
    let literal = host.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')).unwrap_or(host);
    if let Ok(address) = literal.parse::<IpAddr>() {
        return !is_public_ip(address);
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    name.is_empty()
        || matches!(name.as_str(), "localhost" | "localhost.localdomain")
        || SPECIAL_USE_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
}

/// Whether an address belongs to the public internet.
#[must_use]
pub fn is_public_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_ipv4(address),
        IpAddr::V6(address) => is_public_ipv6(address),
    }
}

/// Everything outside the IANA special-purpose, multicast and reserved ranges.
fn is_public_ipv4(address: Ipv4Addr) -> bool {
    !matches!(
        address.octets(),
        // "This network", private, and loopback.
        [0 | 10 | 127, ..]
            | [172, 16..=31, ..]
            | [192, 168, ..]
            // Carrier-grade NAT, also used by overlay networks and cloud metadata.
            | [100, 64..=127, ..]
            // Link-local, including cloud metadata at 169.254.169.254.
            | [169, 254, ..]
            // Protocol assignments, documentation, and benchmarking.
            | [192, 0, 0 | 2, _]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
            // Multicast, reserved, and broadcast.
            | [224..=255, ..]
    )
}

/// Global unicast (`2000::/3`) minus its non-routable carve-outs. Transition
/// formats that carry an IPv4 destination are judged by that destination.
fn is_public_ipv6(address: Ipv6Addr) -> bool {
    let embedded = |high: u16, low: u16| {
        let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
        is_public_ipv4(Ipv4Addr::new(a, b, c, d))
    };
    match address.segments() {
        // IPv4-mapped (`::ffff:0:0/96`) and NAT64 (`64:ff9b::/96`), which
        // IPv6-only networks use for every IPv4 host.
        [0, 0, 0, 0, 0, 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => embedded(high, low),
        // 6to4 (`2002::/16`).
        [0x2002, high, low, ..] => embedded(high, low),
        // Protocol assignments (`2001::/23`, including Teredo) and documentation.
        [0x2001, 0..=0x01ff | 0x0db8, ..] | [0x3fff, 0..=0x0fff, ..] => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn public(raw: &str) -> bool {
        is_public_ip(raw.parse().unwrap())
    }

    /// Each row is a blocked range: first and last address inside it, then the
    /// nearest public neighbours outside it. `None` where the neighbour is
    /// itself another blocked range.
    #[test]
    fn blocked_ipv4_ranges_end_exactly_at_their_boundaries() {
        let ranges = [
            ("0.0.0.0", "0.255.255.255", None, Some("1.0.0.0")),
            ("10.0.0.0", "10.255.255.255", Some("9.255.255.255"), Some("11.0.0.0")),
            ("100.64.0.0", "100.127.255.255", Some("100.63.255.255"), Some("100.128.0.0")),
            ("127.0.0.0", "127.255.255.255", Some("126.255.255.255"), Some("128.0.0.0")),
            ("169.254.0.0", "169.254.255.255", Some("169.253.255.255"), Some("169.255.0.0")),
            ("172.16.0.0", "172.31.255.255", Some("172.15.255.255"), Some("172.32.0.0")),
            ("192.0.0.0", "192.0.0.255", Some("191.255.255.255"), Some("192.0.1.0")),
            ("192.0.2.0", "192.0.2.255", Some("192.0.1.255"), Some("192.0.3.0")),
            ("192.168.0.0", "192.168.255.255", Some("192.167.255.255"), Some("192.169.0.0")),
            ("198.18.0.0", "198.19.255.255", Some("198.17.255.255"), Some("198.20.0.0")),
            ("198.51.100.0", "198.51.100.255", Some("198.51.99.255"), Some("198.51.101.0")),
            ("203.0.113.0", "203.0.113.255", Some("203.0.112.255"), Some("203.0.114.0")),
            ("224.0.0.0", "255.255.255.255", Some("223.255.255.255"), None),
        ];
        for (first, last, before, after) in ranges {
            assert!(!public(first), "{first}");
            assert!(!public(last), "{last}");
            for neighbour in [before, after].into_iter().flatten() {
                assert!(public(neighbour), "{neighbour}");
            }
        }
    }

    #[test]
    fn only_global_unicast_ipv6_is_public() {
        for blocked in [
            "::",
            "::1",
            "64:ff9b:1::808:808",
            "100::1",
            "1fff:ffff::1",
            "4000::1",
            "5f00::1",
            "fc00::1",
            "fdff::1",
            "fe80::1",
            "febf::1",
            "fec0::1",
            "ff02::1",
            "ff0e::1",
            // Carved out of global unicast: protocol assignments (Teredo), documentation.
            "2001::1",
            "2001:1ff:ffff::1",
            "2001:db8::1",
            "2001:db8:ffff::1",
            "3fff::1",
            "3fff:fff:ffff::1",
        ] {
            assert!(!public(blocked), "{blocked}");
        }
        for allowed in [
            "2000::1",
            "2001:200::1",
            "2001:db7::1",
            "2001:db9::1",
            "2606:4700::1111",
            "3ffe::1",
            "3fff:1000::1",
        ] {
            assert!(public(allowed), "{allowed}");
        }
    }

    #[test]
    fn ipv6_that_carries_ipv4_is_judged_by_the_ipv4_address() {
        // IPv4-mapped, NAT64 and 6to4 spellings of a private then a public host.
        for (private, global) in [
            ("::ffff:10.0.0.1", "::ffff:8.8.8.8"),
            ("::ffff:169.254.169.254", "::ffff:1.1.1.1"),
            ("64:ff9b::192.168.1.1", "64:ff9b::8.8.4.4"),
            ("64:ff9b::7f00:1", "64:ff9b::101:101"),
            ("2002:a00:1::1", "2002:808:808::1"),
        ] {
            assert!(!public(private), "{private}");
            assert!(public(global), "{global}");
        }
        assert!(!public("::127.0.0.1"));
    }

    #[test]
    fn non_public_hosts_are_recognised_in_every_spelling() {
        for blocked in [
            "",
            ".",
            "localhost",
            "LOCALHOST",
            "localhost.",
            "localhost.localdomain",
            "localhost.localdomain.",
            "app.localhost",
            "app.localhost.",
            "printer.local",
            "printer.local.",
            "vault.internal",
            "a.test",
            "a.invalid",
            "nas.home.arpa.",
            "127.0.0.1",
            "[::1]",
            "::1",
            "[fe80::1]",
            "[::ffff:127.0.0.1]",
        ] {
            assert!(is_non_public_host(blocked), "{blocked}");
        }
        for allowed in [
            "example.com",
            "example.com.",
            "localhost.example.com",
            "notlocalhost",
            "local",
            "mylocal",
            "internal.example",
            "8.8.8.8",
            "[2606:4700::1111]",
        ] {
            assert!(!is_non_public_host(allowed), "{allowed}");
        }
    }
}
