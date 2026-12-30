//! Document-local late scripts. Every scheduled element owns one terminal
//! result. Pending ordered scripts never stall a ready asynchronous chunk.
use super::{Batch, MAX_SCRIPTS, Resources, Session, Tree};
use alloc::{
    collections::{BTreeSet, VecDeque},
    format,
    string::String,
    vec::Vec,
};

enum Body {
    Inline { base: String, code: String },
    Remote,
    Denied,
}
struct Task {
    key: u32,
    module: bool,
    ordered: bool,
    source: Body,
}
// Counts only. Dynamic element admission and completed V8 batches
// are different milestones. The latter also cover late parser async.
#[cfg(feature = "web-timing")]
#[derive(Default)]
struct Late {
    full_batches: u32,
    shared: u32,
    request: u32,
    inline: u32,
    body: u32,
    prepared: u32,
    submitted: u32,
    dom_errors: u32,
    exceptions: u32,
    // One reply can complete several sources or an event-only step.
    // Keep bounded first/last markers, not a history of page input.
    replies: u32,
    first: [u32; 6],
    last: [u32; 6],
    sources: [u32; 8],
    #[cfg(feature = "web-request-profile")]
    first_exception: Option<[u32; 18]>,
}

#[derive(Default)]
pub(super) struct Dynamic {
    #[cfg(feature = "web-timing")]
    late: Late,
    started: BTreeSet<u32>,
    tasks: VecDeque<Task>,
}

impl Dynamic {
    fn ready(&self, r: &Resources) -> Option<usize> {
        let mut waiting = false;
        for (i, job) in self.tasks.iter().enumerate() {
            if waiting && job.ordered {
                continue;
            }
            if matches!(job.source, Body::Remote) && r.script_pending(job.key) {
                waiting |= job.ordered;
                continue;
            }
            return Some(i);
        }
        None
    }
}

impl Session {
    #[cfg(feature = "web-timing")]
    pub(super) fn record_late_reply(
        &mut self,
        errors: super::ScriptErrors,
        sources: Option<[u16; 7]>,
        nodes: u32,
    ) {
        if self.native && !self.initial {
            let n = &mut self.dynamic.late;
            n.replies = n.replies.saturating_add(1);
            if errors.dom_errors != 0 || errors.v8_exceptions != 0 {
                n.last = [
                    n.replies,
                    n.submitted,
                    errors.submitted,
                    nodes,
                    errors.dom_errors,
                    errors.v8_exceptions,
                ];
                if n.first[0] == 0 {
                    n.first = n.last;
                }
                if let Some(sources) = sources {
                    for (total, count) in n.sources.iter_mut().zip(sources) {
                        *total = total.saturating_add(u32::from(count));
                    }
                } else {
                    // Missing, oversized or pre-diagnostic reply.
                    n.sources[7] = n.sources[7].saturating_add(errors.dom_errors);
                }
            }
            // Each trailer describes one completed batch. Never combine a
            // clue with another batch or fill in a missing first trailer.
            #[cfg(feature = "web-request-profile")]
            if n.exceptions == 0 && errors.v8_exceptions != 0
                && let Some(kinds) = errors.exception_kinds
                && let Some(mask) = errors.reference_globals
                && let Some((codes, sources)) = errors.api_clues
            {
                let mut row = [0; 18];
                row[..3].copy_from_slice(&[n.replies, n.submitted, errors.submitted]);
                row[3..10].copy_from_slice(&kinds);
                row[10..12].copy_from_slice(&[mask as u32, (mask >> 32) as u32]);
                row[12..14].copy_from_slice(&codes);
                row[14..16].copy_from_slice(&sources.map(u32::from));
                if let Some((code, source)) = errors.late_throw {
                    row[16] = code;
                    row[17] = u32::from(source);
                }
                n.first_exception = Some(row);
            }
            n.submitted = n.submitted.saturating_add(errors.submitted);
            n.dom_errors = n.dom_errors.saturating_add(errors.dom_errors);
            n.exceptions = n.exceptions.saturating_add(errors.v8_exceptions);
        }
    }

    #[cfg(feature = "web-request-profile")]
    pub(in crate::apps::browser) fn late_exception_counts(&self) -> Option<[u32; 18]> {
        if !self.native || self.initial {
            return None;
        }
        self.dynamic.late.first_exception
    }

    #[cfg(feature = "web-timing")]
    pub(in crate::apps::browser) fn late_dom_counts(&self) -> Option<[u32; 20]> {
        let n = &self.dynamic.late;
        if !(self.native && !self.initial && n.first[0] != 0) {
            return None;
        }
        let mut out = [0; 20];
        out[..6].copy_from_slice(&n.first);
        out[6..12].copy_from_slice(&n.last);
        out[12..].copy_from_slice(&n.sources);
        Some(out)
    }

    #[cfg(feature = "web-timing")]
    pub(in crate::apps::browser) fn late_v8_counts(&self) -> Option<[u32; 10]> {
        let n = &self.dynamic.late;
        (self.native && !self.initial).then_some([
            self.dynamic.started.len() as u32,
            n.full_batches,
            n.shared,
            n.request,
            n.inline,
            n.body,
            n.prepared,
            n.submitted,
            n.dom_errors,
            n.exceptions,
        ])
    }

    pub(in crate::apps::browser) fn prepare_scripts(
        &mut self,
        r: &mut Resources,
        tree: &Tree,
        url: &str,
        items: Vec<(u32, bool)>,
    ) {
        if !self.enabled || items.is_empty() {
            return;
        }
        let base = tree.base(url);
        for (key, asynchronous) in items {
            if self.dynamic.started.len() >= MAX_SCRIPTS {
                #[cfg(feature = "web-timing")]
                {
                    let n = &mut self.dynamic.late;
                    n.full_batches = n.full_batches.saturating_add(1);
                }
                self.errors = self.errors.saturating_add(1);
                return;
            }
            let Some(i) = tree.index(key) else {
                continue;
            };
            let n = &tree.nodes[i];
            if !n.script()
                || n.has("nomodule")
                || r.parser_async(key)
                || !self.dynamic.started.insert(key)
            {
                continue;
            }
            let module = n.get("type").trim().eq_ignore_ascii_case("module");
            let external = n.has("src");
            // Once ordinary network slots run out the broker charges
            // each accepted external classic a separate late ticket.
            // Like a parser ticket, it covers this element's execution
            // only. Inline scripts and modules still need a shared slot.
            let dedicated = external && !module && r.uses_late_reserve();
            let limited = !dedicated && self.script_count >= MAX_SCRIPTS;
            let source = if limited {
                Body::Denied
            } else {
                self.script_count += usize::from(!dedicated);
                if external {
                    if r.queue_script(&base, n) {
                        Body::Remote
                    } else {
                        Body::Denied
                    }
                } else if !n.text.trim().is_empty() && self.script_bytes.charge(n.text.len(), false)
                {
                    Body::Inline {
                        base: String::from(base.as_ref()),
                        code: n.text.clone(),
                    }
                } else {
                    Body::Denied
                }
            };
            #[cfg(feature = "web-timing")]
            if matches!(source, Body::Denied) {
                let n = &mut self.dynamic.late;
                if limited {
                    n.shared += 1;
                } else if external {
                    n.request += 1;
                } else {
                    n.inline += 1;
                }
            }
            self.dynamic.tasks.push_back(Task {
                key,
                module,
                ordered: (external || module) && !asynchronous,
                source,
            });
        }
    }
    pub(super) fn next_script(&mut self, r: &mut Resources, tree: &Tree) -> Option<Batch> {
        while let Some(index) = self.dynamic.ready(r) {
            let Task {
                key,
                module,
                source,
                ..
            } = self.dynamic.tasks.remove(index)?;
            let element = tree.index(key).map(|i| &tree.nodes[i]);
            let external = matches!(source, Body::Remote);
            let current = !external || r.settle_script(key, element);
            let Some(element) = element else {
                r.scripts.remove(&key);
                continue;
            };
            let accepted = current
                && element.script()
                && !element.has("nomodule")
                && (!external || !element.get("src").trim().is_empty())
                && module == element.get("type").trim().eq_ignore_ascii_case("module");
            #[cfg(feature = "web-timing")]
            let denied = matches!(source, Body::Denied);
            let data = match source {
                Body::Inline { base, code } => Some((base, code)),
                Body::Remote => r.scripts.remove(&key),
                Body::Denied => None,
            };
            let mut batch = Batch::default();
            // Inline code was charged when copied into the queue. Charge
            // downloaded code only after checking the current element.
            if let Some((base, code)) = data
                && accepted
                && (!external || self.script_bytes.charge(code.len(), !module))
            {
                #[cfg(feature = "web-timing")]
                {
                    self.dynamic.late.prepared += 1;
                }
                batch.begin_script(key, module, external);
                batch.script(base, code, module, external, self.recording.as_deref_mut());
            } else {
                #[cfg(feature = "web-timing")]
                if !denied {
                    self.dynamic.late.body += 1;
                }
                self.errors = self.errors.saturating_add(1);
                batch.script_error(key);
            }
            return Some(batch);
        }
        None
    }
}
impl Batch {
    pub(super) fn begin_script(&mut self, key: u32, module: bool, external: bool) {
        self.setup(format!("[1,{key},{module},{external}]"));
    }
    pub(super) fn script_error(&mut self, key: u32) {
        self.setup(format!("[7,{key}]"));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CLASSIC_BYTES, Document, Page, SCRIPT_BYTES, ScriptBytes};
    use super::*;
    use orbita_js::{BUNDLE_BYTES, MESSAGE_BYTES};

    const PAGE: &str = "https://site.test/";

    fn added(doc: &Document, skip: usize) -> Vec<(u32, bool)> {
        doc.tree
            .nodes
            .iter()
            .filter(|n| n.script())
            .skip(skip)
            .map(|n| (n.key, false))
            .collect()
    }

    fn sources(session: &mut Session, r: &mut Resources, doc: &Document) -> Vec<usize> {
        core::iter::from_fn(|| session.next_script(r, &doc.tree))
            .map(|batch| batch.largest_source())
            .collect()
    }

    #[test]
    fn late_scripts_preserve_the_old_deadline_until_a_page_turn() {
        let mut s = Session::default();
        let mut r = Resources::default();
        s.schedule_wakeup(Some(16));
        for i in 1..=4 {
            s.now = u64::from(i) * 6;
            s.late_since_cycle = i;
            s.schedule_wakeup(Some(16));
            assert_eq!(s.deadline, Some(16));
            assert_eq!(s.page_turn_due(&r), i == 4);
        }
        s.schedule_wakeup(None);
        assert_eq!(s.deadline, None);
        assert!(!s.page_turn_due(&r));
        s.late_since_cycle = 1;
        r.source_reply = Some([1, 1, 0, 0, 0, 0]);
        assert!(s.page_turn_due(&r));
        s.late_since_cycle = 0;
        assert!(!s.page_turn_due(&r));
        s.schedule_wakeup(Some(16));
        assert_eq!(s.deadline, Some(40));
    }

    #[test]
    fn negotiated_classic_pool_covers_late_chunks_and_preserves_inline_room() {
        const START: &str =
            "<script>0</script><script src='a.js'></script><script src='b.js'></script>";
        for (before, chunk, large) in [(6_026_947, orbita_web::WIDE_CLASSIC_SCRIPT_BYTES, false),
                                       (5_387_327, orbita_web::LARGE_CLASSIC_SCRIPT_BYTES, true)] {
            exercise(START, before, chunk, large);
        }
    }

    fn exercise(start: &str, before: usize, chunk: usize, large: bool) {
        let pool = if large { 18 << 20 } else { 14 << 20 };
        let last = pool - before - chunk;
        let mut initial = Document::html(start, true).unwrap();
        let mut r = Resources::default();
        r.select_script_budget(|| (true, large));
        r.scan(&mut initial, PAGE, Default::default());
        for size in [before / 2, before - before / 2] {
            r.respond_script(&mut initial, "text/javascript", 200, size);
        }
        let page = Page {
            stores: &mut Default::default(),
            doc: &initial,
            layout: &Default::default(),
            url: PAGE,
            lang: Default::default(),
            region: "US",
            scroll: 0.,
            zoom: 100,
        };
        let mut session = Session::default();
        session.configure(&initial, true);
        (
            session.errors,
            session.script_count,
            session.script_bytes,
            session.asynchronous,
        ) = page.scripts(&mut r, &mut Batch::default(), PAGE, None);
        assert_eq!(session.script_bytes.classic, before);
        assert_eq!(session.script_bytes.ordinary, 1);
        let html = format!(
            "{start}<script src='c.js'></script><script src='d.js'></script><script src='e.js'></script>"
        );
        let mut doc = Document::html(&html, true).unwrap();
        r.scan(&mut doc, PAGE, Default::default());
        session.prepare_scripts(&mut r, &doc.tree, PAGE, added(&doc, 3));
        for size in [chunk, last, 1] {
            r.respond_script(&mut doc, "application/javascript", 200, size);
        }
        assert_eq!((r.failures, r.scripts.len()), (1, 2));
        assert_eq!(sources(&mut session, &mut r, &doc), [chunk, last, 0]);
        let bytes = &mut session.script_bytes;
        assert_eq!((bytes.classic, bytes.ordinary), (pool, 1));
        assert!(!bytes.charge(1, true));
        assert!(!bytes.charge(MESSAGE_BYTES + 1, false));
        assert!(bytes.charge_source(SCRIPT_BYTES - 1, false));
        assert!(!bytes.charge_source(1, false));
    }

    #[test]
    fn late_classic_uses_only_the_reserve_left_by_the_initial_batch() {
        const START: &str = "<script>0</script><script src='start.js'></script>";
        let mut initial = Document::html(START, true).unwrap();
        let mut r = Resources::default();
        r.scan(&mut initial, PAGE, Default::default());
        r.respond_script(&mut initial, "text/javascript", 200, BUNDLE_BYTES);
        let page = Page {
            stores: &mut Default::default(),
            doc: &initial,
            layout: &Default::default(),
            url: PAGE,
            lang: Default::default(),
            region: "US",
            scroll: 0.,
            zoom: 100,
        };
        let mut session = Session::default();
        session.configure(&initial, true);
        (
            session.errors,
            session.script_count,
            session.script_bytes,
            session.asynchronous,
        ) = page.scripts(&mut r, &mut Batch::default(), PAGE, None);
        // Both initial classics fit the dedicated slots.
        assert_eq!((session.errors, session.script_count), (0, 0));

        let html =
            format!("{START}<script src='chunk.js'></script><script src='extra.js'></script>");
        let mut doc = Document::html(&html, true).unwrap();
        r.scan(&mut doc, PAGE, Default::default());
        session.prepare_scripts(&mut r, &doc.tree, PAGE, added(&doc, 2));
        // The network can accept one more byte than execution can: the
        // initial inline script has already spent that byte.
        let chunk = CLASSIC_BYTES + SCRIPT_BYTES - BUNDLE_BYTES - 1;
        assert!(chunk > SCRIPT_BYTES);
        r.respond_script(&mut doc, "text/javascript", 200, chunk);
        r.respond_script(&mut doc, "text/javascript", 200, 1);
        assert_eq!((r.failures, r.scripts.len()), (0, 2));
        assert_eq!(sources(&mut session, &mut r, &doc), [chunk, 0]);
        assert_eq!((session.errors, session.script_count), (1, 2));
        assert!(r.scripts.is_empty());
    }

    #[test]
    fn late_module_inline_and_stale_sources_cannot_use_the_classic_reserve() {
        let mut doc = Document::html(
            "<script type=module src='part.js'></script><script>0</script>
             <script src='stale.js'></script><script src='live.js'></script>",
            true,
        )
        .unwrap();
        let mut r = Resources::default();
        let mut session = Session::default();
        session.configure(&doc, true);
        session.script_bytes.ordinary = SCRIPT_BYTES;
        let items = added(&doc, 0);
        let stale = doc.tree.index(items[2].0).unwrap();
        session.prepare_scripts(&mut r, &doc.tree, PAGE, items);
        for _ in 0..3 {
            r.respond_script(&mut doc, "text/javascript", 200, 1);
        }
        assert_eq!(r.scripts.len(), 3);
        doc.tree.nodes[stale].attrs.clear();
        assert_eq!(sources(&mut session, &mut r, &doc), [0, 0, 0, 1]);
        assert_eq!(session.errors, 3);
        assert_eq!(session.script_bytes.classic, 1);
        assert!(r.scripts.is_empty());
    }

    #[test]
    fn ordinary_download_cannot_escape_the_shared_execution_limit() {
        let doc = Document::html("<script src=ordinary.js></script>", true).unwrap();
        let mut r = Resources::default();
        let mut session = Session::default();
        session.configure(&doc, true);
        session.script_count = MAX_SCRIPTS;
        session.prepare_scripts(&mut r, &doc.tree, PAGE, added(&doc, 0));
        assert_eq!(r.admission_counts(), (0, 0));
        assert_eq!(sources(&mut session, &mut r, &doc), [0]);
        assert_eq!(session.errors, 1);
    }

    #[cfg(feature = "web-timing")]
    #[test]
    fn late_counters_separate_rejections_from_completed_v8_steps() {
        let mut doc = Document::html(
            "<script src=file:///private></script><script></script>
             <script src=missing.js></script><script src=loaded.js></script>",
            true,
        )
        .unwrap();
        let mut r = Resources::default();
        let mut session = Session::default();
        session.configure(&doc, true);
        let errors = super::super::ScriptErrors {
            submitted: 2,
            dom_errors: 3,
            v8_exceptions: 1,
            ..Default::default()
        };
        session.native = true;
        session.record_late_reply(errors, None, 7);
        assert_eq!(session.late_v8_counts(), None);
        assert_eq!(session.late_dom_counts(), None);
        session.initial = false;
        session.prepare_scripts(&mut r, &doc.tree, PAGE, added(&doc, 0));
        r.respond_script(&mut doc, "text/javascript", 404, 1);
        r.respond_script(&mut doc, "text/javascript", 200, 2);
        assert_eq!(sources(&mut session, &mut r, &doc), [0, 0, 0, 2]);
        assert_eq!(
            session.late_v8_counts(),
            Some([4, 0, 0, 1, 1, 1, 1, 0, 0, 0])
        );
        session.record_late_reply(Default::default(), None, 11);
        assert_eq!(session.late_dom_counts(), None);
        let complete = super::super::ScriptErrors {
            exception_kinds: Some([0, 0, 1, 0, 0, 0, 0]),
            reference_globals: Some(1u64 << 34),
            api_clues: Some(([0x11000, 0], [2, 0])),
            ..errors
        };
        session.record_late_reply(complete, Some([1, 0, 2, 0, 0, 0, 0]), 12);
        session.record_late_reply(errors, None, 22);
        #[cfg(feature = "web-request-profile")]
        assert_eq!(
            session.late_exception_counts(),
            Some([2, 0, 2, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0x11000, 0, 2, 0, 0, 0])
        );
        assert_eq!(
            session.late_dom_counts(),
            Some([2, 0, 2, 12, 3, 1, 3, 2, 2, 22, 3, 1, 1, 0, 2, 0, 0, 0, 0, 3,])
        );
        assert_eq!(
            session.late_v8_counts(),
            Some([4, 0, 0, 1, 1, 1, 1, 4, 6, 2])
        );
        session.native = false;
        assert_eq!(session.late_v8_counts(), None);
        assert_eq!(session.late_dom_counts(), None);
    }

    #[test]
    fn ordinary_inputs_cannot_borrow_classic_bytes_and_rejections_are_atomic() {
        let mut bytes = ScriptBytes::default();
        assert!(!bytes.charge(BUNDLE_BYTES + 1, true));
        assert!(!bytes.charge(MESSAGE_BYTES + 1, false));
        for _ in 0..SCRIPT_BYTES / MESSAGE_BYTES {
            assert!(bytes.charge(MESSAGE_BYTES, false));
        }
        assert!(!bytes.charge(1, false));
        assert!(bytes.charge(BUNDLE_BYTES, true));
        let rest = CLASSIC_BYTES - BUNDLE_BYTES;
        assert!(!bytes.charge(rest + 1, true));
        assert!(bytes.charge(rest, true));
        assert!(!bytes.charge(1, true));
    }
}
