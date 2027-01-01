//! Encode a request for an already validated HTTP(S) address. Headers have
//! one source of truth. POST content is appended only after the blank line.
use alloc::{format, vec::Vec};
use orbita_web::{Address, ByteRange, CorsOrigin, FetchHeaders, Post};
use zeroize::Zeroizing;

pub(super) struct Wire {
    bytes: Zeroizing<Vec<u8>>,
    pub post: Option<Post>,
    pub identity: Option<super::client::Identity>,
}

impl Wire {
    #[cfg(test)]
    pub fn anonymous(url: &Address, origin: &CorsOrigin) -> Self {
        Self::encode(url, None, "close", Some(origin), None, None, None)
    }

    #[cfg(test)]
    pub(super) fn range(url: &Address, range: ByteRange, origin: Option<&CorsOrigin>) -> Self {
        Self::encode(url, None, "close", origin, Some(range), None, None)
    }

    #[cfg(test)]
    pub fn new(url: &Address, post: Option<Post>) -> Self {
        Self::encode(url, post, "close", None, None, None, None)
    }

    #[cfg(test)]
    pub(super) fn asset(url: &Address) -> Self {
        Self::encode(url, None, "keep-alive", None, None, None, None)
    }

    /// A separate message carrying only the required, static header names.
    /// The native client has already removed region and preference hints.
    pub(super) fn options(
        url: &Address,
        origin: &CorsOrigin,
        identity: super::client::Identity,
        permit: &super::preflight::Permit,
    ) -> Result<Self, &'static str> {
        let super::preflight::Permit::Waiting { method, required } = permit else {
            return Err(super::scope::DENIED);
        };
        let mut bytes = Zeroizing::new(format!(
            "OPTIONS {} HTTP/1.1\r\nHost: {}\r\n", url.target(), url.authority()
        ).into_bytes());
        identity.append(&mut bytes, true, None);
        bytes.extend_from_slice(b"Accept: */*\r\nConnection: close\r\nOrigin: ");
        bytes.extend_from_slice(origin.as_str().as_bytes());
        bytes.extend_from_slice(b"\r\nAccess-Control-Request-Method: ");
        bytes.extend_from_slice(method.as_bytes());
        if !required.is_empty() {
            bytes.extend_from_slice(b"\r\nAccess-Control-Request-Headers: ");
            for (index, name) in required.iter().enumerate() {
                if index != 0 {
                    bytes.push(b',');
                }
                bytes.extend_from_slice(name.as_bytes());
            }
        }
        bytes.extend_from_slice(b"\r\n\r\n");
        Ok(Self { bytes, post: None, identity: Some(identity) })
    }

    pub(super) fn encode(
        url: &Address,
        post: Option<Post>,
        connection: &'static str,
        origin: Option<&CorsOrigin>,
        range: Option<ByteRange>,
        identity: Option<super::client::Identity>,
        headers: Option<&FetchHeaders>,
    ) -> Self {
        let method = if post.is_some() { "POST" } else { "GET" };
        let coding = if range.is_some() {
            "identity"
        } else {
            "gzip, deflate, br"
        };
        let mut bytes = Zeroizing::new(
            format!(
                "{method} {} HTTP/1.1\r\nHost: {}\r\n",
                url.target(),
                url.authority()
            )
            .into_bytes(),
        );
        if let Some(identity) = identity {
            // Anonymous requests expose a primary language only. Never
            // restore a region from a script echo of navigator.languages.
            let language = headers.and_then(|h| h.language(origin.is_some()));
            identity.append(&mut bytes, url.secure(), language);
        } else {
            bytes.extend_from_slice(b"User-Agent: Orbita/0.1\r\n");
        }
        // Prefer a renderable document on an address-bar navigation.
        // Keep subresource, fetch(), media range and shell negotiation separate.
        if identity.is_some_and(|id| id.navigation) {
            bytes.extend_from_slice(
                b"Accept: text/html,application/xhtml+xml;q=0.9,image/webp,image/png,image/jpeg,*/*;q=0.8\r\n",
            );
        } else {
            let accept = headers.and_then(|fields| fields.get("accept")).unwrap_or("*/*");
            bytes.extend_from_slice(b"Accept: ");
            bytes.extend_from_slice(accept.as_bytes());
            bytes.extend_from_slice(b"\r\n");
        }
        if let Some(headers) = headers {
            for (name, value) in headers.iter() {
                if matches!(name, "accept" | "accept-language") {
                    continue;
                }
                bytes.extend_from_slice(name.as_bytes());
                bytes.extend_from_slice(b": ");
                bytes.extend_from_slice(value.as_bytes());
                bytes.extend_from_slice(b"\r\n");
            }
        }
        bytes.extend_from_slice(b"Accept-Encoding: ");
        bytes.extend_from_slice(coding.as_bytes());
        bytes.extend_from_slice(b"\r\nConnection: ");
        bytes.extend_from_slice(connection.as_bytes());
        bytes.extend_from_slice(b"\r\n");
        if let Some(origin) = origin {
            bytes.extend_from_slice(b"Origin: ");
            bytes.extend_from_slice(origin.as_str().as_bytes());
            bytes.extend_from_slice(b"\r\n");
        }
        if let Some(range) = range {
            bytes.extend_from_slice(format!("Range: {range}\r\n").as_bytes());
        }
        if let Some(body) = post.as_ref() {
            if origin.is_none() {
                let scheme = if url.secure() { "https" } else { "http" };
                bytes.extend_from_slice(format!("Origin: {scheme}://{}\r\n", url.authority()).as_bytes());
            }
            if let Some(media) = body.declared_type() {
                bytes.extend_from_slice(b"Content-Type: ");
                bytes.extend_from_slice(media.as_bytes());
                bytes.extend_from_slice(b"\r\n");
            }
            let headers = format!("Content-Length: {}\r\n\r\n", body.bytes().len());
            bytes.reserve(headers.len() + body.bytes().len());
            bytes.extend_from_slice(headers.as_bytes());
            bytes.extend_from_slice(body.bytes());
        } else {
            bytes.extend_from_slice(b"\r\n");
        }
        Self {
            bytes,
            post,
            identity,
        }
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
