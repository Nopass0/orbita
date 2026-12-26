//! Browser-worker capabilities are issued at boot/launch, never by comparing
//! the caller's name, URL argument, process environment or command line.
use super::*;
use core::task::Poll;
use orbita_abi::{SyscallReq, nr};
use orbita_ui::system::{V8Port, script::Exchange};

const NAME: &str = "v8-engine";
const TEST_DOCUMENT: &str = "http://10.0.2.2:18167/v8";
type Channel = Arc<Mutex<Exchange>>;
struct Runtime {
    package: Arc<Vec<u8>>,
    bundle: Arc<Vec<u8>>,
}

static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
static RESERVED: AtomicBool = AtomicBool::new(false);
// Only the BSP enters a worker. This flag is set for the duration of its
// quantum, including the return from an intercepted guest context.
static EXECUTING: AtomicBool = AtomicBool::new(false);

/// Retain immutable versions from the test delivery disk before autorun.
/// No later file operation or app installation may replace these references.
pub(crate) fn pin(fs: &MemoryVolume) {
    let Ok(package) = fs.file_version("/pkg/v8-engine.orbpkg") else {
        return;
    };
    let Ok(bundle) = fs.file_version("/pkg/v8.tgz") else {
        return;
    };
    if !(1..=64 * 1024 * 1024).contains(&bundle.len()) || !bundle.starts_with(&[0x1f, 0x8b]) {
        return;
    }
    let Ok(binary) = orbita_process::OrbExec::parse_version(&package) else {
        return;
    };
    if binary.name() != NAME || binary.manifest().get("auto").is_some_and(|s| s != "0") {
        return;
    }
    let mut pinned = RUNTIME.lock();
    if pinned.is_none() {
        *pinned = Some(Runtime { package, bundle });
        orbita_platform::log_line("desktop: v8 runtime pinned");
    }
}

/// A one-document endpoint. Dropping a tab cancels even a worker executing
/// guest code. A new tab cannot re-use its context or take outstanding data.
struct Browser(Channel);
impl V8Port for Browser {
    fn send(&mut self, packet: Vec<u8>) -> bool {
        self.0.lock().send(packet, monotonic_ms())
    }
    fn receive(&mut self) -> Poll<Result<Vec<u8>, ()>> {
        self.0.lock().receive(monotonic_ms()).map(|m| m.ok_or(()))
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.0.lock().close();
    }
}

pub(super) struct Worker {
    channel: Channel,
    bundle: Arc<Vec<u8>>,
    reported: bool,
}

impl Worker {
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
        RESERVED.store(false, Ordering::Release);
    }
}

pub(crate) fn open(url: &str) -> Option<Box<dyn V8Port>> {
    if url != TEST_DOCUMENT {
        return None;
    }
    let (package, bundle) = {
        let guard = RUNTIME.lock();
        let pinned = guard.as_ref()?;
        (pinned.package.clone(), pinned.bundle.clone())
    };
    let binary = orbita_process::OrbExec::parse_version(&package).ok()?;
    let mut startup = Startup::new(NAME, [], []).ok()?.with_identity(65534, 65534);
    startup.capabilities = 0;
    startup.effective_capabilities = 0;
    startup.inheritable_capabilities = 0;
    startup.bounding_capabilities = 0;
    startup.ambient_capabilities = 0;
    let channel = Arc::new(Mutex::new(Exchange::new(monotonic_ms())));
    RESERVED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .ok()?;
    let worker = Worker {
        channel: channel.clone(),
        bundle,
        reported: false,
    };
    // On failure the worker drops here and releases the reservation.
    launch(
        NAME,
        String::new(),
        binary.payload(),
        startup,
        None,
        false,
        Some(worker),
    )
    .ok()?;
    orbita_platform::log_line("desktop: v8 worker started");
    Some(Box::new(Browser(channel)))
}

pub(super) fn enter(active: bool) {
    EXECUTING.store(active, Ordering::Relaxed);
}

pub(crate) fn restricted(op: u64) -> bool {
    let script = matches!(op, nr::SCRIPT_READ | nr::SCRIPT_WRITE | nr::SCRIPT_BUNDLE);
    if !EXECUTING.load(Ordering::Relaxed) {
        return script;
    }
    !script
        && !matches!(
            op,
            nr::EXIT
                | nr::TIME_MS
                | nr::TIME_UNIX
                | nr::RANDOM_FILL
                | nr::HEAP_GROW
                | nr::USER_PAGES
                | nr::CONTEXT_RUN
        )
}

pub(crate) fn request(op: u64, r: SyscallReq) -> u64 {
    let cap = match op {
        nr::SCRIPT_BUNDLE => nr::SCRIPT_BUNDLE_CHUNK,
        nr::SCRIPT_READ => nr::SCRIPT_REQUEST_LIMIT,
        nr::SCRIPT_WRITE => nr::SCRIPT_REPLY_LIMIT,
        _ => return u64::MAX,
    };
    if r.a4 != 0
        || (op != nr::SCRIPT_BUNDLE && r.a3 != 0)
        || r.a2 == 0
        || r.a2 > cap as u64
        || !RING3_EXEC.load(Ordering::Relaxed)
        || !mapped_user_buffer(r.a1, r.a2)
    {
        return u64::MAX;
    }
    let mut guard = BRIDGE.lock();
    let Some(b) = guard.as_mut().filter(|b| b.owner == live_pid()) else {
        return u64::MAX;
    };
    let Some(engine) = b.script.as_mut() else {
        return u64::MAX;
    };
    let now = monotonic_ms();
    let mut q = engine.channel.lock();
    if q.closed(now) {
        return u64::MAX;
    }
    match op {
        nr::SCRIPT_BUNDLE => {
            if r.a3 >= engine.bundle.len() as u64 {
                return 0;
            }
            let bytes = &engine.bundle[r.a3 as usize..];
            let n = bytes.len().min(r.a2 as usize);
            // SAFETY: immutable version outside the checked stopped root.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), r.a1 as *mut u8, n) };
            n as u64
        }
        nr::SCRIPT_READ => match q.request(r.a2 as usize, now) {
            Poll::Ready(Some(packet)) => {
                // SAFETY: the exchange checked capacity and owns this packet.
                unsafe { ptr::copy_nonoverlapping(packet.as_ptr(), r.a1 as *mut u8, packet.len()) };
                packet.len() as u64
            }
            Poll::Pending if crate::scheduler::park_alarm(now).is_some() => {
                // Resume with SCRIPT_READY. No pointer is saved for the
                // scheduler to dereference under a different address space.
                b.parked = Some(syscall::captured_frame());
                syscall::finish_ring3(0);
                0
            }
            _ => u64::MAX,
        },
        nr::SCRIPT_WRITE => {
            // SAFETY: the bounded caller slice is copied before returning.
            let bytes = unsafe { core::slice::from_raw_parts(r.a1 as *const u8, r.a2 as usize) };
            if !q.reply(bytes, now) {
                return u64::MAX;
            }
            if !engine.reported {
                orbita_platform::log_line("desktop: v8 reply committed");
                engine.reported = true;
            }
            nr::SCRIPT_ACK
        }
        _ => u64::MAX,
    }
}
