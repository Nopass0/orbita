#![no_std]
//! An isolated JavaScript realm per web document, for the native browser.
//!
//! Only the pinned QuickJS-NG reactor is loaded as WebAssembly. Scripts enter
//! it as UTF-8 text. In addition to the initial seed and clock, the browser
//! bootstrap gets bounded random bytes for the Web Crypto integer APIs.
//! The engine and translated instructions are shared, whereas globals, stack,
//! entropy and memory are private to a realm. A caller may abandon a realm at
//! any yield point. Execution cannot outlive its owning tab.

extern crate alloc;

mod bundle;
pub use bundle::{BUNDLE_BYTES, BUNDLE_THRESHOLD};
mod canvas;
pub use canvas::{CanvasCodec, CanvasFrame};
mod debug;
pub use debug::{CallSite, Debugger, Local, Point, Trace};
mod imports;
pub use imports::ImportMap;
mod limits;
mod park;
pub use park::{Packing, Parked, Parking};
mod modules;
mod style;
pub use style::{StyleQuery, StyleTest};

use alloc::string::String;
use core::task::Poll;
use spin::Once;
use wasmi::{
    Caller, Config, Engine, Linker, Memory, Module, Store, TypedFunc, TypedResumableCall,
    TypedResumableCallHostTrap, TypedResumableCallOutOfFuel, Val,
};
use zeroize::Zeroize;

/// Maximum size of a standard message or any output, in UTF-8 bytes.
/// Larger external classic scripts use [Realm::start_bundle] exclusively.
pub const MESSAGE_BYTES: usize = 512 * 1024;
/// Initial randomness requested by QuickJS-NG for its hash keys and Math.random.
/// Web Crypto never consumes this seed or the state used by Math.random.
pub const SEED_BYTES: usize = 64;
/// Default step budget, in Wasmi units. An indivisible Wasm instruction
/// may request a larger slice, still charged to the same evaluation limit.
pub const STEP: u64 = 1_000_000;
// The bundled reactor splits long Wasm basic blocks at dispatch arms.
// Limit script evaluation separately from DOM work and meter the entire
// evaluation, including its microtasks and any suspension.
const SCRIPT_FUEL: u64 = 64_000_000;
const DOM_FUEL: u64 = 1_536_000_000;
// Parsing a minified module also consumes Wasm fuel before the first JS
// opcode runs. Allow a size-dependent extension, shared by all imports
// inside the bounded page batch. In particular a large module graph
// does not receive a fresh allowance on any suspension or nested import.
// The first 4 KiB of the entire source graph fit the base script allowance.
// Small imported modules still cost parsing work. Charging this threshold
// once per file penalised split libraries relative to the same bundle.
const BASE_SOURCE_BYTES: usize = 4096;
const PARSE_FUEL_PER_BYTE: u64 = 10_000;
const COMPILED_FUEL: u64 = 2_048_000_000;

/// A pending call cannot be replaced. Fatal errors permanently retire the
/// affected realm, avoiding a second call into a partially unwound C stack.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Invalid embedded engine or incompatible host imports.
    Engine,
    /// Caller supplied a message that does not fit in the private mailbox.
    Input,
    /// Evaluation is still suspended. Call [Realm::resume] or drop the realm.
    Busy,
    /// No suspended evaluation to resume.
    Idle,
    /// Total fuel exhausted. The realm has been retired.
    Timeout,
    /// Trap, resource exhaustion or invalid engine response. Realm retired.
    Stopped,
    /// Uncaught JavaScript exception. The realm remains usable.
    Exception(String),
}

/// Select script semantics without giving page scripts an output channel.
#[derive(Clone, Copy)]
#[repr(i32)]
pub enum Mode {
    /// A classic inline or external script. Discard its return value.
    Script = 0,
    /// Return a UTF-8 string, used for the browser's serialized DOM mailbox.
    Value = 1,
    /// A strict ECMAScript module. No system module loader is installed.
    Module = 2,
    /// Install the embedded, ahead-of-time-compiled browser DOM. This
    /// operation accepts an empty input only, never external bytecode.
    Browser = 3,
    /// Parse page input strictly as JSON and pass it to the built-in event loop.
    Message = 4,
    /// Set the base URL used by subsequent scripts. Empty resets to an
    /// opaque filename with no network or filesystem module resolution.
    Base = 5,
}

struct Host {
    limits: limits::Limits,
    seed: [u8; SEED_BYTES],
    left: usize,
    unix_ns: u64,
    monotonic_ns: u64,
    exchange: modules::Exchange,
    bundle: Option<String>,
    debug: debug::Probes,
    style: Option<StyleTest>,
    canvas: canvas::Canvas,
    probes: u16,
    imports: ImportMap,
    resolutions: u16,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.seed.zeroize();
    }
}

const BAD_FD: i32 = 8;
const FAULT: i32 = 21;
const NO_RANDOM: i32 = 29;

fn clock(mut c: Caller<Host>, id: i32, _: i64, ptr: i32) -> i32 {
    // wasi-libc uses the monotonic clock while initializing the reactor.
    // Date.now() separately requests CLOCK_REALTIME.
    let time = match id {
        0 => c.data().unix_ns,
        1 => c.data().monotonic_ns,
        _ => return 28,
    }
    .to_le_bytes();
    let Some(memory) = c.get_export("memory").and_then(|e| e.into_memory()) else {
        return FAULT;
    };
    if memory.write(&mut c, ptr as usize, &time).is_err() {
        return FAULT;
    }
    0
}

fn random(mut c: Caller<Host>, ptr: i32, n: i32) -> i32 {
    let Some(memory) = c.get_export("memory").and_then(|e| e.into_memory()) else {
        return FAULT;
    };
    let (bytes, state) = memory.data_and_store_mut(&mut c);
    let Some(next) = state.left.checked_sub(n as usize) else {
        return NO_RANDOM;
    };
    let Some(dst) = bytes
        .get_mut(ptr as usize..)
        .and_then(|b| b.get_mut(..n as usize))
    else {
        return FAULT;
    };
    let seed = &mut state.seed[next..state.left];
    dst.copy_from_slice(seed);
    seed.zeroize();
    state.left = next;
    0
}

// Separate from WASI random_get. Only the embedded browser bootstrap is
// given this capability. Repeated calls and long requests are also metered
// in web_random.h before crossing the Wasm boundary.
fn web_random(mut c: Caller<Host>, ptr: i32, n: i32) -> i32 {
    if !(1..=65536).contains(&n) {
        return 0;
    }
    let Some(memory) = c.get_export("memory").and_then(|e| e.into_memory()) else {
        return 0;
    };
    let Some(dst) = memory
        .data_mut(&mut c)
        .get_mut(ptr as usize..)
        .and_then(|b| b.get_mut(..n as usize))
    else {
        return 0;
    };
    i32::from(getrandom::getrandom(dst).is_ok())
}

fn link(engine: &Engine) -> Result<Linker<Host>, wasmi::errors::LinkerError> {
    let mut linker = Linker::<Host>::new(engine);
    let wasi = "wasi_snapshot_preview1";
    // wasi-libc retains these imports even when no stdio binding is exposed.
    linker.func_wrap(wasi, "fd_seek", |_: i32, _: i64, _: i32, _: i32| BAD_FD)?;
    linker.func_wrap(wasi, "fd_close", |_: i32| BAD_FD)?;
    linker.func_wrap(wasi, "fd_fdstat_get", |_: i32, _: i32| BAD_FD)?;
    linker.func_wrap(wasi, "fd_write", |_: i32, _: i32, _: i32, _: i32| BAD_FD)?;
    linker.func_wrap(wasi, "clock_time_get", clock)?;
    linker.func_wrap(wasi, "random_get", random)?;
    linker.func_wrap("orbita", "web_random", web_random)?;
    linker.func_wrap("orbita", "resolve", modules::resolve)?;
    linker.func_wrap("orbita", "url", modules::url)?;
    linker.func_wrap("orbita", "style", style::probe)?;
    linker.func_wrap("orbita", "canvas", canvas::frame)?;
    linker.func_wrap("orbita", "request", modules::request)?;
    linker.func_wrap("orbita", "receive", modules::receive)?;
    linker.func_wrap("orbita", "bundle", bundle::receive)?;
    linker.func_wrap("orbita", "should_pause", debug::should_pause)?;
    linker.func_wrap("orbita", "point", debug::point)?;
    Ok(linker)
}

fn compile() -> Option<Module> {
    let mut cfg = Config::default();
    cfg.consume_fuel(true)
        .set_max_recursion_depth(512)
        .set_max_stack_height(1024 * 1024)
        .set_max_cached_stacks(1);
    let engine = Engine::new(&cfg);
    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
        include_bytes!("../engine/engine.wasm.zlib"),
        2 * 1024 * 1024,
    )
    .ok()?;
    Module::new(&engine, bytes.as_slice()).ok()
}

enum Pending {
    Compiled,
    Fuel(TypedResumableCallOutOfFuel<i32>),
    Module(TypedResumableCallHostTrap<i32>),
    Statement(TypedResumableCallHostTrap<i32>),
}

/// A live QuickJS context. A suspended evaluation keeps its instruction
/// pointer, call stack, private linear memory and remaining budget here.
pub struct Realm {
    store: Store<Host>,
    memory: Memory,
    input: usize,
    evaluate: TypedFunc<(i32, i32), i32>,
    output: TypedFunc<(), i32>,
    size: TypedFunc<(), i32>,
    pending: Option<Pending>,
    compilation: Option<bundle::Budget>,
    remaining: u64,
    parse_left: u64,
    base_bytes: usize,
    // Exists only from the browser bootstrap to its first DOM flush.
    // Subresources, timers and subsequent events cannot inherit it.
    startup_credit: Option<u64>,
    initial_graph: bool,
    import_work: modules::ImportWork,
    // One-shot allowances for hydration. Only native, bounded tree sizes
    // enter this calculation. All three expire at the first DOM flush.
    mount: Mount,
    script: bool,
    stopped: bool,
}

#[derive(Default)]
struct Mount {
    script: u64,
    ready: u64,
    publish: u64,
}

impl Mount {
    fn for_nodes(nodes: usize) -> Self {
        // A page with thousands of nodes can attach controllers and publish
        // their edits during DOMContentLoaded. Keep small pages unchanged.
        let n = nodes.min(12_288).saturating_sub(768) as u64;
        Self {
            script: n * 64_000,
            ready: n * 180_000,
            publish: n * 50_000,
        }
    }

    fn take(&mut self, mode: Mode, text: &str) -> u64 {
        match mode {
            Mode::Message if text == "[2]" => core::mem::take(&mut self.ready),
            Mode::Script | Mode::Module if text.len() > 32 * 1024 => {
                let extra = self.script.min(text.len() as u64 * 6_000);
                self.script -= extra;
                extra
            }
            Mode::Value => {
                let extra = if text == "__orbita.flush()" {
                    self.publish
                } else {
                    0
                };
                *self = Self::default();
                extra
            }
            _ => 0,
        }
    }
}

impl Realm {
    /// Allow the first document mount to process an already-validated
    /// native tree. The caller also enforces a cumulative batch deadline.
    /// Normal events, timers and modules never replenish this allowance.
    pub fn with_initial_document(mut self, nodes: usize) -> Self {
        self.mount = Mount::for_nodes(nodes);
        self
    }

    /// Instantiate an isolated realm. Supply fresh OS entropy per page.
    /// Initial validation and compilation are shared across all documents.
    pub fn new(seed: [u8; SEED_BYTES]) -> Result<Self, Error> {
        Self::with_pool(seed, &limits::TOTAL)
    }

    /// Use the browser's own bounded CSS parser for media queries and
    /// feature tests. There is no document, filesystem or transport handle.
    pub fn with_styles(mut self, test: StyleTest) -> Self {
        self.store.data_mut().style = Some(test);
        self
    }

    fn with_pool(
        seed: [u8; SEED_BYTES],
        pool: &'static core::sync::atomic::AtomicUsize,
    ) -> Result<Self, Error> {
        Self::instantiate(seed, pool, None)
    }

    fn instantiate(
        seed: [u8; SEED_BYTES],
        pool: &'static core::sync::atomic::AtomicUsize,
        restored_input: Option<usize>,
    ) -> Result<Self, Error> {
        static MODULE: Once<Option<Module>> = Once::new();
        let module = MODULE.call_once(compile).as_ref().ok_or(Error::Engine)?;
        let engine = module.engine();
        let mut store = Store::new(
            engine,
            Host {
                limits: limits::Limits::new(pool),
                seed,
                left: SEED_BYTES,
                unix_ns: 0,
                monotonic_ns: 0,
                exchange: Default::default(),
                bundle: None,
                debug: Default::default(),
                style: None,
                canvas: canvas::Canvas::default(),
                probes: 0,
                imports: Default::default(),
                resolutions: 0,
            },
        );
        store.limiter(|s| &mut s.limits);
        store.set_fuel(STEP).map_err(|_| Error::Engine)?;
        let instance = link(engine)
            .map_err(|_| Error::Engine)?
            .instantiate_and_start(&mut store, module)
            .map_err(|_| Error::Engine)?;
        let memory = instance.get_memory(&store, "memory").ok_or(Error::Engine)?;
        // Restoring an in-memory realm must not run even the C initializers
        // twice. The reactor has no Wasm start section.
        let input = if let Some(offset) = restored_input {
            offset
        } else {
            instance
                .get_typed_func::<(), ()>(&store, "_initialize")
                .and_then(|f| f.call(&mut store, ()))
                .map_err(|_| Error::Engine)?;
            instance
                .get_typed_func::<(), i32>(&store, "input")
                .and_then(|f| f.call(&mut store, ()))
                .map_err(|_| Error::Engine)? as usize
        };
        let evaluate = instance
            .get_typed_func(&store, "evaluate")
            .map_err(|_| Error::Engine)?;
        let output = instance
            .get_typed_func(&store, "output")
            .map_err(|_| Error::Engine)?;
        let size = instance
            .get_typed_func(&store, "size")
            .map_err(|_| Error::Engine)?;
        Ok(Self {
            store,
            memory,
            input,
            evaluate,
            output,
            size,
            pending: None,
            compilation: None,
            remaining: 0,
            parse_left: 0,
            base_bytes: BASE_SOURCE_BYTES,
            startup_credit: None,
            initial_graph: false,
            import_work: modules::ImportWork::default(),
            mount: Mount::default(),
            script: false,
            stopped: false,
        })
    }

    fn allow_source(&mut self, n: usize) {
        let base = self.base_bytes.min(n);
        self.base_bytes -= base;
        let extra = self
            .parse_left
            .min(((n - base) as u64).saturating_mul(PARSE_FUEL_PER_BYTE));
        self.parse_left -= extra;
        self.remaining += extra;
    }

    // A browser module graph can parse templates and mount an entire
    // component before its initial evaluation yields to a DOM message.
    // Grant that work once per document, within the existing graph limit.
    fn allow_module(&mut self, n: usize) {
        if self.script && self.startup_credit.is_some() && !self.initial_graph {
            self.initial_graph = true;
            // Match the existing DOM event allowance for this first mount.
            let extra = self.parse_left.min(DOM_FUEL - SCRIPT_FUEL);
            self.parse_left -= extra;
            self.remaining += extra;
        }
        self.allow_source(n);
    }

    /// Whether [Self::resume] can continue the current evaluation.
    pub fn suspended(&self) -> bool {
        self.pending.is_some()
    }

    /// Run at most one slice of a new script. The clock is supplied by the
    /// platform in Unix milliseconds. Calls are independent of frame rate.
    pub fn start(&mut self, text: &str, mode: Mode, unix_ms: u64) -> Poll<Result<String, Error>> {
        self.start_source(text, mode, unix_ms, 0)
    }

    /// Like [Self::start], with an optional document-local source number.
    /// Only host-selected classic and module scripts receive statement probes.
    pub fn start_source(
        &mut self,
        text: &str,
        mode: Mode,
        unix_ms: u64,
        source: u16,
    ) -> Poll<Result<String, Error>> {
        if self.stopped {
            return Poll::Ready(Err(Error::Stopped));
        }
        if self.suspended() {
            return Poll::Ready(Err(Error::Busy));
        }
        if text.len() > MESSAGE_BYTES
            || matches!(mode, Mode::Browser) && !text.is_empty()
            || matches!(mode, Mode::Base)
                && !text.is_empty()
                && orbita_web::Address::parse(text).is_none()
        {
            return Poll::Ready(Err(Error::Input));
        }
        self.memory
            .write(&mut self.store, self.input, text.as_bytes())
            .map_err(|_| Error::Input)?;
        let id = self.begin(text, mode, source);
        self.step(Some((text.len() as i32, (mode as i32) | id)), unix_ms)
    }

    fn begin(&mut self, text: &str, mode: Mode, source: u16) -> i32 {
        match mode {
            Mode::Browser => self.startup_credit = Some(0),
            Mode::Value => self.startup_credit = None,
            _ => {}
        }
        self.store.data_mut().probes = 512;
        self.store.data_mut().resolutions = 512;
        self.script = matches!(mode, Mode::Script | Mode::Module);
        // A large external library and its small initializer can be separate
        // scripts. Carry forward only the unspent source allowance within
        // this startup batch. Never replenish it on resume or import.
        if self.script {
            let carry = self
                .startup_credit
                .as_mut()
                .map(core::mem::take)
                .unwrap_or(0);
            self.remaining = SCRIPT_FUEL + carry;
            self.parse_left = COMPILED_FUEL - self.remaining;
        } else {
            self.remaining = DOM_FUEL;
            self.parse_left = 0;
        }
        self.import_work = modules::ImportWork::default();
        self.base_bytes = BASE_SOURCE_BYTES;
        self.allow_source(text.len());
        self.remaining += self.mount.take(mode, text);
        if self.script && source != 0 && self.store.data().debug.active() {
            i32::from(source) << 8
        } else {
            0
        }
    }

    /// Run at most one more slice. An endless loop, including a self-queuing
    /// Promise chain, exhausts the same budget across every suspension.
    pub fn resume(&mut self, unix_ms: u64) -> Poll<Result<String, Error>> {
        if self.stopped {
            return Poll::Ready(Err(Error::Stopped));
        }
        if !self.suspended() {
            return Poll::Ready(Err(Error::Idle));
        }
        self.step(None, unix_ms)
    }

    fn step(&mut self, args: Option<(i32, i32)>, unix_ms: u64) -> Poll<Result<String, Error>> {
        // Any early failure after a call has started is fatal to this realm.
        self.stopped = true;
        let minimum = match self.pending.as_ref() {
            Some(Pending::Fuel(call)) => call.required_fuel(),
            _ => 0,
        };
        let slice = STEP.max(minimum).min(self.remaining);
        if slice == 0 || minimum > slice {
            self.pending = None;
            return Poll::Ready(Err(Error::Timeout));
        }
        self.remaining -= slice;
        let host = self.store.data_mut();
        host.unix_ns = unix_ms.saturating_mul(1_000_000);
        host.monotonic_ns = host.monotonic_ns.max(host.unix_ns);
        self.store.set_fuel(slice).map_err(|_| Error::Stopped)?;
        let call = match args {
            Some(input) => self.evaluate.call_resumable(&mut self.store, input),
            None => match self.pending.take().ok_or(Error::Idle)? {
                Pending::Fuel(call) => call.resume(&mut self.store),
                Pending::Compiled => self
                    .evaluate
                    .call_resumable(&mut self.store, (0, bundle::EXECUTE)),
                Pending::Statement(call) => {
                    self.store.data_mut().debug.paused = None;
                    self.store.data_mut().debug.trace = None;
                    call.resume(&mut self.store, &[])
                }
                Pending::Module(call) => {
                    let length = self.store.data_mut().exchange.finish();
                    call.resume(&mut self.store, &[Val::I32(length)])
                }
            },
        }
        .map_err(|_| Error::Stopped)?;
        let status = match call {
            TypedResumableCall::Finished(status) => status,
            TypedResumableCall::OutOfFuel(call) => {
                self.pending = Some(Pending::Fuel(call));
                self.stopped = false;
                return Poll::Pending;
            }
            TypedResumableCall::HostTrap(call) if self.requested_module().is_some() => {
                self.pending = Some(Pending::Module(call));
                self.stopped = false;
                return Poll::Pending;
            }
            TypedResumableCall::HostTrap(call) if self.paused_at().is_some() => {
                // Keep the unspent part of this slice. Advancing through
                // statements must neither drain nor replenish the fuel quota.
                let left = self.store.get_fuel().map_err(|_| Error::Stopped)?;
                self.remaining += left.min(slice);
                self.pending = Some(Pending::Statement(call));
                self.stopped = false;
                return Poll::Pending;
            }
            TypedResumableCall::HostTrap(_) => return Poll::Ready(Err(Error::Stopped)),
        };
        if status == -2 {
            // An interrupt or a microtask queue limit in the reactor. As
            // with exhausted Wasm fuel, retire this realm permanently.
            return Poll::Ready(Err(Error::Timeout));
        }
        if status == bundle::READY {
            let Some(budget) = self.compilation.take() else {
                return Poll::Ready(Err(Error::Stopped));
            };
            self.remaining = budget.execution(self.remaining);
            self.pending = Some(Pending::Compiled);
            self.stopped = false;
            return Poll::Pending;
        }
        if self.compilation.is_some() || !matches!(status, 0 | 1) {
            return Poll::Ready(Err(Error::Stopped));
        }
        // These two constant getters contain no page-controlled work.
        self.store.set_fuel(1024).map_err(|_| Error::Stopped)?;
        let n = self
            .size
            .call(&mut self.store, ())
            .map_err(|_| Error::Stopped)? as usize;
        let ptr = self
            .output
            .call(&mut self.store, ())
            .map_err(|_| Error::Stopped)? as usize;
        if n > MESSAGE_BYTES {
            return Poll::Ready(Err(Error::Stopped));
        }
        let bytes = self
            .memory
            .data(&self.store)
            .get(ptr..)
            .and_then(|b| b.get(..n))
            .ok_or(Error::Stopped)?;
        let text = String::from_utf8_lossy(bytes).into_owned();
        if self.script
            && status == 0
            && let Some(credit) = &mut self.startup_credit
        {
            let source_allowance = COMPILED_FUEL - SCRIPT_FUEL - self.parse_left;
            *credit = source_allowance.min(self.remaining.saturating_sub(self.import_work.fuel()));
        }
        self.stopped = false;
        Poll::Ready(if status == 1 {
            Err(Error::Exception(text))
        } else {
            Ok(text)
        })
    }
}

#[cfg(test)]
mod tests;
