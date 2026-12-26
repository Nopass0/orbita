//! Bounded, non-recursive imports. A provider cannot ask us to fetch a
//! second link, execute directives or implicitly replace a working session.
use super::{Address, Invalid, MAX_LINK, Proxy, control};
use alloc::{string::String, vec, vec::Vec};
use base64ct::{Base64, Base64Unpadded, Base64Url, Base64UrlUnpadded, Encoding};
use core::{fmt, str};
use zeroize::Zeroizing;

/// Maximum HTTP response body, before Base64 decoding.
pub const MAX_SUBSCRIPTION: usize = 128 * 1024;
/// Maximum number of non-comment entries, including malformed ones.
pub const MAX_PROFILES: usize = 96;

/// Validated HTTPS source. Only the endpoint name can be displayed.
pub struct Source {
    pub(crate) location: Zeroizing<String>,
    host_len: usize,
}

impl Source {
    /// A provider URL is sensitive even if it contains no query string.
    pub fn parse(uri: &str) -> Result<Self, Invalid> {
        if uri.len() > MAX_LINK {
            return Err(Invalid::Size);
        }
        let uri = uri.trim();
        if uri.contains(['#', '\\']) || uri.chars().any(|c| control(c) || c.is_whitespace()) {
            return Err(Invalid::Syntax);
        }
        let address = Address::parse(uri).ok_or(Invalid::Endpoint)?;
        if !address.secure() {
            return Err(Invalid::Verification);
        }
        let host_len = address.host().len();
        let location = Zeroizing::new(address.into_string());
        if location.len() > MAX_LINK {
            return Err(Invalid::Size);
        }
        Ok(Self { location, host_len })
    }

    /// Canonical host, excluding path, query and port.
    pub fn host(&self) -> &str {
        let start = "https://".len();
        &self.location[start..start + self.host_len]
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source").finish_non_exhaustive()
    }
}

/// Candidate profiles for an explicit selection. No implicit default.
#[derive(Debug)]
pub struct Batch {
    /// Valid entries, in the provider's original order.
    pub profiles: Vec<Proxy>,
    /// Entries rejected as unsafe, malformed or unsupported.
    pub rejected: usize,
    /// Identical endpoints with identical credentials were merged.
    pub duplicates: usize,
}

impl Batch {
    /// Accept plain or Base64-encoded lines. No HTTP response can supply
    /// trusted certificates, rules or redirects through this parser.
    pub fn parse(bytes: &[u8]) -> Result<Self, Invalid> {
        if bytes.len() > MAX_SUBSCRIPTION {
            return Err(Invalid::Size);
        }
        let bytes = bytes
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(bytes)
            .trim_ascii();
        if bytes.is_empty() {
            return Err(Invalid::Empty);
        }
        if bytes.windows(3).any(|part| part == b"://") {
            return Self::lines(bytes);
        }
        let encoded = Zeroizing::new(
            bytes
                .iter()
                .copied()
                .filter(|c| !c.is_ascii_whitespace())
                .collect::<Vec<_>>(),
        );
        let mut decoded = Zeroizing::new(vec![0u8; encoded.len()]);
        let url = encoded.iter().any(|c| matches!(c, b'-' | b'_'));
        let plain = match (url, encoded.ends_with(b"=")) {
            (false, true) => Base64::decode(&encoded, &mut decoded),
            (false, false) => Base64Unpadded::decode(&encoded, &mut decoded),
            (true, true) => Base64Url::decode(&encoded, &mut decoded),
            (true, false) => Base64UrlUnpadded::decode(&encoded, &mut decoded),
        }
        .map_err(|_| Invalid::Syntax)?;
        Self::lines(plain)
    }

    fn lines(bytes: &[u8]) -> Result<Self, Invalid> {
        let input = str::from_utf8(bytes)
            .map_err(|_| Invalid::Syntax)?
            .trim_start_matches('\u{feff}');
        let mut batch = Self {
            profiles: Vec::new(),
            rejected: 0,
            duplicates: 0,
        };
        for line in input
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            if batch.profiles.len() + batch.duplicates + batch.rejected >= MAX_PROFILES {
                return Err(Invalid::Size);
            }
            match Proxy::parse(line) {
                Ok(proxy) if batch.profiles.iter().any(|p| p.equivalent(&proxy)) => {
                    batch.duplicates += 1
                }
                Ok(proxy) => batch.profiles.push(proxy),
                Err(_) => batch.rejected += 1,
            }
        }
        if batch.profiles.is_empty() {
            return Err(Invalid::Empty);
        }
        Ok(batch)
    }
}
