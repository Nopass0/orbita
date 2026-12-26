//! Application proxy profiles. Only a verified TLS connection may carry
//! credentials. These links are data, never command lines or shell files.
mod subscription;

use alloc::{format, string::String, vec::Vec};
use core::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};
use orbita_web::Address;
use zeroize::Zeroizing;

pub use subscription::{Batch, MAX_PROFILES, MAX_SUBSCRIPTION, Source};

/// Limit one input, including parameters and the optional display label.
pub const MAX_LINK: usize = 4096;

/// Transport advertised to the user before any traffic is directed to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// The TCP stream is authenticated by the server's X.509 certificate.
    VlessTls,
    /// QUIC with HTTP/3 authentication.
    Hysteria2,
}

/// An import never puts a link, credential or server-supplied error in a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    /// Input, line count or decoded data exceeds a bound.
    Size,
    /// Malformed text, percent encoding or Base64.
    Syntax,
    /// Unsupported protocol or transport feature.
    Unsupported,
    /// Address, hostname or port is not usable.
    Endpoint,
    /// Missing or malformed authentication value.
    Identity,
    /// A link requested an unverified or unencrypted transport.
    Verification,
    /// More than one spelling of a parameter supplied.
    Duplicate,
    /// No supported entries.
    Empty,
}

/// Safe values for the native profile picker. Credentials are stored
/// separately and never reach this type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description {
    /// A bounded display name. It must never be used as a pathname.
    pub label: String,
    /// Protocol family.
    pub protocol: Protocol,
    /// ASCII DNS name, IPv4 address or unbracketed IPv6 address.
    pub server: String,
    /// Nonzero remote port.
    pub port: u16,
    /// Server name for certificate verification, independently of DNS.
    pub certificate: String,
}

pub(super) enum Credentials {
    Vless(Zeroizing<[u8; 16]>),
    Hysteria(Zeroizing<Vec<u8>>),
}

/// Imported link for one endpoint. Deliberately not Clone or Display.
pub struct Proxy {
    pub(super) description: Description,
    pub(super) key: Credentials,
    pub(super) alpn: Vec<Vec<u8>>,
}

impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Proxy")
            .field("protocol", &self.description.protocol)
            .finish_non_exhaustive()
    }
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(10 + c - b'a'),
        b'A'..=b'F' => Some(10 + c - b'A'),
        _ => None,
    }
}

fn hex(a: u8, b: u8) -> Result<u8, Invalid> {
    Ok((nibble(a).ok_or(Invalid::Syntax)? << 4) | nibble(b).ok_or(Invalid::Syntax)?)
}

fn control(c: char) -> bool {
    c.is_control()
        || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
}

// URL userinfo uses literal '+'. Do not run form decoding on passwords.
fn decode(raw: &str) -> Result<Zeroizing<Vec<u8>>, Invalid> {
    let mut out = Zeroizing::new(Vec::with_capacity(raw.len()));
    let mut bytes = raw.bytes();
    while let Some(c) = bytes.next() {
        out.push(if c == b'%' {
            hex(
                bytes.next().ok_or(Invalid::Syntax)?,
                bytes.next().ok_or(Invalid::Syntax)?,
            )?
        } else {
            c
        });
    }
    let text = core::str::from_utf8(&out).map_err(|_| Invalid::Syntax)?;
    if text.chars().any(control) {
        return Err(Invalid::Syntax);
    }
    Ok(out)
}

fn text(raw: &str) -> Result<String, Invalid> {
    let data = decode(raw)?;
    Ok(core::str::from_utf8(&data)
        .map_err(|_| Invalid::Syntax)?
        .into())
}

fn uuid(raw: &[u8]) -> Result<Zeroizing<[u8; 16]>, Invalid> {
    if !matches!(raw.len(), 32 | 36) {
        return Err(Invalid::Identity);
    }
    let mut id = Zeroizing::new([0u8; 16]);
    let mut src = raw.iter().copied();
    for (j, b) in id.iter_mut().enumerate() {
        if raw.len() == 36 && matches!(j, 4 | 6 | 8 | 10) && src.next() != Some(b'-') {
            return Err(Invalid::Identity);
        }
        *b = hex(
            src.next().ok_or(Invalid::Identity)?,
            src.next().ok_or(Invalid::Identity)?,
        )
        .map_err(|_| Invalid::Identity)?;
    }
    if src.next().is_some() || id.iter().all(|b| *b == 0) {
        return Err(Invalid::Identity);
    }
    Ok(id)
}

fn name(raw: &str) -> Result<String, Invalid> {
    if let Ok(ip) = raw.parse::<IpAddr>() {
        if ip.is_multicast() || ip.is_unspecified() || ip == IpAddr::V4(Ipv4Addr::BROADCAST) {
            return Err(Invalid::Endpoint);
        }
        return Ok(format!("{ip}"));
    }
    if raw.is_empty()
        || raw.len() > 1024
        || !raw
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '.'))
    {
        return Err(Invalid::Endpoint);
    }
    let address = Address::parse(&format!("https://{raw}/")).ok_or(Invalid::Endpoint)?;
    // URL parsers normalize legacy non-decimal and shortened IPv4 spellings.
    // Only permit explicit, canonical decimal addresses above.
    if address.host().parse::<IpAddr>().is_ok() {
        return Err(Invalid::Endpoint);
    }
    Ok(address.host().into())
}

fn endpoint(raw: &str, default: Option<u16>) -> Result<(String, u16), Invalid> {
    let (domain, number) = if let Some(raw) = raw.strip_prefix('[') {
        let (ip, rest) = raw.split_once(']').ok_or(Invalid::Endpoint)?;
        ip.parse::<Ipv6Addr>().map_err(|_| Invalid::Endpoint)?;
        (
            ip,
            if rest.is_empty() {
                None
            } else {
                Some(rest.strip_prefix(':').ok_or(Invalid::Endpoint)?)
            },
        )
    } else {
        raw.split_once(':')
            .map_or((raw, None), |(host, port)| (host, Some(port)))
    };
    let port = match number {
        Some(v) if v.bytes().all(|b| b.is_ascii_digit()) => {
            v.parse::<u16>().map_err(|_| Invalid::Endpoint)?
        }
        None => default.ok_or(Invalid::Endpoint)?,
        _ => return Err(Invalid::Endpoint),
    };
    if port == 0 {
        return Err(Invalid::Endpoint);
    }
    Ok((name(domain)?, port))
}

#[derive(Default)]
struct Options {
    tls: bool,
    cert: Option<String>,
    alpn: Vec<Vec<u8>>,
}

impl Options {
    fn parse(raw: &str, protocol: Protocol) -> Result<Self, Invalid> {
        let vless = protocol == Protocol::VlessTls;
        let mut used = Vec::<String>::new();
        let mut opts = Self::default();
        for entry in raw.split('&').filter(|e| !e.is_empty()) {
            let (k, v) = entry.split_once('=').ok_or(Invalid::Syntax)?;
            if used.len() >= 24 || k.len() > 32 {
                return Err(Invalid::Size);
            }
            let key = k.to_ascii_lowercase();
            if used.contains(&key) {
                return Err(Invalid::Duplicate);
            }
            let v = text(v)?;
            let val = v.as_str();
            match key.as_str() {
                "sni" | "servername" => {
                    if opts.cert.is_some() {
                        return Err(Invalid::Duplicate);
                    }
                    opts.cert = Some(name(val)?);
                }
                "security" => match val {
                    "tls" => opts.tls = true,
                    "none" | "" => return Err(Invalid::Verification),
                    _ => return Err(Invalid::Unsupported),
                },
                "insecure" | "allowinsecure" | "skip-cert-verify" => {
                    if !matches!(val, "0" | "false") {
                        return Err(Invalid::Verification);
                    }
                }
                "alpn" => {
                    for id in val.split(',') {
                        if !matches!(
                            (protocol, id),
                            (Protocol::VlessTls, "http/1.1" | "h2") | (Protocol::Hysteria2, "h3")
                        ) {
                            return Err(Invalid::Unsupported);
                        }
                        if opts.alpn.iter().any(|s| s == id.as_bytes()) {
                            return Err(Invalid::Duplicate);
                        }
                        opts.alpn.push(id.as_bytes().to_vec());
                    }
                }
                "type" if vless && matches!(val, "tcp" | "raw") => (),
                "encryption" if vless && val == "none" => (),
                "headertype" if vless && val == "none" => (),
                "flow" if vless && val.is_empty() => (),
                _ => return Err(Invalid::Unsupported),
            }
            used.push(key);
        }
        if vless && !opts.tls {
            return Err(Invalid::Verification);
        }
        if !vless && opts.alpn.is_empty() {
            opts.alpn.push(b"h3".to_vec());
        }
        Ok(opts)
    }
}

impl Proxy {
    /// Validate a single link, rejecting unsupported transport options.
    /// No network or file access is performed here.
    pub fn parse(link: &str) -> Result<Self, Invalid> {
        if link.len() > MAX_LINK {
            return Err(Invalid::Size);
        }
        let link = link.trim();
        if link.chars().any(control) || link.contains('\\') {
            return Err(Invalid::Syntax);
        }
        let (scheme, raw) = link.split_once("://").ok_or(Invalid::Syntax)?;
        let protocol = match scheme.to_ascii_lowercase().as_str() {
            "vless" => Protocol::VlessTls,
            "hy2" | "hysteria2" => Protocol::Hysteria2,
            _ => return Err(Invalid::Unsupported),
        };
        let (raw, tag) = raw.split_once('#').unwrap_or((raw, ""));
        if raw.chars().any(char::is_whitespace) {
            return Err(Invalid::Syntax);
        }
        let (raw, query) = raw.split_once('?').unwrap_or((raw, ""));
        let (userinfo, authority) = raw
            .strip_suffix('/')
            .unwrap_or(raw)
            .split_once('@')
            .ok_or(Invalid::Identity)?;
        if userinfo.is_empty() || userinfo.contains('/') || authority.contains(['@', '/']) {
            return Err(Invalid::Identity);
        }
        let (server, port) = endpoint(authority, (protocol == Protocol::Hysteria2).then_some(443))?;
        let opts = Options::parse(query, protocol)?;
        let label = text(tag)?;
        if label.chars().count() > 96 || label.contains("://") {
            return Err(Invalid::Size);
        }
        let label = if label.trim().is_empty() {
            server.clone()
        } else {
            label.trim().into()
        };
        let identity = decode(userinfo)?;
        let key = match protocol {
            Protocol::VlessTls => Credentials::Vless(uuid(&identity)?),
            Protocol::Hysteria2 => {
                if identity.len() > 512
                    || identity.is_empty()
                    || !identity.iter().all(|&b| (0x21..=0x7e).contains(&b))
                {
                    return Err(Invalid::Identity);
                }
                Credentials::Hysteria(identity)
            }
        };
        let certificate = opts.cert.unwrap_or_else(|| server.clone());
        Ok(Self {
            description: Description {
                label,
                protocol,
                server,
                port,
                certificate,
            },
            key,
            alpn: opts.alpn,
        })
    }

    /// Display-only metadata, excluding the raw query and userinfo.
    pub fn description(&self) -> &Description {
        &self.description
    }

    /// TLS Application-Layer Protocol Negotiation values.
    pub fn protocols(&self) -> &[Vec<u8>] {
        &self.alpn
    }

    /// Compare entries within the same imported batch, without serializing
    /// the credentials back to a URI or exposing them to the settings UI.
    fn equivalent(&self, other: &Self) -> bool {
        self.description.protocol == other.description.protocol
            && self.description.server == other.description.server
            && self.description.port == other.description.port
            && self.description.certificate == other.description.certificate
            && self.alpn == other.alpn
            && match (&self.key, &other.key) {
                (Credentials::Vless(a), Credentials::Vless(b)) => a == b,
                (Credentials::Hysteria(a), Credentials::Hysteria(b)) => a == b,
                _ => false,
            }
    }
}

#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
impl Proxy {
    /// VLESS v0 TCP command, sent as the *first application data* of the
    /// existing verified outer TLS connection. There is no plaintext path.
    pub(crate) fn tcp_request(&self, host: &str, port: u16) -> Result<Zeroizing<Vec<u8>>, Invalid> {
        let Credentials::Vless(id) = &self.key else {
            return Err(Invalid::Unsupported);
        };
        if port == 0 {
            return Err(Invalid::Endpoint);
        }
        let host = name(host)?;
        // The buffer holding the identity must never grow and leave an old
        // copy of a credential in a freed allocation.
        let mut header = Zeroizing::new(Vec::with_capacity(23 + 253));
        header.push(0);
        header.extend_from_slice(&id[..]);
        header.extend_from_slice(&[0, 1]);
        header.extend_from_slice(&port.to_be_bytes());
        match host.parse::<IpAddr>() {
            Ok(IpAddr::V4(ip)) => {
                header.push(1);
                header.extend_from_slice(&ip.octets());
            }
            Ok(IpAddr::V6(ip)) => {
                header.push(3);
                header.extend_from_slice(&ip.octets());
            }
            Err(_) => {
                header.push(2);
                header.push(u8::try_from(host.len()).map_err(|_| Invalid::Endpoint)?);
                header.extend_from_slice(host.as_bytes());
            }
        }
        Ok(header)
    }
}

#[cfg(test)]
mod tests;
