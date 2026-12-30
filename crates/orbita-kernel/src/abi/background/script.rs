//! Browser-worker capabilities are issued at boot/launch, never by comparing
//! the caller's name, URL argument, process environment or command line.
pub(crate) mod client;
use super::*;
use core::task::Poll;
use orbita_abi::nr;
use orbita_compat::native::{ScriptMemory, ScriptProtocols, ScriptQuota};
use orbita_ui::system::{V8_LARGE_REQUEST_LIMIT, V8_REPLY_LIMIT, V8_REQUEST_LIMIT, V8Port, script::Exchange};

const NAME: &str = "v8-engine";
const TEST_DOCUMENT: &str = "http://10.0.2.2:18167/v8";
#[cfg(any(feature = "web-v8-wait", feature = "v8-callbacks"))]
mod callback;
#[cfg(feature = "v8-callbacks")]
pub(crate) use callback::PULSE;
#[cfg(any(feature = "web-v8-wait", feature = "v8-callbacks"))]
type Channel = Arc<Mutex<callback::Channel>>;
#[cfg(not(any(feature = "web-v8-wait", feature = "v8-callbacks")))]
type Channel = Arc<Mutex<Exchange>>;

fn make_channel(exchange: Exchange, _group: u64) -> Channel {
    #[cfg(any(feature = "web-v8-wait", feature = "v8-callbacks"))]
    let exchange = callback::Channel::new(exchange, _group);
    Arc::new(Mutex::new(exchange))
}

struct Runtime {
    protocols: ScriptProtocols,
    memory: ScriptMemory,
    source_limit: usize,
    bundle: Arc<Vec<u8>>,
}

static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
// Only the BSP enters a worker. This flag is set for the duration of its
// quantum, including the return from an intercepted guest context.
static EXECUTING: AtomicBool = AtomicBool::new(false);

/// Retain immutable versions from the delivery disk before autorun.
/// No later file operation or app installation may replace these references.
pub(crate) fn pin(fs: &MemoryVolume) {
    if let Ok(image) = fs.file_version("/pkg/v8-engine.orbimg") {
        if image.len() > 128 << 20 {
            return;
        }
        let Ok(program) = orbita_compat::native::image::read(&image) else {
            return;
        };
        let Some(protocols) = ScriptProtocols::inspect(&program) else {
            return;
        };
        let memory = ScriptMemory::inspect(
            &program,
            orbita_abi::APP_END - orbita_abi::APP_BASE,
            MAX_JOBS,
        );
        drop(program);
        let mut pinned = RUNTIME.lock();
        if pinned.is_none() {
            *pinned = Some(Runtime {
                protocols,
                memory,
                bundle: image,
                source_limit: if protocols.large_classic {
                    V8_LARGE_REQUEST_LIMIT - V8_REPLY_LIMIT
                } else if protocols.wide_classic {
                    V8_REQUEST_LIMIT - V8_REPLY_LIMIT
                } else {
                    nr::SCRIPT_REQUEST_LIMIT - V8_REPLY_LIMIT
                },
            });
            orbita_platform::log_line("desktop: v8 runtime pinned (direct ORBIMG)");
            if protocols.inspector {
                orbita_platform::log_line("desktop: v8 local inspector available");
            }
            if protocols.stepping {
                orbita_platform::log_line("desktop: v8 stack stepping available");
            }
            if protocols.modules {
                orbita_platform::log_line("desktop: v8 module protocol enabled");
            }
            if protocols.client {
                orbita_platform::log_line("desktop: v8 sdk protocol enabled");
            }
            if protocols.console {
                orbita_platform::log_line("desktop: v8 terminal protocol enabled");
            }
        }
    }
}

/// No document or remote source can opt in by itself. Old workers and
/// machines below either memory threshold retain the previous budgets.
pub(crate) fn wide_classic() -> bool {
    let supported = cfg!(feature = "v8-browser")
        && RUNTIME
            .lock()
            .as_ref()
            .is_some_and(|p| p.protocols.wide_classic);
    supported
        && ScriptMemory::wide_classic(
            crate::scheduler::available_frames(),
            crate::ALLOCATOR.stats().free_bytes,
        )
}

/// Only a native browser with a pinned two-level protocol and the higher
/// memory margin can request this source budget for a new document.
pub(crate) fn large_classic() -> bool {
    let supported = cfg!(feature = "v8-browser")
        && RUNTIME.lock().as_ref().is_some_and(|p| p.protocols.large_classic);
    supported
        && ScriptMemory::large_classic(
            crate::scheduler::available_frames(),
            crate::ALLOCATOR.stats().free_bytes,
        )
}

/// A one-document endpoint. Dropping a tab cancels even a worker executing
/// guest code. A new tab cannot re-use its context or take outstanding data.
struct Browser(Channel, usize, ScriptProtocols);
impl V8Port for Browser {
    fn modules(&self) -> bool {
        self.2.modules
    }
    fn inspector(&self) -> bool {
        self.2.inspector
    }
    fn stack_stepping(&self) -> bool {
        self.2.stepping
    }
    #[cfg(feature = "web-online-trace")]
    fn exception_kinds(&self) -> bool {
        self.2.exception_kinds
    }
    #[cfg(feature = "web-request-profile")]
    fn late_exception_kinds(&self) -> bool {
        self.2.late_kinds
    }
    #[cfg(feature = "web-request-profile")]
    fn late_throw(&self) -> bool {
        self.2.late_throw
    }
    #[cfg(feature = "web-online-trace")]
    fn startup_timing(&self) -> bool {
        self.2.timing
    }
    #[cfg(feature = "web-online-trace")]
    fn reference_globals(&self) -> bool {
        self.2.globals
    }
    #[cfg(feature = "web-online-trace")]
    fn api_clues(&self) -> bool {
        self.2.clues
    }
    #[cfg(feature = "web-online-trace")]
    fn api_receiver(&self) -> bool {
        self.2.receiver
    }
    #[cfg(feature = "web-online-trace")]
    fn api_misses(&self) -> bool {
        self.2.misses
    }
    #[cfg(feature = "web-online-trace")]
    fn prototype_site(&self) -> bool {
        self.2.prototype_site
    }
    #[cfg(feature = "web-online-trace")]
    fn prototype_read(&self) -> bool {
        self.2.prototype_read
    }
    #[cfg(feature = "web-online-trace")]
    fn prototype_filter(&self) -> bool {
        self.2.prototype_filter
    }
    #[cfg(feature = "v8-callbacks")]
    fn pending_short_callback(&self, sequence: u32) -> bool {
        self.0.try_lock().is_some_and(|channel| channel.callback_pending(sequence))
    }
    #[cfg(feature = "web-v8-wait")]
    fn callback_waits(&self) -> Option<[u64; 8]> {
        self.0.lock().snapshot()
    }
    fn request_limit(&self) -> usize {
        self.1
    }
    fn send(&mut self, packet: Vec<u8>) -> bool {
        packet.len() <= self.1 && self.0.lock().send(packet, monotonic_ms())
    }
    fn receive(&mut self) -> Poll<Result<Vec<u8>, ()>> {
        let mut channel = self.0.lock();
        let outcome = channel.receive(monotonic_ms());
        #[cfg(feature = "web-v8-wait")]
        if let Poll::Ready(Some(bytes)) = &outcome {
            channel.collected(bytes);
        }
        outcome.map(|m| m.ok_or(()))
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.0.lock().close();
    }
}

pub(super) struct Worker {
    channel: Channel,
    source: crate::scheduler::ScriptSource,
    quota: ScriptQuota,
    reported: bool,
    #[cfg(feature = "web-online-trace")]
    pub(super) trace: Option<orbita_ui::system::script::WireTrace>,
}

impl Worker {
    pub(super) fn resident(&self, startup: &Startup) -> Option<foreign::Resident> {
        foreign::Resident::new(
            self.source.clone(),
            startup,
            self.quota,
            #[cfg(feature = "web-online-trace")]
            self.trace.is_some(),
        )
    }

    pub(super) fn ready(&self, now: u64) -> bool {
        self.channel.lock().ready(now)
    }
    pub(super) fn closed(&self, now: u64) -> bool {
        self.channel.lock().closed(now)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.channel.lock().close();
    }
}

pub(crate) fn open(_group: u64, url: &str, max_source: usize) -> Option<Box<dyn V8Port>> {
    // The legacy probe never authorizes an expanded desktop channel.
    let fixture = cfg!(feature = "v8-probe")
        && url == TEST_DOCUMENT
        && max_source <= V8_REQUEST_LIMIT - V8_REPLY_LIMIT;
    if !fixture && !cfg!(feature = "v8-browser") {
        return None;
    }
    let (bundle, limit, protocols, memory) = {
        let guard = RUNTIME.lock();
        let pinned = guard.as_ref()?;
        if max_source == 0 || max_source > pinned.source_limit {
            return None;
        }
        (
            pinned.bundle.clone(),
            if max_source > V8_REQUEST_LIMIT - V8_REPLY_LIMIT {
                V8_LARGE_REQUEST_LIMIT
            } else if max_source > nr::SCRIPT_REQUEST_LIMIT - V8_REPLY_LIMIT {
                V8_REQUEST_LIMIT
            } else {
                nr::SCRIPT_REQUEST_LIMIT
            },
            pinned.protocols,
            pinned.memory,
        )
    };
    let source = crate::scheduler::ScriptSource::new(bundle.clone());
    let quota = if !fixture {
        let frames = crate::scheduler::available_frames();
        let heap = crate::ALLOCATOR.stats().free_bytes;
        let allowance = memory
            .admit_shared(frames, heap, source.shared_pages())
            .filter(|_| {
                if limit > V8_REQUEST_LIMIT {
                    ScriptMemory::large_classic(frames, heap)
                } else {
                    limit <= nr::SCRIPT_REQUEST_LIMIT || ScriptMemory::wide_classic(frames, heap)
                }
            });
        // Use the same snapshot as the admission check. Never expose the URL.
        #[cfg(feature = "web-online-trace")]
        orbita_platform::log_line_fmt(format_args!(
            "web-online: v8 memory {frames} {heap} {}",
            u8::from(allowance.is_some())
        ));
        if !orbita_ui::system::script::browser_address(url) {
            return None;
        }
        allowance?
    } else {
        ScriptQuota::default()
    };
    // Only the independently admitted, wide document channel has this
    // growth margin. Never inherit settings from the page or desktop.
    let wide = !fixture && limit > nr::SCRIPT_REQUEST_LIMIT;
    let large = wide && limit == V8_LARGE_REQUEST_LIMIT;
    let startup = worker_startup([], wide, large).ok()?;
    let channel = if large {
        Exchange::large_document(monotonic_ms())
    } else {
        Exchange::new(monotonic_ms())
    };
    let channel = make_channel(channel, _group);
    // A native worker owns a complete private root. Desktop job and
    // memory accounting therefore apply independently to every tab.
    let worker = Worker {
        channel: channel.clone(),
        source,
        quota,
        reported: false,
        #[cfg(feature = "web-online-trace")]
        trace: Some(orbita_ui::system::script::WireTrace::new(_group)),
    };
    launch(
        NAME,
        String::new(),
        bundle.as_slice(),
        startup,
        None,
        None,
        Some(worker),
    )
    .ok()?;
    #[cfg(feature = "web-online-trace")]
    orbita_platform::log_line_fmt(format_args!(
        "web-online: v8-classic {_group} {}",
        limit - V8_REPLY_LIMIT
    ));
    orbita_platform::log_line("desktop: v8 worker started");
    Some(Box::new(Browser(channel, limit, protocols)))
}

fn unprivileged<'a>(args: impl IntoIterator<Item = &'a str>) -> Result<Startup, &'static str> {
    worker_startup(args, false, false)
}

fn worker_startup<'a>(
    args: impl IntoIterator<Item = &'a str>,
    wide: bool,
    large: bool,
) -> Result<Startup, &'static str> {
    let env = wide.then_some(("ORBITA_V8_DOCUMENT_HEAP", "96"))
        .into_iter()
        .chain((wide && large).then_some(("ORBITA_V8_CLASSIC_MIB", "12")));
    let mut startup = Startup::new("/pkg/v8-engine.orbimg", args, env)?.with_identity(65534, 65534);
    startup.capabilities = 0;
    startup.effective_capabilities = 0;
    startup.inheritable_capabilities = 0;
    startup.bounding_capabilities = 0;
    startup.ambient_capabilities = 0;
    Ok(startup)
}

/// A separate foreground process. No document channel or SDK capability
/// is installed. A terminal script cannot select the executable by name.
pub(crate) fn console(
    expression: bool,
    input: Arc<Vec<u8>>,
) -> Result<orbita_shell::ConsoleOutput, String> {
    let image = {
        let pinned = RUNTIME.lock();
        let runtime = pinned
            .as_ref()
            .filter(|worker| worker.protocols.console)
            .ok_or("js: install a native V8 worker with terminal support")?;
        runtime.bundle.clone()
    };
    let mode = if expression {
        "--js-expression"
    } else {
        "--js-script"
    };
    let startup = unprivileged([mode])?;
    if cfg!(feature = "test-kit") {
        orbita_platform::log_line_fmt(format_args!(
            "native: V8 terminal input_bytes={} expression={} sdk=0 network=offline",
            input.len(),
            expression
        ));
    }
    orbita_compat::native::image::prepare(&image, |program| {
        foreign::javascript(program, startup, input)
    })
    .map_err(|_| "js: invalid native V8 worker")?
}

pub(super) fn enter(active: bool) {
    EXECUTING.store(active, Ordering::Relaxed);
}

/// The worker never enters the public SDK syscall dispatcher. All
/// supported calls, including messages, go through the private process.
pub(crate) fn executing() -> bool {
    EXECUTING.load(Ordering::Relaxed)
}

/// Message transport for the static worker. Address checks use the actual
/// process mappings, never the SDK application buffer or a saved pointer.
pub(in crate::abi) fn direct(
    op: u64,
    address: u64,
    len: u64,
    memory: &mut impl orbita_compat::native::Host,
    budget: &orbita_process::worker::WorkerBudget,
) -> Option<u64> {
    let rejected = Some(u64::MAX);
    if !EXECUTING.load(Ordering::Relaxed)
        || !RING3_EXEC.load(Ordering::Relaxed)
        || len == 0
        || len > V8_LARGE_REQUEST_LIMIT as u64
    {
        return rejected;
    }
    let mut guard = BRIDGE.lock();
    let Some(b) = guard.as_mut().filter(|b| b.owner == live_pid()) else {
        return rejected;
    };
    let Some(engine) = b.script.as_mut() else {
        return rejected;
    };
    let now = monotonic_ms();
    let mut q = engine.channel.lock();
    if q.closed(now) {
        return rejected;
    }
    match op {
        nr::SCRIPT_READ => match q.request(len as usize, now) {
            Poll::Ready(Some(packet)) => {
                if !memory.write(address, &packet) {
                    #[cfg(feature = "web-online-trace")]
                    if let Some(trace) = &mut engine.trace {
                        trace.request_rejected();
                    }
                    q.close();
                    return rejected;
                }
                #[cfg(feature = "web-online-trace")]
                if let Some(trace) = &mut engine.trace {
                    trace.request(&packet);
                }
                #[cfg(feature = "test-kit")]
                if packet.starts_with(b"OBV1") && packet.get(8) == Some(&150) {
                    // Record only fixed command names. Never log page text,
                    // source locations, stack names or JavaScript values.
                    match packet.get(9..11) {
                        Some([1, 5]) => orbita_platform::log_line("desktop: v8 inspector step into"),
                        Some([1, 9]) => orbita_platform::log_line("desktop: v8 inspector step out"),
                        _ => {}
                    }
                    orbita_platform::log_line("desktop: v8 inspector continued");
                }
                #[cfg(feature = "web-v8-wait")]
                q.delivered(&packet);
                Some(packet.len() as u64)
            }
            Poll::Pending => {
                b.parked = Some(syscall::captured_frame());
                syscall::finish_ring3(0);
                None
            }
            _ => {
                #[cfg(feature = "web-online-trace")]
                if let Some(trace) = &mut engine.trace {
                    trace.request_rejected();
                }
                rejected
            }
        },
        nr::SCRIPT_WRITE if len <= nr::SCRIPT_REPLY_LIMIT as u64 => {
            let Some(bytes) = memory.read(address, len as usize) else {
                #[cfg(feature = "web-online-trace")]
                if let Some(trace) = &mut engine.trace {
                    trace.reply_rejected();
                }
                return rejected;
            };
            let accepted = q.reply(bytes, now);
            #[cfg(feature = "web-online-trace")]
            if let Some(trace) = &mut engine.trace {
                if accepted {
                    trace.reply(bytes);
                } else {
                    trace.reply_rejected();
                }
            }
            if !accepted {
                return rejected;
            }
            #[cfg(any(feature = "web-v8-wait", feature = "v8-callbacks"))]
            q.accepted(bytes);
            #[cfg(feature = "test-kit")]
            if bytes.starts_with(b"OBV1") && bytes.get(8) == Some(&22) {
                orbita_platform::log_line("desktop: v8 inspector pause requested");
            }
            if !engine.reported {
                orbita_platform::log_line("desktop: v8 reply committed (direct ORBIMG)");
                #[cfg(feature = "web-online-trace")]
                orbita_platform::log_line_fmt(format_args!(
                    "web-online: v8 first-reply {}",
                    now.saturating_sub(b.started)
                ));
                if cfg!(feature = "test-kit") {
                    let (ticks, yields) = budget.counts();
                    orbita_platform::log_line_fmt(format_args!(
                        "desktop: v8 first reply pid={} elapsed_ms={} ticks={ticks} yields={yields}",
                        b.owner,
                        now.saturating_sub(b.started)
                    ));
                    #[cfg(feature = "web-online-trace")]
                    orbita_platform::log_line_fmt(format_args!(
                        "desktop: v8 resources pid={} frames={} heap={}",
                        b.owner,
                        crate::scheduler::available_frames(),
                        crate::ALLOCATOR.stats().free_bytes
                    ));
                }
                engine.reported = true;
            }
            Some(nr::SCRIPT_ACK)
        }
        _ => rejected,
    }
}
