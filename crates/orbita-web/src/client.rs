//! Browser-supplied request metadata. Fetch can add only typed fields.
//! Origin, device and transport settings remain native.
use crate::{ByteRange, Post};

/// Ordinary HTTP payload limit before decoding content encodings.
pub const HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Maximum external classic script accepted by baseline workers.
pub const CLASSIC_SCRIPT_BYTES: usize = 4 * 1024 * 1024;
/// Ceiling for a typed external classic script with an explicitly negotiated
/// native worker and sufficient memory. Not a default HTTP or SDK allowance.
pub const WIDE_CLASSIC_SCRIPT_BYTES: usize = 8 * 1024 * 1024;

/// Maximum for a native document that separately negotiated the largest
/// source channel. This does not increase the document's cumulative budget.
pub const LARGE_CLASSIC_SCRIPT_BYTES: usize = 12 * 1024 * 1024;

/// JavaScript MIME type essence from the MIME Sniffing standard.
/// Neither filenames nor an untyped body authorize script transport or execution.
pub fn javascript_mime(content_type: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or("").trim();
    [
        "text/javascript",
        "application/javascript",
        "application/ecmascript",
        "text/ecmascript",
        "application/x-ecmascript",
        "application/x-javascript",
        "text/javascript1.0",
        "text/javascript1.1",
        "text/javascript1.2",
        "text/javascript1.3",
        "text/javascript1.4",
        "text/javascript1.5",
        "text/jscript",
        "text/livescript",
        "text/x-ecmascript",
        "text/x-javascript",
    ]
    .iter()
    .any(|name| essence.eq_ignore_ascii_case(name))
}

/// A browser HTTP request. All non-navigation requests carry the URL of
/// their issuing document for transport-level origin validation.
pub enum BrowserRequest<'a> {
    /// A top-level GET.
    Navigate,
    /// Same-origin, single-use GET without a cache lookup.
    Resource(&'a str),
    /// A static asset. Its group belongs to the current live document.
    Asset(&'a str, u64),
    /// A parser or DOM request for an external classic script. The browser
    /// supplies a remaining byte budget, never a page-specified header.
    /// Scope, anonymous CORS, MIME and final admission still apply.
    ClassicScript {
        /// Issuing document URL, checked on the same basis as a regular asset.
        document: &'a str,
        /// Use the anonymous, credential-free cross-origin transport.
        anonymous: bool,
        /// Smaller of the source allowance and the remaining document budget.
        max_bytes: usize,
    },
    /// A classic script for a separately admitted native document. The
    /// ordinary ClassicScript variant retains its original ceiling.
    LargeClassicScript {
        /// Issuing document with a nonzero client id.
        document: &'a str,
        /// Apply the same anonymous CORS policy as ClassicScript.
        anonymous: bool,
        /// Remaining document allowance, bounded again by the transport.
        max_bytes: usize,
    },
    /// A page Fetch carrying an additional set of validated fields.
    /// Only a live browser client can start this request. The network
    /// stack computes the necessary OPTIONS names and owns each grant.
    Fetch {
        /// Issuing document URL.
        document: &'a str,
        /// Use cross-origin HTTPS without ambient credentials, otherwise require same origin.
        anonymous: bool,
        /// Validated fields. Explicit tokens require HTTPS and, across origins,
        /// a server grant naming the authorization header.
        headers: crate::FetchHeaders,
        /// POST when present. Mutually exclusive with a range.
        body: Option<Post>,
        /// Optional single interval for GET.
        range: Option<ByteRange>,
    },
    /// CORS-protected, credential-free cross-origin HTTPS request.
    Anonymous(&'a str),
    /// One validated interval. The final flag requests anonymous CORS.
    Range(&'a str, ByteRange, bool),
    /// Anonymous HTTPS body. The native client must obtain an explicit
    /// grant by OPTIONS before sending the body, then check CORS again.
    /// Neither step accepts redirects.
    AnonymousPost(&'a str, Post),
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
    fn classic_scripts_require_an_explicit_mime_essence() {
        for ty in [
            "TEXT/JAVASCRIPT",
            " application/javascript ; charset=utf-8",
            "text/javascript1.5",
            "text/x-ecmascript",
            "application/x-javascript",
        ] {
            assert!(super::javascript_mime(ty), "{ty}");
        }
        for ty in [
            "",
            "text/plain",
            "application/json",
            "application/octet-stream",
            "text/javascript2.0",
            "text/javascript, text/css",
            "text/css; text/javascript",
        ] {
            assert!(!super::javascript_mime(ty), "{ty}");
        }
    }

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
