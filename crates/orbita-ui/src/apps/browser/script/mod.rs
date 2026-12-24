//! Script batches and event dispatch for one page. The realm can only
//! exchange value messages. It has no SystemPort, native DOM pointers or UI.
mod engine;
mod media;
mod message;
#[cfg(test)]
mod tests;

use super::{
    Document, Layout, SystemPort, document::Kind, dom::Tree, resources::Resources, worker::Work,
};
use alloc::{boxed::Box, collections::VecDeque, format, string::String, vec::Vec};
use core::task::Poll;
use engine::{Batch, Engine, Lease, State};
use orbita_abi::appearance::Language;

const MAX_SCRIPTS: usize = 32;
const SCRIPT_BYTES: usize = 2 * 1024 * 1024;
const MAX_EVENTS: usize = 32;
const MAX_RECTS: usize = 768;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    Entropy,
    Capacity,
    Timeout,
    Message,
    Engine,
}

pub(super) enum Fetch {
    Request {
        id: u32,
        path: String,
        body: Option<orbita_web::Post>,
    },
    Abort(u32),
}

pub(super) struct Change {
    pub tree: Option<Tree>,
    pub media: Vec<media::Control>,
    pub values: Vec<(u32, String, bool)>,
    pub fetch: Vec<Fetch>,
    pub delay: Option<u32>,
    pub prevented: bool,
    pub redirect: Option<String>,
    pub routes: Vec<super::history::Route>,
    pub focus: Option<u32>,
    pub scroll: Option<u32>,
    watch_geometry: bool,
    watch_scroll: bool,
    pub errors: u32,
}

/// This field is supplied by native hit-testing only. A forged reply cannot
/// synthesize a click, submit a form, or select an arbitrary system action.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum DefaultAction {
    #[default]
    None,
    Click(u32),
    Submit {
        form: u32,
        submitter: u32,
    },
}

#[derive(Default)]
pub(super) struct Event {
    pub kind: &'static str,
    pub target: u32,
    pub value: Option<String>,
    pub checked: Option<bool>,
    pub position: [i32; 2],
    pub action: DefaultAction,
}

pub(super) struct Page<'a> {
    pub doc: &'a Document,
    pub layout: &'a Layout,
    pub url: &'a str,
    pub lang: Language,
    pub scroll: f32,
    pub zoom: u16,
}

// Keep scroll and layout at the tail. A page without observers does not
// receive a new script task for every pixel of a touch scroll.
type View = (
    u16,
    u16,
    bool,
    bool,
    bool,
    &'static str,
    u16,
    u32,
    u32,
    u32,
    bool,
);
impl Page<'_> {
    fn view(&self) -> View {
        let v = self.doc.view;
        (
            v.width as u16,
            v.height as u16,
            v.dark,
            v.coarse,
            v.reduced_motion,
            self.lang.key(),
            (v.ratio * 100.) as u16,
            (self.scroll * 100. / f32::from(self.zoom)) as u32,
            self.doc.geometry_revision,
            (self.layout.height * 100. / f32::from(self.zoom)) as u32,
            cfg!(any(not(target_os = "uefi"), target_feature = "sse2")),
        )
    }
    fn rects(&self) -> Vec<(u32, [i32; 8])> {
        let scale = 100. / f32::from(self.zoom);
        self.doc
            .boxes
            .iter()
            .zip(&self.layout.boxes)
            .filter(|(b, _)| !matches!(b.kind, Kind::Lines { .. }))
            .take(MAX_RECTS)
            .map(|(b, geo)| {
                let r = geo.bounds;
                let c = geo.content;
                let bounds = [
                    r.x,
                    r.y - self.scroll,
                    r.w,
                    r.h,
                    c.x - r.x,
                    c.y - r.y,
                    c.w,
                    c.h,
                ]
                .map(|n| (n * scale) as i32);
                (self.doc.tree.nodes[b.node].key, bounds)
            })
            .collect()
    }
    fn scripts(&self, r: &mut Resources, batch: &mut Batch, url: &str) -> (u32, usize, usize) {
        let (mut bytes, mut count, mut errors) = (0, 0, 0);
        for n in self
            .doc
            .tree
            .nodes
            .iter()
            .filter(|n| n.script() && !n.has("nomodule"))
        {
            let external = n.has("src");
            if !external && n.text.trim().is_empty() {
                continue;
            }
            let len = if external {
                r.scripts.get(&n.key).map_or(0, |(_, v)| v.len())
            } else {
                n.text.len()
            };
            if len == 0 {
                continue;
            }
            if count >= MAX_SCRIPTS || len > orbita_js::MESSAGE_BYTES || bytes + len > SCRIPT_BYTES
            {
                errors += 1;
                continue;
            }
            let module = n.get("type").trim().eq_ignore_ascii_case("module");
            let (base, source) = if external {
                r.scripts.remove(&n.key).unwrap_or_default()
            } else {
                (String::from(url), n.text.clone())
            };
            bytes += len;
            count += 1;
            batch.setup(format!("[1,{}]", if module { 0 } else { n.key }));
            batch.script(base, source, module);
        }
        r.scripts.clear();
        (errors, count, bytes)
    }
}

#[derive(Default)]
pub(super) struct Session {
    pub now: u64,
    pub fault: Option<Fault>,
    pub errors: u32,
    pub enabled: bool,
    initial: bool,
    importing: bool,
    script_count: usize,
    script_bytes: usize,
    offset: u64,
    deadline: Option<u64>,
    view: Option<View>,
    watch_geometry: bool,
    watch_scroll: bool,
    ready: Option<Box<Engine>>,
    work: Option<Work<State>>,
    media: media::Monitor,
    events: VecDeque<Event>,
    action: DefaultAction,
}

impl Session {
    pub fn configure(&mut self, doc: &Document, allow: bool) {
        self.enabled = allow
            && doc.tree.nodes.iter().any(|n| {
                n.script() && !n.has("nomodule") && (n.has("src") || !n.text.trim().is_empty())
                    || n.attrs
                        .iter()
                        .any(|(name, v)| name.starts_with("on") && name.len() > 2 && !v.is_empty())
            });
        self.initial = self.enabled;
    }
    pub fn starting(&self) -> bool {
        self.initial
    }
    pub fn timed(&self) -> bool {
        self.deadline
            .is_some_and(|d| d <= self.now.saturating_add(1000))
    }
    pub fn push(&mut self, input: Event) {
        if !self.enabled {
            return;
        }
        if input.kind == "input"
            && self
                .events
                .back()
                .is_some_and(|last| last.kind == "input" && last.target == input.target)
        {
            self.events.pop_back();
        }
        // The latest native history index must reach JS even when an
        // unresponsive page has accumulated pointer or keyboard events.
        if input.kind == "navigation" && self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
        }
        if self.events.len() < MAX_EVENTS {
            self.events.push_back(input);
        }
    }
    fn start(
        &mut self,
        sys: &mut dyn SystemPort,
        r: &mut Resources,
        p: &Page,
    ) -> Result<(), Fault> {
        let lease = Lease::acquire()?;
        let mut seed = [0; orbita_js::SEED_BYTES];
        if !sys.random_bytes(&mut seed) {
            return Err(Fault::Entropy);
        }
        let view = p.view();
        let rows = p.doc.tree.snapshot().map_err(|_| Fault::Capacity)?;
        // Only a canonical network address is made visible to script.
        // Local directory names and internal URLs are never passed through.
        let url = if orbita_web::Address::parse(p.url).is_some() {
            p.url
        } else {
            ""
        };
        let env = serde_json::to_string(&(url, view, p.rects(), self.now))
            .map_err(|_| Fault::Capacity)?;
        let init = format!("[0,{rows},{}", &env[1..]);
        if init.len() > orbita_js::MESSAGE_BYTES {
            return Err(Fault::Capacity);
        }
        self.view = Some(view);
        self.offset = sys
            .clock()
            .and_then(|t| {
                orbita_abi::unix_seconds_from_utc(
                    t.year, t.month, t.day, t.hour, t.minute, t.second,
                )
            })
            .unwrap_or(0)
            .saturating_mul(1000)
            .saturating_sub(self.now);
        let mut batch = Batch::default();
        batch.boot();
        batch.setup(init);
        (self.errors, self.script_count, self.script_bytes) = p.scripts(r, &mut batch, url);
        batch.setup("[2]");
        self.work = Some(Engine::launch(
            lease,
            seed,
            batch,
            self.offset.saturating_add(self.now),
        ));
        Ok(())
    }
    fn next(&mut self, r: &mut Resources, p: &Page) -> Result<bool, Fault> {
        let view = p.view();
        let resize = self.view != Some(view);
        // Moving the viewport does not change a single document-space
        // rectangle. Send only the new offset. Resize-only observers do
        // not need a JS task until the actual layout changes.
        let scrolling = self.view.is_some_and(|mut last| {
            last.7 = view.7;
            last == view
        });
        let interested = resize
            && ((if scrolling {
                self.watch_scroll
            } else {
                self.watch_geometry
            }) || self.view.is_none_or(|mut last| {
                (last.7, last.8, last.9) = (view.7, view.8, view.9);
                last != view
            }));
        let media = self.media.report(r, self.now);
        if !interested
            && media.is_none()
            && self.events.is_empty()
            && r.images.is_empty()
            && r.replies.is_empty()
            && self.deadline.is_none_or(|d| d > self.now)
        {
            return Ok(false);
        }
        let realm = self.ready.take().ok_or(Fault::Engine)?;
        let event = self
            .events
            .pop_front()
            .or_else(|| r.images.pop_front())
            .map(|e| {
                self.action = e.action;
                let btn = match e.action {
                    DefaultAction::Submit { submitter, .. } => submitter,
                    _ => 0,
                };
                (
                    e.kind,
                    e.target,
                    e.value,
                    e.checked,
                    e.position[0],
                    e.position[1],
                    btn,
                )
            });
        let reply = r
            .replies
            .pop_front()
            .map(|m| (m.id, m.status, m.url, m.mime, m.text));
        let data = (
            3,
            self.now,
            resize.then_some(view),
            (resize && !scrolling).then(|| p.rects()),
            event,
            reply,
            media,
        );
        let encoded = serde_json::to_string(&data).map_err(|_| Fault::Capacity)?;
        if encoded.len() > orbita_js::MESSAGE_BYTES {
            return Err(Fault::Capacity);
        }
        self.view = Some(view);
        self.deadline = None;
        let mut batch = Batch::default();
        batch.setup(encoded);
        self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
        Ok(true)
    }

    /// Pending means the caller should schedule another frame. An idle
    /// realm consumes neither a CPU worker nor a queue entry.
    pub fn poll(
        &mut self,
        sys: &mut dyn SystemPort,
        r: &mut Resources,
        p: Page,
    ) -> Poll<Option<(Change, DefaultAction)>> {
        if !self.enabled {
            return Poll::Ready(None);
        }
        match self.advance(sys, r, &p) {
            Ok(result) => result,
            Err(fault) => {
                r.scripts.clear();
                *self = Self {
                    fault: Some(fault),
                    now: self.now,
                    ..Self::default()
                };
                Poll::Pending
            }
        }
    }
    fn advance(
        &mut self,
        sys: &mut dyn SystemPort,
        r: &mut Resources,
        p: &Page,
    ) -> Result<Poll<Option<(Change, DefaultAction)>>, Fault> {
        if self.work.is_none() {
            if self.importing {
                let Some(answer) = r.imported.take() else {
                    return Ok(Poll::Pending);
                };
                let mut realm = self.ready.take().ok_or(Fault::Engine)?;
                if let Some((url, text)) = answer
                    && self.script_bytes + text.len() <= SCRIPT_BYTES
                {
                    self.script_bytes += text.len();
                    realm.deliver(url, text)?;
                }
                self.importing = false;
                self.work = Some(realm.resume(self.offset.saturating_add(self.now)));
            } else if self.initial {
                if r.blocking() {
                    return Ok(Poll::Pending);
                }
                self.start(sys, r, p)?;
            } else if !self.next(r, p)? {
                return Ok(Poll::Ready(None));
            }
        }
        let outcome = self.work.as_mut().ok_or(Fault::Engine)?.poll(sys);
        let Poll::Ready(outcome) = outcome else {
            return Ok(Poll::Pending);
        };
        self.work = None;
        match outcome.map_err(|_| Fault::Engine)? {
            State::Module(realm, name) => {
                if self.script_count >= MAX_SCRIPTS {
                    // Resume with a refused import. Existing handlers may
                    // catch it and continue to operate the rest of the page.
                    self.work = Some(realm.resume(self.offset.saturating_add(self.now)));
                } else {
                    self.script_count += 1;
                    self.importing = true;
                    self.ready = Some(realm);
                    r.module(p.url, &name);
                }
                Ok(Poll::Pending)
            }
            State::Active(realm) => {
                self.work = Some(realm.resume(self.offset.saturating_add(self.now)));
                Ok(Poll::Pending)
            }
            State::Complete(realm, change) => {
                self.initial = false;
                self.ready = Some(realm);
                self.errors = self.errors.saturating_add(change.errors);
                self.watch_geometry = change.watch_geometry;
                self.watch_scroll = change.watch_scroll;
                self.deadline = change.delay.map(|ms| self.now.saturating_add(ms.into()));
                if change.tree.is_some() {
                    self.view = None;
                }
                if !change.media.is_empty() {
                    self.media.refresh();
                }
                let action = core::mem::take(&mut self.action);
                Ok(Poll::Ready(Some((change, action))))
            }
            State::Failed(reason) => Err(reason),
        }
    }
}
