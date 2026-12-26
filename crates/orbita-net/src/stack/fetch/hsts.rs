//! Volatile HTTP Strict Transport Security for browser contexts (RFC 6797).
//! Only authenticated origin traffic can update the table. Proxy CONNECT,
//! redirects' Location values, cache hits and anonymous embeds never write it.
//! All deadlines are monotonic milliseconds for this network stack lifetime.
use super::{Address, BrowserClient, INVALID_URL, NetworkStack};
use alloc::{string::String, vec::Vec};
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
use core::net::Ipv4Addr;

// Do not let private browsing activity evict another profile's policies.
// At capacity, an unknown host cannot dislodge an unexpired known host.
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
const REGULAR: usize = 128;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
const ISOLATED: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Policy {
    seconds: u64,
    subdomains: bool,
}

fn token(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_|~\x60".contains(&byte)
}

fn whitespace(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
}

fn word<'a>(s: &mut &'a str) -> Option<&'a str> {
    let len = s.bytes().take_while(|&b| token(b)).count();
    if len == 0 {
        return None;
    }
    let (head, tail) = s.split_at(len);
    *s = whitespace(tail);
    Some(head)
}

// Consume one directive value. An extension can contain quoted semicolons.
// Escaped or nondecimal digits cannot turn into a valid delta-seconds.
fn value<'a>(s: &mut &'a str) -> Option<&'a str> {
    let Some(inner) = s.strip_prefix('"') else {
        return word(s);
    };
    let mut escaped = false;
    for (i, b) in inner.bytes().enumerate() {
        if (b.is_ascii_control() && b != b'\t') || !b.is_ascii() {
            return None;
        }
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            *s = whitespace(&inner[i + 1..]);
            return Some(&inner[..i]);
        }
    }
    None
}

impl Policy {
    /// A malformed directive invalidates this field only, not the response.
    /// The fixed-size name set bounds duplicate detection on hostile inputs.
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let mut s = whitespace(raw);
        let mut names = [""; 32];
        let mut count = 0;
        let mut age = None;
        let mut subdomains = false;
        while !s.is_empty() {
            if let Some(rest) = s.strip_prefix(';') {
                s = whitespace(rest);
                continue;
            }
            let name = word(&mut s)?;
            if names[..count].iter().any(|n| name.eq_ignore_ascii_case(n)) {
                return None;
            }
            *names.get_mut(count)? = name;
            count += 1;
            let arg = if let Some(rest) = s.strip_prefix('=') {
                s = whitespace(rest);
                Some(value(&mut s)?)
            } else {
                None
            };
            if name.eq_ignore_ascii_case("max-age") {
                let digits = arg?;
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                age = Some(digits.bytes().fold(0u64, |n, b| {
                    n.saturating_mul(10).saturating_add(u64::from(b - b'0'))
                }));
            } else if name.eq_ignore_ascii_case("includeSubDomains") {
                if arg.is_some() {
                    return None;
                }
                subdomains = true;
            }
            if !s.is_empty() && !s.starts_with(';') {
                return None;
            }
        }
        Some(Self {
            seconds: age?,
            subdomains,
        })
    }
}

struct Entry {
    host: String,
    expires: u64,
    partition: u64,
    include: bool,
}

#[derive(Default)]
pub(super) struct Store(Vec<Entry>);

impl core::fmt::Debug for Store {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.debug_tuple("Hsts").field(&self.0.len()).finish()
    }
}

impl Store {
    pub(super) fn close(&mut self, group: u64) {
        if group != 0 {
            self.0.retain(|e| e.partition != group);
        }
    }

    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    fn set(&mut self, url: &Address, policy: Policy, now: u64, partition: u64) {
        // HTTP ports are deliberately not part of the key. DNS already
        // canonicalized the host through the same URL parser as the request.
        let host = url.host();
        if !url.secure() || host.parse::<Ipv4Addr>().is_ok() || partition == u64::MAX {
            return;
        }
        self.0
            .retain(|e| e.expires > now && !(e.partition == partition && e.host == host));
        if policy.seconds == 0 {
            return;
        }
        let regular = partition == 0;
        let capacity = if regular { REGULAR } else { ISOLATED };
        if self
            .0
            .iter()
            .filter(|e| (e.partition == 0) == regular)
            .count()
            < capacity
        {
            self.0.push(Entry {
                host: host.into(),
                expires: now.saturating_add(policy.seconds.saturating_mul(1000)),
                partition,
                include: policy.subdomains,
            });
        }
    }

    fn applies(&self, url: &Address, now: u64, client: Option<BrowserClient>) -> bool {
        let Some(client) = client else { return false };
        if url.secure() || self.0.is_empty() {
            return false;
        }
        let host = url.host();
        self.0.iter().any(|e| {
            e.partition == client.transport_partition
                && e.expires > now
                && (host == e.host
                    || e.include
                        && host
                            .strip_suffix(e.host.as_str())
                            .is_some_and(|prefix| prefix.ends_with('.')))
        })
    }

    /// Upgrade before authorization and cache lookup. If the extra byte no
    /// longer fits, report an invalid destination, never fall back to HTTP.
    pub(super) fn enforce(
        &self,
        url: Address,
        now: u64,
        client: Option<BrowserClient>,
    ) -> Result<Address, &'static str> {
        if self.applies(&url, now, client) {
            url.into_https().ok_or(INVALID_URL)
        } else {
            Ok(url)
        }
    }

    pub(super) fn initial(
        &self,
        raw: &str,
        now: u64,
        client: Option<BrowserClient>,
    ) -> Result<Option<Address>, &'static str> {
        if self.0.is_empty()
            || client.is_none()
            || !raw
                .get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        {
            return Ok(None);
        }
        if raw.contains(char::is_whitespace) {
            return Err(INVALID_URL);
        }
        let url = Address::parse(raw).ok_or(INVALID_URL)?;
        if self.applies(&url, now, client) {
            Ok(Some(url.into_https().ok_or(INVALID_URL)?))
        } else {
            Ok(None)
        }
    }
}

impl NetworkStack {
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    pub(super) fn remember_transport(&mut self, job: &super::Job) {
        // Called at wire completion, before pooled TLS ownership moves. Do
        // not refresh when decoding a compressed body or serving the cache.
        if let Some(policy) = job.decoder.hsts
            && let Some(id) = job.request.identity
            && id.client.document != 0
            && job.scope.cors().is_none()
            && job.tls.is_some()
        {
            self.fetch.hsts.set(
                &job.url,
                policy,
                self.tcp_now,
                id.client.transport_partition,
            );
        }
    }
}

#[cfg(test)]
mod tests;
