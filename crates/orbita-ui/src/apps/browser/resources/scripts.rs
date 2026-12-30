//! Late script requests use the same admission checks and transport as the
//! original document. No script supplies its own headers or request body.
use super::super::dom::Node;
use super::{Destination, Integrity, Request, Resources, Role};
use alloc::string::String;

pub(super) struct AsyncClassic {
    integrity: String,
    completed: Option<usize>,
}

impl AsyncClassic {
    pub(super) fn new(node: &Node) -> Self {
        Self {
            integrity: node.get("integrity").into(),
            completed: None,
        }
    }

    pub(super) fn matches(&self, node: &Node) -> bool {
        !node.get("type").trim().eq_ignore_ascii_case("module")
            && node.get("integrity") == self.integrity
    }
}

// Match the evaluator for both parser-discovered and late scripts. A
// nomodule fallback must not take a blocking ticket, consume the module
// budget or suppress a real modulepreload for the same URL.
pub(super) fn external_source(node: &Node) -> Option<&str> {
    if !node.script() || node.has("nomodule") {
        return None;
    }
    node.attr("src").filter(|src| !src.trim().is_empty())
}

impl Request {
    pub(super) fn classic(&self, doc: &super::Document) -> bool {
        self.role == Role::Script
            && doc.tree.index(self.key).is_some_and(|i| {
                let n = &doc.tree.nodes[i];
                external_source(n).is_some() && !n.get("type").trim().eq_ignore_ascii_case("module")
            })
    }
}

impl Resources {
    pub(in crate::apps::browser) fn parser_async(&self, key: u32) -> bool {
        self.async_classics.contains_key(&key)
    }

    // Remember completion order even while the realm is busy or hidden.
    // SRI work is not complete until install or a terminal rejection.
    pub(super) fn finish_async_script(&mut self, key: u32) {
        if let Some(task) = self.async_classics.get_mut(&key) {
            self.async_completed += 1;
            task.completed = Some(self.async_completed);
        }
    }

    pub(in crate::apps::browser) fn async_result_order(&self, key: u32) -> Option<usize> {
        if !self.seen.contains_key(&(Role::Script, key)) {
            // Detached and revoked sources have no network completion.
            return Some(usize::MAX);
        }
        self.async_classics.get(&key)?.completed
    }

    // A first DOM publication can detach or replace an async source while
    // its original request is still in flight. A failed realm loses all of
    // these requests. Neither path returns a ticket to the document.
    pub(in crate::apps::browser) fn reconcile_async_scripts(
        &mut self,
        sys: &mut dyn super::SystemPort,
        abort: bool,
    ) {
        if self.async_classics.is_empty() && self.late.idle() {
            return;
        }
        let keep = |r: &Request| {
            r.role != Role::Script
                || !(self.async_classics.contains_key(&r.key) || self.late.contains(r.key))
                || (!abort && self.seen.get(&(r.role, r.key)) == Some(&r.url))
        };
        self.queue.retain(keep);
        self.verifying.retain(|v| keep(&v.request));
        self.loading.retain(|entry| {
            if keep(&entry.request) {
                return true;
            }
            sys.http_cancel(entry.ticket);
            false
        });
        if abort {
            self.late.discard_scripts();
        }
    }

    pub(in crate::apps::browser) fn select_script_budget(
        &mut self,
        enabled: impl FnOnce() -> (bool, bool),
    ) {
        self.script_budget.get_or_insert_with(|| {
            let (wide, large) = enabled();
            super::ClassicBudget { wide, large: wide && large }
        });
    }

    pub(in crate::apps::browser) fn script_budget(&self) -> super::ClassicBudget {
        self.script_budget.unwrap_or_default()
    }

    pub(super) fn classic_extension_left(&self) -> usize {
        self.script_budget()
            .page_extension()
            .saturating_sub(self.classic_extension)
    }

    pub(super) fn classic_page_room(&self) -> usize {
        super::TOTAL
            .checked_sub(self.used)
            .map_or(0, |room| room + self.classic_extension_left())
    }

    // The reserve also counts against the shared document budget.
    // A response must fit before integrity verification and again after it.
    pub(super) fn script_room(&self, classic: bool) -> usize {
        let remaining = super::SCRIPT_BYTES
            .saturating_sub(self.script_bytes.saturating_sub(self.classic_bytes));
        if classic {
            self.script_budget().room(self.classic_bytes, remaining)
        } else {
            remaining.min(orbita_js::MESSAGE_BYTES)
        }
    }
    pub(in crate::apps::browser) fn queue_script(&mut self, base: &str, n: &Node) -> bool {
        if self.cancelled
            || self.parser_async(n.key)
            || self.seen.contains_key(&(Role::Script, n.key))
        {
            return false;
        }
        let Some(src) = external_source(n) else {
            return false;
        };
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
        if !self.admit_dynamic_request(n, anonymous) {
            return false;
        }
        self.seen.insert((Role::Script, n.key), url.clone());
        self.queue.push_back(Request {
            key: n.key,
            role: Role::Script,
            url,
            anonymous,
            integrity,
            body: None,
            headers: None,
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
    use super::super::{Document, Preferences, REQUESTS};
    use super::*;

    impl Resources {
        pub(in crate::apps::browser) fn respond_script(
            &mut self,
            doc: &mut Document,
            mime: &str,
            code: u16,
            bytes: usize,
        ) {
            let req = self.next_dispatch().unwrap();
            assert_eq!(req.role, Role::Script);
            let url = req.url.clone();
            self.receive(doc, req, code, url, mime, alloc::vec![b' '; bytes]);
        }
    }

    fn response(mime: &str, code: u16, bytes: usize) -> Resources {
        let page = "https://site.test/index.html";
        let mut doc = Document::html("<script src='/bundle.js'></script>", true).unwrap();
        let mut r = Resources::default();
        let mut prefs = Preferences::default();
        prefs.scripts = true;
        r.scan(&mut doc, page, prefs);
        r.respond_script(&mut doc, mime, code, bytes);
        r
    }

    #[test]
    fn inert_script_sources_never_block_or_spend_network_tickets() {
        let page = "https://site.test/index.html";
        let html = r#"<script NOMODULE src=/fallback.js></script>
            <script nomodule="false" src=/legacy.js integrity=invalid></script>
            <script type=application/json src=/data.js></script>
            <script type=importmap src=/map.js></script>
            <script src="   "></script>
            <script src=""></script>
            <script>window.ready=true</script>
            <noscript><script src=/off.js></script></noscript>
            <template><script src=/inside.js></script></template>"#;
        let mut doc = Document::parse_html(html, true, true, None).unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, page, Preferences::default());
        for node in doc.tree.nodes.iter().filter(|n| n.tag == "script") {
            assert!(!r.queue_script(page, node));
        }
        assert!(!r.busy());
        assert!(!r.blocking());
        assert!(r.seen.is_empty());
        assert_eq!((r.attempts, r.reserved_imports, r.failures), (0, 0, 0));
    }

    #[test]
    fn fallbacks_cannot_crowd_out_an_executable_bundle() {
        let page = "https://site.test/index.html";
        let mut html = "<script nomodule src=/fallback.js></script>".repeat(REQUESTS);
        html.push_str("<script async src=' /main.js '></script>");
        let mut doc = Document::parse_html(&html, true, true, None).unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, page, Preferences::default());
        assert_eq!((r.attempts, r.queue.len()), (1, 1));
        assert!(!r.blocking());
        assert!(r.busy());
        let req = r.queue.pop_front().unwrap();
        assert!(req.classic(&doc));
        assert_eq!(req.url, "https://site.test/main.js");
    }

    #[test]
    fn only_parser_classics_with_async_bypass_the_startup_gate() {
        let page = "https://site.test/index.html";
        let html = r#"<script async defer src=slow.js></script>
            <script defer src=vendor.js></script>
            <script async type=module src=module.js></script>
            <script src=main.js></script>"#;
        let mut doc = Document::parse_html(html, true, true, None).unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, page, Preferences::default());
        for path in ["vendor.js", "module.js", "main.js"] {
            assert!(r.blocking());
            let req = r.next_dispatch().unwrap();
            assert!(req.url.ends_with(path));
            r.failed(req);
        }
        assert!(!r.blocking());
        assert!(r.busy());
        let key = r.queue.front().unwrap().key;
        assert_eq!(r.async_result_order(key), None);
        r.respond_script(&mut doc, "text/javascript", 200, 1);
        assert_eq!(r.async_result_order(key), Some(1));
        assert!(!r.busy());
    }

    #[test]
    fn classic_extensions_do_not_increase_module_limits_or_other_resource_caps() {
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
    fn late_large_source_requires_both_grants_and_the_remaining_page_room() {
        use orbita_web::{BrowserRequest, LARGE_CLASSIC_SCRIPT_BYTES as CAP};
        // After 15 external scripts the former 14 MiB aggregate
        // truncated an otherwise eligible large response at 9_292_737.
        const PRIOR: usize = 5_387_327;
        const PAGE: &str = "https://news.example.org/";
        for (wide, large, before, total, expected) in [
            (false, true, 1_636_947, 5_532_673, 4 << 20),
            (true, false, PRIOR, 9_897_437, 8 << 20),
            (true, true, PRIOR, 9_897_437, CAP),
        ] {
            let mut doc = Document::html("<script src='/late.js'></script>", true).unwrap();
            let mut r = Resources::default();
            r.select_script_budget(|| (wide, large));
            r.select_script_budget(|| panic!("a document cannot renegotiate"));
            r.scan(&mut doc, PAGE, Default::default());
            r.classic_bytes = before;
            r.script_bytes = before;
            r.classic_extension = if wide { before } else { 0 };
            r.used = total - r.classic_extension;
            assert_eq!(r.script_room(true), expected);
            let mut req = r.next_dispatch().unwrap();
            let action = req.transport(PAGE, &doc, &r, 2);
            if expected == CAP {
                assert!(matches!(action, Some(BrowserRequest::LargeClassicScript {
                    document: PAGE, anonymous: false, max_bytes: CAP,
                })));
                assert_eq!(r.classic_page_room(), (24 << 20) - total);
                r.used = super::super::TOTAL - 3;
                let room = r.classic_page_room();
                assert_eq!(room, CAP - before + 3);
                assert!(room < orbita_web::WIDE_CLASSIC_SCRIPT_BYTES);
                assert!(matches!(req.transport(PAGE, &doc, &r, 2),
                    Some(BrowserRequest::ClassicScript {max_bytes, ..}) if max_bytes == room));
            } else {
                assert!(matches!(action,
                    Some(BrowserRequest::ClassicScript {max_bytes, ..}) if max_bytes == expected));
            }
        }
    }

    #[test]
    fn late_request_after_six_million_bytes_requires_a_negotiated_profile() {
        use orbita_web::{BrowserRequest, WIDE_CLASSIC_SCRIPT_BYTES as CAP};
        const PAGE: &str = "https://news.example.org/";
        const BEFORE: usize = 6_026_947;
        let mut doc = Document::html("<script src='/part.js'></script>", true).unwrap();
        for wide in [false, true] {
            let mut r = Resources::default();
            r.select_script_budget(|| (wide, false));
            r.select_script_budget(|| panic!("a document cannot renegotiate its budget"));
            r.scan(&mut doc, PAGE, Default::default());
            r.classic_bytes = BEFORE.min(r.script_budget().reserve());
            r.script_bytes = BEFORE;
            r.classic_extension = if wide { BEFORE } else { 0 };
            r.used = 6_128_875 - r.classic_extension;
            let mut req = r.next_dispatch().unwrap();
            let request = req.transport(PAGE, &doc, &r, 9);
            if !wide {
                assert_eq!(r.script_room(true), 1_313_085);
                assert!(matches!(request, Some(BrowserRequest::Asset(PAGE, 9))));
                continue;
            }
            assert!(matches!(
                request,
                Some(BrowserRequest::ClassicScript {
                    document: PAGE,
                    anonymous: false,
                    max_bytes: CAP,
                })
            ));
            let url = req.url.clone();
            r.receive(
                &mut doc,
                req,
                200,
                url,
                "text/javascript",
                alloc::vec![b' '; CAP],
            );
            assert_eq!(r.script_bytes, BEFORE + CAP);
            assert_eq!(r.script_room(true), (14 << 20) - BEFORE - CAP);
            assert_eq!(r.script_room(false), orbita_js::MESSAGE_BYTES);
            assert_eq!(r.used + r.classic_extension, 6_128_875 + CAP);
            #[cfg(feature = "web-timing")]
            assert_eq!(r.asset_counts()[15], (6_128_875 + CAP) as u32);
            assert_eq!(r.failures, 0);
        }
    }

    #[test]
    fn only_successful_typed_classic_responses_use_the_document_extension() {
        use super::super::TOTAL;
        const PAGE: &str = "https://news.example.org/";
        for (tag, mime, status, accepted) in [
            ("", "text/javascript", 200, true),
            ("", "text/plain", 200, false),
            ("", "text/javascript", 404, false),
            ("type=module", "application/javascript", 200, false),
        ] {
            let html = alloc::format!("<script {tag} src='/part.js'></script>");
            let mut doc = Document::html(&html, true).unwrap();
            let mut r = Resources::default();
            r.select_script_budget(|| (true, false));
            r.scan(&mut doc, PAGE, Default::default());
            r.used = TOTAL - 1;
            r.classic_extension = (8 << 20) - 1;
            assert_eq!(r.classic_page_room(), 2);
            r.respond_script(&mut doc, mime, status, 2);
            assert_eq!(r.scripts.len(), usize::from(accepted));
            assert_eq!(r.classic_extension, (8 << 20) - usize::from(!accepted));
            assert_eq!(r.classic_page_room(), 0);
            assert_eq!(r.used + r.classic_extension, 20 << 20);
        }
    }

    #[test]
    fn classic_transport_uses_headroom_and_rechecks_competing_completions() {
        use super::super::{CLASSIC_BYTES, SCRIPT_BYTES, TOTAL};
        use orbita_web::{BrowserRequest, HTTP_BODY_BYTES};

        const PAGE: &str = "https://news.example.org/";
        const SOURCE: usize = 3_465_823;
        let mut doc = Document::html("<script src='/bundle.js'></script>", true).unwrap();
        let mut r = Resources::default();
        let prefs = Preferences {
            scripts: true,
            ..Default::default()
        };
        r.scan(&mut doc, PAGE, prefs);
        let mut req = r.next_dispatch().unwrap();
        assert!(matches!(
            req.transport(PAGE, &doc, &r, 0),
            Some(BrowserRequest::Asset(PAGE, 0))
        ));
        for room in [orbita_js::BUNDLE_BYTES, SOURCE] {
            r.used = TOTAL - room;
            assert!(matches!(req.transport(PAGE, &doc, &r, 7),
                Some(BrowserRequest::ClassicScript {
                    document: PAGE, anonymous: false, max_bytes,
                }) if max_bytes == room
            ));
        }
        r.used = 0;
        r.classic_bytes = CLASSIC_BYTES - (SOURCE - SCRIPT_BYTES);
        r.script_bytes = r.classic_bytes;
        assert!(matches!(
            req.transport(PAGE, &doc, &r, 7),
            Some(BrowserRequest::ClassicScript {
                max_bytes: SOURCE,
                ..
            })
        ));
        r.classic_bytes = CLASSIC_BYTES;
        r.script_bytes = CLASSIC_BYTES + SCRIPT_BYTES - HTTP_BODY_BYTES;
        assert!(matches!(
            req.transport(PAGE, &doc, &r, 7),
            Some(BrowserRequest::Asset(PAGE, 7))
        ));
        let url = req.url.clone();
        r.receive(
            &mut doc,
            req,
            200,
            url,
            "text/javascript",
            alloc::vec![b' '; SOURCE],
        );
        assert!(r.scripts.is_empty());
        assert_eq!(r.failures, 1);
        let admitted = response("application/javascript", 200, SOURCE);
        assert_eq!((admitted.scripts.len(), admitted.script_bytes), (1, SOURCE));
    }

    #[test]
    fn classic_transport_respects_revocation_and_leaves_modules_and_fetch_alone() {
        use orbita_web::BrowserRequest;

        const PAGE: &str = "https://news.example.org/";
        let mut doc = Document::html(
            "<script src='https://cdn.example.org/a.js'></script><script type=module src='/b.js'></script>",
            true,
        ).unwrap();
        let mut r = Resources::default();
        let prefs = Preferences {
            scripts: true,
            external: true,
            ..Default::default()
        };
        r.scan(&mut doc, PAGE, prefs);
        let mut cross = r
            .queue
            .remove(r.queue.iter().position(|q| q.anonymous).unwrap())
            .unwrap();
        assert!(matches!(
            cross.transport(PAGE, &doc, &r, 7),
            Some(BrowserRequest::ClassicScript {
                anonymous: true,
                ..
            })
        ));
        r.external = false;
        assert!(cross.transport(PAGE, &doc, &r, 7).is_none());
        let mut module = r.next_dispatch().unwrap();
        assert!(matches!(
            module.transport(PAGE, &doc, &r, 7),
            Some(BrowserRequest::Asset(PAGE, 7))
        ));
        module.role = Role::Fetch;
        assert!(matches!(
            module.transport(PAGE, &doc, &r, 7),
            Some(BrowserRequest::Resource(PAGE))
        ));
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
        for i in 0..crate::apps::browser::script::MAX_IMPORTS {
            r.module(PAGE, &alloc::format!("./part-{i}.js"));
            assert_eq!(r.queue.pop_front().unwrap().role, Role::Import);
            assert_eq!(r.attempts, REQUESTS);
        }
        r.module(PAGE, "./last.js");
        assert!(r.queue.is_empty());
        assert!(matches!(r.imported, Some(None)));
    }
}
