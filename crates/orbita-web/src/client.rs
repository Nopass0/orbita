//! Browser-supplied request metadata. A web page cannot supply a header
//! field or a free-form language, region, device or product name.
use crate::{ByteRange, Post};

/// A browser HTTP request. All non-navigation requests carry the URL of
/// their issuing document for transport-level origin validation.
pub enum BrowserRequest<'a> {
    /// A top-level GET.
    Navigate,
    /// Same-origin, single-use GET without a cache lookup.
    Resource(&'a str),
    /// A static asset. Its group belongs to the current live document.
    Asset(&'a str, u64),
    /// CORS-protected, credential-free cross-origin HTTPS request.
    Anonymous(&'a str),
    /// One validated interval. The final flag requests anonymous CORS.
    Range(&'a str, ByteRange, bool),
    /// Same-origin body with a fixed set of allowed content types.
    Post(&'a str, Post),
}

/// Native preferences sampled at request start. No global user agent is
/// mutated, even while multiple documents are loading or redirecting.
#[derive(Debug, Default, Copy, Clone, Eq, PartialEq)]
pub struct BrowserClient {
    /// Opaque document id, never serialized on the wire.
    pub document: u64,
    /// Opaque browser policy scope. The normal session uses zero. A
    /// private tab or embedded reader owns a separate short-lived id.
    /// Never transmitted, even during a redirect.
    pub transport_partition: u64,
    /// Touch handset or desktop.
    pub mobile: bool,
    /// English or Russian desktop locale.
    pub english: bool,
    /// Whether this context allows a same-origin HTTPS site to opt into
    /// color scheme and reduced motion with Accept-CH.
    pub allow_hints: bool,
    /// Preferred CSS color scheme.
    pub dark: bool,
    /// Reduced motion, independent of the pointer type.
    pub reduced: bool,
    region: &'static str,
}

impl BrowserClient {
    /// Accept only two uppercase ASCII letters. City names and timezone
    /// identifiers have no representation here.
    pub fn with_region(mut self, region: &'static str) -> Self {
        self.region = if region.len() == 2 && region.bytes().all(|n| n.is_ascii_uppercase()) {
            region
        } else {
            ""
        };
        self
    }

    /// Region subtag, empty by default and for anonymous requests.
    pub fn region(&self) -> &'static str {
        self.region
    }

    /// The primary language, even when region sharing is disabled.
    pub fn language(&self) -> &'static str {
        if self.english { "en" } else { "ru" }
    }

    /// Stable product/version, without device model or exact OS version.
    pub fn user_agent(&self) -> &'static str {
        if self.mobile {
            "Mozilla/5.0 (Orbita OS; Mobile) OrbitaWeb/1.0 Orbita/1.0"
        } else {
            "Mozilla/5.0 (Orbita OS; Desktop) OrbitaWeb/1.0 Orbita/1.0"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::BrowserClient;

    #[test]
    fn region_is_a_subtag_not_a_header_fragment_or_location() {
        let c = BrowserClient::default().with_region("JP");
        assert_eq!(c.region(), "JP");
        for value in [
            "",
            "X",
            "ru",
            "R!",
            "US ",
            "RU\r\nX:",
            "Москва",
            "Asia/Tokyo",
        ] {
            assert_eq!(c.with_region(value).region(), "");
        }
    }
}
