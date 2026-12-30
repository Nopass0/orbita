//! Client metadata for one browser request. Low-entropy brand and mobile
//! hints are limited to HTTPS. The two preference hints require a valid
//! opt-in from the secure top-level response and the same live document.
use super::{Address, Job, NetworkStack, Scope};
use alloc::vec::Vec;
use orbita_web::BrowserClient;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Hints {
    scheme: bool,
    motion: bool,
    invalid: bool,
}

impl Hints {
    pub(super) fn observe(&mut self, value: &str) {
        for key in value.split(',').map(|v| v.trim_matches([' ', '\t'])) {
            if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                self.invalid = true;
            }
            self.scheme |= key.eq_ignore_ascii_case("Sec-CH-Prefers-Color-Scheme");
            self.motion |= key.eq_ignore_ascii_case("Sec-CH-Prefers-Reduced-Motion");
        }
    }
    fn any(self) -> bool {
        !self.invalid && (self.scheme || self.motion)
    }
}

#[derive(Debug)]
struct Grant {
    document: u64,
    origin: Address,
    hints: Hints,
}

#[derive(Default)]
pub(super) struct Grants(Vec<Grant>);

impl core::fmt::Debug for Grants {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Grants").field(&self.0.len()).finish()
    }
}

impl Grants {
    pub(super) fn forget(&mut self, document: u64) {
        self.0.retain(|e| e.document != document);
    }

    fn store(&mut self, client: BrowserClient, url: &Address, hints: Hints) {
        self.forget(client.document);
        if client.document == 0 || !client.allow_hints || !url.secure() || !hints.any() {
            return;
        }
        // Retain only the origin, never a path or query.
        let Some(origin) = Address::parse(&alloc::format!("https://{}/", url.authority())) else {
            return;
        };
        if self.0.len() >= 32 {
            self.0.remove(0);
        }
        self.0.push(Grant {
            document: client.document,
            origin,
            hints,
        });
    }

    pub(super) fn identity(
        &self,
        url: &Address,
        scope: &Scope,
        client: Option<BrowserClient>,
    ) -> Option<Identity> {
        let mut client = client?;
        let mut hints = Hints::default();
        if scope.cors().is_some() {
            client = client.with_region("");
            client.allow_hints = false;
        } else if client.allow_hints && url.secure() && !matches!(scope, Scope::Navigation) {
            if let Some(entry) = self
                .0
                .iter()
                .find(|e| e.document == client.document && e.origin.same_origin(url))
            {
                hints = entry.hints;
            }
        }
        Some(Identity {
            client,
            hints,
            navigation: matches!(scope, Scope::Navigation),
        })
    }
}

impl NetworkStack {
    pub(super) fn learn_hints(&mut self, job: &Job) {
        if matches!(job.scope, Scope::Navigation)
            && job.decoder.status == 200
            && let Some(id) = job.request.identity
        {
            self.fetch
                .grants
                .store(id.client, &job.url, job.decoder.hints);
        }
    }
}

/// The exact metadata used for cache partitioning and request encoding.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(super) struct Identity {
    pub client: BrowserClient,
    pub(super) navigation: bool,
    hints: Hints,
}

impl Identity {
    pub(super) fn append(self, bytes: &mut Vec<u8>, secure: bool, language: Option<&str>) {
        let c = self.client;
        let lang = language.unwrap_or_else(|| c.language()).as_bytes();
        bytes.extend_from_slice(b"User-Agent: ");
        bytes.extend_from_slice(c.user_agent().as_bytes());
        bytes.extend_from_slice(b"\r\nAccept-Language: ");
        bytes.extend_from_slice(lang);
        if language.is_none() && !c.region().is_empty() {
            bytes.push(b'-');
            bytes.extend_from_slice(c.region().as_bytes());
            bytes.push(b',');
            bytes.extend_from_slice(lang);
            bytes.extend_from_slice(b";q=0.9");
        }
        bytes.extend_from_slice(b"\r\n");
        if !secure {
            return;
        }
        if self.navigation {
            bytes.extend_from_slice(b"Sec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document\r\n");
        }
        bytes.extend_from_slice(b"Sec-CH-UA: \"Orbita\";v=\"1\"\r\nSec-CH-UA-Platform: \"Orbita\"\r\nSec-CH-UA-Mobile: ?");
        bytes.push(if c.mobile { b'1' } else { b'0' });
        bytes.extend_from_slice(b"\r\n");
        if self.hints.scheme {
            bytes.extend_from_slice(b"Sec-CH-Prefers-Color-Scheme: ");
            bytes.extend_from_slice(if c.dark { b"dark\r\n" } else { b"light\r\n" });
        }
        if self.hints.motion {
            bytes.extend_from_slice(b"Sec-CH-Prefers-Reduced-Motion: ");
            bytes.extend_from_slice(if c.reduced {
                b"reduce\r\n"
            } else {
                b"no-preference\r\n"
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Decoder, Wire};
    use super::*;
    use alloc::string::String;
    use orbita_web::CorsOrigin;

    #[test]
    fn secure_hints_require_a_final_valid_opt_in_and_same_document_and_origin() {
        let url = Address::parse("https://news.example.org/data?secret").unwrap();
        let other = Address::parse("https://static.example.org/asset").unwrap();
        let mut d = Decoder::default();
        d.feed(b"HTTP/1.1 103 Early Hints\r\nAccept-CH: Sec-CH-Prefers-Color-Scheme\r\n\r\nHTTP/1.1 200 OK\r\nAccept-CH: Sec-CH-Prefers-Reduced-Motion, Sec-CH-UA-Model\r\nContent-Length: 0\r\n\r\n",false).unwrap();
        let mut c = BrowserClient::default().with_region("UA");
        c.document = 3;
        c.allow_hints = true;
        c.dark = true;
        let mut g = Grants::default();
        g.store(c, &url, d.hints);
        let print = |g: &Grants, c: BrowserClient, url: &Address, scope: &Scope| {
            let id = g.identity(url, scope, Some(c)).unwrap();
            let bytes = Wire::encode(url, None, "close", scope.cors(), None, Some(id), None);
            String::from_utf8(bytes.to_vec()).unwrap()
        };
        let navigation = print(&g, c, &url, &Scope::Navigation);
        assert!(navigation.contains("\r\nAccept: text/html,"));
        assert!(navigation.contains("\r\nSec-Fetch-Mode: navigate\r\n"));
        assert!(navigation.contains("\r\nSec-Fetch-Dest: document\r\n"));
        assert!(!navigation.contains("Sec-Fetch-User:"));
        let first = print(&g, c, &url, &Scope::SameOrigin);
        assert!(!first.contains("Sec-Fetch-"));
        assert!(first.contains("\r\nAccept: */*\r\n"));
        assert!(first.contains("\r\nSec-CH-Prefers-Reduced-Motion: no-preference\r\n"));
        assert!(!first.contains("Color-Scheme") && !first.contains("Model"));
        assert!(first.contains("\r\nSec-CH-UA-Mobile: ?0\r\n"));
        assert!(first.contains("\r\nSec-CH-UA-Platform: \"Orbita\"\r\n"));
        assert!(first.contains("\r\nSec-CH-UA: \"Orbita\";v=\"1\"\r\n"));
        assert_eq!(g.0[0].origin.as_str(), "https://news.example.org/");
        let mut changed = c;
        changed.document = 4;
        assert!(!print(&g, changed, &url, &Scope::SameOrigin).contains("Prefers"));
        changed = c;
        changed.allow_hints = false;
        assert!(!print(&g, changed, &url, &Scope::SameOrigin).contains("Prefers"));
        assert!(!print(&g, c, &url, &Scope::Navigation).contains("Prefers"));
        assert!(!print(&g, c, &other, &Scope::SameOrigin).contains("Prefers"));
        let cors = Scope::Anonymous(CorsOrigin::between(&other, &url).unwrap());
        let ext = print(&g, c, &url, &cors);
        assert!(!ext.contains("Prefers") && !ext.contains("ru-UA"));
        assert!(ext.contains("\r\nAccept-Language: ru\r\n"));
        d.hints.observe("sec-ch-prefers-color-scheme");
        g.store(c, &url, d.hints);
        c.reduced = true;
        let full = print(&g, c, &url, &Scope::Asset(3));
        assert!(full.contains("\r\nSec-CH-Prefers-Reduced-Motion: reduce\r\n"));
        assert!(full.contains("\r\nSec-CH-Prefers-Color-Scheme: dark\r\n"));
        g.forget(3);
        assert!(!print(&g, c, &url, &Scope::SameOrigin).contains("Prefers"));
        d.hints.observe("Sec-CH-UA, bad key");
        g.store(c, &url, d.hints);
        assert!(g.0.is_empty());
    }
}
