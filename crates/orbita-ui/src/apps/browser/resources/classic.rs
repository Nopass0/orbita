//! Only the initial parser on a page without a module graph can borrow
//! import slots for external classics. Once parsing ends, the unused tail
//! of the separate classic allowance can carry a chunk's linked styles.
//! Future imports, late scripts and fetches keep their existing budgets.
use super::super::script::MAX_IMPORTS;
use super::{Resources, TOTAL, Tree, preload};

const FUTURE_IMPORTS: usize = 16;
const BORROWED: usize = MAX_IMPORTS - FUTURE_IMPORTS;
const PARSER_ONLY: usize = 16;
const EXTRA_CLASSICS: usize = BORROWED + PARSER_ONLY;

// Inspect the whole tree once when the first overflow candidate arrives.
// A declaration after the last ordinary ticket must still protect its graph.
pub(super) fn only(tree: &Tree) -> bool {
    !tree.nodes.iter().any(|n| {
        preload::candidate(n)
            || n.tag == "script"
                && ["module", "importmap"]
                    .iter()
                    .any(|kind| n.get("type").trim().eq_ignore_ascii_case(kind))
    })
}

impl Resources {
    pub(super) fn can_extend_classics(&self) -> bool {
        let extra = self.classic_tickets.len();
        self.used < TOTAL
            && (extra + self.reserved_imports < BORROWED
                || self.reserved_imports == 0 && extra + self.late.sheets < EXTRA_CLASSICS)
    }

    // A lazy route can wait for both its script and a stylesheet. Only
    // documents that used extra classic tickets have a tail to share.
    // Never borrow from the import budget or grow the lifetime ceiling.
    pub(super) fn can_extend_sheets(&self) -> bool {
        let extra = self.classic_tickets.len();
        !self.cancelled
            && self.used < TOTAL
            && self.css_bytes < super::STYLES
            && extra != 0
            && extra.saturating_sub(BORROWED) + self.late.sheets < PARSER_ONLY
    }

    // Both the evaluator and request broker consult the same lifetime cap.
    // Cancelling a download or removing a node never returns its ticket.
    pub(in crate::apps::browser) fn import_limit(&self) -> usize {
        MAX_IMPORTS - self.classic_tickets.len().min(BORROWED)
    }

    pub(in crate::apps::browser) fn classic_ticket(&self, key: u32) -> bool {
        self.classic_tickets.contains(&key)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Document, Preferences, REQUESTS, Role};
    use super::*;
    use crate::system::NullSystem;
    use alloc::{format, string::String};

    // Both endpoints of an anonymous request must be CORS-eligible.
    const PAGE: &str = "https://news.example.org/";

    fn scan(html: &str) -> (Resources, Document) {
        let mut r = Resources {
            attempts: REQUESTS,
            ..Default::default()
        };
        let mut doc = Document::parse_html(html, true, true, None).unwrap();
        r.scan(&mut doc, PAGE, Preferences::default());
        (r, doc)
    }

    #[test]
    fn later_module_declarations_protect_the_whole_graph() {
        for marker in [
            "<script type=' MoDuLe ' src=entry.js></script>",
            "<script type=importmap>{}</script>",
            "<link rel=modulepreload href=child.js>",
        ] {
            let classics = "<script src=classic.js></script>".repeat(EXTRA_CLASSICS + 1);
            let (r, _) = scan(&format!("{classics}{marker}"));
            assert_eq!(r.import_limit(), MAX_IMPORTS);
            assert!(r.queue.iter().all(|request| request.role == Role::Import));
            assert_eq!(r.reserved_imports, usize::from(marker.starts_with("<link")));
        }
    }

    #[test]
    fn parser_extension_neither_spends_nor_extends_style_and_image_budgets() {
        let mut html =
            String::from("<link rel=stylesheet href=page.css><style>@import 'base.css';</style>");
        for i in 0..111 {
            if i == 94 {
                html.push_str(
                    "<script nomodule src=fallback.js></script>\
                     <script type=application/json src=data.js></script>\
                     <script src=file:///local></script>\
                     <script integrity=invalid src=bad.js></script>\
                     <link rel=stylesheet href=late.css><style>@import 'late.css';</style>\
                     <img src=extra.png>",
                );
            }
            html.push_str(&format!("<script src=chunk-{i}.js></script>"));
        }
        let mut doc = Document::parse_html(&html, true, true, None).unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, Preferences::default());
        assert_eq!(r.admission_counts(), (112, 0));
        assert_eq!(r.remaining_styles(), 2);
        assert_eq!(r.attempts, REQUESTS);
        assert_eq!(r.classic_tickets.len(), 64);
        assert_eq!(r.failures, 2);
        for role in [Role::Sheet, Role::StyleImport] {
            let req = r.next_dispatch().unwrap();
            assert_eq!(req.role, role);
            let url = req.url.clone();
            r.receive(
                &mut doc,
                req,
                200,
                url,
                "text/css",
                b"p{color:red}".to_vec(),
            );
        }
        for i in 0..110 {
            assert_eq!(r.queue.front().unwrap().url, format!("{PAGE}chunk-{i}.js"));
            r.respond_script(&mut doc, "text/javascript", 200, 1);
        }
        assert!(!r.busy());
        assert_eq!(r.scripts.len(), 110);
        assert_eq!(r.import_limit(), FUTURE_IMPORTS);
        r.scan(&mut doc, PAGE, Preferences::default());
        assert!(!r.busy());
        assert_eq!(r.admission_counts(), (112, 0));
    }

    #[test]
    fn linked_styles_use_only_unspent_parser_slots_after_classic_overflow() {
        for (extra, available) in [(0, 0), (1, 16), (48, 16), (49, 15), (62, 2), (64, 0)] {
            let (mut r, _) = scan(&"<script src=part.js></script>".repeat(extra));
            assert_eq!(r.classic_tickets.len(), extra);
            while let Some(request) = r.next_dispatch() {
                r.failed(request);
            }
            let imports = r.import_limit();
            let mut doc =
                Document::html(&"<link rel=stylesheet href=chunk.css>".repeat(17), true).unwrap();
            let original = r.css_bytes;
            r.css_bytes = super::super::STYLES;
            assert!(!r.can_extend_sheets());
            r.css_bytes = original;
            r.scan(&mut doc, PAGE, Preferences::default());
            assert_eq!(r.queue.len(), available);
            assert_eq!(r.late.sheets, available);
            assert_eq!(r.admission_counts(), (REQUESTS + extra + available, 0));
            assert_eq!(r.import_limit(), imports);
            assert_eq!(r.classic_tickets.len(), extra);
            assert!(!r.can_extend_sheets());
            while let Some(request) = r.next_dispatch() {
                assert_eq!(request.role, Role::Sheet);
                r.failed(request);
            }
            let mut other = Document::html("<link rel=stylesheet href=other.css>", true).unwrap();
            r.scan(&mut other, PAGE, Preferences::default());
            assert!(r.queue.is_empty());
            assert_eq!(r.late.sheets, available);
        }
    }

    #[test]
    fn parser_only_tickets_do_not_refresh_the_classic_byte_pool() {
        let html = "<script src=part.js></script>".repeat(BORROWED + 2);
        let (mut r, mut doc) = scan(&html);
        for _ in 0..BORROWED {
            r.respond_script(&mut doc, "text/javascript", 200, 1);
        }
        r.classic_bytes = super::super::CLASSIC_BYTES;
        r.script_bytes = r.classic_bytes + super::super::SCRIPT_BYTES - 1;
        r.respond_script(&mut doc, "text/javascript", 200, 2);
        r.respond_script(&mut doc, "text/javascript", 200, 1);
        assert_eq!(r.failures, 1);
        assert_eq!(r.scripts.len(), BORROWED + 1);
        assert_eq!(r.script_room(true), 0);
        assert_eq!(r.script_room(false), 0);
        assert_eq!(r.import_limit(), FUTURE_IMPORTS);
    }

    #[test]
    fn parser_and_dynamic_imports_share_one_finite_allowance() {
        for (extra, remaining) in [(1, 63), (47, 17), (48, 16), (49, 16), (63, 16), (64, 16)] {
            let mut html = String::new();
            for i in 0..extra {
                html.push_str(&format!("<script src=chunk-{i}.js></script>"));
            }
            if extra == EXTRA_CLASSICS {
                html.push_str("<script src=excess.js></script>");
            }
            let (mut r, _) = scan(&html);
            assert_eq!(r.queue.len(), extra);
            assert_eq!(r.admission_counts(), (REQUESTS + extra, 0));
            while let Some(request) = r.next_dispatch() {
                assert_eq!(request.role, Role::Script);
                assert!(r.classic_ticket(request.key));
                r.failed(request);
            }
            assert_eq!(r.import_limit(), remaining);
            assert!(r.import_limit() >= FUTURE_IMPORTS);
            for i in 0..r.import_limit() {
                r.module(PAGE, &format!("part-{i}.mjs"));
                let request = r.next_dispatch().unwrap();
                assert_eq!(request.role, Role::Import);
                r.failed(request);
            }
            r.module(PAGE, "excess.mjs");
            assert!(matches!(r.imported.take(), Some(None)));
            assert!(r.queue.is_empty());
            assert_eq!(r.admission_counts(), (REQUESTS + extra, remaining));
            // The initial batch spends neither late allowance. Count lifetime
            // tickets here. Only 16 scripts may be dispatched at a time.
            for (role, limit) in [(Role::Fetch, 16), (Role::Script, 32)] {
                for _ in 0..limit {
                    assert!(r.admit_late(role));
                }
                assert!(!r.admit_late(role));
            }
            let (ordinary, imports) = r.admission_counts();
            assert_eq!(ordinary + imports, 160 + extra.saturating_sub(48));
            assert!(ordinary + imports <= 176);
        }
    }

    #[test]
    fn extra_tickets_require_valid_metadata_and_do_not_survive_revocation_as_code() {
        let (mut r, mut doc) = scan(
            "<script src=file:///local></script>\
             <script src=bad.js integrity=invalid></script>\
             <script src=https://cdn.example.org/no.js crossorigin=use-credentials></script>\
             <script src=https://cdn.example.test/special.js></script>\
             <script src=legacy.js nomodule></script>\
             <script type='module;foo' src=invalid.js></script>\
             <script src=https://cdn.example.org/ok.js></script>\
             <script src=bad-mime.js></script><script src=failed.js></script>\
             <img src=never.png><link rel=stylesheet href=never.css>",
        );
        assert_eq!(r.admission_counts(), (REQUESTS + 3, 0));
        assert_eq!(r.queue.len(), 3);
        assert!(r.queue[0].anonymous);
        assert_eq!(r.queue[0].url, "https://cdn.example.org/ok.js");
        let prefs = Preferences {
            external: false,
            ..Default::default()
        };
        r.restrict(&mut NullSystem, prefs);
        assert_eq!(r.queue.len(), 2);
        assert!(r.queue.iter().all(|request| !request.anonymous));
        r.respond_script(&mut doc, "text/html", 200, 1);
        r.respond_script(&mut doc, "text/javascript", 404, 1);
        assert!(r.scripts.is_empty());
        let mut next = Document::html("<script src=late.js></script>", true).unwrap();
        r.scan(&mut next, PAGE, prefs);
        assert!(r.queue.is_empty());
        assert_eq!(r.import_limit(), MAX_IMPORTS - 3);
        assert_eq!(r.admission_counts(), (REQUESTS + 3, 0));
    }

    #[test]
    fn classic_tickets_cannot_reset_document_bytes() {
        let (mut r, mut doc) = scan("<script src=too-large.js></script>");
        r.used = TOTAL - 1;
        r.respond_script(&mut doc, "text/javascript", 200, 2);
        assert!(r.scripts.is_empty());
        assert!(!r.can_extend_classics());
        assert_eq!(r.import_limit(), MAX_IMPORTS - 1);
        assert!(!r.admit_late(Role::Script));
        r.module(PAGE, "denied.mjs");
        assert!(matches!(r.imported, Some(None)));
        assert!(r.queue.is_empty());
    }
}
