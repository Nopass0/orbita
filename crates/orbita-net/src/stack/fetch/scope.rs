//! Transport policies are selected once, before DNS. A redirect cannot
//! promote a subresource into navigation or a credential-bearing request.
use super::{Address, FetchDns, Ipv4Address, NetworkStack};
use orbita_web::{BrowserClient, BrowserRequest, ByteRange, CorsOrigin, FetchHeaders};

#[derive(Debug)]
pub(super) enum Scope {
    Navigation,
    Measure { started: u64, first: Option<u64> },
    SameOrigin,
    // Opt in explicitly. This key comes only from the native document's
    // resource queue and is never supplied by JS or a response header.
    Asset(u64),
    // During OPTIONS values and body live only here, never on the wire.
    Preflight(CorsOrigin, super::preflight::Deferred),
    Script {
        origin: Option<CorsOrigin>,
        headers: FetchHeaders,
        range: Option<ByteRange>,
        granted: bool,
    },
    Anonymous(CorsOrigin),
    ClassicScript {
        group: u64,
        origin: Option<CorsOrigin>,
        max_bytes: usize,
    },
    Range(ByteRange, Option<CorsOrigin>),
}

pub(super) const DENIED: &str = "Доступ к внешнему ресурсу HTTPS запрещён";

impl Scope {
    pub(super) fn group(&self) -> Option<u64> {
        match self {
            Self::Asset(n) | Self::ClassicScript { group: n, origin: None, .. }
                if *n != 0 => Some(*n),
            _ => None,
        }
    }

    pub(super) fn cors(&self) -> Option<&CorsOrigin> {
        match self {
            Self::Preflight(origin, _)
            | Self::Script { origin: Some(origin), .. }
            | Self::Anonymous(origin)
            | Self::Range(_, Some(origin))
            | Self::ClassicScript { origin: Some(origin), .. } => Some(origin),
            _ => None,
        }
    }

    pub(super) fn range(&self) -> Option<ByteRange> {
        match self {
            Self::Range(range, _) => Some(*range),
            Self::Script { range, .. } => *range,
            _ => None,
        }
    }
    pub(super) fn allows_redirect(&self, from: &Address, to: &Address) -> bool {
        !matches!(self, Self::Preflight(..) | Self::Script { .. })
            && (matches!(self, Self::Navigation | Self::Measure { .. }) || from.same_origin(to))
    }
    pub(super) fn destination_ip(
        &self,
        stack: &NetworkStack,
        address: core::net::IpAddr,
    ) -> Result<(), &'static str> {
        if self.cors().is_none() { return Ok(()); }
        stack.remote_address(address).then_some(()).ok_or(DENIED)
    }

    pub(super) fn destination(
        &self,
        stack: &NetworkStack,
        ip: Ipv4Address,
    ) -> Result<(), &'static str> {
        self.destination_ip(stack, core::net::IpAddr::from(ip.0))
    }
}

impl NetworkStack {
    /// Public unicast destinations outside the directly attached networks.
    /// Excludes special ranges, link-local addresses, gateways, local
    /// interfaces and configured DNS servers, including IPv4 mapped in IPv6.
    pub fn remote_address(&self, address: core::net::IpAddr) -> bool {
        use core::net::IpAddr;
        if self.isolated_link { return false; }
        let ip = match address.to_canonical() {
            IpAddr::V4(ip) => return self.remote_v4(Ipv4Address(ip.octets())),
            IpAddr::V6(ip) => ip,
        };
        // Only globally routable unicast for an anonymous cross-origin
        // request. Also exclude transition protocols, documentation space,
        // the connected prefix, router and recursive resolvers.
        let [first, second, ..] = ip.segments();
        let global = (0x2000..0x4000).contains(&first)
            && !matches!((first, second),
                (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff));
        let local = self.interfaces.iter().any(|nic| {
            nic.link_local == Some(ip)
                || nic.ipv6_router == Some(ip)
                || nic.ipv6_dns.contains(&ip)
                || nic.ipv6_global.is_some_and(|(address, prefix)| {
                    prefix > 0 && (address.to_bits() ^ ip.to_bits()).leading_zeros() >= u32::from(prefix)
                })
        });
        !local && global
    }

    fn remote_v4(&self, ip: Ipv4Address) -> bool {
        let local = self.interfaces.iter().any(|nic| {
            nic.address == ip
                || nic.gateway == Some(ip)
                || nic.ipv4_dns.contains(&ip)
                || nic.prefix > 0 && nic.address.same_network(ip, nic.prefix)
        });
        !local && public(ip)
    }
}

// Exclude special-purpose IPv4 ranges, including shared address space,
// documentation, link-local metadata, benchmark and multicast addresses.
fn public(ip: Ipv4Address) -> bool {
    !matches!(
        ip.0,
        [0 | 10 | 127 | 224..=255, ..]
            | [100, 64..=127, ..]
            | [168, 63, 129, 16]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [192, 168, ..]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
    )
}

impl NetworkStack {
    /// Send one validated byte interval. The anonymous variant requires the
    /// same external-resource permission, HTTPS origin and DNS checks as
    /// any other anonymous request. Neither variant carries credentials.
    pub fn fetch_range(
        &mut self,
        url: &str,
        document: &str,
        dns: impl Into<FetchDns>,
        range: ByteRange,
        anonymous: bool,
    ) -> Result<u64, &'static str> {
        self.fetch_typed(
            url,
            dns,
            BrowserRequest::Range(document, range, anonymous),
            None,
        )
    }

    /// Request an anonymous HTTPS resource on behalf of a different secure
    /// origin. This method only issues GET. The Origin header is generated from the
    /// document. Every final response and redirect must opt in via CORS.
    pub fn fetch_anonymous(
        &mut self,
        url: &str,
        document: &str,
        dns: impl Into<FetchDns>,
    ) -> Result<u64, &'static str> {
        self.fetch_typed(url, dns, BrowserRequest::Anonymous(document), None)
    }

    /// Submit a validated request on behalf of a browser document.
    /// Exactly the same origin and redirect checks apply to every client.
    pub fn fetch_browser(
        &mut self,
        url: &str,
        client: BrowserClient,
        request: BrowserRequest<'_>,
        dns: impl Into<FetchDns>,
    ) -> Result<u64, &'static str> {
        self.fetch_typed(url, dns, request, Some(client))
    }

    pub(super) fn fetch_typed(
        &mut self,
        url: &str,
        dns: impl Into<FetchDns>,
        request: BrowserRequest<'_>,
        client: Option<BrowserClient>,
    ) -> Result<u64, &'static str> {
        // Validate the destination after any HSTS upgrade. This also
        // prevents an old insecure document from reading an HTTPS body
        // through a same-origin request that changed schemes.
        let upgraded = self.fetch.hsts.initial(url, self.tcp_now, client)?;
        let url = upgraded.as_ref().map_or(url, Address::as_str);
        let pair = |doc: &str, error: &'static str| -> Result<_, &'static str> {
            Ok((
                Address::parse(doc).ok_or(error)?,
                Address::parse(url).ok_or(error)?,
            ))
        };
        let same = |doc: &str| -> Result<(), &'static str> {
            let (owner, dest) = pair(doc, super::INVALID_URL)?;
            if !owner.same_origin(&dest) {
                return Err("Загрузка ресурса с другого источника заблокирована");
            }
            Ok(())
        };
        let anonymous = |doc: &str| -> Result<CorsOrigin, &'static str> {
            if self.isolated_link {
                return Err(DENIED);
            }
            let (owner, dest) = pair(doc, DENIED)?;
            CorsOrigin::between(&owner, &dest).ok_or(DENIED)
        };
        let checked_origin = |doc: &str, cors: bool| -> Result<_, &'static str> {
            if cors {
                Ok(Some(anonymous(doc)?))
            } else {
                same(doc).map_err(|_| DENIED)?;
                Ok(None)
            }
        };
        let mut post = None;
        let large = matches!(request, BrowserRequest::LargeClassicScript { .. });
        let scope = match request {
            BrowserRequest::Navigate => Scope::Navigation,
            BrowserRequest::Resource(doc) => {
                same(doc)?;
                Scope::SameOrigin
            }
            BrowserRequest::AnonymousPost(doc, data) => {
                // Only a live browser document can initiate a preflight.
                if client.is_none_or(|c| c.document == 0) {
                    return Err(DENIED);
                }
                Scope::Preflight(anonymous(doc)?, data.into())
            }
            BrowserRequest::Fetch { document, anonymous, headers, body, range } => {
                if client.is_none_or(|c| c.document == 0) || headers.is_empty()
                    || body.is_some() && range.is_some()
                {
                    return Err(DENIED);
                }
                let origin = checked_origin(document, anonymous)?;
                if headers.get("authorization").is_some() {
                    let (owner, destination) = pair(document, DENIED)?;
                    if !owner.secure() || !destination.secure() {
                        return Err(DENIED);
                    }
                }
                match origin {
                    Some(owner) if body.is_some() || headers.preflight().next().is_some() => {
                        Scope::Preflight(owner, super::preflight::Deferred { body, headers, range })
                    }
                    origin => {
                        post = body;
                        Scope::Script { origin, headers, range, granted: false }
                    }
                }
            }
            BrowserRequest::Post(doc, data) => {
                same(doc)?;
                post = Some(data);
                Scope::SameOrigin
            }
            BrowserRequest::Asset(doc, group) => {
                same(doc)?;
                if client.is_some_and(|c| c.document != group) {
                    return Err(DENIED);
                }
                Scope::Asset(group)
            }
            BrowserRequest::Anonymous(doc) => Scope::Anonymous(anonymous(doc)?),
            BrowserRequest::ClassicScript { document, anonymous, max_bytes }
            | BrowserRequest::LargeClassicScript { document, anonymous, max_bytes } => {
                let max_bytes = max_bytes.min(if large {
                    orbita_web::LARGE_CLASSIC_SCRIPT_BYTES
                } else {
                    orbita_web::WIDE_CLASSIC_SCRIPT_BYTES
                });
                let group = client.map(|c| c.document).filter(|&n| n != 0).ok_or(DENIED)?;
                Scope::ClassicScript {
                    group,
                    origin: checked_origin(document, anonymous)?,
                    max_bytes,
                }
            }
            BrowserRequest::Range(doc, range, cors) => {
                Scope::Range(range, checked_origin(doc, cors)?)
            }
        };
        self.fetch_with_scope(url, dns.into(), scope, post, client)
    }
}
