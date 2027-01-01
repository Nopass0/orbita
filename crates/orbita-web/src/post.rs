//! Typed POST bodies shared by the browser and the network client. Neither
//! caller can attach an arbitrary header, override the target or select a
//! shell operation through the payload.
use alloc::{string::String, vec::Vec};
use zeroize::Zeroizing;

/// Fits the network client's TLS flight including a maximal request target
/// and the fixed headers. A larger submission is refused in full.
pub const POST_LIMIT: usize = 12 * 1024;

/// A single outgoing body. Debug output and the address bar must not contain
/// the user's input. Only the network queue retains the body after submit.
#[derive(PartialEq, Eq)]
pub struct Post {
    media: Option<&'static str>,
    body: Zeroizing<Vec<u8>>,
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
        Self::from_bytes(Some(mime), body.into_bytes())
    }

    /// Take ownership of a bounded body without re-encoding its bytes.
    /// No Content-Type is inferred for an untyped Blob or BufferSource.
    pub fn from_bytes(mime: Option<&str>, body: Vec<u8>) -> Option<Self> {
        let body = Zeroizing::new(body);
        if body.len() > POST_LIMIT {
            return None;
        }
        let Some(mime) = mime else {
            return Some(Self { media: None, body });
        };
        if mime.len() > 96 || mime.contains(char::is_control) {
            return None;
        }
        let mut parts = mime.split(';').map(str::trim);
        let kind = parts.next()?;
        for binary in [
            "application/octet-stream",
            "application/protobuf",
            "application/x-protobuf",
        ] {
            if kind.eq_ignore_ascii_case(binary) {
                return parts.next().is_none().then_some(Self {
                    media: Some(binary),
                    body,
                });
            }
        }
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
        Some(Self {
            media: Some(media),
            body,
        })
    }

    /// Effective type for consumers, including opaque buffers.
    pub fn content_type(&self) -> &'static str {
        self.media.unwrap_or("application/octet-stream")
    }

    /// Only a declared, validated type may produce an HTTP header.
    pub fn declared_type(&self) -> Option<&'static str> {
        self.media
    }

    /// Bytes after the HTTP header terminator. No interpolation or decoding.
    pub fn bytes(&self) -> &[u8] {
        &self.body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binary_post_preserves_an_untyped_body_and_only_exact_media_types() {
        let source = b"\0\xff\x80user-input\r\n\r\nX-Test: body";
        let plain = Post::from_bytes(None, source.to_vec()).unwrap();
        assert_eq!(plain.bytes(), source);
        assert_eq!(plain.declared_type(), None);
        assert_eq!(plain.content_type(), "application/octet-stream");
        assert!(!alloc::format!("{plain:?}").contains("user-input"));
        for name in [
            "application/octet-stream",
            "application/x-protobuf",
            "application/protobuf",
        ] {
            let post = Post::from_bytes(Some(&name.to_ascii_uppercase()), source.to_vec()).unwrap();
            assert_eq!(post.bytes(), source);
            assert_eq!(post.declared_type(), Some(name));
        }
        for invalid in [
            "",
            "application/zip",
            "application/octet-stream;",
            "application/octet-stream\r\nCookie: no",
            "application/x-protobuf;charset=UTF-8",
            "application/protobuf, text/plain",
        ] {
            assert!(Post::from_bytes(Some(invalid), source.to_vec()).is_none());
        }
        assert!(Post::from_bytes(None, alloc::vec![0; POST_LIMIT]).is_some());
        assert!(Post::from_bytes(None, alloc::vec![0; POST_LIMIT + 1]).is_none());
    }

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
