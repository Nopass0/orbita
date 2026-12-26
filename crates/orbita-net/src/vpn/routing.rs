//! Explicit exclusions are separate from the provider's AllowedIPs. Match
//! the validated authority of an individual request, not a global list of
//! answers. Two names sharing a CDN address may take different paths.
use super::{Error, Plan, Route};
use crate::ipv4::Ipv4Address;
use alloc::{format, string::String, vec::Vec};
use core::net::Ipv4Addr;
use orbita_web::Address;

/// Largest local rule set accepted from the current user's settings.
pub const MAX_RULE_BYTES: usize = 8192;
const LIMIT: usize = 96;

/// Disposition of a new connection, before any socket is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    /// Use the ordinary network interface.
    Direct,
    /// Require an authenticated tunnel.
    Tunnel,
    /// An explicit protected name has no permitted tunnel route.
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Host {
    name: String,
    subtree: bool,
}

impl Host {
    fn parse(raw: &str) -> Option<Self> {
        let value = raw
            .strip_prefix("*.")
            .or_else(|| raw.strip_prefix('.'))
            .unwrap_or(raw);
        let subtree = value != raw;
        let value = value.strip_suffix('.').unwrap_or(value);
        // URL parsing supplies the same IDNA normalization as the browser.
        // Do not allow URL path, credentials, ports, escape or query syntax.
        if value.is_empty()
            || value.len() > 1024
            || !value
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '.')
        {
            return None;
        }
        let url = Address::parse(&format!("https://{value}/"))?;
        let canonical = url.host();
        if !valid_name(canonical) {
            return None;
        }
        Some(Self {
            name: canonical.into(),
            subtree,
        })
    }

    fn matches(&self, host: &str) -> bool {
        if host.len() == self.name.len() {
            return host.eq_ignore_ascii_case(&self.name);
        }
        if !self.subtree || host.len() < self.name.len() + 2 {
            return false;
        }
        let from = host.len() - self.name.len();
        host.as_bytes()[from - 1] == b'.' && host[from..].eq_ignore_ascii_case(&self.name)
    }
}

fn valid_name(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.is_ascii()
        && host.as_bytes().iter().any(u8::is_ascii_alphabetic)
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b == b'-' || b.is_ascii_alphanumeric())
        })
}

fn network(raw: &str) -> Option<Route> {
    let (ip, bits) = raw.split_once('/').unwrap_or((raw, "32"));
    let address = Ipv4Address(ip.parse::<Ipv4Addr>().ok()?.octets());
    let prefix = bits.parse::<u8>().ok()?;
    if !(1..=32).contains(&prefix)
        || !bits.bytes().all(|c| c.is_ascii_digit())
        || matches!(address.0[0], 0 | 127 | 224..=255)
        || u32::from_be_bytes(address.0) & u32::MAX.checked_shr(u32::from(prefix)).unwrap_or(0) != 0
    {
        return None;
    }
    Some(Route { address, prefix })
}

/// Local, opt-in rules. Construction validates bounds and canonicalizes
/// host names once. No allocation, parsing or string formatting per packet.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Rules {
    nets: Vec<(Route, Path)>,
    hosts: Vec<(Host, Path)>,
}

impl Rules {
    /// One `direct` or `vpn` followed by an IPv4, CIDR, exact hostname,
    /// or DNS suffix starting with a dot per line. Blank lines and comments
    /// beginning with # are ignored. Duplicate targets are rejected.
    pub fn parse(input: &str) -> Result<Self, Error> {
        if input.len() > MAX_RULE_BYTES {
            return Err(Error::TooLarge);
        }
        if input.contains('\0') {
            return Err(Error::Routes);
        }
        let mut rules = Self::default();
        for line in input.lines() {
            let clean = line.split('#').next().unwrap_or("").trim();
            if clean.is_empty() {
                continue;
            }
            if rules.len() >= LIMIT {
                return Err(Error::TooLarge);
            }
            let mut words = clean.split_ascii_whitespace();
            let via = match words.next() {
                Some("direct") => Path::Direct,
                Some("vpn") => Path::Tunnel,
                _ => return Err(Error::Routes),
            };
            let target = words.next().ok_or(Error::Routes)?;
            if words.next().is_some() {
                return Err(Error::Routes);
            }
            if let Some(route) = network(target) {
                if rules.nets.iter().any(|(r, _)| *r == route) {
                    return Err(Error::Duplicate);
                }
                rules.nets.push((route, via));
            } else {
                let host = Host::parse(target).ok_or(Error::Routes)?;
                if rules.hosts.iter().any(|(h, _)| *h == host) {
                    return Err(Error::Duplicate);
                }
                rules.hosts.push((host, via));
            }
        }
        // More specific prefixes first; an exact name outranks a suffix
        // of the same length. The resulting preview has deterministic order.
        rules
            .nets
            .sort_unstable_by_key(|(r, _)| (32 - r.prefix, r.address.0));
        rules.hosts.sort_unstable_by(|(a, _), (b, _)| {
            b.name
                .len()
                .cmp(&a.name.len())
                .then(a.subtree.cmp(&b.subtree))
                .then(a.name.cmp(&b.name))
        });
        Ok(rules)
    }

    /// Ordinary packet policy, independent of a DNS cache.
    pub fn for_ip(&self, ip: Ipv4Address) -> Option<Path> {
        self.nets
            .iter()
            .find(|(r, _)| r.contains(ip))
            .map(|(_, v)| *v)
    }

    /// Use an ASCII DNS authority from the URL parser. Literal addresses
    /// and invalid names never authorize direct egress by suffix.
    pub fn for_host(&self, name: &str) -> Option<Path> {
        if self.hosts.is_empty() {
            return None;
        }
        let name = name.strip_suffix('.').unwrap_or(name);
        if !valid_name(name) {
            return None;
        }
        self.hosts
            .iter()
            .find(|(h, _)| h.matches(name))
            .map(|(_, v)| *v)
    }

    /// Total number of exact names, suffixes and network rules.
    pub fn len(&self) -> usize {
        self.nets.len() + self.hosts.len()
    }

    /// No rules is the normal, provider-supplied policy.
    pub fn is_empty(&self) -> bool {
        self.nets.is_empty() && self.hosts.is_empty()
    }

    /// Canonical preview of user choices, safe to display without profile keys.
    pub fn lines(&self) -> Vec<String> {
        let verb = |v: &Path| if *v == Path::Direct { "direct" } else { "vpn" };
        let nets = self
            .nets
            .iter()
            .map(|(r, v)| format!("{} {}/{}", verb(v), r.address.text(), r.prefix));
        let hosts = self
            .hosts
            .iter()
            .map(|(h, v)| format!("{} {}{}", verb(v), if h.subtree { "." } else { "" }, h.name));
        nets.chain(hosts).collect()
    }

    pub(super) fn validate(&self, plan: &Plan) -> Result<(), Error> {
        if plan
            .dns
            .is_some_and(|ip| self.for_ip(ip) == Some(Path::Direct))
        {
            return Err(Error::Dns);
        }
        for (r, path) in &self.nets {
            if *path == Path::Tunnel
                && !plan.full_ipv4()
                && !plan
                    .routes
                    .iter()
                    .any(|base| base.prefix <= r.prefix && base.contains(r.address))
            {
                return Err(Error::Routes);
            }
        }
        Ok(())
    }
}

impl Plan {
    /// Numeric exceptions are explicit and take precedence over name rules.
    /// DNS for a protected resolver always stays on the virtual interface.
    pub fn path(&self, ip: Ipv4Address, host: Option<&str>) -> Path {
        if ip.is_loopback() {
            return Path::Direct;
        }
        // Do not shortcut provider route validation, including for DNS.
        let choice = if self.dns == Some(ip) || ip == self.local.address {
            None
        } else {
            self.rules
                .for_ip(ip)
                .or_else(|| host.and_then(|s| self.rules.for_host(s)))
        };
        if choice == Some(Path::Direct) {
            return Path::Direct;
        }
        if self.routes.iter().any(|r| r.contains(ip)) {
            Path::Tunnel
        } else if choice == Some(Path::Tunnel) {
            Path::Unavailable
        } else {
            Path::Direct
        }
    }
}

#[cfg(test)]
mod tests;
