//! Resolver configuration parsing for `/etc/resolv.conf`.
//!
//! Orbita accepts standard `nameserver`, `search`/`domain` and `options
//! ndots:N` lines. An optional `:port` suffix keeps the deterministic test
//! responder on a non-53 port.

use alloc::string::String;
use alloc::vec::Vec;
use core::net::Ipv4Addr;

use crate::Ipv4Address;

/// Parsed `/etc/resolv.conf` subset used by the kernel resolver.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolverConfig {
    /// IPv4 name servers in query order (with custom test ports).
    pub servers: Vec<(Ipv4Address, u16)>,
    /// Search domains applied in order.
    pub search: Vec<String>,
    /// Minimum dot count before trying a name as absolute first (default 1).
    pub ndots: usize,
}

fn valid_domain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && value.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() && byte != b'.' && byte != b'\\')
        })
}

/// Parse nameserver, search/domain and `options ndots:N` directives.
pub fn parse_config(text: &str) -> ResolverConfig {
    let mut config = ResolverConfig { ndots: 1, ..ResolverConfig::default() };
    for raw in text.lines() {
        let line = raw
            .split(['#', ';'])
            .next()
            .unwrap_or("")
            .trim();
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("nameserver") => {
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
                if !config.servers.iter().any(|(existing, _)| *existing == address) {
                    config.servers.push((address, port));
                }
            }
            Some("search") => {
                for domain in fields {
                    if config.search.len() >= 6 {
                        break;
                    }
                    if valid_domain(domain) && !config.search.iter().any(|seen| seen == domain) {
                        config.search.push(String::from(domain));
                    }
                }
            }
            Some("domain") => {
                if let Some(domain) = fields.next() {
                    if config.search.is_empty() && config.search.len() < 6 && valid_domain(domain) {
                        config.search.push(String::from(domain));
                    }
                }
            }
            Some("options") => {
                for option in fields {
                    if let Some(value) = option.strip_prefix("ndots:") {
                        if let Ok(ndots) = value.parse::<usize>() {
                            if ndots <= 15 {
                                config.ndots = ndots;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    config
}

/// Parse nameserver entries in order, dropping comments, duplicates and
/// malformed addresses. IPv6 nameservers are ignored by this IPv4 resolver.
pub fn parse_resolv_conf(text: &str) -> Vec<(Ipv4Address, u16)> {
    parse_config(text).servers
}

/// Candidate names for a lookup following `ndots` and the `search` list.
/// A trailing dot requests absolute lookup only. Duplicate candidates and
/// invalid wire names are dropped while preserving order.
pub fn search_candidates(name: &str, search: &[String], ndots: usize) -> Vec<String> {
    let trimmed = name.trim_end_matches('.');
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    let mut push = |candidate: String| {
        if candidate.len() <= crate::dns::MAX_HOST
            && valid_domain(&candidate)
            && !candidates.iter().any(|seen: &String| seen.eq_ignore_ascii_case(&candidate))
        {
            candidates.push(candidate);
        }
    };
    if name.ends_with('.') || search.is_empty() {
        push(String::from(trimmed));
        return candidates;
    }
    let dots = trimmed.bytes().filter(|byte| *byte == b'.').count();
    let append_search = |push: &mut dyn FnMut(String)| {
        for domain in search {
            if let Some(base) = domain.strip_prefix('.') {
                push(alloc::format!("{trimmed}.{base}"));
            } else {
                push(alloc::format!("{trimmed}.{domain}"));
            }
        }
    };
    if dots >= ndots {
        push(String::from(trimmed));
        append_search(&mut push);
    } else {
        append_search(&mut push);
        push(String::from(trimmed));
    }
    candidates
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

    #[test]
    fn parses_search_ndots_and_rejects_bad_domains() {
        let config = parse_config(
            "nameserver 10.0.2.2:5399\nsearch lab.test orbita.test lab.test\ndomain fallback.test\noptions timeout:2 ndots:2 rotate\n",
        );
        assert_eq!(config.ndots, 2);
        assert_eq!(config.search, alloc::vec![
            String::from("lab.test"),
            String::from("orbita.test")
        ]);
        assert_eq!(config.servers.len(), 1);
        assert_eq!(parse_config("options ndots:99\n").ndots, 1);
        assert!(parse_config("search ../bad ok.test\n").search == alloc::vec![String::from("ok.test")]);
    }

    #[test]
    fn search_candidates_apply_ndots_order_dedup_and_trailing_dot() {
        let search = alloc::vec![String::from("lab.test"), String::from("corp.test")];
        assert_eq!(
            search_candidates("orbita", &search, 1),
            alloc::vec![
                String::from("orbita.lab.test"),
                String::from("orbita.corp.test"),
                String::from("orbita")
            ]
        );
        assert_eq!(
            search_candidates("order.test", &search, 1),
            alloc::vec![
                String::from("order.test"),
                String::from("order.test.lab.test"),
                String::from("order.test.corp.test")
            ]
        );
        assert_eq!(
            search_candidates("ndots.test", &search, 2),
            alloc::vec![
                String::from("ndots.test.lab.test"),
                String::from("ndots.test.corp.test"),
                String::from("ndots.test")
            ]
        );
        assert_eq!(
            search_candidates("absolute.test.", &search, 2),
            alloc::vec![String::from("absolute.test")]
        );
        assert!(search_candidates("", &search, 1).is_empty());
        assert_eq!(search_candidates("a", &[], 1), alloc::vec![String::from("a")]);
    }
}
