use super::{Error, MAX_CONFIG, Path, Rules};
use crate::ipv4::Ipv4Address;
use alloc::vec::Vec;
use base64ct::{Base64, Encoding};
use core::{net::Ipv4Addr, num::NonZeroU16};
use wireguard_sans_io::{PresharedKey, PublicKey, StaticSecret};
use zeroize::Zeroizing;

const MAX_ROUTES: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// An IPv4 interface or a canonical allowed prefix.
pub struct Route {
    /// Local interface address and prefix.
    pub address: Ipv4Address,
    /// Length in bits, in the range zero to 32.
    pub prefix: u8,
}

impl Route {
    fn parse(s: &str) -> Option<Self> {
        let (address, length) = s.split_once('/')?;
        let address = parse_ip(address)?;
        let prefix = length.parse::<u8>().ok()?;
        if prefix > 32 {
            return None;
        }
        Some(Self { address, prefix })
    }

    /// Return whether an address is inside the prefix.
    pub fn contains(self, destination: Ipv4Address) -> bool {
        self.address.same_network(destination, self.prefix)
    }
}

/// Redacted preview. The private key and preshared key have no accessors.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Plan {
    /// The virtual interface and prefix.
    pub local: Route,
    /// Numeric IPv4 endpoint and port.
    pub endpoint: (Ipv4Address, u16),
    /// Local UDP port, if explicitly requested.
    pub listen_port: Option<NonZeroU16>,
    /// Canonical IPv4 prefixes for this peer.
    pub routes: Vec<Route>,
    /// A separate, locally authorized routing policy. Never read from a server profile.
    pub rules: Rules,
    /// Optional resolver reachable through this tunnel.
    pub dns: Option<Ipv4Address>,
    /// Maximum inner IPv4 datagram size.
    pub mtu: u16,
    /// Optional keepalive interval in seconds.
    pub keepalive: Option<NonZeroU16>,
}

impl Plan {
    /// Test complete IPv4 coverage even with several complementary routes.
    pub fn full_ipv4(&self) -> bool {
        // Providers sometimes split the default route into two /1s.
        // Treat a complete union exactly like a literal /0, including DNS
        // and IPv6 policy. Profiles are sorted once while parsing.
        self.allows_prefix(Route {
            address: Ipv4Address::ZERO,
            prefix: 0,
        })
    }

    /// Check the provider's sorted AllowedIPs before applying local rules.
    /// Both the requested prefix and the provider routes are canonical.
    pub(super) fn allows_prefix(&self, requested: Route) -> bool {
        if requested.prefix > 32 {
            return false;
        }
        // Exclusive ends may reach 2^32. Start at the first requested
        // address so unrelated gaps before the prefix do not matter.
        let mut next = u64::from(u32::from_be_bytes(requested.address.0));
        let end = next + (1u64 << (32 - requested.prefix));
        for route in &self.routes {
            let start = u64::from(u32::from_be_bytes(route.address.0));
            if start > next || route.prefix > 32 {
                return false;
            }
            next = next.max(start + (1u64 << (32 - route.prefix)));
            if next >= end {
                return true;
            }
        }
        false
    }

    /// Check routing policy. Loopback always stays local.
    pub fn covers(&self, ip: Ipv4Address) -> bool {
        self.path(ip, None) == Path::Tunnel
    }
}

// Keep fields private. Only parse() can construct a config, and an accepted
// config moves into a single tunnel without clone, display or serialization.
/// Validated configuration with private, non-cloneable key material.
pub struct Config {
    plan: Plan,
    wire: wireguard_sans_io::Config,
}

fn parse_ip(text: &str) -> Option<Ipv4Address> {
    Some(Ipv4Address(text.trim().parse::<Ipv4Addr>().ok()?.octets()))
}

fn unicast(ip: Ipv4Address) -> bool {
    !matches!(ip.0[0], 0 | 127 | 224..=255)
}

fn decode(value: &str) -> Result<Zeroizing<[u8; 32]>, Error> {
    let mut raw = Zeroizing::new([0u8; 32]);
    if value.len() != 44
        || Base64::decode(value, &mut raw[..])
            .map_err(|_| Error::Key)?
            .len()
            != 32
        || raw.iter().all(|b| *b == 0)
    {
        return Err(Error::Key);
    }
    Ok(raw)
}

fn assign<T>(slot: &mut Option<T>, value: T) -> Result<(), Error> {
    if slot.is_some() {
        return Err(Error::Duplicate);
    }
    *slot = Some(value);
    Ok(())
}

#[derive(Clone, Copy)]
enum Section {
    None,
    Interface,
    Peer,
}

impl Config {
    /// Borrow the public, key-free network settings for review.
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Validate a complete replacement before changing any routing choice.
    /// A policy cannot enlarge AllowedIPs or send the tunnel resolver outside.
    pub fn set_rules(&mut self, rules: Rules) -> Result<(), Error> {
        rules.validate(&self.plan)?;
        self.plan.rules = rules;
        Ok(())
    }

    pub(crate) fn into_parts(self) -> (Plan, wireguard_sans_io::Config) {
        (self.plan, self.wire)
    }

    /// Accept one `[Interface]` and one `[Peer]`, with a numeric IPv4 endpoint
    /// so bootstrap does not send plaintext DNS. Unknown directives, including
    /// wg-quick shell commands, fail closed. The caller wipes the source bytes.
    pub fn parse(input: &[u8]) -> Result<Self, Error> {
        if input.len() > MAX_CONFIG {
            return Err(Error::TooLarge);
        }
        let input = core::str::from_utf8(input).map_err(|_| Error::Invalid)?;
        if input.contains('\0') {
            return Err(Error::Invalid);
        }
        let mut section = Section::None;
        let (mut address, mut mtu, mut dns, mut port) = (None, None, None, None);
        let (mut secret, mut peer, mut psk) = (None, None, None);
        let (mut endpoint, mut routes, mut interval) = (None, None, None);
        for raw in input.trim_start_matches('\u{feff}').lines() {
            let line = raw.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            if line == "[Interface]" {
                if !matches!(section, Section::None) {
                    return Err(Error::Duplicate);
                }
                section = Section::Interface;
                continue;
            }
            if line == "[Peer]" {
                if !matches!(section, Section::Interface) {
                    return Err(Error::Unsupported);
                }
                section = Section::Peer;
                continue;
            }
            let (k, v) = line.split_once('=').ok_or(Error::Invalid)?;
            let v = v.trim();
            if v.is_empty() {
                return Err(Error::Invalid);
            }
            match (section, k.trim()) {
                (Section::Interface, "PrivateKey") => {
                    assign(&mut secret, StaticSecret::from_bytes(*decode(v)?))?
                }
                (Section::Interface, "Address") => {
                    let r = Route::parse(v).ok_or(Error::Address)?;
                    if !unicast(r.address) || r.prefix == 0 {
                        return Err(Error::Address);
                    }
                    assign(&mut address, r)?;
                }
                (Section::Interface, "DNS") => {
                    assign(
                        &mut dns,
                        parse_ip(v).filter(|ip| unicast(*ip)).ok_or(Error::Dns)?,
                    )?;
                }
                (Section::Interface, "MTU") => {
                    let n = v.parse::<u16>().map_err(|_| Error::Mtu)?;
                    if !(576..=1420).contains(&n) {
                        return Err(Error::Mtu);
                    }
                    assign(&mut mtu, n)?;
                }
                (Section::Interface, "ListenPort") => {
                    let n = v.parse::<NonZeroU16>().map_err(|_| Error::Endpoint)?;
                    if n.get() < 1024 {
                        return Err(Error::Endpoint);
                    }
                    assign(&mut port, n)?;
                }
                (Section::Peer, "PublicKey") => {
                    assign(&mut peer, PublicKey::from_bytes(*decode(v)?))?
                }
                (Section::Peer, "PresharedKey") => {
                    assign(&mut psk, PresharedKey::from_bytes(*decode(v)?))?
                }
                (Section::Peer, "Endpoint") => {
                    let (ip, remote_port) = v.split_once(':').ok_or(Error::Endpoint)?;
                    let ip = parse_ip(ip)
                        .filter(|ip| unicast(*ip))
                        .ok_or(Error::Endpoint)?;
                    let remote_port = remote_port
                        .parse::<NonZeroU16>()
                        .map_err(|_| Error::Endpoint)?;
                    assign(&mut endpoint, (ip, remote_port.get()))?;
                }
                (Section::Peer, "AllowedIPs") => {
                    let mut policies = Vec::new();
                    for prefix in v.split(',') {
                        if policies.len() >= MAX_ROUTES {
                            return Err(Error::TooLarge);
                        }
                        let r = Route::parse(prefix.trim()).ok_or(Error::Routes)?;
                        let mask = u32::MAX.checked_shl(32 - u32::from(r.prefix)).unwrap_or(0);
                        if u32::from_be_bytes(r.address.0) & !mask != 0
                            || r.address.is_loopback()
                            || r.address.is_multicast()
                            || r.address.is_broadcast()
                            || policies.contains(&r)
                        {
                            return Err(Error::Routes);
                        }
                        policies.push(r);
                    }
                    policies.sort_unstable_by_key(|r| r.address.0);
                    assign(&mut routes, policies)?;
                }
                (Section::Peer, "PersistentKeepalive") => {
                    let value = if v == "off" {
                        0
                    } else {
                        v.parse::<u16>().map_err(|_| Error::Invalid)?
                    };
                    assign(&mut interval, value)?;
                }
                _ => return Err(Error::Unsupported),
            }
        }
        let plan = Plan {
            local: address.ok_or(Error::Address)?,
            endpoint: endpoint.ok_or(Error::Endpoint)?,
            listen_port: port,
            routes: routes.ok_or(Error::Routes)?,
            rules: Rules::default(),
            dns,
            mtu: mtu.unwrap_or(1280),
            keepalive: interval.and_then(NonZeroU16::new),
        };
        if plan.local.address == plan.endpoint.0 {
            return Err(Error::Endpoint);
        }
        if (plan.full_ipv4() && plan.dns.is_none())
            || plan
                .dns
                .is_some_and(|ip| !plan.covers(ip) || ip == plan.local.address)
        {
            return Err(Error::Dns);
        }
        let secret = secret.ok_or(Error::Key)?;
        let peer = peer.ok_or(Error::Key)?;
        if secret.public_key().as_bytes() == peer.as_bytes() {
            return Err(Error::Key);
        }
        let mut wire = wireguard_sans_io::Config::new(secret, peer);
        if let Some(psk) = psk {
            wire.psk = psk;
        }
        wire.mtu = NonZeroU16::new(plan.mtu);
        wire.persistent_keepalive = plan.keepalive;
        Ok(Self { plan, wire })
    }
}
