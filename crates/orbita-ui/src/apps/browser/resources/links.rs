//! Dynamic stylesheet notifications. A loader may attach listeners after
//! appending the node and suspend until this particular sheet settles.
//! Keep these independent of user input and the "load images" preference.
use super::{Document, REQUESTS, Request, Resources, Role};
use crate::apps::browser::script::Event;
use alloc::collections::{BTreeSet, VecDeque};

#[derive(Default)]
pub(super) struct Links {
    active: BTreeSet<u32>,
    ready: VecDeque<(u32, bool)>,
}

impl Links {
    pub(super) fn start(&mut self, key: u32) {
        self.active.insert(key);
    }
    pub(super) fn discard(&mut self, key: u32) {
        self.active.remove(&key);
        self.ready.retain(|&(id, _)| id != key);
    }
}

impl Resources {
    pub(super) fn reconcile_links(&mut self) {
        self.links
            .active
            .retain(|&key| self.seen.contains_key(&(Role::Sheet, key)));
        self.links.ready.retain(|&(key, _)| {
            self.seen.contains_key(&(Role::Sheet, key))
                || self.denied.contains_key(&(Role::Sheet, key))
        });
    }

    pub(super) fn refuse_link(&mut self, key: u32, value: &str) {
        if self.denied.len() < REQUESTS
            && self.links.ready.len() < REQUESTS
            && value.len() <= super::location::LIMIT
            && !self.denied.contains_key(&(Role::Sheet, key))
        {
            self.denied.insert((Role::Sheet, key), value.into());
            self.links.ready.push_back((key, false));
        }
    }

    pub(super) fn finish_link(&mut self, req: &Request, ok: bool) {
        if req.role == Role::Sheet
            && self.seen.get(&(Role::Sheet, req.key)) == Some(&req.url)
            && self.links.active.remove(&req.key)
        {
            self.links.ready.push_back((req.key, ok));
        }
    }

    /// No successful notification before publication or an outstanding
    /// nested import. Failures (including rejected imports) always unblock.
    pub fn next_link_event(&mut self, doc: &Document) -> Option<Event> {
        let i = self.links.ready.iter().position(|&(key, ok)| {
            !ok || self.pending_style_since.is_none()
                && doc.imports.get(&key).is_none_or(|root| {
                    root.rules.is_empty()
                        || !self
                            .queue
                            .iter()
                            .chain(self.loading.iter().map(|r| &r.request))
                            .chain(self.verifying.iter().map(|r| &r.request))
                            .any(|r| {
                                r.role == Role::StyleImport
                                    && root.rules.iter().any(|rule| rule.current(r.key, &r.url))
                            })
                })
        })?;
        let (target, ok) = self.links.ready.remove(i)?;
        Some(Event {
            kind: "stylesheet",
            target,
            checked: Some(ok),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Preferences;
    use super::*;

    const PAGE: &str = "https://example.test/home";
    fn dynamic() -> Resources {
        let mut r = Resources::default();
        r.scan(
            &mut Document::html("<p>Ready</p>", true).unwrap(),
            PAGE,
            Preferences::default(),
        );
        r
    }
    #[test]
    fn dynamic_sheet_awaits_imports_and_rejects_stale_answers() {
        let mut r = dynamic();
        let mut original = Document::html("<link rel=stylesheet href='/old.css'>", true).unwrap();
        r.scan(&mut original, PAGE, Preferences::default());
        let old = r.queue.pop_front().unwrap();
        let mut doc = Document::html("<link rel=stylesheet href='/live.css'>", true).unwrap();
        r.scan(&mut doc, PAGE, Preferences::default());
        r.failed(old);
        assert!(r.next_link_event(&doc).is_none());
        let current = r.queue.pop_front().unwrap();
        let key = current.key;
        r.receive(
            &mut doc,
            current,
            200,
            "https://example.test/live.css".into(),
            "text/css".into(),
            b"@import 'next.css';p{color:blue}".to_vec(),
        );
        r.now += 400;
        r.publish_styles(&mut doc);
        assert!(r.next_link_event(&doc).is_none());
        let nested = r.queue.pop_front().unwrap();
        r.failed(nested);
        r.publish_styles(&mut doc);
        let event = r.next_link_event(&doc).unwrap();
        assert_eq!((event.target, event.checked), (key, Some(true)));
        assert!(r.next_link_event(&doc).is_none());
    }

    #[test]
    fn exhausted_budget_settles_a_loader_once_even_after_restyle() {
        let mut r = dynamic();
        r.attempts = REQUESTS;
        let mut doc = Document::html("<link rel=stylesheet href='/live.css'>", true).unwrap();
        r.scan(&mut doc, PAGE, Preferences::default());
        assert_eq!(r.next_link_event(&doc).unwrap().checked, Some(false));
        r.scan(&mut doc, PAGE, Preferences::default());
        assert!(r.next_link_event(&doc).is_none());
        assert!(r.queue.is_empty());
    }
}
