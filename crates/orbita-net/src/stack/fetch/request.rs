//! Encode a request for an already validated HTTP(S) address. Headers have
//! one source of truth. POST content is appended only after the blank line.
use alloc::{format, vec::Vec};
use orbita_web::{Address, CorsOrigin, Post};
use zeroize::Zeroizing;

pub(super) struct Wire {
    bytes: Zeroizing<Vec<u8>>,
    pub post: Option<Post>,
}

impl Wire {
    pub fn anonymous(url: &Address, origin: &CorsOrigin) -> Self {
        let mut request = Self::new(url, None);
        let body = request.bytes.len() - 2;
        request.bytes.truncate(body);
        request.bytes.extend_from_slice(b"Origin: ");
        request.bytes.extend_from_slice(origin.as_str().as_bytes());
        request.bytes.extend_from_slice(b"\r\n\r\n");
        request
    }

    pub fn new(url: &Address, post: Option<Post>) -> Self {
        Self::encode(url, post, "close")
    }

    pub(super) fn asset(url: &Address) -> Self {
        Self::encode(url, None, "keep-alive")
    }

    fn encode(url: &Address, post: Option<Post>, connection: &'static str) -> Self {
        let method = if post.is_some() { "POST" } else { "GET" };
        let mut bytes=Zeroizing::new(format!(
            "{method} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Orbita/0.1\r\nAccept: */*\r\nAccept-Encoding: gzip, deflate, br\r\nConnection: {connection}\r\n",
            url.target(),url.authority()
        ).into_bytes());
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
