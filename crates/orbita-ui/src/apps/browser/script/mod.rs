//! Script batches and event dispatch for one page. The realm can only
//! exchange value messages. It has no SystemPort, native DOM pointers or UI.
mod admission;
mod captions;
mod console;
pub(super) use console::COMMAND;
mod debug;
pub(super) use debug::{CallStep, Recording};
#[cfg(feature = "v8-callbacks")]
mod pulse;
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
use engine::{Batch, Engine, Lease, SleepingV8, State};
use orbita_abi::appearance::Language;

const MAX_SCRIPTS: usize = 32;
// A bundle may split one entry point into many small ES modules. Imported
// modules share the byte and network budgets, but do not consume new script
// tags or event handlers. Count refusals as well as successful requests.
pub(super) const MAX_IMPORTS: usize = 64;
pub(super) const SCRIPT_BYTES: usize = 2 * 1024 * 1024;
// Initial and late external classic scripts share this additional byte pool.
pub(super) const CLASSIC_BYTES: usize = 5 * 1024 * 1024;

/// Selected once before the first script request or VM launch. The wide
/// profile never spends the 2 MiB ordinary pool on external classic code.
#[derive(Clone, Copy, Default)]
pub(super) struct ClassicBudget {
    pub(super) wide: bool,
    pub(super) large: bool,
}

impl ClassicBudget {
    pub(super) fn source(self) -> usize {
        if self.wide && self.large {
            orbita_web::LARGE_CLASSIC_SCRIPT_BYTES
        } else if self.wide {
            orbita_web::WIDE_CLASSIC_SCRIPT_BYTES
        } else {
            orbita_js::BUNDLE_BYTES
        }
    }

    pub(super) fn reserve(self) -> usize {
        // Allow the same 6 MiB of earlier bundles before one full source
        // in either negotiated profile. Keep the ordinary pool separate.
        if self.wide { self.source() + (6 << 20) } else { CLASSIC_BYTES }
    }

    pub(super) fn room(self, spent: usize, ordinary: usize) -> usize {
        let remaining = self.reserve().saturating_sub(spent);
        let shared = if self.wide { 0 } else { ordinary };
        (remaining + shared).min(self.source())
    }

    pub(super) fn page_extension(self) -> usize {
        if self.wide { self.source() } else { 0 }
    }
}

// Initial classic scripts share these slots, with downloaded sources first.
const CLASSIC_TAGS: usize = 32;
const MAX_EVENTS: usize = 32;
const MAX_RECTS: usize = 768;
const WAKE_RETRY_MS: u64 = 700;

// Admission runs before the engine is selected. Publish these counters only
// after the native worker has returned the entire initial batch.
#[cfg(feature = "web-timing")]
#[derive(Clone, Copy, Default)]
struct ScriptErrors {
    tag_limit: u32,
    byte_limit: u32,
    unavailable: u32,
    missing: [u32; 7],
    submitted: u32,
    dom_errors: u32,
    v8_exceptions: u32,
    exception_kinds: Option<[u32; 7]>,
    reference_globals: Option<u64>,
    api_clues: Option<([u32; 2], [u8; 2])>,
    #[cfg(feature = "web-request-profile")]
    late_throw: Option<(u32, u8)>,
    api_receiver: Option<u8>,
    api_misses: Option<[u16; 4]>,
    prototype_site: Option<[u16; 4]>,
}

// Resources accounts for received bodies. Execution also needs to account
// for inline code and imports, and must not renew the reserve between batches.
#[derive(Default)]
struct ScriptBytes {
    budget: ClassicBudget,
    ordinary: usize,
    classic: usize,
}

impl ScriptBytes {
    fn charge(&mut self, len: usize, external_classic: bool) -> bool {
        (external_classic || len <= orbita_js::MESSAGE_BYTES)
            && self.charge_source(len, external_classic)
    }

    // The parser can submit a complete inline classic source through the
    // bundle transport. It still pays every byte from the ordinary pool.
    fn charge_source(&mut self, len: usize, external_classic: bool) -> bool {
        let remaining = SCRIPT_BYTES.saturating_sub(self.ordinary);
        let reserved = if external_classic {
            if len > self.budget.room(self.classic, remaining) {
                return false;
            }
            len.min(self.budget.reserve().saturating_sub(self.classic))
        } else {
            if len > remaining {
                return false;
            }
            0
        };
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
        headers: Option<Box<orbita_web::FetchHeaders>>,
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
    #[cfg(feature = "web-timing")]
    playback: Option<[u16; 12]>,
    #[cfg(feature = "web-request-profile")]
    request_profile: Option<[u16; 20]>,
    #[cfg(feature = "web-request-profile")]
    codec_refusals: u16,
    #[cfg(feature = "web-request-profile")]
    header_refusals: u8,
    #[cfg(feature = "web-request-profile")]
    first_header: Option<u8>,
    #[cfg(feature = "web-timing")]
    dom_sources: Option<[u16; 7]>,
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
    /// Native transaction, touch, button, buttons, Ctrl, Shift, Alt, Meta, click count.
    pub pointer: Option<(u32, bool, u8, u8, bool, bool, bool, bool, u8)>,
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
    sleeping_v8: Option<SleepingV8>,
    retry_at: Option<u64>,
    initial: bool,
    importing: bool,
    script_count: usize,
    import_count: usize,
    script_bytes: ScriptBytes,
    asynchronous: admission::AsyncScripts,
    offset: u64,
    deadline: Option<u64>,
    next_immediate_message: u64,
    late_since_cycle: u8,
    view: Option<View>,
    watch_geometry: bool,
    watch_scroll: bool,
    ready: Option<Box<Engine>>,
    native: bool,
    waiting: Option<Box<Engine>>,
    waiting_since: Option<u64>,
    #[cfg(any(feature = "web-v8-wait", all(test, feature = "v8-callbacks")))]
    callback_counts: [u64; 2],
    #[cfg(feature = "v8-callbacks")]
    callback_fault: Option<Fault>,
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

    /// No call is made into this page until its original realm is active.
    pub fn asleep(&self) -> bool {
        #[cfg(feature = "quickjs")]
        if self.parked.is_some() {
            return true;
        }
        self.sleeping_v8.is_some()
    }
    #[cfg(test)]
    pub(super) fn awaiting_v8(&self) -> bool {
        self.waiting.is_some()
    }
    #[cfg(feature = "web-v8-wait")]
    pub(super) fn initial_callback_waits(&mut self) -> Option<[u64; 10]> {
        if !self.native || self.initial || self.fault.is_some() {
            return None;
        }
        let mut out = [0; 10];
        out[..8].copy_from_slice(&self.ready.as_mut()?.callback_waits()?);
        out[8..].copy_from_slice(&self.callback_counts);
        Some(out)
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

    #[cfg(feature = "web-timing")]
    pub(super) fn initial_exception_kinds(&self) -> Option<[u32; 7]> {
        self.initial_v8_errors()?;
        self.initial_cost.errors.exception_kinds
    }

    #[cfg(feature = "web-timing")]
    pub(super) fn initial_api_clues(&self) -> Option<([u32; 2], [u8; 2])> {
        self.initial_reference_globals()?;
        self.initial_cost.errors.api_clues
    }

    #[cfg(feature = "web-timing")]
    pub(super) fn initial_api_receiver(&self) -> Option<u8> {
        self.initial_api_clues()?;
        self.initial_cost.errors.api_receiver
    }

    #[cfg(feature = "web-timing")]
    pub(super) fn initial_api_misses(&self) -> Option<[u16; 4]> {
        self.initial_api_receiver()?;
        self.initial_cost.errors.api_misses
    }

    #[cfg(feature = "web-timing")]
    pub(super) fn initial_prototype_site(&self) -> Option<[u16; 4]> {
        self.initial_api_misses()?;
        self.initial_cost.errors.prototype_site
    }

    #[cfg(feature = "web-timing")]
    pub(super) fn initial_reference_globals(&self) -> Option<u64> {
        self.initial_exception_kinds()?;
        self.initial_cost.errors.reference_globals
    }

    #[cfg(feature = "web-timing")]
    pub(super) fn initial_missing_scripts(&self) -> Option<[u32; 7]> {
        self.initial_v8_errors()?;
        Some(self.initial_cost.errors.missing)
    }

    pub fn starting(&self) -> bool {
        self.initial && self.paused.is_none()
    }
    // The first posted task may run in the next poll. Bound repeated
    // self-posting as strictly as timers, even for forged zero delays.
    fn schedule_wakeup(&mut self, delay: Option<u32>) {
        let previous = self.deadline;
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
        // A script-only batch does not advance the JS event clock. Repeated
        // flushes can report the same relative delay, even after the real
        // deadline has passed. A cancellation still clears it immediately.
        if self.late_since_cycle != 0
            && let (Some(old), Some(new)) = (previous, self.deadline)
        {
            self.deadline = Some(old.min(new));
        }
    }

    fn page_turn_due(&self, r: &Resources) -> bool {
        // Yield at a script boundary. Alternate ready response bodies and
        // SourceBuffer acknowledgements with scripts. Amortize timer and
        // message dispatch across short bursts of already available chunks.
        self.late_since_cycle != 0
            && (r.source_reply.is_some()
                || !r.replies.is_empty()
                || self.late_since_cycle >= 4 && self.deadline.is_some_and(|at| at <= self.now))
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
            #[cfg(feature = "web-timing")]
            true,
            #[cfg(feature = "web-request-profile")]
            true,
            // Older bootstraps ignore extra arguments and retain 32
            // counters or 33 fields with codec reasons. OBV1 is unchanged.
            #[cfg(feature = "web-request-profile")]
            true,
            #[cfg(feature = "web-request-profile")]
            true,
            // Request a first-header category only with the 34-field
            // request and codec extension. No additional channel or flush.
            #[cfg(feature = "web-request-profile")]
            true,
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
        r.select_script_budget(|| (sys.wide_classic_scripts(), sys.large_classic_scripts()));
        (
            self.errors,
            self.script_count,
            self.script_bytes,
            self.asynchronous,
        ) = p.scripts(r, &mut batch, &base, self.recording.as_deref_mut());
        let pending = self.asynchronous.waiting();
        // Flush parser edits and requests even if the network still owes
        // this document an async script. Only [2] completes the window.
        batch.setup(if pending { "[1,0,true]" } else { "[2]" });
        // Select once per document before exposing any page data. A failed
        // or cancelled process is never retried in another engine.
        // An event handler or console on a script-free document also
        // needs a V8 context. The nonzero minimum requests this capability.
        let largest = if pending || self.script_bytes.budget.wide {
            // Pending and dynamically inserted classics share this realm.
            self.script_bytes.budget.source()
        } else {
            batch.largest_source().max(1)
        };
        let needs_modules = p.doc.tree.nodes.iter().any(|n| {
            n.tag == "script"
                && ["module", "importmap"].iter().any(|t| n.get("type").trim().eq_ignore_ascii_case(t))
        });
        let id = r.identity().document;
        // Opaque documents use a fresh, isolated context too. Only the
        // sanitized empty string reaches the broker, never a local path.
        let port = if id != 0 {
            sys.open_v8(id, url, largest)
                .filter(|port| !needs_modules || port.modules())
                .filter(|port| self.recording.is_none() || port.inspector())
        } else {
            None
        };
        // A wide source must never fall back to a smaller Wasm compiler.
        self.native = port.is_some() || self.script_bytes.budget.wide || !cfg!(feature = "quickjs");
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
            self.late_since_cycle = 0;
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
        let page_turn = self.page_turn_due(r);
        if !page_turn
            && self.events.is_empty()
            && let Some(batch) = self.next_async_script(r, &p.doc.tree)
        {
            let realm = self.ready.take().ok_or(Fault::Engine)?;
            self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
            return Ok(true);
        }
        if !page_turn
            && self.events.is_empty()
            && let Some(message) = r.sockets.next()
        {
            let mut batch = Batch::default();
            batch.setup(message);
            let realm = self.ready.take().ok_or(Fault::Engine)?;
            self.work = Some(realm.submit(batch, self.offset.saturating_add(self.now)));
            return Ok(true);
        }
        if !page_turn
            && self.events.is_empty()
            && let Some(batch) = self.next_script(r, &p.doc.tree)
        {
            self.late_since_cycle = self.late_since_cycle.saturating_add(1);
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
        if !page_turn
            && self.events.is_empty()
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
            // A preceding input handler may have replaced or disabled the
            // target while the release and click were waiting in this queue.
            .filter(|e| e.pointer.is_none() || super::forms::pointer_available(&p.doc.tree, e.target))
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
                    e.pointer,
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
        self.late_since_cycle = 0;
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
        if self.hidden {
            self.events.retain(|event| event.pointer.is_none());
            if matches!(self.action, DefaultAction::Click(_) | DefaultAction::Link(..)) {
                self.action = DefaultAction::None;
            }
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
                r.reconcile_async_scripts(sys, true);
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
        #[cfg(feature = "v8-callbacks")]
        if let Some(error) = self.callback_fault.take() {
            return Err(error);
        }
        // Send visibilitychange first. A frozen heap can still have timers,
        // fetch replies and native events pending. They remain in their
        // bounded queues and keep their ordering across the transfer.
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
        if self.work.is_none() {
            if self.asleep() && (self.hidden || self.retry_at.is_some_and(|at| at > self.now)) {
                return Ok(Poll::Ready(None));
            }
            if let Some(sleeping) = self.sleeping_v8.take() {
                let Ok(lease) = Lease::acquire() else {
                    self.sleeping_v8 = Some(sleeping);
                    self.retry_at = Some(self.now.saturating_add(WAKE_RETRY_MS));
                    return Ok(Poll::Pending);
                };
                self.ready = Some(sleeping.wake(lease));
                self.retry_at = None;
            }
            #[cfg(feature = "quickjs")]
            if let Some(image) = self.parked.take() {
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
                if compact && self.native {
                    // The hidden notification has completed. V8 waits for
                    // its next message in the original private process.
                    let ready = self.ready.take().ok_or(Fault::Engine)?;
                    self.sleeping_v8 = Some(ready.sleep_v8()?);
                    return Ok(Poll::Pending);
                }
                #[cfg(feature = "quickjs")]
                if compact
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
                self.retry_at = Some(self.now.saturating_add(WAKE_RETRY_MS));
                Ok(Poll::Pending)
            }
            State::Module(realm, name) => {
                if self.import_count >= r.import_limit() {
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
                #[cfg(feature = "web-timing")]
                self.record_late_reply(
                    change.cost.errors,
                    change.dom_sources,
                    change.tree.as_ref().unwrap_or(&p.doc.tree).nodes.len() as u32,
                );
                #[cfg(feature = "web-timing")]
                if let Some(counts) = change.playback {
                    r.note_script_playback(counts);
                }
                #[cfg(feature = "web-request-profile")]
                if let Some(counts) = change.request_profile {
                    r.note_script_requests(counts, change.first_header);
                    r.note_codec_refusals(change.codec_refusals);
                    r.note_header_refusals(change.header_refusals);
                }
                self.initial = false;
                self.asynchronous.completing = false;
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
