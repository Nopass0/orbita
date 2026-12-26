//! Late script requests use the same admission checks and transport as the
//! original document. No script supplies its own headers or request body.
use super::super::dom::Node;
use super::{Destination, Integrity, REQUESTS, Request, Resources, Role};

/// https://mimesniff.spec.whatwg.org/#javascript-mime-type
/// Only a recognized response essence is executable. In particular, a .js
/// suffix, generic text or a binary body cannot override the received type.
pub(super) fn javascript_response(mime: &str) -> bool {
    matches!(
        mime,
        "text/javascript"
            | "application/javascript"
            | "application/ecmascript"
            | "text/ecmascript"
            | "application/x-ecmascript"
            | "application/x-javascript"
            | "text/javascript1.0"
            | "text/javascript1.1"
            | "text/javascript1.2"
            | "text/javascript1.3"
            | "text/javascript1.4"
            | "text/javascript1.5"
            | "text/jscript"
            | "text/livescript"
            | "text/x-ecmascript"
            | "text/x-javascript"
    )
}

impl Request {
    pub(super) fn classic(&self, doc: &super::Document) -> bool {
        self.role == Role::Script
            && doc.tree.index(self.key).is_some_and(|i| {
                let n = &doc.tree.nodes[i];
                n.script()
                    && n.has("src")
                    && !n.has("nomodule")
                    && !n.get("type").trim().eq_ignore_ascii_case("module")
            })
    }
}

impl Resources {
    // The reserve also counts against the normal 8 MiB document budget.
    // A response must fit before integrity verification and again after it.
    pub(super) fn script_room(&self, classic: bool) -> usize {
        let remaining = super::SCRIPT_BYTES
            .saturating_sub(self.script_bytes.saturating_sub(self.classic_bytes));
        if classic {
            (remaining + super::CLASSIC_BYTES.saturating_sub(self.classic_bytes))
                .min(orbita_js::BUNDLE_BYTES)
        } else {
            remaining.min(orbita_js::MESSAGE_BYTES)
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn response(mime: &str, code: u16, bytes: usize) -> Resources {
        use super::super::{Document, Preferences};
        let page = "https://site.test/index.html";
        let mut doc = Document::html("<script src='/bundle.js'></script>", true).unwrap();
        let mut r = Resources::default();
        let mut prefs = Preferences::default();
        prefs.scripts = true;
        r.scan(&mut doc, page, prefs);
        let req = r.queue.pop_front().unwrap();
        assert_eq!(req.role, Role::Script);
        let url = req.url.clone();
        r.receive(&mut doc, req, code, url, mime, alloc::vec![b'x'; bytes]);
        r
    }

    #[test]
    fn classic_extensions_do_not_increase_module_limits_or_other_resource_caps() {
        use super::super::{Document, Preferences};
        let r = response("application/x-javascript", 200, 1_809_726);
        assert_eq!(r.script_bytes, 1_809_726);
        assert_eq!(r.scripts.len(), 1);
        assert_eq!(r.failures, 0);
        let page = "https://site.test/start";
        let mut doc =
            Document::html("<script type=module src='/chunk.js'></script>", true).unwrap();
        let mut r = Resources::default();
        let mut prefs = Preferences::default();
        prefs.scripts = true;
        r.scan(&mut doc, page, prefs);
        let req = r.queue.pop_front().unwrap();
        let url = req.url.clone();
        r.receive(
            &mut doc,
            req,
            200,
            url,
            "text/javascript",
            alloc::vec![b' ';orbita_js::MESSAGE_BYTES+1],
        );
        assert_eq!(r.failures, 1);
        assert!(r.scripts.is_empty());
        r.script_bytes = super::super::SCRIPT_BYTES;
        assert_eq!(r.script_room(false), 0);
        assert_eq!(r.script_room(true), orbita_js::BUNDLE_BYTES);
        r.classic_bytes = super::super::CLASSIC_BYTES;
        r.script_bytes += r.classic_bytes;
        assert_eq!(r.script_room(true), 0);
        assert_eq!(r.script_room(false), 0);
    }

    #[test]
    fn standardized_legacy_media_types_arrive_at_the_normal_evaluator() {
        for mime in [
            "text/javascript",
            "application/javascript",
            "text/ecmascript",
            "application/ecmascript",
            "APPLICATION/X-JavaScript; charset=UTF-8",
            "application/x-ecmascript",
            "text/jscript",
            "text/livescript",
            "text/x-ecmascript",
            "text/x-javascript",
            "text/javascript1.0",
            "text/javascript1.1",
            "text/javascript1.2",
            "text/javascript1.3",
            "text/javascript1.4",
            "text/javascript1.5",
        ] {
            let r = response(mime, 200, 8);
            assert_eq!(r.scripts.len(), 1, "{mime}");
            assert_eq!(r.script_bytes, 8);
            assert_eq!(r.failures, 0);
        }
    }

    #[test]
    fn script_suffix_does_not_bypass_media_types_status_or_size_checks() {
        for mime in [
            "",
            "text/html",
            "text/plain",
            "application/json",
            "text/javascript1.6",
            "application/octet-stream",
            "text/javascript+json",
            "application/x-javascript.invalid",
        ] {
            let r = response(mime, 200, 8);
            assert!(r.scripts.is_empty(), "{mime}");
            assert_eq!(r.failures, 1);
        }
        for (status, size) in [(403, 8), (200, orbita_js::BUNDLE_BYTES + 1)] {
            let r = response("application/x-javascript", status, size);
            assert!(r.scripts.is_empty());
            assert_eq!(r.failures, 1);
        }
    }

    #[test]
    fn only_accepted_modules_can_spend_the_import_reserve() {
        const PAGE: &str = "https://site.test/index.html";
        let mut r = Resources::default();
        r.attempts = REQUESTS;
        r.module(PAGE, "file:///never.js");
        assert!(matches!(r.imported, Some(None)));
        assert_eq!(r.reserved_imports, 0);
        for i in 0..super::super::IMPORT_RESERVE {
            r.module(PAGE, &alloc::format!("./part-{i}.js"));
            assert_eq!(r.queue.pop_front().unwrap().role, Role::Import);
            assert_eq!(r.attempts, REQUESTS);
        }
        r.module(PAGE, "./last.js");
        assert!(r.queue.is_empty());
        assert!(matches!(r.imported, Some(None)));
    }
}
