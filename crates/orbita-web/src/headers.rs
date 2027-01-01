//! Additional Fetch fields are a closed set. Never accept a page-supplied
//! name for framing, origin or routing. Application identifiers are
//! supplied by the page only. They and explicit HTTP tokens require
//! separate HTTPS and CORS checks in the transport.
use alloc::{string::String, vec::Vec};
use zeroize::Zeroizing;

// Fit a maximal POST, target and fixed headers in the existing TLS flight.
const MAX_BYTES: usize = 768;
const MAX_FIELDS: usize = 8;
const MAX_VALUE: usize = 128;

/// Validated HTTP fields for one Fetch. These fields do not grant access.
/// No implicit defaults, tracking ids or values from persistent storage.
/// Values are excluded from Debug and cleared on drop.
#[derive(Default)]
pub struct FetchHeaders {
    fields: Vec<(&'static str, Zeroizing<String>)>,
    bytes: usize,
}

impl core::fmt::Debug for FetchHeaders {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("FetchHeaders")
            .field(&self.fields.len())
            .finish()
    }
}

impl FetchHeaders {
    /// Check a normalized Fetch name and value. Duplicates, non-ASCII,
    /// leading/trailing whitespace, controls and unknown fields fail closed.
    /// The caller must reject the entire request on any failure.
    #[must_use]
    pub fn insert(&mut self, name: &str, value: &str) -> bool {
        if self.fields.len() >= MAX_FIELDS
            || name.len() > 32
            || value.is_empty()
            || value.len() > MAX_BYTES
            || name != "authorization" && value.len() > MAX_VALUE
            || value.trim() != value
            || !value.bytes().all(|c| (0x20..=0x7e).contains(&c))
        {
            return false;
        }
        let Some(&key) = NAMES.iter().find(|&&key| key == name) else {
            return false;
        };
        let size = key.len() + value.len() + 4;
        if self.bytes + size > MAX_BYTES || !valid(key, value) {
            return false;
        }
        let Err(pos) = self.fields.binary_search_by_key(&key, |&(n, _)| n) else {
            return false;
        };
        self.fields
            .insert(pos, (key, Zeroizing::new(String::from(value))));
        self.bytes += size;
        true
    }

    /// Fields for which a cross-origin grant must name the exact key.
    /// The browser never derives an identifier from the user's system.
    pub fn requires_named_grant(name: &str) -> bool {
        matches!(
            name,
            "authorization" | "client-session-id" | "device-id" | "x-device-id"
        )
    }

    /// These fields require HTTPS at both ends, including same-origin calls.
    pub fn requires_https(&self) -> bool {
        self.fields
            .iter()
            .any(|&(key, _)| Self::requires_named_grant(key))
    }

    /// Whether the standard header-free transport is sufficient.
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Lowercase, statically known field names in byte order. Values belong
    /// only in the final HTTP request, never in a preflight or log.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.fields.iter().map(|(k, v)| (*k, v.as_str()))
    }

    /// Retrieve a validated value by its canonical name.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.iter().find_map(|(k, v)| (k == key).then_some(v))
    }

    /// For an external site keep only the preferred primary language. Never
    /// turn a q=0 refusal into a preference or send a regional subtag.
    pub fn language(&self, anonymous: bool) -> Option<&str> {
        let value = self.get("accept-language")?;
        if !anonymous {
            return Some(value);
        }
        let mut best = "*;q=0";
        let mut priority = 0;
        for item in value.split(',') {
            let (tag, q) = language_range(item)?;
            if q > priority {
                priority = q;
                best = tag.split('-').next()?;
            }
        }
        Some(best)
    }

    /// Additional names that need server permission. The three safelisted
    /// names have already passed the value and size checks at insertion.
    pub fn preflight(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.fields.iter().filter_map(|&(key, _)| {
            (!matches!(key, "accept" | "accept-language" | "content-language")).then_some(key)
        })
    }
}

// Only exact, known names. A prefix such as X- is never sufficient.
const NAMES: &[&str] = &[
    "accept",
    "accept-language",
    "authorization",
    "cache-control",
    "client-id",
    "client-session-id",
    "client-version",
    "content-language",
    "device-id",
    "pragma",
    "x-api-version",
    "x-client-id",
    "x-client-version",
    "x-device-id",
    "x-request-id",
    "x-requested-with",
];

fn valid(name: &str, v: &str) -> bool {
    match name {
        "accept" => v.split(',').all(|part| {
            let mut fields = part.split(';').map(str::trim);
            let Some((ty, subtype)) = fields.next().and_then(|s| s.split_once('/')) else {
                return false;
            };
            token(ty)
                && token(subtype)
                && (ty != "*" || subtype == "*")
                && fields.all(|param| {
                    param.split_once('=').is_some_and(|(k, v)| {
                        token(k)
                            && if k.eq_ignore_ascii_case("q") {
                                weight(v).is_some()
                            } else {
                                token(v)
                            }
                    })
                })
        }),
        // Do not accept arbitrary strings merely because they use the
        // language safelist's alphabet. Require a language range per item.
        "accept-language" => v.split(',').all(|s| language_range(s).is_some()),
        "content-language" => v.split(',').all(|s| language(s.trim())),
        "authorization" => explicit_token(v),
        "cache-control" => cache_directives(v),
        "pragma" => v.eq_ignore_ascii_case("no-cache"),
        _ => v
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
    }
}

// RFC 9110 credentials use 1*SP. No challenges, parameters, duplicate
// fields joined by commas, passwords or proxy credentials.
fn explicit_token(value: &str) -> bool {
    let Some((scheme, data)) = value.split_once(' ') else {
        return false;
    };
    let token = data.trim_start_matches(' ').trim_end_matches('=');
    (scheme.eq_ignore_ascii_case("Bearer") || scheme.eq_ignore_ascii_case("OAuth"))
        && !token.is_empty()
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
}

// Header names remain unique. A list value may result from appending
// multiple Cache-Control fields in Fetch or XMLHttpRequest.
fn cache_directives(value: &str) -> bool {
    let mut seen = 0u8;
    for part in value.split(',').map(str::trim) {
        let flag = if part.eq_ignore_ascii_case("no-cache") {
            1
        } else if part.eq_ignore_ascii_case("no-store") {
            2
        } else if part.eq_ignore_ascii_case("max-age=0") {
            4
        } else {
            return false;
        };
        if seen & flag != 0 {
            return false;
        }
        seen |= flag;
    }
    true
}

fn language(tag: &str) -> bool {
    let mut tags = tag.split('-');
    tags.next()
        .is_some_and(|s| (2..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic()))
        && tags.all(|s| (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn token(v: &str) -> bool {
    !v.is_empty()
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_|~".contains(&b))
}

fn language_range(item: &str) -> Option<(&str, u16)> {
    let (tag, q) = match item.trim().split_once(';') {
        Some((tag, q)) => {
            let (key, v) = q.trim_start().split_once('=')?;
            if !key.eq_ignore_ascii_case("q") {
                return None;
            }
            (tag.trim_end(), weight(v)?)
        }
        None => (item.trim(), 1000),
    };
    (tag == "*" || language(tag)).then_some((tag, q))
}

// Thousandths, to avoid floating point in native HTTP parsing.
fn weight(v: &str) -> Option<u16> {
    // RFC 9110 §12.4.2 permits zero to three digits after the point.
    if matches!(v, "0" | "0.") {
        return Some(0);
    }
    if matches!(v, "1" | "1.") {
        return Some(1000);
    }
    let (whole, fraction) = v.split_once('.')?;
    if !(1..=3).contains(&fraction.len()) || !fraction.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let q = fraction.parse::<u16>().ok()? * [0, 100, 10, 1][fraction.len()];
    match whole {
        "0" => Some(q),
        "1" if q == 0 => Some(1000),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiation_is_bounded_sorted_and_redacted() {
        let mut h = FetchHeaders::default();
        for (k, v) in [
            ("x-request-id", "test-marker"),
            ("accept", "application/ld+json, */*;q=0.1"),
            ("accept-language", "zh-Hant-TW, en;q=0.9, *;q=0.01"),
            ("content-language", "es, en-US"),
            ("client-id", "example.2025-1"),
            ("cache-control", "no-store"),
        ] {
            assert!(h.insert(k, v));
            assert_eq!(h.get(k), Some(v));
            assert!(!h.insert(k, v));
        }
        assert_eq!(
            h.preflight().collect::<Vec<_>>(),
            ["cache-control", "client-id", "x-request-id"]
        );
        assert_eq!(alloc::format!("{h:?}"), "FetchHeaders(6)");
        assert!(!h.is_empty());
        assert!(h.insert("client-version", "1"));
        assert!(h.insert("x-client-id", "2"));
        assert!(!h.insert("x-client-version", "3"));
    }

    #[test]
    fn external_language_preserves_priority_without_disclosing_subtags() {
        for (input, reduced) in [
            ("de-DE;q=0, fr-CA;q=0.3, it-CH;q=0.299", "fr"),
            ("es;q=0.999, ja-JP;q=1.00, zh-Hant-TW", "ja"),
            ("de;q=0, it;q=0.000", "*;q=0"),
            ("*;q=0.1, it;q=0.01", "*"),
        ] {
            let mut h = FetchHeaders::default();
            assert!(h.insert("accept-language", input));
            assert_eq!(h.language(false), Some(input));
            assert_eq!(h.language(true), Some(reduced));
        }
    }

    #[test]
    fn appended_cache_fields_and_language_weights_keep_their_original_scope() {
        let mut h = FetchHeaders::default();
        assert!(h.insert("accept", "application/json;Q=1., */*;q=0."));
        assert!(h.insert("accept-language", "en-US; Q=0., fr-QC;Q=1."));
        assert_eq!(h.language(true), Some("fr"));
        assert!(h.insert("pragma", "No-Cache"));
        let directives = "NO-STORE, no-cache, Max-Age=0";
        assert!(h.insert("cache-control", directives));
        assert_eq!(h.get("cache-control"), Some(directives));
        assert_eq!(
            h.preflight().collect::<Vec<_>>(),
            ["cache-control", "pragma"]
        );
        for value in [
            "private",
            "no-cache, No-Cache",
            "no-store,",
            ",no-store",
            "no-store,,no-cache",
            "no-cache, max-age=30",
            "max-age=0,public",
        ] {
            assert!(!FetchHeaders::default().insert("cache-control", value));
        }
        for value in ["de;q=.", "de;Q=1.0001", "de;Q=1.1", "de;q=.1", "de;Q =1"] {
            assert!(!FetchHeaders::default().insert("accept-language", value));
        }
    }

    #[test]
    fn explicit_http_tokens_stay_single_bounded_and_redacted() {
        for token in [
            "Bearer example-token._~+/==",
            "oAUth example-token",
            "Bearer  example-token",
            "OAuth   example-token",
        ] {
            let mut h = FetchHeaders::default();
            assert!(h.insert("authorization", token));
            assert!(!h.insert("authorization", token));
            assert_eq!(h.get("authorization"), Some(token));
            assert_eq!(h.preflight().collect::<Vec<_>>(), ["authorization"]);
            assert!(!alloc::format!("{h:?}").contains("example-token"));
        }
        let at_limit = alloc::format!("Bearer {}", "x".repeat(744));
        let mut h = FetchHeaders::default();
        assert!(h.insert("authorization", &at_limit));
        assert!(!h.insert("client-id", "x"));
        assert!(!FetchHeaders::default().insert("authorization", &(at_limit + "x")));
        for bad in [
            "OAuth",
            "Basic c2FtcGxl",
            "Bearer",
            "Bearer =",
            "Bearer  ",
            "Bearer  a b",
            "null",
            "undefined",
            "Bearer sam=ple",
            "OAuth test, OAuth other",
            "Bearer \tvalue",
            "OAuth x\r\nOther: y",
            "OAuth \u{a0}text",
            "Bearer sample:port",
            "Bearer demo?",
            "Bearer \"value\"",
        ] {
            assert!(!FetchHeaders::default().insert("authorization", bad));
        }
        assert!(!FetchHeaders::default().insert("proxy-authorization", "Bearer x"));
    }

    #[test]
    fn ids_are_explicit_single_tokens_scoped_to_one_secure_fetch() {
        for key in ["device-id", "x-device-id", "client-session-id"] {
            let mut h = FetchHeaders::default();
            assert!(!h.requires_https() && h.get(key).is_none());
            for bad in ["", "x\r\ncookie:x", "a,b", "a b", "=", &"x".repeat(129)] {
                assert!(!h.insert(key, bad));
            }
            assert!(h.insert(key, "page-id_01.2"));
            assert!(h.requires_https());
            assert!(!h.insert(key, "other"));
            assert_eq!(h.preflight().collect::<Vec<_>>(), [key]);
            assert!(!alloc::format!("{h:?}").contains("page-id"));
        }
    }

    #[test]
    fn credentials_framing_private_names_and_malformed_values_never_cross() {
        let mut h = FetchHeaders::default();
        for key in [
            "Content-Length",
            "origin",
            "authorization",
            "cookie",
            "host",
            "content-type",
            "transfer-encoding",
            "connection",
            "range",
            "referer",
            "x-forwarded-for",
            "x-http-method-override",
            "sec-fetch-mode",
            "proxy-authorization",
            "x-private",
            "x-device-uuid",
            "session-id",
            "x-session-id",
            "x-api-key",
            "x-auth-token",
            "client-id ",
            "Client-Id",
            "accept-language\r\norigin",
        ] {
            assert!(!h.insert(key, "sample"));
        }
        for (key, v) in [
            ("client-id", "abc, def"),
            ("client-id", "abc\r\ncookie: a"),
            ("client-id", "secret\u{7f}"),
            ("client-id", "abc="),
            ("accept", "text/html;key=\"x\""),
            ("accept", "a/*;q=1.001"),
            ("accept", "application/json,"),
            ("accept", "*/json"),
            ("accept-language", "en_US"),
            ("accept-language", "en;q=1.9"),
            ("accept-language", "en;q=0.9999"),
            ("accept-language", " RU"),
            ("content-language", "*"),
            ("content-language", "escape whitespace"),
            ("pragma", "anything"),
            ("cache-control", "private"),
        ] {
            assert!(!h.insert(key, v), "{key}");
        }
        assert!(h.is_empty());
        assert!(!h.insert("x-client-version", &"a".repeat(129)));
        for &name in &[
            "client-id",
            "client-version",
            "x-client-id",
            "x-client-version",
            "x-api-version",
        ] {
            assert!(h.insert(name, &"z".repeat(128)));
        }
        assert!(!h.insert("x-request-id", &"z".repeat(128)));
        assert_eq!(h.iter().count(), 5);
    }
}
