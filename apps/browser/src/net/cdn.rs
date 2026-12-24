//! Anonymous public stylesheets and integrity-pinned scripts. An HTTPS page
//! may ask a public HTTPS CDN for a static file. Redirects stay at that CDN.
//! The document cannot read arbitrary response bodies through this path.
use super::*;

/// Whether an HTTPS document may request a CORS-protected static asset.
pub(crate) fn permitted(page: &Url, url: &Url) -> bool {
    valid(url)
        && valid(page)
        && page.scheme() == "https"
        && url.scheme() == "https"
        && url.port().is_none()
        && url.domain().is_some_and(|domain| {
            let host = domain.trim_end_matches('.');
            host.contains('.')
                && !host.ends_with(".local")
                && !host.ends_with(".localhost")
                && !host.ends_with(".internal")
                && !host.ends_with(".invalid")
                && !host.ends_with(".test")
                && !host.ends_with(".example")
        })
}

/// Only public unicast addresses are usable in the CDN pool. Check each
/// address returned by DNS at the point where the socket would be opened.
pub(super) fn public(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)))
                || (a == 198 && (b == 18 || b == 19)))
        }
        std::net::IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            // Limit to global unicast, excluding documentation, special
            // purpose, benchmark and transition prefixes.
            (0x2000..0x4000).contains(&a)
                && a != 0x2002
                && !(a == 0x2001 && (b < 0x200 || b == 0x0db8))
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}

#[derive(Default)]
pub(super) struct Permission {
    value: Option<String>,
    ambiguous: bool,
}

impl Permission {
    pub(super) fn set(&mut self, header: &str) {
        if self.value.is_some() || header.len() > 4096 {
            self.ambiguous = true;
        } else {
            self.value = Some(header.to_string());
        }
    }
    pub(super) fn allows(&self, origin: &str) -> bool {
        !self.ambiguous
            && self
                .value
                .as_deref()
                .is_some_and(|v| v == "*" || v == origin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_anonymous_origins_are_accepted() {
        let page = Url::parse("https://www.example.org/read").unwrap();
        let origin = page.origin().ascii_serialization();
        let mut allow = Permission::default();
        assert!(!allow.allows(&origin));
        allow.set("https://www.example.org");
        assert!(allow.allows(&origin));
        assert!(!allow.allows("https://www.example.org:444"));
        allow.set("*");
        assert!(!allow.allows(&origin));
        let mut any = Permission::default();
        any.set("*");
        assert!(any.allows(&origin));
        for target in [
            "http://cdn.example.org",
            "https://localhost",
            "https://a.local",
            "https://127.0.0.1",
            "https://x.org:3210",
            "https://[::1]",
        ] {
            assert!(!permitted(&page, &Url::parse(target).unwrap()));
        }
        assert!(permitted(
            &page,
            &Url::parse("https://cdn.example.org/app.css").unwrap()
        ));
    }

    #[test]
    fn automatic_cross_origin_requests_cannot_target_lan_or_loopback() {
        for ip in [
            "127.0.0.1",
            "0.1.2.3",
            "192.168.1.2",
            "10.0.2.2",
            "169.254.3.4",
            "100.64.1.2",
            "203.0.113.1",
            "198.18.0.1",
            "224.0.0.1",
            "::1",
            "::ffff:127.0.0.1",
            "fd00::1",
            "2001:db8::1",
        ] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "2606:4700:4700::1111"] {
            assert!(public(ip.parse().unwrap()));
        }
    }
}
