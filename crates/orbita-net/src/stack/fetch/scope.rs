//! Transport policies are selected once, before DNS. A redirect cannot
//! promote a subresource into navigation or a credential-bearing request.
use super::{Address, Ipv4Address, NetworkStack};
use orbita_web::CorsOrigin;

#[derive(Debug)]
pub(super) enum Scope {
    Navigation,
    SameOrigin,
    // Opt in explicitly. This key comes only from the native document's
    // resource queue and is never supplied by JS or a response header.
    Asset(u64),
    Anonymous(CorsOrigin),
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
        if let Self::Anonymous(origin) = self {
            Some(origin)
        } else {
            None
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
                || nic.ipv4_dns.contains(&ip)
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
