//! Encode a request for an already validated HTTP(S) address. Headers have
//! one source of truth. POST content is appended only after the blank line.
use alloc::{format, vec::Vec};
use orbita_web::{Address, ByteRange, CorsOrigin, Post};
use zeroize::Zeroizing;

pub(super) struct Wire {
    bytes: Zeroizing<Vec<u8>>,
    pub post: Option<Post>,
}

impl Wire {
    pub fn anonymous(url: &Address, origin: &CorsOrigin) -> Self {
        Self::encode(url, None, "close", Some(origin), None)
    }

    pub(super) fn range(url: &Address, range: ByteRange, origin: Option<&CorsOrigin>) -> Self {
        Self::encode(url, None, "close", origin, Some(range))
    }

    pub fn new(url: &Address, post: Option<Post>) -> Self {
        Self::encode(url, post, "close", None, None)
    }

    pub(super) fn asset(url: &Address) -> Self {
        Self::encode(url, None, "keep-alive", None, None)
    }

    fn encode(
        url: &Address,
        post: Option<Post>,
        connection: &'static str,
        origin: Option<&CorsOrigin>,
        range: Option<ByteRange>,
    ) -> Self {
        let method = if post.is_some() { "POST" } else { "GET" };
        let coding = if range.is_some() {
            "identity"
        } else {
            "gzip, deflate, br"
        };
        let mut bytes=Zeroizing::new(format!(
            "{method} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Orbita/0.1\r\nAccept: */*\r\nAccept-Encoding: {coding}\r\nConnection: {connection}\r\n",
            url.target(),url.authority()
        ).into_bytes());
        if let Some(origin) = origin {
            bytes.extend_from_slice(b"Origin: ");
            bytes.extend_from_slice(origin.as_str().as_bytes());
            bytes.extend_from_slice(b"\r\n");
        }
        if let Some(range) = range {
            bytes.extend_from_slice(format!("Range: {range}\r\n").as_bytes());
        }
        if let Some(body) = post.as_ref() {
            let scheme = if url.secure() { "https" } else { "http" };
            let headers = format!(
                "Origin: {scheme}://{}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\r\n",
                url.authority(),
                body.content_type(),
                body.bytes().len(),
            );
            bytes.reserve(headers.len() + body.bytes().len());
            bytes.extend_from_slice(headers.as_bytes());
            bytes.extend_from_slice(body.bytes());
        } else {
            bytes.extend_from_slice(b"\r\n");
        }
        Self { bytes, post }
    }
}

impl core::ops::Deref for Wire {
    type Target = [u8];
    fn deref(&self) -> &Self::Target {
        &self.bytes
    }
}

impl core::fmt::Debug for Wire {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Wire")
            .field("bytes", &self.bytes.len())
            .field("post", &self.post.is_some())
            .finish()
    }
}
