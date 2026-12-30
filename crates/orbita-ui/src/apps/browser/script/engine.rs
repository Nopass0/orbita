//! The page runs on a worker CPU if available. A worker returns its realm
//! between quanta. On single CPU systems this is one fuel slice per redraw.
use super::super::worker::Work;
#[cfg(feature = "quickjs")]
use super::super::worker::Execution;
use super::{CallStep, Change, Fault};
use alloc::{borrow::Cow, boxed::Box, collections::VecDeque, string::String};
use core::sync::atomic::{AtomicUsize, Ordering};
use orbita_js::{Mode, SEED_BYTES};
#[cfg(feature = "quickjs")]
use core::task::Poll;
#[cfg(feature = "quickjs")]
use orbita_js::{Error, Packing, Parked, Parking, Realm};

mod v8;

static LIVE: AtomicUsize = AtomicUsize::new(0);
// Admission for active realms. A sleeping V8 process still counts against
// the kernel's independent process and memory limits.
const MAX_LIVE: usize = 8;
// A large initial DOM can span thousands of Wasmi slices. Amortize
// handoffs only while an independent AP is idle. The deadline below
// counts individual slices, never quanta.
#[cfg(feature = "quickjs")]
const WORKER_SLICES: u16 = 8;
#[cfg(feature = "quickjs")]
const SPARE_SLICES: u16 = 48;
// A quarter-sized Wasmi slice keeps foreground quanta short. Preserve
// the aggregate batch limit. The startup extension remains per node.
#[cfg(feature = "quickjs")]
const MAX_BATCH: u16 = 4_096;

pub(super) struct Lease;
impl Lease {
    pub fn acquire() -> Result<Self, Fault> {
        LIVE.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < MAX_LIVE).then_some(n + 1)
        })
        .map_err(|_| Fault::Capacity)?;
        Ok(Self)
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Step {
    code: Cow<'static, str>,
    mode: Mode,
    page: bool,
    bundle: bool,
    inline_module: bool,
    source: u16,
}

// js-source codes describe the submitted entry, even when it calls a
// function defined elsewhere. Zero is reserved for an absent API clue.
#[cfg(feature = "web-timing")]
#[derive(Clone, Copy)]
#[repr(u8)]
enum SourceKind {
    InlineClassic = 1,
    ExternalClassic = 2,
    InlineModule = 3,
    ExternalModule = 4,
}

/// Only the initial batch gets a clock. Measure each worker call on the
/// CPU that ran it. Waiting between polls and imports is deliberately out.
#[cfg(feature = "web-timing")]
#[derive(Default, Clone, Copy)]
pub(in crate::apps::browser) struct ScriptCost {
    pub clock: Option<fn() -> u64>,
    pub calls: [u32; 8],
    pub us: [u64; 8],
    pub(super) errors: super::ScriptErrors,
}
#[cfg(feature = "web-timing")]
impl ScriptCost {
    fn begin(&self) -> u64 {
        self.clock.map_or(0, |clock| clock())
    }
    fn end(&mut self, phase: usize, start: u64) {
        if let Some(clock) = self.clock {
            self.us[phase] = self.us[phase].saturating_add(clock().saturating_sub(start));
            self.calls[phase] = self.calls[phase].saturating_add(1);
        }
    }
}
#[derive(Default)]
pub(super) struct Batch {
    #[cfg(feature = "web-timing")]
    pub(super) cost: ScriptCost,
    #[cfg(feature = "web-timing")]
    source_kinds: alloc::vec::Vec<SourceKind>,
    pub debugger: Option<alloc::sync::Arc<orbita_js::Debugger>>,
    pub maps: super::imports::Maps,
    queue: VecDeque<Step>,
    pub(super) initial_nodes: u16,
    #[cfg(feature = "quickjs")]
    slices: u16,
    #[cfg(feature = "quickjs")]
    compiler_slices: u32,
    #[cfg(feature = "quickjs")]
    import_slices: u16,
    exceptions: u32,
    #[cfg(feature = "quickjs")]
    messages: alloc::vec::Vec<String>,
}
impl Batch {
    #[cfg(feature = "quickjs")]
    fn instantiate(&mut self, seed: [u8; SEED_BYTES]) -> Result<Realm, Error> {
        #[cfg(feature = "web-timing")]
        let started = self.cost.begin();
        let built = Realm::new(seed);
        #[cfg(feature = "web-timing")]
        self.cost.end(0, started);
        built
    }

    // Retain short dispatches for tiny pages and fresh user input. A
    // busy UI or a file/image decoder must never inherit the larger burst.
    // A long script on an idle dedicated CPU can run up to six ordinary
    // quanta, including the microtasks and encoded DOM of dynamic pages.
    #[cfg(feature = "quickjs")]
    fn quantum(&self, worker: Execution) -> u16 {
        match worker {
            Execution::Ui => 1,
            Execution::Spare if self.initial_nodes > 768 || self.slices >= WORKER_SLICES => {
                SPARE_SLICES
            }
            Execution::Shared | Execution::Spare => WORKER_SLICES,
        }
    }

    #[cfg(test)]
    pub(super) fn initial_messages(&self) -> impl Iterator<Item = &str> {
        self.queue.iter().map(|step| step.code.as_ref())
    }

    pub fn setup(&mut self, code: impl Into<Cow<'static, str>>) {
        self.queue.push_back(Step {
            code: code.into(),
            mode: Mode::Message,
            page: false,
            bundle: false,
            inline_module: false,
            source: 0,
        });
    }
    // Only author code counts against the negotiated source limit.
    pub(super) fn largest_source(&self) -> usize {
        self.queue
            .iter()
            .filter(|step| step.page && matches!(step.mode, Mode::Script | Mode::Module))
            .map(|step| step.code.len())
            .max()
            .unwrap_or(0)
    }

    pub fn boot(&mut self) {
        self.queue.push_back(Step {
            code: "".into(),
            mode: Mode::Browser,
            page: false,
            bundle: false,
            inline_module: false,
            source: 0,
        });
    }
    pub fn script(
        &mut self,
        url: String,
        body: String,
        module: bool,
        external: bool,
        recording: Option<&mut super::Recording>,
    ) {
        let bundle = external && !module && body.len() > orbita_js::BUNDLE_THRESHOLD;
        self.push_script(url, body, module, external, bundle, recording);
    }

    // Only the native parser has a complete inline source outside the DOM
    // mailbox. Keep the inline identity for currentScript and the debugger.
    pub(super) fn parser_classic(
        &mut self,
        url: String,
        body: String,
        recording: Option<&mut super::Recording>,
    ) {
        let bundle = body.len() > orbita_js::MESSAGE_BYTES && body.len() <= super::SCRIPT_BYTES;
        self.push_script(url, body, false, false, bundle, recording);
    }

    fn push_script(
        &mut self,
        url: String,
        body: String,
        module: bool,
        external: bool,
        bundle: bool,
        recording: Option<&mut super::Recording>,
    ) {
        let source = recording.map_or(0, |rec| rec.add(&url, &body, module, external));
        // Only the opt-in request profile can report later script failures.
        // Keep one byte per author step across packet drains. Ordinary timing
        // still records only startup, whose first step is the browser install.
        #[cfg(feature = "web-timing")]
        if cfg!(feature = "web-request-profile") || self
            .queue
            .front()
            .is_some_and(|step| matches!(step.mode, Mode::Browser))
        {
            self.source_kinds.push(match (module, external) {
                (false, false) => SourceKind::InlineClassic,
                (false, true) => SourceKind::ExternalClassic,
                (true, false) => SourceKind::InlineModule,
                (true, true) => SourceKind::ExternalModule,
            });
        }
        self.queue.push_back(Step {
            code: url.into(),
            mode: Mode::Base,
            page: false,
            bundle: false,
            inline_module: false,
            source: 0,
        });
        self.queue.push_back(Step {
            inline_module: module && !external,
            bundle,
            code: body.into(),
            mode: if module { Mode::Module } else { Mode::Script },
            page: true,
            source,
        });
    }
}

enum Runtime {
    #[cfg(feature = "quickjs")]
    Wasm(Box<Realm>),
    V8(Box<v8::Remote>),
}

pub(super) struct Engine {
    _lease: Lease,
    realm: Runtime,
    batch: Batch,
}

// Only an idle document can enter this state. Keep the sole owner of the
// port, sequence, import graph and inspector, but no execution lease. A
// dropped tab closes the port even if it never regains a foreground slot.
pub(super) struct SleepingV8(Box<v8::Remote>);

impl SleepingV8 {
    pub(super) fn wake(self, lease: Lease) -> Box<Engine> {
        Box::new(Engine {
            _lease: lease,
            realm: Runtime::V8(self.0),
            batch: Batch::default(),
        })
    }
}

pub(super) enum State {
    #[cfg(feature = "quickjs")]
    Active(Box<Engine>),
    Waiting(Box<Engine>),
    Statement(Box<Engine>, orbita_js::Point),
    #[cfg(feature = "quickjs")]
    Packing(Lease, Box<Packing>),
    #[cfg(feature = "quickjs")]
    Stored(Box<Parked>),
    #[cfg(feature = "quickjs")]
    Retry(Box<Parked>),
    #[cfg(feature = "quickjs")]
    Resident(Box<Engine>),
    Module(Box<Engine>, String),
    Complete(Box<Engine>, Change),
    Failed(Fault),
}

impl Engine {
    pub(super) fn sleep_v8(self: Box<Self>) -> Result<SleepingV8, Fault> {
        if !self.batch.queue.is_empty() {
            return Err(Fault::Engine);
        }
        // Moving the remote out drops this engine's lease exactly once.
        match self.realm {
            Runtime::V8(remote) => Ok(SleepingV8(remote)),
            #[cfg(feature = "quickjs")]
            Runtime::Wasm(_) => Err(Fault::Engine),
        }
    }

    pub(super) fn can_step_call(&self, action: CallStep) -> bool {
        match &self.realm {
            #[cfg(feature = "quickjs")]
            Runtime::Wasm(_) => false,
            Runtime::V8(remote) => remote.can_step_call(action),
        }
    }

    pub(super) fn step_call(&mut self, action: CallStep) -> bool {
        Self::remote(&mut self.realm).is_some_and(|remote| remote.step_call(action))
    }

    pub(super) fn trace(&self) -> Option<&orbita_js::Trace> {
        match &self.realm {
            #[cfg(feature = "quickjs")]
            Runtime::Wasm(realm) => realm.trace(),
            Runtime::V8(remote) => remote.trace(),
        }
    }

    #[cfg(feature = "quickjs")]
    fn idle(lease: Lease, realm: Realm) -> State {
        State::Resident(Box::new(Self {
            _lease: lease,
            realm: Runtime::Wasm(Box::new(realm)),
            batch: Batch::default(),
        }))
    }
    #[cfg(feature = "quickjs")]
    fn packed(lease: Lease, progress: Parking) -> State {
        match progress {
            Parking::Complete(image) => State::Stored(image),
            Parking::Pending(part) => State::Packing(lease, part),
            Parking::Unchanged(live) => Self::idle(lease, *live),
        }
    }
    #[cfg(feature = "quickjs")]
    pub fn park(self: Box<Self>) -> Work<State> {
        debug_assert!(self.batch.queue.is_empty());
        Work::new(move |worker| {
            let Self {
                _lease,
                realm: Runtime::Wasm(realm),
                ..
            } = *self
            else {
                return State::Resident(self);
            };
            Self::packed(_lease, realm.park(if worker { 8 } else { 1 }))
        })
    }
    #[cfg(feature = "quickjs")]
    pub fn advance(lease: Lease, part: Box<Packing>) -> Work<State> {
        Work::new(move |worker| Self::packed(lease, part.advance(if worker { 8 } else { 1 })))
    }
    #[cfg(feature = "quickjs")]
    pub fn wake(image: Box<Parked>) -> Work<State> {
        Work::new(move |_| {
            let Ok(lease) = Lease::acquire() else {
                return State::Retry(image);
            };
            match image.restore() {
                Ok(realm) => Self::idle(lease, realm),
                Err(image) => State::Retry(image),
            }
        })
    }
    #[cfg(feature = "quickjs")]
    pub fn interrupted(lease: Lease, part: Box<Packing>) -> Box<Self> {
        Box::new(Self {
            _lease: lease,
            realm: Runtime::Wasm(part.cancel()),
            batch: Batch::default(),
        })
    }
    #[cfg(all(feature = "web-timing", feature = "quickjs"))]
    pub(super) fn cost(&self) -> ScriptCost {
        self.batch.cost
    }
    pub fn launch(
        lease: Lease,
        seed: [u8; SEED_BYTES],
        batch: Batch,
        epoch: u64,
        port: Option<Box<dyn crate::system::V8Port>>,
    ) -> Work<State> {
        if let Some(port) = port {
            return Work::script(move |_| {
                Box::new(Self {
                    _lease: lease,
                    realm: Runtime::V8(Box::new(v8::Remote::new(port))),
                    batch,
                })
                .request()
            });
        }
        #[cfg(not(feature = "quickjs"))]
        {
            let _ = (seed, epoch);
            Work::script(|_| State::Failed(Fault::Engine))
        }
        #[cfg(feature = "quickjs")]
        Self::local(lease, seed, batch, epoch)
    }

    #[cfg(feature = "quickjs")]
    fn local(lease: Lease, seed: [u8; SEED_BYTES], mut batch: Batch, epoch: u64) -> Work<State> {
        Work::script(move |worker| match batch.instantiate(seed) {
            Ok(realm) => Box::new(Self {
                _lease: lease,
                realm: Runtime::Wasm(Box::new(
                    realm
                        .with_initial_document(usize::from(batch.initial_nodes))
                        .with_debugger(batch.debugger.take())
                        .with_imports(core::mem::take(&mut batch.maps).compile())
                        .with_canvas(super::super::resources::canvas::CODEC)
                        .with_styles(super::super::css::probe),
                )),
                batch,
            })
            .run(worker, epoch),
            Err(_) => State::Failed(Fault::Engine),
        })
    }
    pub fn deliver(&mut self, url: String, text: String) -> Result<(), Fault> {
        match &mut self.realm {
            Runtime::V8(remote) => remote.deliver(url, text),
            #[cfg(feature = "quickjs")]
            Runtime::Wasm(realm) => {
                realm.supply_module(url, text).map_err(|_| Fault::Message)?;
                // Never grant the entire graph again on each import.
                self.batch.import_slices = self.batch.import_slices.max(realm.import_slices());
                Ok(())
            }
        }
    }

    fn remote(realm: &mut Runtime) -> Option<&mut v8::Remote> {
        match realm {
            Runtime::V8(remote) => Some(remote),
            #[cfg(feature = "quickjs")]
            Runtime::Wasm(_) => None,
        }
    }

    pub fn submit(mut self: Box<Self>, batch: Batch, epoch: u64) -> Work<State> {
        self.batch = batch;
        self.resume(epoch)
    }
    pub fn resume(self: Box<Self>, epoch: u64) -> Work<State> {
        #[cfg(feature = "quickjs")]
        return Work::script(move |worker| self.run(worker, epoch));
        #[cfg(not(feature = "quickjs"))]
        {
            let _ = epoch;
            Work::script(move |_| self.request())
        }
    }
    #[cfg(feature = "quickjs")]
    fn run(mut self: Box<Self>, worker: Execution, epoch: u64) -> State {
        let Runtime::Wasm(realm) = &mut self.realm else {
            return self.request();
        };
        for _ in 0..self.batch.quantum(worker) {
            if realm.compiling_bundle() {
                // Only a genuine in-flight compiler reaches this phase.
                // No script, promise or nested import receives these slices.
                const MAX_PARSE: u32 = ((super::SCRIPT_BYTES + super::CLASSIC_BYTES) as u64
                    * 10_000
                    / orbita_js::STEP) as u32;
                self.batch.compiler_slices += 1;
                if self.batch.compiler_slices > MAX_PARSE {
                    return State::Failed(Fault::Timeout);
                }
            } else {
                self.batch.slices += 1;
                let initial = self.batch.initial_nodes.saturating_sub(768).min(11_520);
                if self.batch.slices > MAX_BATCH + initial + self.batch.import_slices {
                    return State::Failed(Fault::Timeout);
                }
            }
            #[cfg(feature = "web-timing")]
            let phase = match self.batch.queue.front() {
                None => 6,
                Some(step) => match step.mode {
                    Mode::Browser => 1,
                    Mode::Message if step.code == "[2]" => 5,
                    Mode::Message | Mode::Base => 2,
                    Mode::Script => 3,
                    Mode::Module => 4,
                    Mode::Value => 6,
                },
            };
            #[cfg(feature = "web-timing")]
            let started = self.batch.cost.begin();
            let p = if realm.suspended() {
                realm.resume(epoch)
            } else if let Some(s) = self.batch.queue.front_mut() {
                if s.bundle {
                    let text = core::mem::take(&mut s.code).into_owned();
                    realm.start_bundle(text, epoch, s.source)
                } else {
                    realm.start_source(&s.code, s.mode, epoch, s.source)
                }
            } else {
                realm.start("__orbita.flush()", Mode::Value, epoch)
            };
            #[cfg(feature = "web-timing")]
            self.batch.cost.end(phase, started);
            let Poll::Ready(result) = p else {
                if let Some(point) = realm.paused_at() {
                    return State::Statement(self, point);
                }
                if let Some(url) = realm.requested_module() {
                    let name = String::from(url);
                    return State::Module(self, name);
                }
                continue;
            };
            let step = self.batch.queue.pop_front();
            match result {
                Ok(value) if step.is_none() => {
                    #[cfg(feature = "web-timing")]
                    let started = self.batch.cost.begin();
                    let mut change = match Change::decode(&value) {
                        Ok(v) => v,
                        Err(e) => return State::Failed(e),
                    };
                    change.canvases = realm
                        .take_canvases()
                        .into_iter()
                        .filter_map(super::super::resources::canvas::convert)
                        .collect();
                    change.errors = change.errors.saturating_add(self.batch.exceptions);
                    for message in self.batch.messages.drain(..) {
                        change.notes.push((4, message));
                    }
                    #[cfg(feature = "web-timing")]
                    {
                        self.batch.cost.end(7, started);
                        change.cost = self.batch.cost;
                    }
                    self.batch = Batch::default();
                    return State::Complete(self, change);
                }
                Ok(_) => {}
                Err(Error::Exception(mut message)) if step.is_some_and(|s| s.page) => {
                    if self.batch.messages.len() < 8 {
                        message.truncate(message.floor_char_boundary(message.len().min(1024)));
                        self.batch.messages.push(message);
                    }
                    self.batch.exceptions += 1;
                }
                Err(Error::Timeout) => return State::Failed(Fault::Timeout),
                Err(Error::Input) => return State::Failed(Fault::Capacity),
                Err(_) => return State::Failed(Fault::Engine),
            }
        }
        State::Active(self)
    }
}

#[test]
#[cfg(feature = "quickjs")]
fn only_a_spare_cpu_amortises_long_script_dispatch() {
    let mut batch = Batch::default();
    assert_eq!(batch.quantum(Execution::Spare), WORKER_SLICES);
    for (nodes, slices) in [(1, WORKER_SLICES), (769, 0), (11_000, 200)] {
        batch.initial_nodes = nodes;
        batch.slices = slices;
        assert_eq!(batch.quantum(Execution::Spare), SPARE_SLICES);
        assert_eq!(batch.quantum(Execution::Shared), WORKER_SLICES);
        assert_eq!(batch.quantum(Execution::Ui), 1);
        assert_eq!(batch.slices, slices);
    }
}
