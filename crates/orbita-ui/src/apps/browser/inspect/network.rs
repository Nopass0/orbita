//! Per-document diagnostics. Never retain bodies, cookies, form data, raw
//! errors, arbitrary headers, query strings, fragments or local paths.
//! Rejected CORS responses are visible as failures only.
use super::super::HttpProgress;
use super::timeline::Span;
use alloc::{collections::VecDeque, format, string::String};
use core::fmt::Write;
use orbita_web::ContentRange;
const ROWS: usize = 64;

pub(in crate::apps::browser) enum Reply<'a> {
    Response(&'a HttpProgress),
    Failed(&'a str),
    Blocked,
}

pub(in crate::apps::browser) struct Entry {
    pub url: String,
    pub kind: &'static str,
    pub verb: &'static str,
    pub status: u16,
    pub bytes: usize,
    // Raw frame clocks never leave this module. All visible offsets and
    // searches use the same origin, even after the first row is evicted.
    started: u64,
    pub elapsed: Option<u64>,
    pub mime: String,
    pub length: Option<usize>,
    pub range: Option<ContentRange>,
    pub target: Option<String>,
    pub failure: Option<&'static str>,
}

impl Entry {
    pub(super) fn line(&self) -> String {
        let mut text = format!("{} {} {} ", self.verb, self.kind, self.url);
        if let Some(target) = &self.target {
            let _ = write!(text, "→ {target} ");
        }
        if let Some(error) = self.failure {
            let _ = write!(text, "ERROR {error}");
        } else {
            let _ = write!(text, "HTTP {} {} B", self.status, self.bytes);
            if self.status >= 400 {
                text.push_str(" ERROR");
            }
            if !self.mime.is_empty() {
                let _ = write!(text, " Content-Type={}", self.mime);
            }
            if let Some(n) = self.length {
                let _ = write!(text, " Content-Length={n}");
            }
            if let Some(value) = self.range {
                let _ = write!(text, " Content-Range={value}");
            }
        }
        if let Some(ms) = self.elapsed {
            let _ = write!(text, " {ms} ms");
        }
        text
    }
}

#[derive(Default)]
pub(in crate::apps::browser) struct Network {
    pub rows: VecDeque<Entry>,
    pub revision: u64,
    origin: u64,
}

fn address(url: &str) -> Option<String> {
    let trimmed = url.split(['?', '#']).next()?;
    let ("http" | "https", tail) = trimmed.split_once("://")? else {
        return None;
    };
    let host = tail.split('/').next()?;
    if host.is_empty() || host.contains('@') || trimmed.contains(['\\', '\r', '\n']) {
        return None;
    }
    Some(super::label(trimmed, 192))
}

fn media_type(header: &str) -> String {
    let name = header.split(';').next().unwrap_or_default().trim();
    if name.len() <= 96
        && let Some((ty, subtype)) = name.split_once('/')
        && [ty, subtype].iter().all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_+.-".contains(&b))
        })
    {
        name.to_ascii_lowercase()
    } else {
        String::new()
    }
}

impl Network {
    pub(in crate::apps::browser) fn document_elapsed(&self) -> Option<u32> {
        self.rows
            .iter()
            .rev()
            .find(|entry| entry.kind == "Doc")?
            .elapsed
            .map(|ms| ms.min(u64::from(u32::MAX)) as u32)
    }

    pub(super) fn span(&self, row: &Entry) -> Option<Span> {
        let start = row.started.checked_sub(self.origin)?;
        Some(Span {
            start,
            end: start.checked_add(row.elapsed?)?,
        })
    }

    /// Count distinct other requests that intersect this one, including
    /// those outside the user's current filter. Shared endpoints don't count.
    pub(super) fn overlaps(&self, row: &Entry) -> usize {
        let Some(span) = self.span(row) else { return 0 };
        self.rows
            .iter()
            .filter(|other| !core::ptr::eq(*other, row))
            .filter_map(|other| self.span(other))
            .filter(|other| span.start.max(other.start) < span.end.min(other.end))
            .count()
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.origin = 0;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn record(
        &mut self,
        url: &str,
        kind: &'static str,
        verb: &'static str,
        reply: Reply<'_>,
        times: (u64, u64),
    ) {
        let Some(url) = address(url) else { return };
        let (start, now) = times;
        let mut entry = Entry {
            url,
            kind,
            verb,
            status: 0,
            bytes: 0,
            mime: String::new(),
            length: None,
            range: None,
            target: None,
            failure: None,
            started: start,
            elapsed: if start == 0 {
                None
            } else {
                now.checked_sub(start)
            },
        };
        match reply {
            Reply::Response(HttpProgress::Receiving { .. }) => return,
            Reply::Response(HttpProgress::Complete {
                status,
                url,
                content_type,
                body,
                wire_length,
                content_range,
            }) => {
                entry.target = address(url).filter(|other| *other != entry.url);
                entry.status = *status;
                entry.bytes = body.len();
                entry.mime = media_type(content_type);
                entry.length = *wire_length;
                entry.range = *content_range;
            }
            Reply::Failed(reason) => {
                entry.failure = Some(super::super::transport::category(reason))
            }
            Reply::Blocked => entry.failure = Some("BLOCKED"),
        }
        // A slow request can finish after one that started later. Only a
        // completed, admitted entry with a known interval can move time zero.
        if entry.elapsed.is_some() && (self.origin == 0 || start < self.origin) {
            self.origin = start;
        }
        if self.rows.len() >= ROWS {
            self.rows.pop_front();
        }
        self.rows.push_back(entry);
        self.revision = self.revision.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    #[test]
    fn failed_connect_is_a_transport_failure_even_when_its_proxy_reports_403() {
        let mut network = Network::default();
        let uri = "https://example.test/?private=token";
        network.record(
            uri,
            "Doc",
            "GET",
            Reply::Failed("Прокси запретил соединение с сайтом"),
            (1000, 1125),
        );
        assert_eq!(network.document_elapsed(), Some(125));
        let req = &network.rows[0];
        assert_eq!(req.status, 0);
        assert_eq!(req.failure, Some("PROXY_CONNECT_403"));
        assert!(req.line().contains("ERROR PROXY_CONNECT_403"));
        assert!(!req.line().contains("HTTP 403"));
        assert!(!req.line().contains("private"));
        network.record(
            uri,
            "Doc",
            "GET",
            Reply::Response(&HttpProgress::Complete {
                status: 403,
                url: uri.into(),
                content_type: "text/html".into(),
                body: vec![],
                wire_length: None,
                content_range: None,
            }),
            (1145, 1241),
        );
        let response = &network.rows[1];
        assert!(response.line().contains("HTTP 403"));
        assert_eq!(response.failure, None);
        assert_eq!(network.document_elapsed(), Some(96));
        assert!(!response.line().contains("PROXY"));
    }

    #[test]
    fn recent_transfers_discard_fragments_form_values_and_paths() {
        let mut network = Network::default();
        for url in [
            "/home/user/secret",
            "file:///home/test",
            "data:text/plain,abc",
            "https://token@site.test/path",
            "https:///home/user/token",
            "https://site.test\n/path",
        ] {
            network.record(url, "Doc", "GET", Reply::Blocked, (0, 56));
        }
        assert!(network.rows.is_empty());
        for i in 0..100 {
            network.record(
                "https://site.test/path?q=private#token",
                "Doc",
                "POST",
                Reply::Response(&HttpProgress::Complete {
                    url: "https://site.test/final?t=key#details".into(),
                    status: 201,
                    content_type: "TEXT/Plain; charset=secret".into(),
                    body: vec![b'!'; i],
                    wire_length: Some(259),
                    content_range: None,
                }),
                (96, 174),
            );
        }
        assert_eq!(network.rows.len(), ROWS);
        let first = &network.rows[0];
        assert_eq!(first.url, "https://site.test/path");
        assert_eq!(first.bytes, 100 - ROWS);
        assert_eq!(first.elapsed, Some(78));
        assert_eq!(
            first.line(),
            "POST Doc https://site.test/path → https://site.test/final HTTP 201 36 B Content-Type=text/plain Content-Length=259 78 ms"
        );
        assert_eq!(network.revision, 100);
        network.clear();
        assert!(network.rows.is_empty());
        assert_eq!(network.revision, 101);
    }

    #[test]
    fn failed_transfers_preserve_categories_without_server_text_or_headers() {
        let mut network = Network::default();
        for reply in [
            Reply::Blocked,
            Reply::Failed(orbita_web::network::NAME_MISSING),
            Reply::Failed("Истёк срок действия сертификата"),
            Reply::Failed("file=/home/user/secret"),
        ] {
            network.record("https://a.test/?x=1", "Fetch", "GET", reply, (30, 100));
        }
        for (row, reason) in
            network
                .rows
                .iter()
                .zip(["BLOCKED", "DNS_NXDOMAIN", "TLS_CERTIFICATE", "NETWORK"])
        {
            assert_eq!(
                row.line(),
                format!("GET Fetch https://a.test/ ERROR {reason} 70 ms")
            );
            assert_eq!(row.length, None);
            assert!(row.mime.is_empty() && row.target.is_none());
        }
        for malformed in [
            "none",
            "image/jpeg\nCustom: secret",
            "txt/x?secret",
            &"x".repeat(500),
        ] {
            assert_eq!(media_type(malformed), "");
        }
        assert_eq!(media_type("application/ld+json"), "application/ld+json");
    }
}
