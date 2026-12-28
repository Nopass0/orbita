//! Reserve space for downloaded scripts before assigning the remaining
//! slots to inline code. Preserve tree order within each execution phase.
use super::{Batch, CLASSIC_TAGS, MAX_SCRIPTS, Page, Recording, Resources, ScriptBytes};
use alloc::{string::String, vec::Vec};

impl Page<'_> {
    pub(super) fn scripts(
        &self,
        r: &mut Resources,
        batch: &mut Batch,
        url: &str,
        mut recording: Option<&mut Recording>,
    ) -> (u32, usize, ScriptBytes) {
        let nodes = &self.doc.tree.nodes;
        let mut bytes = ScriptBytes::default();
        let (mut count, mut errors, mut slots) = (0, 0, CLASSIC_TAGS);
        let mut notifications = 0;
        #[cfg(feature = "web-timing")]
        let missing = r.take_missing_scripts();
        // Keep only indices and script kinds until admission is final. Even
        // a document full of failed requests adds at most MAX_SCRIPTS events.
        let mut plan = Vec::new();
        for external in [true, false] {
            for (index, n) in nodes.iter().enumerate() {
                if n.tag != "script" || n.has("src") != external || !n.script() || n.has("nomodule")
                {
                    continue;
                }
                let module = n.get("type").trim().eq_ignore_ascii_case("module");
                // This batch starts with all parser requests settled. Ready
                // async scripts keep their tree position, even with defer.
                // Inline classics ignore both attributes.
                let deferred = !n.has("async") && (module || external && n.has("defer"));
                let len = if external {
                    let Some((_, body)) = r.scripts.get(&n.key) else {
                        // Missing sources can fire error handlers. They do
                        // not consume a code slot or count as JS exceptions.
                        #[cfg(feature = "web-timing")]
                        {
                            batch.cost.errors.unavailable += 1;
                            missing.count(n.key, &mut batch.cost.errors.missing);
                        }
                        if notifications < MAX_SCRIPTS {
                            plan.push((deferred, index, module));
                            notifications += 1;
                        }
                        continue;
                    };
                    body.len()
                } else if n.text.trim().is_empty() {
                    continue;
                } else {
                    n.text.len()
                };
                // Each extra parser request has an execution slot that
                // belongs only to that external classic script element.
                let ticket = external && !module && r.classic_ticket(n.key);
                let dedicated = !module && slots != 0;
                if !ticket && !dedicated && count >= MAX_SCRIPTS {
                    #[cfg(feature = "web-timing")]
                    {
                        batch.cost.errors.tag_limit += 1;
                    }
                    errors += 1;
                    continue;
                }
                let charged = if module {
                    bytes.charge(len, false)
                } else {
                    bytes.charge_source(len, external)
                };
                if !charged {
                    #[cfg(feature = "web-timing")]
                    {
                        batch.cost.errors.byte_limit += 1;
                    }
                    errors += 1;
                    continue;
                }
                if !ticket {
                    if dedicated {
                        slots -= 1;
                    } else {
                        count += 1;
                    }
                }
                plan.push((deferred, index, module));
            }
        }
        // Order only admitted entries. Missing sources dispatch their error
        // in the same phase and position as a successful script.
        plan.sort_unstable();
        let mut interactive = false;
        for (deferred, index, module) in plan {
            if deferred && !interactive {
                // Key zero belongs to the document. Older workers accept
                // this message without selecting a current script.
                batch.setup("[1,0]");
                interactive = true;
            }
            let n = &nodes[index];
            let external = n.has("src");
            let (base, source) = if external {
                let Some(body) = r.scripts.remove(&n.key) else {
                    batch.script_error(n.key);
                    continue;
                };
                body
            } else {
                (String::from(url), n.text.clone())
            };
            batch.begin_script(n.key, module, external);
            if !module && !external {
                batch.parser_classic(base, source, recording.as_deref_mut());
            } else {
                batch.script(base, source, module, external, recording.as_deref_mut());
            }
        }
        r.scripts.clear();
        (errors, count, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CLASSIC_BYTES, Document, SCRIPT_BYTES};
    use super::*;
    use alloc::format;
    use orbita_js::{BUNDLE_BYTES, MESSAGE_BYTES};

    const PAGE: &str = "https://example.test/";

    fn admit(
        html: &str,
        response: impl Fn(&str) -> Option<String>,
    ) -> (Batch, u32, usize, ScriptBytes) {
        let doc = Document::html(html, false).unwrap();
        let mut r = Resources::default();
        for node in &doc.tree.nodes {
            if let Some(src) = node.attr("src")
                && let Some(code) = response(src)
            {
                r.scripts.insert(node.key, (src.into(), code));
            }
        }
        queue(&doc, &mut r)
    }

    fn queue(doc: &Document, r: &mut Resources) -> (Batch, u32, usize, ScriptBytes) {
        let page = Page {
            stores: &mut Default::default(),
            doc,
            layout: &Default::default(),
            url: PAGE,
            lang: Default::default(),
            region: "US",
            scroll: 0.,
            zoom: 100,
        };
        let mut batch = Batch::default();
        let (errors, count, bytes) = page.scripts(r, &mut batch, PAGE, None);
        assert!(r.scripts.is_empty());
        (batch, errors, count, bytes)
    }

    #[test]
    fn classic_tickets_are_bound_to_delivered_elements_and_keep_the_same_event_limit() {
        let mut html = "<script>init()</script>".repeat(17);
        const EXTERNAL: usize = 112;
        for i in 0..(EXTERNAL + MAX_SCRIPTS + 1) {
            html.push_str(&format!("<script src=chunk-{i}.js></script>"));
        }
        for failed in [0, 1] {
            let mut doc = Document::parse_html(&html, true, true, None).unwrap();
            let mut r = Resources::default();
            r.scan(&mut doc, PAGE, Default::default());
            assert_eq!(r.admission_counts(), (EXTERNAL, 0));
            for i in 0..EXTERNAL {
                let status = if i < EXTERNAL - failed { 200 } else { 404 };
                r.respond_script(&mut doc, "text/javascript", status, 1);
            }
            assert!(!r.blocking());
            let (batch, errors, count, bytes) = queue(&doc, &mut r);
            // Even a failed extra request cannot lend its slot to the
            // seventeenth inline script, or replenish the import budget.
            assert_eq!((errors, count), (1, MAX_SCRIPTS));
            assert_eq!(r.import_limit(), 16);
            assert_eq!(bytes.classic, EXTERNAL - failed);
            assert_eq!(bytes.ordinary, "init()".len() * 16);
            #[cfg(feature = "web-timing")]
            {
                let costs = batch.cost.errors;
                assert_eq!(costs.missing, [33, 0, 0, 0, failed as u32, 0, 0]);
                assert_eq!(costs.unavailable, costs.missing.iter().sum::<u32>());
            }
            assert_eq!(
                batch
                    .initial_messages()
                    .filter(|s| s.starts_with("[7,"))
                    .count(),
                MAX_SCRIPTS
            );
            assert_eq!(
                batch.initial_messages().count(),
                3 * (EXTERNAL + 16 - failed) + MAX_SCRIPTS
            );
        }
    }

    #[test]
    fn large_classic_page_keeps_external_and_inline_order_across_both_reserves() {
        let mut html = String::new();
        for i in 0..109 {
            if i % 9 == 0 && i < 108 {
                html.push_str("<script>init()</script>");
            }
            html.push_str(&format!("<script src=part-{i}.js></script>"));
        }
        let mut doc = Document::parse_html(&html, true, true, None).unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, Default::default());
        assert_eq!(r.admission_counts(), (109, 0));
        for _ in 0..109 {
            r.respond_script(&mut doc, "application/x-javascript", 200, 1);
        }
        let (batch, errors, count, bytes) = queue(&doc, &mut r);
        assert_eq!((errors, count, bytes.classic), (0, 28, 109));
        assert_eq!(bytes.ordinary, "init()".len() * 12);
        let mut steps = batch.initial_messages();
        for i in 0..109 {
            if i % 9 == 0 && i < 108 {
                assert_eq!(steps.nth(2), Some("init()"));
            }
            assert!(steps.next().unwrap().ends_with(",false,true]"));
            assert_eq!(steps.next().unwrap(), format!("{PAGE}part-{i}.js"));
            assert_eq!(steps.next(), Some(" "));
        }
        assert!(steps.next().is_none());
        #[cfg(feature = "web-timing")]
        assert_eq!(batch.cost.errors.missing, [0; 7]);
    }

    #[cfg(feature = "web-timing")]
    #[test]
    fn missing_sources_are_attributed_once_per_initial_script_only() {
        let html = "<script src=ok.js></script>\
            <script src=rate.js></script><script src=mime.js></script>\
            <script src=wrong.js integrity='sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0='></script>\
            <script src=offline.js></script><script src=''></script>\
            <script src=file:///local></script><script src=invalid.js integrity=invalid></script>\
            <script nomodule src=legacy.js></script><link rel=modulepreload href=child.js>\
            <img src=picture.png>";
        let mut doc = Document::parse_html(html, true, true, None).unwrap();
        let mut r = Resources::default();
        r.scan(&mut doc, PAGE, Default::default());
        for (mime, status) in [
            ("text/javascript", 200),
            ("text/javascript", 429),
            ("text/html", 200),
            ("text/javascript", 200),
        ] {
            r.respond_script(&mut doc, mime, status, 1);
        }
        r.poll(&mut crate::system::NullSystem, &mut doc, PAGE);
        assert!(!r.busy());
        assert_eq!(r.asset_counts()[8], 3);
        let (batch, errors, _, _) = queue(&doc, &mut r);
        assert_eq!(errors, 0);
        assert_eq!(batch.cost.errors.missing, [0, 1, 2, 1, 1, 1, 1]);
        assert_eq!(batch.cost.errors.unavailable, 7);
        assert_eq!(batch.initial_messages().count(), 3 + 7);
    }

    #[test]
    fn parser_scripts_precede_deferred_classics_and_modules_in_tree_order() {
        let (batch, errors, count, _) = admit(
            "<script type=module>inlineModule()</script><script defer src=first></script>\
             <script async defer src=fast></script><script src=classic></script>\
             <script defer>inlineClassic()</script><script type=module src=file></script>\
             <script type=module async>asyncModule()</script>\
             <script type=module async src=immediate></script><script defer src=last></script>",
            |src| Some(format!("{src}()")),
        );
        assert_eq!((errors, count), (0, 4));
        let mut steps = batch.initial_messages();
        for (i, (source, flags)) in [
            ("fast()", ",false,true]"),
            ("classic()", ",false,true]"),
            ("inlineClassic()", ",false,false]"),
            ("asyncModule()", ",true,false]"),
            ("immediate()", ",true,true]"),
            ("inlineModule()", ",true,false]"),
            ("first()", ",false,true]"),
            ("file()", ",true,true]"),
            ("last()", ",false,true]"),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 5 {
                assert_eq!(steps.next(), Some("[1,0]"));
            }
            assert!(steps.next().unwrap().ends_with(flags));
            assert_eq!(steps.nth(1), Some(source));
        }
        assert!(steps.next().is_none());
    }

    #[test]
    fn inline_classics_use_spare_slots_without_displacing_later_files() {
        let mut html = "<script>init()</script>".repeat(CLASSIC_TAGS + MAX_SCRIPTS - 2);
        html.push_str(
            "<script>overflow()</script><script src=a.js></script><script src=a.js></script>",
        );
        let (batch, errors, count, bytes) = admit(&html, |_| Some("run()".into()));
        assert_eq!((errors, count), (1, MAX_SCRIPTS));
        assert_eq!(bytes.classic, 2 * "run()".len());
        assert_eq!(
            bytes.ordinary,
            (CLASSIC_TAGS + MAX_SCRIPTS - 2) * "init()".len()
        );
        let code: Vec<_> = batch
            .initial_messages()
            .filter(|s| s.ends_with("()"))
            .collect();
        assert_eq!(code.len(), CLASSIC_TAGS + MAX_SCRIPTS);
        assert!(!code.contains(&"overflow()"));
        assert_eq!(&code[code.len() - 2..], ["run()", "run()"]);
    }

    #[test]
    fn missing_sources_preserve_event_order_and_have_a_separate_bound() {
        let html = format!(
            "<script>first()</script><script src=gone></script>\
             <script src=empty></script><script type=application/json>data()</script>\
             <script nomodule src=skip></script>{}{}{}<script>last()</script>",
            "<script src=part></script>".repeat(46),
            "<script src=gone></script>".repeat(61),
            "<script>next()</script>".repeat(10),
        );
        let (batch, errors, count, _) = admit(&html, |src| match src {
            "part" => Some("part()".into()),
            "empty" => Some(String::new()),
            _ => None,
        });
        assert_eq!((errors, count), (0, 59 - CLASSIC_TAGS));
        let steps: Vec<_> = batch.initial_messages().collect();
        assert_eq!(steps[2], "first()");
        assert!(steps[3].starts_with("[7,"));
        assert!(steps[4].ends_with(",false,true]"));
        assert_eq!(steps[5..7], ["empty", ""]);
        assert_eq!(
            steps.iter().filter(|s| s.starts_with("[7,")).count(),
            MAX_SCRIPTS
        );
        assert_eq!(steps.len(), 3 * 59 + MAX_SCRIPTS);
        assert_eq!(steps.last(), Some(&"last()"));
        #[cfg(feature = "web-timing")]
        assert_eq!(batch.cost.errors.unavailable, 62);
    }

    #[test]
    fn parser_classics_use_only_ordinary_bytes_and_refusals_are_atomic() {
        let html = format!(
            "<script>{}</script><script>22</script><script>3</script>",
            "1".repeat(SCRIPT_BYTES - 1),
        );
        let (batch, errors, count, bytes) = admit(&html, |_| None);
        assert_eq!((errors, count), (1, 0));
        assert_eq!((bytes.ordinary, bytes.classic), (SCRIPT_BYTES, 0));
        assert_eq!(batch.largest_source(), SCRIPT_BYTES - 1);
        assert_eq!(batch.initial_messages().last(), Some("3"));
        #[cfg(feature = "web-timing")]
        assert_eq!(batch.cost.errors.byte_limit, 1);
    }

    #[test]
    fn a_single_inline_or_external_classic_still_has_a_hard_limit() {
        let html = format!(
            "<script>{}</script><script src=big></script><script>ok()</script>",
            "1".repeat(SCRIPT_BYTES + 1),
        );
        let (batch, errors, count, bytes) = admit(&html, |_| Some("2".repeat(BUNDLE_BYTES + 1)));
        assert_eq!((errors, count), (2, 0));
        assert_eq!((bytes.ordinary, bytes.classic), ("ok()".len(), 0));
        assert_eq!(batch.largest_source(), "ok()".len());
    }

    #[test]
    fn large_inline_cannot_take_bytes_required_by_downloaded_scripts() {
        let html = format!(
            "<script>{}</script><script src=a></script><script src=b></script>",
            "1".repeat(SCRIPT_BYTES),
        );
        let (batch, errors, _, bytes) = admit(&html, |src| {
            let len = if src == "a" {
                BUNDLE_BYTES
            } else {
                CLASSIC_BYTES - BUNDLE_BYTES + 1
            };
            Some("x".repeat(len))
        });
        assert_eq!(errors, 1);
        assert_eq!((bytes.ordinary, bytes.classic), (1, CLASSIC_BYTES));
        assert_eq!(batch.largest_source(), BUNDLE_BYTES);
        assert_eq!(batch.initial_messages().count(), 6);
    }

    #[test]
    fn modules_keep_the_normal_message_and_tag_limits() {
        let html = format!(
            "<script type=module>{}</script>{}<script>ok()</script>",
            "1".repeat(MESSAGE_BYTES + 1),
            "<script type=module>0</script>".repeat(MAX_SCRIPTS + 1),
        );
        let (batch, errors, count, bytes) = admit(&html, |_| None);
        assert_eq!((errors, count), (2, MAX_SCRIPTS));
        assert_eq!(
            (bytes.ordinary, bytes.classic),
            (MAX_SCRIPTS + "ok()".len(), 0)
        );
        let mut steps = batch.initial_messages();
        assert_eq!(steps.nth(2), Some("ok()"));
        assert_eq!(steps.next(), Some("[1,0]"));
        assert_eq!(steps.filter(|s| *s == "0").count(), MAX_SCRIPTS);
    }
}
