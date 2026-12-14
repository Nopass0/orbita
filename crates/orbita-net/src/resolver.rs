//! Resolver configuration parsing for `/etc/resolv.conf`.
//!
//! Orbita accepts standard `nameserver` lines. An optional `:port` suffix
//! keeps the deterministic test responder on a non-53 port.

use alloc::vec::Vec;
use core::net::Ipv4Addr;

use crate::Ipv4Address;

/// Parse nameserver entries in order, dropping comments, duplicates and
/// malformed addresses. IPv6 nameservers are ignored by this IPv4 resolver.
pub fn parse_resolv_conf(text: &str) -> Vec<(Ipv4Address, u16)> {
    let mut servers = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut fields = line.split_whitespace();
        if fields.next() != Some("nameserver") {
            continue;
        }
        let Some(spec) = fields.next() else { continue };
        let (address_text, port) = match spec.rsplit_once(':') {
            Some((address, port)) => {
                let Ok(port) = port.parse::<u16>() else { continue };
                (address, port)
            }
            None => (spec, 53),
        };
        if port == 0 {
            continue;
        }
        let Ok(address) = address_text.parse::<Ipv4Addr>() else { continue };
        let address = Ipv4Address::new(address.octets());
        if !servers.iter().any(|(existing, _)| *existing == address) {
            servers.push((address, port));
        }
    }
    servers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nameservers_ports_and_comments() {
        let text = "# generated\nnameserver 10.0.2.3\n\
                    nameserver 10.0.2.2:5399 # test responder\n\
                    nameserver 10.0.2.2:5399\n\
                    nameserver bad\n\
                    search example.test\n";
        let servers = parse_resolv_conf(text);
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0].0, Ipv4Address::new([10, 0, 2, 3]));
        assert_eq!(servers[0].1, 53);
        assert_eq!(servers[1].0, Ipv4Address::new([10, 0, 2, 2]));
        assert_eq!(servers[1].1, 5399);
    }

    #[test]
    fn empty_or_ipv6_config_yields_no_servers() {
        assert!(parse_resolv_conf("").is_empty());
        assert!(parse_resolv_conf("nameserver ::1\n").is_empty());
        assert!(parse_resolv_conf("nameserver 10.0.2.2:0\n").is_empty());
    }
}
