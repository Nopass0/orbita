//! A parser that found no module graph may use part of its request allowance
//! for external classic scripts. Keep a minimum for future dynamic imports.
use super::super::script::MAX_IMPORTS;
use super::{Resources, TOTAL, Tree, preload};

const FUTURE_IMPORTS: usize = 16;
const EXTRA_CLASSICS: usize = MAX_IMPORTS - FUTURE_IMPORTS;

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
        self.used < TOTAL && self.classic_tickets.len() + self.reserved_imports < EXTRA_CLASSICS
    }

    // Both the evaluator and request broker consult the same lifetime cap.
    // Cancelling a download or removing a node never returns its ticket.
    pub(in crate::apps::browser) fn import_limit(&self) -> usize {
        MAX_IMPORTS - self.classic_tickets.len()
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
            let (r, _) = scan(&format!("<script src=classic.js></script>{marker}"));
            assert_eq!(r.import_limit(), MAX_IMPORTS);
            assert!(r.queue.iter().all(|request| request.role == Role::Import));
            assert_eq!(r.reserved_imports, usize::from(marker.starts_with("<link")));
        }
    }

    #[test]
    fn parser_and_dynamic_imports_share_one_finite_allowance() {
        for extra in [1, EXTRA_CLASSICS / 2, EXTRA_CLASSICS] {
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
            assert_eq!(r.import_limit(), MAX_IMPORTS - extra);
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
            assert_eq!(
                r.admission_counts(),
                (REQUESTS + extra, MAX_IMPORTS - extra)
            );
            // Neither fetch nor late script tickets funded the initial batch.
            for role in [Role::Fetch, Role::Script] {
                for _ in 0..16 {
                    assert!(r.admit_late(role));
                }
                assert!(!r.admit_late(role));
            }
            let (ordinary, imports) = r.admission_counts();
            assert_eq!(ordinary + imports, REQUESTS + MAX_IMPORTS + 16 + 16);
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
