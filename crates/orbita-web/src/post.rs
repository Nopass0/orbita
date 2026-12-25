//! Typed POST bodies shared by the browser and the network client. Neither
//! caller can attach an arbitrary header, override the target or select a
//! shell operation through the payload.
use alloc::string::String;
use zeroize::Zeroizing;

/// Fits the network client's TLS flight including a maximal request target
/// and the fixed headers. A larger submission is refused in full.
pub const POST_LIMIT: usize = 12 * 1024;

/// A single outgoing body. Debug output and the address bar must not contain
/// the user's input. Only the network queue retains the body after submit.
#[derive(PartialEq, Eq)]
pub struct Post {
    media: &'static str,
    body: Zeroizing<String>,
}

impl core::fmt::Debug for Post {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Post")
            .field("content_type", &self.media)
            .field("bytes", &self.body.len())
            .finish()
    }
}

impl Post {
    /// Recognize a single UTF-8 text body. Return a fixed header value
    /// instead of reflecting a header supplied by JavaScript.
    pub fn new(mime: &str, body: String) -> Option<Self> {
        let body = Zeroizing::new(body);
        if body.len() > POST_LIMIT || mime.len() > 96 || mime.contains(char::is_control) {
            return None;
        }
        let mut parts = mime.split(';').map(str::trim);
        let kind = parts.next()?;
        if let Some(param) = parts.next() {
            let (key, value) = param.split_once('=')?;
            if !key.trim().eq_ignore_ascii_case("charset")
                || !value.trim().eq_ignore_ascii_case("utf-8")
                || parts.next().is_some()
            {
                return None;
            }
        }
        let media = if kind.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
            "application/x-www-form-urlencoded;charset=UTF-8"
        } else if kind.eq_ignore_ascii_case("application/json") {
            "application/json"
        } else if kind.eq_ignore_ascii_case("text/plain") {
            "text/plain;charset=UTF-8"
        } else {
            return None;
        };
        Some(Self { media, body })
    }

    /// Safe constant to place in Content-Type.
    pub fn content_type(&self) -> &'static str {
        self.media
    }

    /// Bytes after the HTTP header terminator. No interpolation or decoding.
    pub fn bytes(&self) -> &[u8] {
        self.body.as_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn post_header_allowlist_length_and_debug_redaction() {
        let p = Post::new("Text/plain; Charset=UTF-8", "test-secret".into()).unwrap();
        assert_eq!(p.bytes(), b"test-secret");
        assert_eq!(p.content_type(), "text/plain;charset=UTF-8");
        assert!(!alloc::format!("{p:?}").contains("secret"));
        for mime in [
            "",
            "text/html",
            "text/plain\r\nHost: elsewhere",
            "application/json; charset=ascii",
            "application/json;a=b",
            "multipart/form-data",
            "text/plain;charset=utf-8;charset=utf-8",
        ] {
            assert!(Post::new(mime, "".into()).is_none());
        }
        assert!(Post::new("application/json", "a".repeat(POST_LIMIT)).is_some());
        assert!(Post::new("application/json", "a".repeat(POST_LIMIT + 1)).is_none());
    }
}
