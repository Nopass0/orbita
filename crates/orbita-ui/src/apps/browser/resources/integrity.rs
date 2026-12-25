//! Subresource integrity for external scripts and linked stylesheets.
//! The metadata travels with the initial request. The strongest supported
//! algorithm is computed once over the complete content-decoded body.
use super::{Request, Work};
use alloc::{string::String, vec::Vec};
use base64ct::{Base64, Base64Unpadded, Base64Url, Base64UrlUnpadded, Encoding};
use core::task::Poll;
use sha2::{Digest, Sha256, Sha384, Sha512};

const DIGESTS: usize = 16;
const METADATA: usize = 2_048;

#[derive(Debug)]
pub(super) struct Integrity {
    size: usize,
    hashes: Vec<Vec<u8>>,
}

impl Integrity {
    pub(super) fn parse(metadata: &str) -> Result<Option<Self>, ()> {
        if metadata.len() > METADATA {
            return Err(());
        }
        let mut size = 0;
        let mut hashes = Vec::new();
        for (i, token) in metadata.split_ascii_whitespace().enumerate() {
            if i >= DIGESTS {
                return Err(());
            }
            let (algorithm, value) = token.split_once('-').ok_or(())?;
            let bytes = match algorithm {
                "sha256" => 32,
                "sha384" => 48,
                "sha512" => 64,
                _ => continue,
            };
            if bytes < size {
                continue;
            }
            if bytes > size {
                size = bytes;
                hashes.clear();
            }
            let digest = Base64::decode_vec(value)
                .or_else(|_| Base64Unpadded::decode_vec(value))
                .or_else(|_| Base64Url::decode_vec(value))
                .or_else(|_| Base64UrlUnpadded::decode_vec(value))
                .map_err(|_| ())?;
            if digest.len() != size {
                return Err(());
            }
            hashes.push(digest);
        }
        if hashes.is_empty() {
            return if metadata.trim_ascii().is_empty() {
                Ok(None)
            } else {
                Err(())
            };
        }
        Ok(Some(Self { size, hashes }))
    }

    fn accepts(&self, body: &[u8]) -> bool {
        let matches = |digest: &[u8]| self.hashes.iter().any(|v| v.as_slice() == digest);
        match self.size {
            32 => matches(&Sha256::digest(body)),
            48 => matches(&Sha384::digest(body)),
            64 => matches(&Sha512::digest(body)),
            _ => false,
        }
    }
}

pub(super) struct Verify {
    pub request: Request,
    pub url: String,
    pub mime: String,
    work: Work<Option<Vec<u8>>>,
}

impl Verify {
    pub fn new(
        request: Request,
        url: String,
        mime: String,
        body: Vec<u8>,
        integrity: Integrity,
    ) -> Self {
        Self {
            request,
            url,
            mime,
            work: Work::new(move |_| integrity.accepts(&body).then_some(body)),
        }
    }
    pub fn poll(&mut self, sys: &mut dyn super::SystemPort) -> Poll<Option<Vec<u8>>> {
        self.work.poll(sys).map(|result| result.ok().flatten())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn sri_accepts_any_matching_strongest_digest_and_checks_exact_bytes() {
        let good = "sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=";
        let weak = Integrity::parse(good).unwrap().unwrap();
        assert!(weak.accepts(b"abc"));
        assert!(!weak.accepts(b"abc\n"));
        let alt = Base64UrlUnpadded::encode_string(&Sha384::digest(b"other"));
        let best = Base64::encode_string(&Sha512::digest(b"abc"));
        let metadata = format!("{good} sha384-{alt}");
        let mixed = Integrity::parse(&metadata).unwrap().unwrap();
        assert!(!mixed.accepts(b"abc"));
        assert!(mixed.accepts(b"other"));
        let strongest = Integrity::parse(&format!("{metadata} sha512-{best}"))
            .unwrap()
            .unwrap();
        assert!(strongest.accepts(b"abc"));
        assert!(!strongest.accepts(b"other"));
    }

    #[test]
    fn sri_invalid_and_excess_metadata_fail_closed() {
        assert!(Integrity::parse(" ").unwrap().is_none());
        for invalid in ["sha256-AA==", "sha384-invalid!", "xx-abc", "something"] {
            assert!(Integrity::parse(invalid).is_err());
        }
        assert!(Integrity::parse(&"x".repeat(METADATA + 1)).is_err());
        assert!(Integrity::parse(&"x-y ".repeat(DIGESTS + 1)).is_err());
    }
}
