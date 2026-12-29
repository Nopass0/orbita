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
#[derive(Default)]
pub(super) struct Dynamic {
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
            let source = if self.script_count >= MAX_SCRIPTS {
                Body::Denied
            } else {
                self.script_count += 1;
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
            let Some(i) = tree.index(key) else {
                r.scripts.remove(&key);
                continue;
            };
            let element = &tree.nodes[i];
            let external = matches!(source, Body::Remote);
            let accepted = element.script()
                && !element.has("nomodule")
                && (!external || !element.get("src").trim().is_empty())
                && module == element.get("type").trim().eq_ignore_ascii_case("module");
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
                batch.begin_script(key, module, external);
                batch.script(base, code, module, external, self.recording.as_deref_mut());
            } else {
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
    fn wide_document_shares_fourteen_mib_with_late_chunks_and_preserves_inline_room() {
        const START: &str =
            "<script>0</script><script src='a.js'></script><script src='b.js'></script>";
        for (before, chunk, large) in [(6_026_947, orbita_web::WIDE_CLASSIC_SCRIPT_BYTES, false),
                                       (1_636_947, orbita_web::LARGE_CLASSIC_SCRIPT_BYTES, true)] {
            exercise(START, before, chunk, large);
        }
    }

    fn exercise(start: &str, before: usize, chunk: usize, large: bool) {
        let last = (14 << 20) - before - chunk;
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
        assert_eq!((bytes.classic, bytes.ordinary), (14 << 20, 1));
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
