//! Resolver configuration parsing for `/etc/resolv.conf`.
//!
//! Orbita accepts standard `nameserver`, `search`/`domain` and `options
//! ndots:N` lines. An optional `:port` suffix keeps the deterministic test
//! responder on a non-53 port.

use alloc::string::String;
use alloc::vec::Vec;
use core::net::{Ipv4Addr, Ipv6Addr};

use crate::Ipv4Address;
pub use orbita_web::network::NO_ADAPTER;

/// One configured recursive name server in query order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameServer {
    V4(Ipv4Address, u16),
    V6(Ipv6Addr, u16),
}

/// Small, immutable set of name servers selected for one HTTP ticket.
/// A nonempty profile is exclusive. Automatic lookup uses the current
/// DHCP or router advertisement when no manual server is configured.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FetchDns {
    servers: [Option<NameServer>; Self::MAX_SERVERS],
    learned: bool,
}

impl FetchDns {
    pub(crate) const MAX_SERVERS: usize = 3;

    /// Maximum /etc/resolv.conf size read synchronously by the browser.
    pub const MAX_FILE_BYTES: usize = 4096;

    /// Read up to three distinct IPv4 or IPv6 name servers in file order.
    /// Hostnames entered as browser URLs never gain a search-domain suffix.
    /// This runs on the UI path, without allocating a new ResolverConfig.
    pub fn from_resolv_conf(bytes: &[u8]) -> Self {
        if bytes.len() > Self::MAX_FILE_BYTES {
            return Self::default();
        }
        let Ok(text) = core::str::from_utf8(bytes) else {
            return Self::default();
        };
        Self::collect(text.lines().filter_map(|line| {
            let mut fields = line.split(['#', ';']).next()?.split_whitespace();
            if fields.next()? != "nameserver" {
                return None;
            }
            parse_nameserver(fields.next()?)
        }), false)
    }

    /// Distinguish DHCP/RA from an explicit configuration even if the
    /// same recursive resolver happens to serve both profiles.
    pub(crate) fn learned(servers: impl Iterator<Item = NameServer>) -> Self {
        Self::collect(servers, true)
    }

    fn collect(servers: impl Iterator<Item = NameServer>, learned: bool) -> Self {
        let mut profile = Self::default();
        let mut used = 0;
        for endpoint in servers {
            if !profile.servers.contains(&Some(endpoint)) {
                profile.servers[used] = Some(endpoint);
                profile.learned = learned;
                used += 1;
                if used == Self::MAX_SERVERS {
                    break;
                }
            }
        }
        profile
    }

    /// Configured servers, in the order attempted. An empty iterator
    /// selects the active network's automatic DNS settings.
    pub fn servers(&self) -> impl Iterator<Item = NameServer> + '_ {
        self.servers.iter().copied().flatten()
    }
}

impl From<Option<(Ipv4Address, u16)>> for FetchDns {
    fn from(endpoint: Option<(Ipv4Address, u16)>) -> Self {
        let mut profile = Self::default();
        profile.servers[0] = endpoint.map(|(address, port)| NameServer::V4(address, port));
        profile
    }
}

/// Time budget for one DNS server and transport. A stream shares this budget
/// across its handshake, write and read. UDP can resend once after one second.
/// The caller supplies milliseconds from the same monotonic clock on each poll.
#[derive(Debug)]
pub struct QueryTimer {
    started_ms: u64,
    resent: bool,
}

impl QueryTimer {
    /// Start the timer when the first request is issued.
    pub fn new(now_ms: u64) -> Self {
        Self { started_ms: now_ms, resent: false }
    }

    /// Check the total wait budget even if sending or reading made no progress.
    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.started_ms) >= 2_500
    }

    /// Claim the single UDP retry only while a response is still pending.
    pub fn take_retry(&mut self, now_ms: u64) -> bool {
        if self.resent || self.expired(now_ms) || now_ms.saturating_sub(self.started_ms) < 1_000 {
            return false;
        }
        self.resent = true;
        true
    }
}

/// Parsed `/etc/resolv.conf` subset used by the kernel resolver.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolverConfig {
    /// Name servers in query order, including IPv6 literals and optional
    /// bracketed/test `:port` suffixes.
    pub servers: Vec<NameServer>,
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
                let Some(server) = parse_nameserver(spec) else { continue };
                if !config.servers.contains(&server) {
                    config.servers.push(server);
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

fn parse_port(text: &str) -> Option<u16> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let port = text.parse::<u16>().ok()?;
    (port != 0).then_some(port)
}

fn parse_nameserver(spec: &str) -> Option<NameServer> {
    if let Some(rest) = spec.strip_prefix('[') {
        let (address, tail) = rest.split_once(']')?;
        let port = if tail.is_empty() {
            53
        } else {
            parse_port(tail.strip_prefix(':')?)?
        };
        let address = address.parse::<Ipv6Addr>().ok()?;
        return Some(NameServer::V6(address, port));
    }
    if let Ok(address) = spec.parse::<Ipv6Addr>() {
        return Some(NameServer::V6(address, 53));
    }
    let (address_text, port) = match spec.rsplit_once(':') {
        Some((address, port)) => (address, parse_port(port)?),
        None => (spec, 53),
    };
    let address = address_text.parse::<Ipv4Addr>().ok()?;
    Some(NameServer::V4(Ipv4Address::new(address.octets()), port))
}

/// Parse IPv4 nameserver entries in order, dropping comments, duplicates and
/// malformed addresses. Use [`parse_config`] for mixed IPv4/IPv6 servers.
pub fn parse_resolv_conf(text: &str) -> Vec<(Ipv4Address, u16)> {
    parse_config(text)
        .servers
        .into_iter()
        .filter_map(|server| match server {
            NameServer::V4(address, port) => Some((address, port)),
            NameServer::V6(_, _) => None,
        })
        .collect()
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
    fn dns_waits_for_cold_answers_independent_of_cpu_speed() {
        let mut timer = QueryTimer::new(2000);
        // WHPX used to abandon a lookup after 200,000 polls in 38 ms.
        for _ in 0..300_000 {
            assert!(!timer.expired(2038));
            assert!(!timer.take_retry(2038));
        }
        assert!(!timer.expired(2347));
        assert!(!timer.take_retry(2999));
        assert!(timer.take_retry(3000));
        assert!(!timer.take_retry(4499));
        assert!(!timer.expired(4499));
        assert!(timer.expired(4500));
    }

    #[test]
    fn dns_never_resends_after_deadline_or_on_backwards_clock_sample() {
        let mut timer = QueryTimer::new(500);
        assert!(!timer.take_retry(499));
        assert!(!timer.expired(499));
        assert!(!timer.take_retry(3500));
        assert!(timer.expired(3500));
    }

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
        let config = parse_config(text);
        assert_eq!(config.servers.len(), 2);
        assert_eq!(config.servers[0], NameServer::V4(Ipv4Address::new([10, 0, 2, 3]), 53));
        assert_eq!(config.servers[1], NameServer::V4(Ipv4Address::new([10, 0, 2, 2]), 5399));
    }

    #[test]
    fn empty_and_ipv6_config_parsing() {
        assert!(parse_resolv_conf("").is_empty());
        assert!(parse_resolv_conf("nameserver 10.0.2.2:0\n").is_empty());
        let config = parse_config(
            "nameserver ::1\nnameserver [2001:db8::53]:5353\nnameserver [::1]:0\nnameserver [::1\nnameserver [::1]:bad\n",
        );
        assert_eq!(
            config.servers,
            alloc::vec![
                NameServer::V6(Ipv6Addr::LOCALHOST, 53),
                NameServer::V6("2001:db8::53".parse::<Ipv6Addr>().unwrap(), 5353)
            ]
        );
        assert!(parse_config("nameserver ::1\n").servers
            == alloc::vec![NameServer::V6(Ipv6Addr::LOCALHOST, 53)]);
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
    fn parse_config_mixed_dedupe_limits_and_ndots_edges() {
        let config = parse_config(
            "nameserver 10.0.2.3\nnameserver ::1\nnameserver 10.0.2.3\nnameserver [::1]\n\
             nameserver 10.0.2.2:+53\nnameserver 10.0.2.2:5399\n",
        );
        assert_eq!(
            config.servers,
            alloc::vec![
                NameServer::V4(Ipv4Address::new([10, 0, 2, 3]), 53),
                NameServer::V6(Ipv6Addr::LOCALHOST, 53),
                NameServer::V4(Ipv4Address::new([10, 0, 2, 2]), 5399),
            ]
        );
        let v4 = parse_resolv_conf(
            "nameserver ::1\nnameserver 10.0.2.3\nnameserver 10.0.2.3\nnameserver 10.0.2.4\n",
        );
        assert_eq!(
            v4,
            alloc::vec![
                (Ipv4Address::new([10, 0, 2, 3]), 53),
                (Ipv4Address::new([10, 0, 2, 4]), 53),
            ]
        );
        let limited = parse_config("search a.test b.test c.test d.test e.test f.test g.test\n");
        assert_eq!(limited.search.len(), 6);
        assert_eq!(limited.search[5], String::from("f.test"));
        assert_eq!(parse_config("domain only.test\n").search, alloc::vec![String::from("only.test")]);
        assert_eq!(parse_config("options ndots:0\n").ndots, 0);
        assert_eq!(parse_config("options ndots:15\n").ndots, 15);
        assert_eq!(parse_config("options ndots:16\n").ndots, 1);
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
