//! Transport policies are selected once, before DNS. A redirect cannot
//! promote a subresource into navigation or a credential-bearing request.
use super::{Address, Ipv4Address, NetworkStack};
use orbita_web::{ByteRange, CorsOrigin};

#[derive(Debug)]
pub(super) enum Scope {
    Navigation,
    SameOrigin,
    // Opt in explicitly. This key comes only from the native document's
    // resource queue and is never supplied by JS or a response header.
    Asset(u64),
    Anonymous(CorsOrigin),
    Range(ByteRange, Option<CorsOrigin>),
}

pub(super) const DENIED: &str = "Доступ к внешнему ресурсу HTTPS запрещён";

impl Scope {
    pub(super) fn group(&self) -> Option<u64> {
        match self {
            Self::Asset(n) if *n != 0 => Some(*n),
            _ => None,
        }
    }

    pub(super) fn cors(&self) -> Option<&CorsOrigin> {
        match self {
            Self::Anonymous(origin) | Self::Range(_, Some(origin)) => Some(origin),
            _ => None,
        }
    }

    pub(super) fn range(&self) -> Option<ByteRange> {
        match self {
            Self::Range(range, _) => Some(*range),
            _ => None,
        }
    }
    pub(super) fn allows_redirect(&self, from: &Address, to: &Address) -> bool {
        matches!(self, Self::Navigation) || from.same_origin(to)
    }
    pub(super) fn destination(
        &self,
        stack: &NetworkStack,
        ip: Ipv4Address,
    ) -> Result<(), &'static str> {
        if self.cors().is_none() {
            return Ok(());
        }
        let local = stack.interfaces.iter().any(|nic| {
            nic.address == ip
                || nic.gateway == Some(ip)
                || nic.ipv4_dns == Some(ip)
                || nic.prefix > 0 && nic.address.same_network(ip, nic.prefix)
        });
        if stack.isolated_link || local || !public(ip) {
            return Err(DENIED);
        }
        Ok(())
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
        dns: Option<(Ipv4Address, u16)>,
        range: ByteRange,
        anonymous: bool,
    ) -> Result<u64, &'static str> {
        let owner = Address::parse(document).ok_or(DENIED)?;
        let destination = Address::parse(url).ok_or(DENIED)?;
        let origin = if anonymous && !self.isolated_link {
            Some(CorsOrigin::between(&owner, &destination).ok_or(DENIED)?)
        } else if !anonymous && owner.same_origin(&destination) {
            None
        } else {
            return Err(DENIED);
        };
        self.fetch_with_scope(url, dns, Scope::Range(range, origin), None)
    }

    /// Request an anonymous HTTPS resource on behalf of a different secure
    /// origin. Only GET is available. The Origin header is generated from the
    /// document. Every final response and redirect must opt in via CORS.
    pub fn fetch_anonymous(
        &mut self,
        url: &str,
        document: &str,
        dns: Option<(Ipv4Address, u16)>,
    ) -> Result<u64, &'static str> {
        if self.isolated_link {
            return Err(DENIED);
        }
        let owner = Address::parse(document).ok_or(DENIED)?;
        let destination = Address::parse(url).ok_or(DENIED)?;
        let origin = CorsOrigin::between(&owner, &destination).ok_or(DENIED)?;
        self.fetch_with_scope(url, dns, Scope::Anonymous(origin), None)
    }
}
