//! Anonymous HTTPS subresources only. These checks are independent of the
//! resolver. The transport must also reject non-public and directly attached
//! destinations after DNS, and authenticate the TLS host before any HTTP data.
use super::Address;
use alloc::{format, string::String};
use core::net::Ipv4Addr;

/// Canonical requesting origin for a cross-origin GET. Construction never
/// copies a page path, query, credential or fragment into the Origin header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorsOrigin(String);

fn eligible(address: &Address) -> bool {
    let name = address.host();
    address.secure()
        && address.port() == 443
        && name.contains('.')
        && name.parse::<Ipv4Addr>().is_err()
        && !matches!(
            name.rsplit('.').next(),
            Some(
                "localhost"
                    | "local"
                    | "lan"
                    | "internal"
                    | "home"
                    | "corp"
                    | "onion"
                    | "test"
                    | "invalid"
                    | "example"
                    | "arpa"
            )
        )
}

impl CorsOrigin {
    /// Select anonymous requests between distinct HTTPS origins on port 443.
    /// Same-origin resources use the ordinary origin-confined transport.
    pub fn between(document: &Address, resource: &Address) -> Option<Self> {
        if document.same_origin(resource) || !eligible(document) || !eligible(resource) {
            return None;
        }
        Some(Self(format!("https://{}", document.authority())))
    }

    /// Serialized Origin header value.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Match one Access-Control-Allow-Origin value. Duplicate header lines
    /// must be rejected by the caller before invoking this check.
    pub fn permits(&self, value: &str) -> bool {
        let value = value.trim_matches([' ', '\t']);
        value == "*" || value == self.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn url(raw: &str) -> Address {
        Address::parse(raw).unwrap()
    }
    #[test]
    fn cors_anonymous_origin_contains_no_page_information() {
        let a = url("HTTPS://Reader.Example.org:443/private?key=abc#part");
        let b = url("https://static.example.net/ui.js");
        let origin = CorsOrigin::between(&a, &b).unwrap();
        assert_eq!(origin.as_str(), "https://reader.example.org");
        for allowed in ["*", " https://reader.example.org\t"] {
            assert!(origin.permits(allowed));
        }
        for denied in [
            "",
            "null",
            "https://reader.example.org/",
            "https://Reader.Example.org",
            "https://reader.example.org:443",
            "https://reader.example.org.evil",
            "*.example.org",
            "https://reader.example.org,*",
            "\u{a0}*",
            "*\r\n",
        ] {
            assert!(!origin.permits(denied));
        }
    }
    #[test]
    fn cors_both_ends_require_secure_hostnames_and_no_special_use_tlds() {
        let page = url("https://example.org");
        for denied in [
            "https://example.org/same",
            "http://example.com",
            "https://example.com:8443",
            "https://loopback",
            "https://127.1",
            "https://[::1]",
            "https://1.2.3.4",
            "https://assets.local",
            "https://gateway.home.arpa",
            "https://page.test",
            "https://metadata.google.internal",
            "https://intranet.corp",
            "https://cdn.onion",
            "https://example.com@cloud.example.org/",
        ] {
            if let Some(other) = Address::parse(denied) {
                assert!(CorsOrigin::between(&page, &other).is_none(), "{denied}");
                assert!(CorsOrigin::between(&other, &page).is_none(), "{denied}");
            }
        }
    }
}
