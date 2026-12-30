#![no_std]
//! Shared, filesystem-independent web primitives for the browser and network stack.

extern crate alloc;

pub mod network;
pub mod socket;
mod client;
pub use client::{
    BrowserClient, BrowserRequest, CLASSIC_SCRIPT_BYTES, HTTP_BODY_BYTES,
    LARGE_CLASSIC_SCRIPT_BYTES, WIDE_CLASSIC_SCRIPT_BYTES, javascript_mime,
};
mod headers;
pub use headers::FetchHeaders;
mod cors;
pub use cors::CorsOrigin;
mod range;
pub use range::{ByteRange, ContentRange};
mod post;
pub use post::{POST_LIMIT, Post};

use alloc::string::String;
use url::{Host, Position, Url};

/// Machine-wide budget shared by navigation, file transfers and assets.
/// Active jobs and completed replies waiting for collection count equally.
pub const HTTP_SLOTS: usize = 8;

/// Maximum length before parsing and after percent-encoding, in bytes.
pub const URL_LIMIT: usize = 2048;

/// A normalized HTTP(S) address for an IPv4 endpoint. Never carries
/// credentials or fragments, even when derived from a relative link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address(Url);

fn clean(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= URL_LIMIT
        && !s.contains('\\')
        && !s.contains(char::is_control)
        && s == s.trim()
}

fn authority(raw: &str) -> bool {
    let server = raw.split(['/', '?', '#']).next().unwrap_or_default();
    !server.is_empty()
        && !server.contains('@')
        && !server.ends_with(':')
        && !server.contains(char::is_whitespace)
}

impl Address {
    /// Parse an explicit web address. Only the address bar can infer a
    /// default scheme or interpret a literal filesystem path.
    pub fn parse(raw: &str) -> Option<Self> {
        if !clean(raw) {
            return None;
        }
        let (scheme, rest) = raw.split_once("://")?;
        if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            || !authority(rest)
        {
            return None;
        }
        Self::checked(Url::parse(raw).ok()?)
    }

    fn checked(mut u: Url) -> Option<Self> {
        if !matches!(u.scheme(), "http" | "https")
            || u.port() == Some(0)
            || !u.username().is_empty()
            || u.password().is_some()
        {
            return None;
        }
        match u.host()? {
            Host::Ipv6(_) => return None,
            Host::Domain(name)
                if name.len() > 253
                    || name.split('.').any(|label| {
                        label.is_empty()
                            || label.len() > 63
                            || label.starts_with('-')
                            || label.ends_with('-')
                            || !label
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    }) =>
            {
                return None;
            }
            _ => {}
        }
        u.set_fragment(None);
        if u.as_str().len() > URL_LIMIT || !u.as_str().bytes().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        Some(Self(u))
    }

    /// Resolve a web link against the effective response address. A web
    /// document can never resolve a local file or internal command.
    pub fn resolve(&self, href: &str) -> Option<Self> {
        if !clean(href) {
            return None;
        }
        if let Some(rest) = href.strip_prefix("//") {
            if !authority(rest) {
                return None;
            }
        } else if href.split(['/', '?', '#']).next()?.contains(':') {
            return Self::parse(href);
        }
        Self::checked(self.0.join(href).ok()?)
    }

    /// Compare effective origins, including the scheme and default port.
    /// Paths, queries and DNS aliases do not change this comparison.
    pub fn same_origin(&self, other: &Self) -> bool {
        self.secure() == other.secure()
            && self.port() == other.port()
            && self.host() == other.host()
    }

    /// Whether this endpoint requires TLS.
    pub fn secure(&self) -> bool {
        self.0.scheme() == "https"
    }

    /// Apply an authenticated Strict-Transport-Security rule. The URL
    /// parser has already normalized HTTP's default port (including an
    /// explicit 80). Other ports, escaped path and query are preserved.
    pub fn into_https(mut self) -> Option<Self> {
        self.0.set_scheme("https").ok()?;
        Self::checked(self.0)
    }

    /// ASCII host for DNS and certificate checking.
    pub fn host(&self) -> &str {
        self.0.host_str().unwrap()
    }

    /// HTTP Host value, with the port only when non-default.
    pub fn authority(&self) -> &str {
        &self.0[Position::BeforeHost..Position::BeforePath]
    }

    /// TCP port including the scheme default.
    pub fn port(&self) -> u16 {
        self.0.port_or_known_default().unwrap()
    }

    /// Percent-encoded request target, with optional query.
    pub fn target(&self) -> &str {
        &self.0[Position::BeforePath..]
    }

    /// Canonical serialized URL excluding the fragment.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Retain the URL allocation for history or a request.
    pub fn into_string(self) -> String {
        self.0.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_dns_paths_and_encoded_dot_segments_share_one_parser() {
        let a = Address::parse("HTTPS://пример.рф:443/a//b/x?ref=2#frag").unwrap();
        assert!(a.secure());
        assert_eq!(a.port(), 443);
        assert_eq!(a.host(), "xn--e1afmkfd.xn--p1ai");
        assert_eq!(a.authority(), a.host());
        assert_eq!(a.target(), "/a//b/x?ref=2");
        assert_eq!(a.resolve("%2e%2e/я 1").unwrap().target(), "/a//%D1%8F%201");
        assert_eq!(
            a.resolve("?u=http://other").unwrap().target(),
            "/a//b/x?u=http://other"
        );
        let b = a.resolve("//example.org:7443/").unwrap();
        assert_eq!(b.authority(), "example.org:7443");
        assert_eq!(b.as_str(), "https://example.org:7443/");
    }

    #[test]
    fn subresources_use_the_canonical_scheme_host_and_port() {
        let a = Address::parse("https://ExAmPle.org:443/home").unwrap();
        assert!(a.same_origin(&Address::parse("https://example.org/assets/main.css?v=1").unwrap()));
        for other in [
            "http://example.org:443/",
            "https://example.org:7443/",
            "https://example.org.test/",
            "https://static.example.org/",
        ] {
            assert!(!a.same_origin(&Address::parse(other).unwrap()));
        }
    }

    #[test]
    fn no_credentials_controls_unsupported_or_ambiguous_schemes() {
        let a = Address::parse("http://localhost/").unwrap();
        for reference in [
            "file:///etc/file",
            "orbita:home",
            "javascript:x",
            "https:example.org",
            "https://@example.org",
            "//@example.org",
            "http://n:p@a",
            "//x:/",
            "http:///example.org",
            "///server/file",
            "http://bad..example",
            "http://example.org:0",
            "http://example.org:65536",
            "http://[::1]",
            "a\\b",
            "x\r\nHost: bad",
        ] {
            assert!(a.resolve(reference).is_none(), "{reference}");
        }
        assert!(a.resolve(&"a".repeat(URL_LIMIT)).is_none());
        assert!(a.resolve(&"ё".repeat(400)).is_none());
        assert_eq!(
            a.resolve("/home/user/a").unwrap().as_str(),
            "http://localhost/home/user/a"
        );
    }
}
