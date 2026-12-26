//! Late script requests use the same admission checks and transport as the
//! original document. No script supplies its own headers or request body.
use super::super::dom::Node;
use super::{Destination, Integrity, REQUESTS, Request, Resources, Role};

impl Resources {
    pub(in crate::apps::browser) fn queue_script(&mut self, base: &str, n: &Node) -> bool {
        if self.cancelled
            || self.attempts >= REQUESTS
            || self.seen.contains_key(&(Role::Script, n.key))
            || !n.script()
            || n.has("nomodule")
        {
            return false;
        }
        let src = n.get("src").trim();
        if src.is_empty() {
            return false;
        }
        let foreign = self.external
            && !n
                .get("crossorigin")
                .trim()
                .eq_ignore_ascii_case("use-credentials");
        let Some(Destination { url, anonymous }) =
            Destination::resolve(base, src, Role::Script, foreign)
        else {
            return false;
        };
        let Ok(integrity) = Integrity::parse(n.get("integrity")) else {
            return false;
        };
        self.seen.insert((Role::Script, n.key), url.clone());
        self.attempts += 1;
        self.queue.push_back(Request {
            key: n.key,
            role: Role::Script,
            url,
            anonymous,
            integrity,
            body: None,
            range: None,
        });
        self.queue.make_contiguous().sort_by_key(|q| q.role);
        true
    }
    pub(in crate::apps::browser) fn script_pending(&self, key: u32) -> bool {
        self.queue
            .iter()
            .chain(self.loading.iter().map(|a| &a.request))
            .chain(self.verifying.iter().map(|a| &a.request))
            .any(|r| r.role == Role::Script && r.key == key)
    }
}
