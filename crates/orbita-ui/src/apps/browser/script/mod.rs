//! Script batches and event dispatch for one page. The realm can only
//! exchange value messages. It has no SystemPort, native DOM pointers or UI.
mod captions;
mod console;
pub(super) use console::COMMAND;
mod debug;
pub(super) use debug::{CallStep, Recording};
mod dynamic;
mod engine;
mod imports;
mod initial;
mod media;
mod message;
mod picture;
mod storage;
pub(super) use storage::Stores;
#[cfg(all(test, feature = "quickjs"))]
mod tests;

use super::{
    Document, Layout, SystemPort,
    document::Kind,
    dom::{Edits, Tree},
    resources::Resources,
    worker::Work,
};
use alloc::{boxed::Box, collections::VecDeque, format, string::String, vec::Vec};
use core::task::Poll;
use engine::{Batch, Engine, Lease, State};
use orbita_abi::appearance::Language;

const MAX_SCRIPTS: usize = 32;
// A bundle may split one entry point into many small ES modules. Imported
// modules share the byte and network budgets, but do not consume new script
// tags or event handlers. Count refusals as well as successful requests.
pub(super) const MAX_IMPORTS: usize = 64;
pub(super) const SCRIPT_BYTES: usize = 2 * 1024 * 1024;
// Initial and late external classic scripts share this additional pool.
// Extra tag slots apply only to the initial batch.
pub(super) const CLASSIC_BYTES: usize = 5 * 1024 * 1024;
const CLASSIC_TAGS: usize = 32;
const MAX_EVENTS: usize = 32;
const MAX_RECTS: usize = 768;

// Admission runs before the engine is selected. Publish these counters only
// after the native worker has returned the entire initial batch.
#[cfg(feature = "web-timing")]
#[derive(Clone, Copy, Default)]
struct ScriptErrors {
    tag_limit: u32,
    byte_limit: u32,
    unavailable: u32,
    submitted: u32,
    dom_errors: u32,
    v8_exceptions: u32,
}

// Resources accounts for received bodies. Execution also needs to account
// for inline code and imports, and must not renew the reserve between batches.
#[derive(Default)]
struct ScriptBytes {
    ordinary: usize,
    classic: usize,
}

impl ScriptBytes {
    fn charge(&mut self, len: usize, external_classic: bool) -> bool {
        let (limit, reserved) = if external_classic {
            let remaining = CLASSIC_BYTES - self.classic;
            (orbita_js::BUNDLE_BYTES, len.min(remaining))
        } else {
            (orbita_js::MESSAGE_BYTES, 0)
        };
        if len > limit || len - reserved > SCRIPT_BYTES - self.ordinary {
            return false;
        }
        self.classic += reserved;
        self.ordinary += len - reserved;
        true
    }
}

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
        range: Option<orbita_web::ByteRange>,
        cors: bool,
    },
    Abort(u32),
    Read(u32),
}

pub(super) struct Change {
    #[cfg(feature = "web-timing")]
    cost: engine::ScriptCost,
    notes: Vec<(u8, String)>,
    writes: Vec<storage::Edit>,
    pub canvases: Vec<(u32, super::resources::Picture)>,
    pub tree: Option<Tree>,
    splice: Option<Vec<serde_json::Value>>,
    pub edits: Edits,
    pub media: Vec<media::Control>,
    pub capture: Option<super::capture::Command>,
    video_watch: Vec<u32>,
    pub source: Option<super::resources::source::Command>,
    pub values: Vec<(u32, String, bool)>,
    pub fetch: Vec<Fetch>,
    pub sockets: Vec<super::sockets::Command>,
    pub delay: Option<u32>,
    pub prevented: bool,
    pub redirect: Option<String>,
    pub popup: Option<String>,
    pub pip: Option<(u32, Option<u32>)>,
    pub fullscreen: Option<(u32, Option<u32>)>,
    pub scripts: Vec<(u32, bool)>,
    pub routes: Vec<super::history::Route>,
    /// Native control key and whether scrolling must be suppressed.
    pub focus: Option<(u32, bool)>,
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
    Link(u32, super::tabs::links::Gesture),
    Keyboard {
        target: u32,
        kind: super::forms::KeyboardAction,
    },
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
    pub stroke: Option<(String, String, u16, bool, bool, bool)>,
    pub action: DefaultAction,
}

pub(super) struct Page<'a> {
    pub stores: &'a mut Stores,
    pub doc: &'a Document,
    pub layout: &'a Layout,
    pub url: &'a str,
    pub lang: Language,
    pub region: &'static str,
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
    &'static str,
);
// Sparse supplementary tables: ordinary flow boxes do not need any
// scrolling constraints or layer metadata.
type Rectangles = (
    &'static str,
    Vec<(u32, [i32; 8])>,
    Vec<(u32, [i32; 3])>,
    Vec<(u32, (u8, Option<i32>, u8, bool))>,
    Vec<u32>,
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
            self.region,
        )
    }
    fn rects(&self) -> Rectangles {
        use super::css::Placement;
        use taffy::prelude::Display;
        let scale = 100. / f32::from(self.zoom);
        let (mut rectangles, mut anchors, mut layers) = (Vec::new(), Vec::new(), Vec::new());
        let mut through = 0;
        for (i, (b, geo)) in self.doc.boxes.iter().zip(&self.layout.boxes).enumerate() {
            if b.decor.generated != 0 || matches!(b.kind, Kind::Lines { .. }) {
                continue;
            }
            let r = geo.bounds;
            let c = geo.content;
            let key = self.doc.tree.nodes[b.node].key;
            rectangles.push((
                key,
                [
                    r.x,
                    r.y - self.scroll,
                    r.w,
                    r.h,
                    c.x - r.x,
                    c.y - r.y,
                    c.w,
                    c.h,
                ]
                .map(|n| (n * scale) as i32),
            ));
            through = i;
            if let Some(pin) = geo.anchor {
                anchors.push((key, pin.css(scale)));
            }
            let position = match b.decor.position {
                Placement::Static => 0,
                Placement::Relative => 1,
                Placement::Absolute => 2,
                Placement::Fixed => 3,
                Placement::Sticky => 4,
            };
            let display = match b.layout.display {
                Display::Flex => 1,
                Display::Grid => 2,
                _ => 0,
            };
            if position != 0 || b.decor.z.is_some() || display != 0 || b.disabled {
                layers.push((key, (position, b.decor.z, display, b.disabled)));
            }
            if rectangles.len() == MAX_RECTS {
                break;
            }
        }
        let order = self
            .layout
            .stacking()
            .iter()
            .filter_map(|&i| {
                let el = &self.doc.boxes[i];
                (i <= through && el.decor.generated == 0 && !matches!(el.kind, Kind::Lines { .. }))
                    .then(|| self.doc.tree.nodes[el.node].key)
            })
            .collect();
        ("geometry", rectangles, anchors, layers, order)
    }
    fn scripts(
        &self,
        r: &mut Resources,
        batch: &mut Batch,
        url: &str,
        mut recording: Option<&mut Recording>,
    ) -> (u32, usize, ScriptBytes) {
        let mut bytes = ScriptBytes::default();
        let (mut count, mut errors, mut slots) = (0, 0, CLASSIC_TAGS);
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
            if len == 0 && !r.scripts.contains_key(&n.key) {
                // A missing external body can trigger an error handler. It
                // does not itself increment the execution error total.
                #[cfg(feature = "web-timing")]
                if external {
                    batch.cost.errors.unavailable += 1;
                }
                if external && count < MAX_SCRIPTS {
                    batch.script_error(n.key);
                    count += 1;
                }
                continue;
            }
            let module = n.get("type").trim().eq_ignore_ascii_case("module");
            let classic = external && !module;
            let dedicated = classic && slots != 0;
            let tag_limit = !dedicated && count >= MAX_SCRIPTS;
            if tag_limit || !bytes.charge(len, classic) {
                #[cfg(feature = "web-timing")]
                if tag_limit {
                    batch.cost.errors.tag_limit += 1;
                } else {
                    batch.cost.errors.byte_limit += 1;
                }
                errors += 1;
                continue;
            }
            let (base, source) = if external {
                r.scripts.remove(&n.key).unwrap_or_default()
            } else {
                (String::from(url), n.text.clone())
            };
            if dedicated {
                slots -= 1;
            } else {
                count += 1;
            }
            batch.begin_script(n.key, module, external);
            batch.script(base, source, module, external, recording.as_deref_mut());
        }
        r.scripts.clear();
        (errors, count, bytes)
    }
}

#[derive(Default)]
pub(super) struct Session {
    #[cfg(feature = "web-timing")]
    pub(super) initial_cost: engine::ScriptCost,
    pub console: console::Console,
    pub alert: Option<String>,
    pub recording: Option<Box<Recording>>,
    paused: Option<(Box<Engine>, orbita_js::Point, u64)>,
    interactive: bool,
    pub now: u64,
    pub fault: Option<Fault>,
    pub errors: u32,
    pub enabled: bool,
    pub hidden: bool,
    was_hidden: bool,
    pub cold: bool,
    #[cfg(feature = "quickjs")]
    park_tried: bool,
    #[cfg(feature = "quickjs")]
    parked: Option<Box<orbita_js::Parked>>,
    retry_at: Option<u64>,
    initial: bool,
    importing: bool,
    script_count: usize,
    import_count: usize,
    script_bytes: ScriptBytes,
    offset: u64,
    deadline: Option<u64>,
    next_immediate_message: u64,
    view: Option<View>,
    watch_geometry: bool,
    watch_scroll: bool,
    ready: Option<Box<Engine>>,
    native: bool,
    waiting: Option<Box<Engine>>,
    waiting_since: Option<u64>,
    work: Option<Work<State>>,
    media: media::Monitor,
    picture: picture::Picture,
    pub(super) camera: super::capture::Bridge,
    pub(super) fullscreen: picture::Fullscreen,
    dynamic: dynamic::Dynamic,
    captions: captions::Transfer,
    events: VecDeque<Event>,
    action: DefaultAction,
}

impl Session {
    /// Only a foreground render pass has the current window identity,
    /// permissions and focus. Do not stage a photo in a background queue.
    pub(super) fn capture_reply(&mut self, cx: &mut crate::apps::AppCx, url: &str, epoch: u64) {
        if !self.camera.ready()
            || self.hidden
            || self.was_hidden
            || !self.enabled
            || self.work.is_some()
            || self.ready.is_none()
            || self.importing
            || self.paused.is_some()
            || self.fault.is_some()
        {
            return;
        }
        if let Some(message) = self.camera.reply(cx, url, epoch)
            && let Some(realm) = self.ready.take()
        {
            let mut batch = Batch::default();
            batch.setup(message);
            self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
            cx.ui.anims.mark_active();
        }
    }

    /// No call is made into this page until its original store is restored.
    pub fn asleep(&self) -> bool {
        #[cfg(feature = "quickjs")]
        return self.parked.is_some();
        #[cfg(not(feature = "quickjs"))]
        false
    }
    pub fn waiting_for_memory(&self) -> bool {
        self.retry_at.is_some()
    }
    pub fn cancel_captions(&mut self) {
        self.captions.cancel();
    }
    pub fn configure(&mut self, doc: &Document, allow: bool) {
        self.enabled = allow
            && doc.tree.nodes.iter().any(|n| {
                n.script() && !n.has("nomodule") && (n.has("src") || !n.text.trim().is_empty())
                    || n.attrs
                        .iter()
                        .any(|(name, v)| name.starts_with("on") && name.len() > 2 && !v.is_empty())
            });
        self.initial = self.enabled;
        self.interactive = allow;
    }
    pub fn console_enabled(&self) -> bool {
        self.interactive && self.fault.is_none() && self.paused.is_none()
    }
    pub fn evaluate(&mut self, code: &str, selected: Option<u32>) -> bool {
        if !self.console_enabled() || !self.console.evaluate(code, selected) {
            return false;
        }
        if !self.enabled {
            // A script-free page may opt into a realm through the inspector.
            // A cancelled or failed context is never started for a second time.
            self.enabled = true;
            self.initial = true;
        }
        true
    }
    #[cfg(feature = "web-timing")]
    pub(super) fn import_attempts(&self) -> usize {
        self.import_count
    }

    #[cfg(feature = "web-timing")]
    pub(super) fn initial_v8_errors(&self) -> Option<[u32; 6]> {
        let e = self.initial_cost.errors;
        (self.native && !self.initial && self.fault.is_none()).then_some([
            e.tag_limit,
            e.byte_limit,
            e.unavailable,
            e.submitted,
            e.dom_errors,
            e.v8_exceptions,
        ])
    }

    pub fn starting(&self) -> bool {
        self.initial && self.paused.is_none()
    }
    // The first posted task may run in the next poll. Bound repeated
    // self-posting as strictly as timers, even for forged zero delays.
    fn schedule_wakeup(&mut self, delay: Option<u32>) {
        self.deadline = delay.map(|ms| {
            if ms != 0 {
                return self.now.saturating_add(u64::from(ms.max(4)));
            }
            let at = if self.now >= self.next_immediate_message {
                self.now
            } else {
                self.now.saturating_add(4)
            };
            self.next_immediate_message = at.saturating_add(4);
            at
        });
    }

    pub fn timed(&self) -> bool {
        self.paused.is_none()
            && !self.hidden
            && (self.retry_at.is_some()
                || self
                    .deadline
                    .is_some_and(|d| d <= self.now.saturating_add(1000)))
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
        p: &mut Page,
    ) -> Result<(), Fault> {
        let lease = Lease::acquire()?;
        let mut seed = [0; orbita_js::SEED_BYTES];
        if !sys.random_bytes(&mut seed) {
            return Err(Fault::Entropy);
        }
        let view = p.view();
        // Only a canonical network address is made visible to script.
        // Local directory names and internal URLs are never passed through.
        let url = if orbita_web::Address::parse(p.url).is_some() {
            p.url
        } else {
            ""
        };
        let snapshot = p.stores.open(url);
        let env = serde_json::to_string(&(
            url,
            view,
            p.rects(),
            self.now,
            true,
            snapshot,
            p.doc.charset.name(),
        ))
        .map_err(|_| Fault::Capacity)?;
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
        #[cfg(feature = "web-timing")]
        {
            self.initial_cost = Default::default();
            batch.cost.clock = sys.web_script_clock();
        }
        let base = p.doc.tree.base(url);
        batch.maps.collect(&p.doc.tree, &base);
        batch.boot();
        initial::queue(&mut batch, &p.doc.tree, &env)?;
        batch.debugger = self.recording.as_ref().map(|r| r.controls.clone());
        self.import_count = 0;
        (self.errors, self.script_count, self.script_bytes) =
            p.scripts(r, &mut batch, &base, self.recording.as_deref_mut());
        batch.setup("[2]");
        // Select once per document before exposing any page data. A failed
        // or cancelled process is never retried in another engine.
        // An event handler or console on a script-free document also
        // needs a V8 context. The nonzero minimum requests this capability.
        let largest = batch.largest_source().max(1);
        let needs_modules = p.doc.tree.nodes.iter().any(|n| {
            n.tag == "script"
                && ["module", "importmap"].iter().any(|t| n.get("type").trim().eq_ignore_ascii_case(t))
        });
        let id = r.identity().document;
        let port = if !url.is_empty() && id != 0 {
            sys.open_v8(id, url, largest)
                .filter(|port| !needs_modules || port.modules())
                .filter(|port| self.recording.is_none() || port.inspector())
        } else {
            None
        };
        self.native = port.is_some() || !cfg!(feature = "quickjs");
        if self.native && port.is_none() {
            return Err(Fault::Engine);
        }
        self.work = Some(Engine::launch(
            lease,
            seed,
            batch,
            self.offset.saturating_add(self.now),
            port,
        ));
        Ok(())
    }
    fn next(&mut self, r: &mut Resources, p: &mut Page) -> Result<bool, Fault> {
        let snapshot = if self.hidden {
            None
        } else {
            p.stores.refresh()
        };
        if self.was_hidden != self.hidden || snapshot.is_some() {
            // A visibility transition is never a trusted user action. Keep
            // accepted input, HTTP responses and metadata for the next
            // foreground batch. Hidden pages cannot wake up on deadlines.
            let mut batch = Batch::default();
            let realm = self.ready.take().ok_or(Fault::Engine)?;
            let snapshot = serde_json::to_string(&snapshot).map_err(|_| Fault::Capacity)?;
            batch.setup(format!(
                "[3,{},null,null,null,null,null,{},{}]",
                self.now, self.hidden, snapshot
            ));
            self.was_hidden = self.hidden;
            self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
            return Ok(true);
        }
        if self.hidden {
            return Ok(false);
        }
        if self.camera.ready() {
            // Yield this realm to the visible page, even when the site has a
            // continuous animation frame loop.
            return Ok(false);
        }
        if let Some(message) = self
            .camera
            .failure()
            .or_else(|| self.picture.next())
            .or_else(|| self.fullscreen.next())
        {
            let mut batch = Batch::default();
            batch.setup(message);
            let realm = self.ready.take().ok_or(Fault::Engine)?;
            self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
            return Ok(true);
        }
        if let Some(message) = self.console.take(self.now)? {
            let mut batch = Batch::default();
            batch.setup(message);
            let realm = self.ready.take().ok_or(Fault::Engine)?;
            self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
            return Ok(true);
        }
        if self.events.is_empty()
            && let Some(message) = r.sockets.next()
        {
            let mut batch = Batch::default();
            batch.setup(message);
            let realm = self.ready.take().ok_or(Fault::Engine)?;
            self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
            return Ok(true);
        }
        if self.events.is_empty()
            && let Some(batch) = self.next_script(r, &p.doc.tree)
        {
            let realm = self.ready.take().ok_or(Fault::Engine)?;
            self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
            return Ok(true);
        }
        let link = self
            .events
            .is_empty()
            .then(|| r.next_link_event(p.doc))
            .flatten();
        // Caption batches carry plain strings in a separate envelope.
        // Do not delay a click, an awaited request or a SourceBuffer ACK.
        if self.events.is_empty()
            && link.is_none()
            && r.images.is_empty()
            && r.replies.is_empty()
            && r.source_reply.is_none()
            && let Some(encoded) = self.captions.next(r, p.doc, self.now)?
        {
            let mut batch = Batch::default();
            batch.setup(encoded);
            let realm = self.ready.take().ok_or(Fault::Engine)?;
            self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
            return Ok(true);
        }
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
        let video_frame = self.media.video_frame(r);
        if !interested
            && media.is_none()
            && video_frame.is_none()
            && self.events.is_empty()
            && link.is_none()
            && r.images.is_empty()
            && r.replies.is_empty()
            && r.source_reply.is_none()
            && self.deadline.is_none_or(|d| d > self.now)
        {
            return Ok(false);
        }
        let realm = self.ready.take().ok_or(Fault::Engine)?;
        let event = self
            .events
            .pop_front()
            .or(link)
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
                    e.stroke,
                    match e.action {
                        DefaultAction::Link(_, mode) => mode as u8,
                        _ => 0,
                    },
                )
            });
        let reply = r.replies.pop_front().map(|m| {
            (
                m.id,
                m.status,
                m.url,
                m.mime,
                m.text,
                m.binary,
                m.content_range,
                m.deferred,
                m.anonymous,
                m.wire_length,
            )
        });
        let data = (
            3,
            self.now,
            resize.then_some(view),
            (resize && !scrolling).then(|| p.rects()),
            event,
            reply,
            media,
            Option::<bool>::None,
            Option::<bool>::None,
            r.source_reply.take(),
            video_frame,
            self.media.quality,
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
        mut p: Page,
    ) -> Poll<Option<(Change, DefaultAction)>> {
        if !self.enabled {
            return Poll::Ready(None);
        }
        self.check_debugger(p.url);
        if self.paused.is_some() {
            return Poll::Ready(None);
        }
        match self.advance(sys, r, &mut p) {
            Ok(result) => result,
            Err(fault) => {
                r.sockets.restrict(sys, false, false);
                r.drop_source(false);
                r.scripts.clear();
                let mut console = core::mem::take(&mut self.console);
                console.cancel();
                let engine = if self.native { "V8" } else { "QuickJS" };
                console.push(self.now, 4, &format!("{engine} · {fault:?}"));
                *self = Self {
                    console,
                    fault: Some(fault),
                    now: self.now,
                    ..Self::default()
                };
                Poll::Pending
            }
        }
    }
    fn resume_import(&mut self, answer: Option<(String, String)>) -> Result<(), Fault> {
        let mut realm = self.ready.take().ok_or(Fault::Engine)?;
        if let Some((url, text)) = answer
            && self.script_bytes.charge(text.len(), false)
        {
            realm.deliver(url, text)?;
        }
        self.importing = false;
        self.work = Some(realm.resume(self.offset.saturating_add(self.now)));
        Ok(())
    }

    fn advance(
        &mut self,
        sys: &mut dyn SystemPort,
        r: &mut Resources,
        p: &mut Page,
    ) -> Result<Poll<Option<(Change, DefaultAction)>>, Fault> {
        // Send visibilitychange first. A frozen heap can still have timers,
        // fetch replies and native events pending. They remain in their
        // bounded queues and keep their ordering across the transfer.
        #[cfg(feature = "quickjs")]
        let compact = self.hidden && self.cold;
        #[cfg(feature = "quickjs")]
        if !compact {
            self.park_tried = false;
        }
        // Waiting on IPC must not consume AP quanta or poll a worker queue.
        // The kernel enforces its own deadline independently of UI frames.
        if let Some(waiting) = self.waiting.as_mut() {
            if self
                .waiting_since
                .is_some_and(|start| self.now.saturating_sub(start) > 120_000)
            {
                return Err(Fault::Timeout);
            }
            let Some(reply) = waiting.receive(sys)? else {
                return Ok(Poll::Pending);
            };
            self.work = Some(self.waiting.take().ok_or(Fault::Engine)?.answer(reply));
        }
        #[cfg(feature = "quickjs")]
        if self.work.is_none() {
            if let Some(image) = self.parked.take() {
                if self.hidden || self.retry_at.is_some_and(|at| at > self.now) {
                    self.parked = Some(image);
                    return Ok(Poll::Ready(None));
                }
                self.work = Some(Engine::wake(image));
            }
        }
        if self.work.is_none() {
            if self.importing {
                let Some(answer) = r.imported.take() else {
                    return Ok(Poll::Pending);
                };
                self.resume_import(answer)?;
            } else if self.initial {
                if self.hidden {
                    return Ok(Poll::Ready(None));
                }
                if r.blocking() {
                    return Ok(Poll::Pending);
                }
                // The final stylesheet (including @import) can arrive in
                // this very poll. Wait for the renderer to commit new boxes
                // before exposing geometry to author JS. Headless loads do
                // not have a previous layout to invalidate.
                if p.doc.needs_layout() && !p.layout.boxes.is_empty() {
                    return Ok(Poll::Ready(None));
                }
                self.start(sys, r, p)?;
            } else if !self.next(r, p)? {
                #[cfg(feature = "quickjs")]
                if compact
                    && !self.native
                    && !self.park_tried
                    && let Some(ready) = self.ready.take()
                {
                    self.park_tried = true;
                    self.work = Some(ready.park());
                }
                if self.work.is_none() {
                    return Ok(Poll::Ready(None));
                }
            }
        }
        let outcome = self.work.as_mut().ok_or(Fault::Engine)?.poll(sys);
        let Poll::Ready(outcome) = outcome else {
            return Ok(Poll::Pending);
        };
        self.work = None;
        match outcome.map_err(|_| Fault::Engine)? {
            #[cfg(feature = "quickjs")]
            State::Packing(lease, part) => {
                if compact {
                    self.work = Some(Engine::advance(lease, part));
                } else {
                    self.ready = Some(Engine::interrupted(lease, part));
                }
                Ok(Poll::Pending)
            }
            #[cfg(feature = "quickjs")]
            State::Resident(realm) => {
                self.ready = Some(realm);
                self.retry_at = None;
                Ok(Poll::Pending)
            }
            #[cfg(feature = "quickjs")]
            State::Stored(image) => {
                self.parked = Some(image);
                Ok(Poll::Pending)
            }
            #[cfg(feature = "quickjs")]
            State::Retry(image) => {
                self.parked = Some(image);
                self.retry_at = Some(self.now.saturating_add(700));
                Ok(Poll::Pending)
            }
            State::Module(realm, name) => {
                if self.import_count >= MAX_IMPORTS {
                    // Resume with a refused import. Existing handlers may
                    // catch it and continue to operate the rest of the page.
                    self.work = Some(realm.resume(self.offset.saturating_add(self.now)));
                } else {
                    self.import_count += 1;
                    self.importing = true;
                    self.ready = Some(realm);
                    r.module(p.url, &name);
                    // A completed speculative load has already passed the
                    // same origin, MIME, integrity and resource checks.
                    // Don't spend a UI tick waiting for an answer in hand.
                    if let Some(answer) = r.imported.take() {
                        self.resume_import(answer)?;
                    }
                }
                if let Some(work) = &mut self.work {
                    work.prefetch(sys);
                }
                Ok(Poll::Pending)
            }
            State::Statement(realm, point) => {
                self.stop_at(realm, point);
                Ok(Poll::Pending)
            }
            State::Waiting(realm) => {
                self.waiting_since.get_or_insert(self.now);
                self.waiting = Some(realm);
                Ok(Poll::Pending)
            }
            #[cfg(feature = "quickjs")]
            State::Active(realm) => {
                #[cfg(feature = "web-timing")]
                if self.initial {
                    self.initial_cost = realm.cost();
                }
                let mut work = realm.resume(self.offset.saturating_add(self.now));
                work.prefetch(sys);
                self.work = Some(work);
                Ok(Poll::Pending)
            }
            State::Complete(realm, mut change) => {
                self.waiting_since = None;
                self.console.finish(self.now);
                #[cfg(feature = "web-timing")]
                if self.initial {
                    self.initial_cost = change.cost;
                }
                if let Some(rows) = change.splice.take() {
                    change.tree = Some(p.doc.tree.splice(&rows).map_err(|_| Fault::Message)?);
                }
                change
                    .edits
                    .validate(&p.doc.tree)
                    .map_err(|_| Fault::Message)?;
                p.stores.apply(core::mem::take(&mut change.writes))?;
                self.initial = false;
                self.ready = Some(realm);
                self.errors = self.errors.saturating_add(change.errors);
                for (level, note) in change.notes.drain(..) {
                    if level == 7 {
                        self.console.push(self.now, 1, &note);
                        self.alert.get_or_insert(note);
                    } else {
                        self.console.push(self.now, level, &note);
                    }
                }
                self.watch_geometry = change.watch_geometry;
                self.watch_scroll = change.watch_scroll;
                self.media
                    .subscribe(r, core::mem::take(&mut change.video_watch));
                self.schedule_wakeup(change.delay);
                if change.tree.is_some() || !change.edits.is_empty() {
                    self.view = None;
                }
                if !change.media.is_empty() {
                    for control in &change.media {
                        if let Some(track) = control.caption {
                            self.captions.select(control.key, track);
                        }
                    }
                    self.media.refresh();
                }
                let action = core::mem::take(&mut self.action);
                Ok(Poll::Ready(Some((change, action))))
            }
            State::Failed(reason) => Err(reason),
        }
    }
}
