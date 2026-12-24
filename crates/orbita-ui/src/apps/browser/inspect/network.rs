//! Per-document, transient diagnostics. The browser stores no HTTP bodies,
//! cookie values, request headers, query strings, fragments or local paths
//! in this view. Rejected CORS responses are visible as failures only.
use alloc::{collections::VecDeque, string::String};
const ROWS: usize = 64;

pub(in crate::apps::browser) struct Entry {
    pub url: String,
    pub kind: &'static str,
    pub verb: &'static str,
    pub status: u16,
    pub bytes: usize,
    pub elapsed: Option<u32>,
}

#[derive(Default)]
pub(in crate::apps::browser) struct Network {
    pub rows: VecDeque<Entry>,
}

impl Network {
    pub fn record(
        &mut self,
        url: &str,
        kind: &'static str,
        verb: &'static str,
        status: u16,
        bytes: usize,
        times: (u64, u64),
    ) {
        let no_params = url.split(['?', '#']).next().unwrap_or_default();
        if !matches!(no_params.split_once("://"),Some(("http"|"https",host)) if !host.split('/').next().unwrap_or("").contains('@'))
        {
            return;
        }
        if self.rows.len() >= ROWS {
            self.rows.pop_front();
        }
        let (start, now) = times;
        self.rows.push_back(Entry {
            url: super::label(no_params, 192),
            kind,
            verb,
            status,
            bytes,
            elapsed: if start == 0 {
                None
            } else {
                now.checked_sub(start)
                    .map(|ms| ms.min(u64::from(u32::MAX)) as u32)
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recent_transfers_discard_fragments_form_values_and_paths() {
        let mut network = Network::default();
        for url in [
            "/home/user/secret",
            "file:///home/test",
            "data:text/plain,abc",
            "https://token@site.test/path",
        ] {
            network.record(url, "Doc", "GET", 200, 96, (0, 56));
        }
        assert!(network.rows.is_empty());
        for i in 0..100 {
            network.record(
                "https://site.test/path?q=private#token",
                "Doc",
                "POST",
                201,
                i,
                (96, 174),
            );
        }
        assert_eq!(network.rows.len(), ROWS);
        assert_eq!(network.rows[0].url, "https://site.test/path");
        assert_eq!(network.rows[0].bytes, 100 - ROWS);
        assert_eq!(network.rows[0].elapsed, Some(78));
    }
}
