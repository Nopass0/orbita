//! Document-local late scripts. Every scheduled element owns one terminal
//! result. Pending ordered scripts never stall a ready asynchronous chunk.
use super::{Batch, MAX_SCRIPTS, Page, Resources, SCRIPT_BYTES, Session, Tree};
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
            if !n.script() || n.has("nomodule") || !self.dynamic.started.insert(key) {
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
                } else if !n.text.trim().is_empty()
                    && n.text.len() <= orbita_js::MESSAGE_BYTES
                    && self.script_bytes + n.text.len() <= SCRIPT_BYTES
                {
                    self.script_bytes += n.text.len();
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
    pub(super) fn next_script(&mut self, r: &mut Resources, p: &Page) -> Option<Batch> {
        while let Some(index) = self.dynamic.ready(r) {
            let Task {
                key,
                module,
                source,
                ..
            } = self.dynamic.tasks.remove(index)?;
            let Some(i) = p.doc.tree.index(key) else {
                r.scripts.remove(&key);
                continue;
            };
            let element = &p.doc.tree.nodes[i];
            let external = matches!(source, Body::Remote);
            let accepted = element.script()
                && !element.has("nomodule")
                && module == element.get("type").trim().eq_ignore_ascii_case("module");
            let data = match source {
                Body::Inline { base, code } => Some((base, code)),
                Body::Remote => r.scripts.remove(&key).filter(|(_, text)| {
                    if self.script_bytes + text.len() > SCRIPT_BYTES {
                        return false;
                    }
                    self.script_bytes += text.len();
                    true
                }),
                Body::Denied => None,
            };
            let mut batch = Batch::default();
            if let Some((base, code)) = data.filter(|_| accepted) {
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
