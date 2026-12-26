//! @import never inherits the authority of an anonymous stylesheet.
//! All children stay on the page's origin, use the final response URL
//! as a base, and share the document's CSS and network budgets.
use super::{Charset, Document, REQUESTS, Request, Resources, Role, same_origin};
use crate::apps::browser::css::imports::{Entry, Included, leading};
use alloc::{string::String, vec::Vec};

const IMPORTS: u32 = 24;
const DEPTH: usize = 4;
// Bound the blank page when a third party stylesheet is stalled. Late
// arrivals still participate in the cascade in their original source order.
const FIRST_PAINT_LIMIT_MS: u64 = 1_200;

fn pending<'a>(
    rules: &'a mut [Entry],
    id: u32,
    parents: &mut Vec<String>,
) -> Option<&'a mut Entry> {
    for rule in rules {
        if rule.id == id && rule.source.is_none() {
            return Some(rule);
        }
        if !rule.nested.is_empty() {
            parents.push(rule.url.clone());
            if let Some(child) = pending(&mut rule.nested, id, parents) {
                return Some(child);
            }
            parents.pop();
        }
    }
    None
}

impl Resources {
    pub fn remaining_styles(&self) -> usize {
        self.queue
            .iter()
            .chain(self.loading.iter().map(|r| &r.request))
            .chain(self.verifying.iter().map(|r| &r.request))
            .filter(|r| matches!(r.role, Role::Sheet | Role::StyleImport))
            .count()
    }

    // Only a new document can enter this state. A late stylesheet added by
    // script or a preference change must never hide already visible content.
    pub fn begin_first_paint(&mut self, now: u64) {
        self.waiting_for_styles = (self.remaining_styles() != 0).then_some(now);
    }

    pub fn waiting_for_styles(&self) -> bool {
        self.waiting_for_styles.is_some()
    }

    // Keep the navigation indicator until the initial styles (including
    // imports) complete. A stalled stylesheet must not hide the page forever.
    // Once visible, continue batching nearby arrivals to avoid a full reflow
    // per response. Failures count as completion too.
    pub fn publish_styles(&mut self, doc: &mut Document) {
        if self.waiting_for_styles.is_none() && self.pending_style_since.is_none() {
            return;
        }
        let pending = self.remaining_styles() != 0;
        let first = self.waiting_for_styles.is_some();
        if let Some(start) = self.waiting_for_styles {
            if pending && self.now.saturating_sub(start) < FIRST_PAINT_LIMIT_MS {
                return;
            }
            self.waiting_for_styles = None;
        }
        if let Some(start) = self.pending_style_since
            && (first || !pending || self.now.saturating_sub(start) >= 300)
        {
            self.pending_style_since = None;
            doc.restyle(true);
        }
    }

    fn schedule_css(&mut self, source: &str, parents: &[String], charset: Charset) -> Vec<Entry> {
        let mut rules = Vec::new();
        let Some(base) = parents.last() else {
            return rules;
        };
        if parents.len() > DEPTH || self.style_count >= IMPORTS || self.attempts >= REQUESTS {
            return rules;
        }
        for mut rule in leading(source) {
            if self.style_count >= IMPORTS || self.attempts >= REQUESTS {
                break;
            }
            let Some(url) = same_origin(base, &rule.url) else {
                continue;
            };
            if parents.contains(&url) {
                continue;
            }
            self.style_count += 1;
            self.attempts += 1;
            rule.id = self.style_count;
            self.style_encodings.insert(rule.id, charset);
            rule.url = url.clone();
            self.queue
                .push_back(Request::local(rule.id, Role::StyleImport, url));
            rules.push(rule);
        }
        rules
    }

    pub(super) fn css_root(
        &mut self,
        base: &str,
        text: &str,
        inline: bool,
        charset: Charset,
    ) -> Option<Included> {
        if !text.contains('@') {
            return None;
        }
        let base = String::from(base);
        let rules = self.schedule_css(text, core::slice::from_ref(&base), charset);
        (!rules.is_empty()).then(|| Included {
            base,
            inline: inline.then(|| text.into()),
            rules,
        })
    }

    pub(super) fn css_response(
        &mut self,
        doc: &mut Document,
        id: u32,
        url: String,
        text: String,
        charset: Charset,
    ) -> bool {
        let mut parents = Vec::new();
        for root in doc.imports.values_mut() {
            parents.clear();
            parents.push(root.base.clone());
            if let Some(rule) = pending(&mut root.rules, id, &mut parents) {
                if parents.contains(&url) {
                    return false;
                }
                parents.push(url.clone());
                rule.url = url;
                rule.nested = self.schedule_css(&text, &parents, charset);
                rule.source = Some(text);
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Preferences, Viewport};
    use super::*;
    use taffy::prelude::length;

    const PAGE: &str = "https://example.test/sites/weather.html";

    fn send(r: &mut Resources, doc: &mut Document, request: Request, final_url: &str, css: &str) {
        assert!(request.valid_reply(PAGE, final_url, false));
        r.receive(
            doc,
            request,
            200,
            final_url.into(),
            "text/css",
            css.as_bytes().to_vec(),
        );
    }

    #[test]
    fn component_bundle_keeps_late_rules_across_dom_changes_and_rejects_overflow() {
        let mut d = Document::html(
            r#"<link rel="stylesheet" href="/app.css"><p class="actual">Hi</p>"#,
            true,
        )
        .unwrap();
        let mut r = Resources::default();
        r.scan(&mut d, PAGE, Preferences::default());
        let request = r.queue.pop_front().unwrap();
        let mut css =
            ".unused button:hover{color:red;min-height:50px;display:inline-block}".repeat(55_000);
        css.push_str(".next{width:75px}.old,.actual{width:68px}");
        assert!(css.len() > 3_600_000 && css.len() <= super::super::STYLES);
        let root = request.key;
        send(
            &mut r,
            &mut d,
            request,
            "https://example.test/app.css",
            &css,
        );
        r.publish_styles(&mut d);
        assert_eq!(r.failures, 0);
        assert_eq!(r.css_bytes, css.len());
        assert_eq!(d.styles[&root].len(), css.len());
        d.prepare(Viewport::default()).unwrap();
        assert!(d.boxes.iter().any(|b| b.layout.size.width == length(68.)));
        let node = d.tree.nodes.iter_mut().find(|n| n.tag == "p").unwrap();
        node.attrs
            .iter_mut()
            .find(|(name, _)| name == "class")
            .unwrap()
            .1 = "next".into();
        d.restyle(true);
        d.prepare(Viewport::default()).unwrap();
        assert!(d.boxes.iter().any(|b| b.layout.size.width == length(75.)));
        assert!(!d.boxes.iter().any(|b| b.layout.size.width == length(68.)));

        // A second sheet cannot consume the first allocation a second time.
        let over = " ".repeat(super::super::STYLES - r.css_bytes + 1);
        let new = Request::local(root, Role::Sheet, "https://example.test/app.css".into());
        send(&mut r, &mut d, new, "https://example.test/app.css", &over);
        assert_eq!(r.failures, 1);
        assert_eq!(r.css_bytes, css.len());
        assert_eq!(d.styles[&root].len(), css.len());
    }

    #[test]
    fn initial_css_holds_the_first_frame_while_imports_load_but_never_hides_it_again() {
        let mut d = Document::html(
            r#"<link rel="stylesheet" href="/a.css"><p>Hi</p><img src="/photo.png">"#,
            true,
        )
        .unwrap();
        let mut r = Resources::default();
        r.scan(&mut d, PAGE, Preferences::default());
        r.begin_first_paint(20_000);
        r.now = 20_400;
        assert!(r.waiting_for_styles());
        assert_eq!(r.remaining_styles(), 1);
        let first = r.queue.pop_front().unwrap();
        send(
            &mut r,
            &mut d,
            first,
            "https://example.test/a.css",
            "@import 'b.css'; p{width:50px}",
        );
        assert_eq!(r.remaining_styles(), 1);
        r.now += 400;
        r.publish_styles(&mut d);
        assert!(r.waiting_for_styles());
        assert!(!d.needs_layout());
        let import = r.queue.pop_front().unwrap();
        assert!(import.role == Role::StyleImport);
        r.failed(import);
        r.publish_styles(&mut d);
        assert!(d.needs_layout());
        assert!(r.busy(), "a picture is still queued");
        assert!(!r.waiting_for_styles());
        d.prepare(Viewport::default()).unwrap();
        assert!(d.boxes.iter().any(|b| b.layout.size.width == length(50.)));
        r.queue.push_front(Request::local(
            13,
            Role::Sheet,
            "https://example.test/late.css".into(),
        ));
        r.publish_styles(&mut d);
        assert!(!r.waiting_for_styles());
    }

    #[test]
    fn a_stalled_first_sheet_is_bounded_and_late_styles_still_apply() {
        let mut d =
            Document::html(r#"<link rel="stylesheet" href="/a.css"><p>Hi</p>"#, true).unwrap();
        let mut r = Resources::default();
        r.scan(&mut d, PAGE, Preferences::default());
        r.begin_first_paint(9_000);
        r.now = 9_000 + FIRST_PAINT_LIMIT_MS - 1;
        r.publish_styles(&mut d);
        assert!(r.waiting_for_styles());
        r.now += 1;
        r.publish_styles(&mut d);
        assert!(!r.waiting_for_styles());
        assert!(!d.needs_layout());
        let late = r.queue.pop_front().unwrap();
        send(
            &mut r,
            &mut d,
            late,
            "https://example.test/a.css",
            "p{width:30px}",
        );
        assert!(d.needs_layout());
        assert!(!r.waiting_for_styles());
    }

    #[test]
    fn linked_style_batch_finishes_on_last_response_or_bounded_delay() {
        for wait in [false, true] {
            let mut d = Document::html(r#"<link rel="stylesheet" href="/a.css"><link rel="stylesheet" href="/b.css"><p>Hello</p>"#,true).unwrap();
            let mut r = Resources::default();
            r.scan(&mut d, PAGE, Preferences::default());
            let first = r.queue.pop_front().unwrap();
            send(
                &mut r,
                &mut d,
                first,
                "https://example.test/a.css",
                "p{width:40px}",
            );
            assert!(!d.needs_layout());
            r.now = if wait { 300 } else { 299 };
            r.publish_styles(&mut d);
            assert_eq!(d.needs_layout(), wait);
            d.prepare(Viewport::default()).unwrap();
            let last = r.queue.pop_front().unwrap();
            send(
                &mut r,
                &mut d,
                last,
                "https://example.test/b.css",
                "p{width:50px}",
            );
            assert!(d.needs_layout());
            d.prepare(Viewport::default()).unwrap();
            assert!(d.boxes.iter().any(|b| b.layout.size.width == length(50.)));
        }
    }

    #[test]
    fn redirect_bases_order_queries_and_layer_priority_survive_reversed_delivery() {
        let mut doc = Document::html(
            r#"<link rel="stylesheet" href="/main.css"><p id="test">A</p>"#,
            true,
        )
        .unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, Preferences::default());
        let main = r.queue.pop_front().unwrap();
        send(
            &mut r,
            &mut doc,
            main,
            "https://example.test/ui/theme.css",
            r#"
            @layer defaults, cards;
            @import "base.css" layer(defaults);
            @import url(tile.css) layer(cards) supports(display: grid) (width < 40em);
            @import url(https://elsewhere.test/wrong.css);
            @import "not-supported.css" supports(display:masonry);
            @import "theme.css";
            p { padding: 8px }
        "#,
        );
        assert!(r.blocking());
        assert_eq!(r.queue.len(), 2);
        let base = r.queue.pop_front().unwrap();
        let tile = r.queue.pop_back().unwrap();
        assert_eq!(base.url, "https://example.test/ui/base.css");
        assert_eq!(tile.url, "https://example.test/ui/tile.css");
        send(
            &mut r,
            &mut doc,
            tile,
            "https://example.test/patterns/card.css",
            "@import 'spacing.css'; p{width:95px}",
        );
        send(
            &mut r,
            &mut doc,
            base,
            "https://example.test/ui/base.css",
            "#test{width:200px}",
        );
        let spacing = r.queue.pop_front().unwrap();
        assert_eq!(spacing.url, "https://example.test/patterns/spacing.css");
        send(
            &mut r,
            &mut doc,
            spacing,
            "https://example.test/patterns/spacing.css",
            "@import '/ui/theme.css'; p{height:35px;width:55px}",
        );
        assert!(!r.busy());
        for (width, expected) in [(390., 95.), (960., 200.)] {
            doc.prepare(Viewport {
                width,
                ..Viewport::default()
            })
            .unwrap();
            let panel = doc
                .boxes
                .iter()
                .find(|b| doc.tree.nodes[b.node].get("id") == "test")
                .unwrap();
            assert_eq!(panel.layout.size.width, length(expected));
            if width < 400. {
                assert_eq!(panel.layout.size.height, length(35.));
            }
        }
    }

    #[test]
    fn revoked_inline_pending_and_anonymous_roots_cannot_spawn_late_requests() {
        let mut doc =
            Document::html(r#"<style>@import "same.css";</style><b>B</b>"#, true).unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, Preferences::default());
        let stale = r.queue.pop_front().unwrap();
        r.scan(
            &mut doc,
            PAGE,
            Preferences {
                css: false,
                ..Preferences::default()
            },
        );
        assert!(!r.current(&doc, &stale));
        assert!(doc.imports.is_empty());
        send(
            &mut r,
            &mut doc,
            stale,
            "https://example.test/sites/same.css",
            "@import 'late.css';",
        );
        assert_eq!(r.css_bytes, 0);
        assert!(r.queue.is_empty());
        let mut foreign = Request::local(8, Role::Sheet, "https://cdn.example/base.css".into());
        foreign.anonymous = true;
        r.install(
            &mut doc,
            foreign,
            "https://cdn.example/base.css".into(),
            "text/css".into(),
            b"@import 'other.css'; p{color:orange}".to_vec(),
        );
        assert!(r.queue.is_empty());
        assert!(
            r.css_root(
                "file:///home/page.html",
                "@import 'file:///home/style.css';",
                true,
                Default::default()
            )
            .is_none()
        );
    }
    #[test]
    fn background_urls_keep_each_import_base_after_redirect_and_skip_ignored_queries() {
        let mut doc = Document::html(
            r#"
          <link rel=stylesheet href="/start.css">
          <p>Hello</p><section></section><div></div>"#,
            true,
        )
        .unwrap();
        let mut r = Resources::default();
        let prefs = Preferences::default();
        r.scan(&mut doc, PAGE, prefs);
        let root = r.queue.pop_front().unwrap();
        send(
            &mut r,
            &mut doc,
            root,
            "https://example.test/theme/winter/main.css",
            r#"@import '../parts.css'; section { background: #223344 url('../hero.svg') center/cover no-repeat }
               @media (max-width:300px) { div { background: url('hidden.png') } }"#,
        );
        let imported = r.queue.pop_front().unwrap();
        assert_eq!(imported.url, "https://example.test/theme/parts.css");
        send(
            &mut r,
            &mut doc,
            imported,
            "https://example.test/shared/current/controls.css",
            r#":root {--icon:url('panel.png')} p {background-image:var(--icon)}"#,
        );
        doc.prepare(Viewport::default()).unwrap();
        r.sync_backgrounds(&mut crate::system::NullSystem, &mut doc, PAGE, prefs);
        let urls = r
            .queue
            .iter()
            .map(|req| req.url.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            urls,
            [
                "https://example.test/shared/current/panel.png",
                "https://example.test/theme/hero.svg"
            ]
        );
        assert!(!r.blocking());
    }
}
