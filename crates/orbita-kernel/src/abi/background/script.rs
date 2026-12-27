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
    modules: bool,
    inspector: bool,
    source_limit: usize,
    package: Option<Arc<Vec<u8>>>,
    bundle: Arc<Vec<u8>>,
}

static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
static LEGACY_RESERVED: AtomicBool = AtomicBool::new(false);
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
        if program.platform() != orbita_compat::Platform::Linux {
            return;
        }
        // Format negotiation only. This immutable, aligned marker changes
        // neither the process capabilities nor any origin checks.
        let supports = |marker: &[u8; 16]| program.regions().iter().any(|region| {
            region.rights() == 1
                && region
                    .data()
                    .chunks_exact(16)
                    .any(|chunk| chunk == marker)
        });
        let modules = supports(b"OBV1:ES-MODULES1");
        let inspector = supports(b"OBV1:INSPECTOR01");
        drop(program);
        let mut pinned = RUNTIME.lock();
        if pinned.is_none() {
            *pinned = Some(Runtime {
                modules,
                inspector,
                package: None,
                bundle: image,
                source_limit: 4 << 20,
            });
            orbita_platform::log_line("desktop: v8 runtime pinned (direct ORBIMG)");
            if inspector {
                orbita_platform::log_line("desktop: v8 local inspector available");
            }
            if modules {
                orbita_platform::log_line("desktop: v8 module protocol enabled");
            }
        }
        return;
    }
    #[cfg(feature = "quickjs")]
    pin_archive(fs);
}

// Only the optional dual-engine builds support the old SDK archive.
// A missing, corrupt or incompatible native image must fail closed.
#[cfg(feature = "quickjs")]
fn pin_archive(fs: &MemoryVolume) {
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
        // This selects the transport size only. The pinned launch and its
        // permissions are identical for both versions of the protocol.
        // Old archives have no FNAME and retain their original 2 MiB limit.
        // Never interpret the label as a path or a trust decision.
        let extended = bundle.starts_with(b"\x1f\x8b\x08\x08")
            && bundle
                .get(10..)
                .is_some_and(|s| s.starts_with(b"orbita-v8-4m\0"));
        let source_limit = if extended { 4 << 20 } else { 2 << 20 };
        *pinned = Some(Runtime {
            modules: false,
            inspector: false,
            package: Some(package),
            bundle,
            source_limit,
        });
        orbita_platform::log_line("desktop: v8 runtime pinned");
    }
}

/// A one-document endpoint. Dropping a tab cancels even a worker executing
/// guest code. A new tab cannot re-use its context or take outstanding data.
struct Browser(Channel, usize, bool, bool);
impl V8Port for Browser {
    fn modules(&self) -> bool {
        self.2
    }
    fn inspector(&self) -> bool {
        self.3
    }
    fn request_limit(&self) -> usize {
        self.1
    }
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
    pub(super) direct: bool,
}

impl Worker {
    pub(super) fn resident(&self, startup: &Startup) -> Option<foreign::Resident> {
        foreign::Resident::new(self.bundle.clone(), startup)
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
        if !self.direct {
            LEGACY_RESERVED.store(false, Ordering::Release);
        }
    }
}

pub(crate) fn open(url: &str, max_source: usize) -> Option<Box<dyn V8Port>> {
    let fixture = cfg!(feature = "v8-probe") && url == TEST_DOCUMENT;
    if !fixture && !cfg!(feature = "v8-browser") {
        return None;
    }
    let (package, bundle, limit, modules, inspector) = {
        let guard = RUNTIME.lock();
        let pinned = guard.as_ref()?;
        if max_source == 0 || max_source > pinned.source_limit {
            return None;
        }
        (
            pinned.package.clone(),
            pinned.bundle.clone(),
            pinned.source_limit + (512 << 10),
            pinned.modules,
            pinned.inspector,
        )
    };
    if !fixture
        && !orbita_ui::system::script::browser_candidate(
            url,
            orbita_mm::available_persistent_frames(),
            crate::ALLOCATOR.stats().free_bytes,
        )
    {
        return None;
    }
    let binary = match &package {
        Some(pkg) => Some(orbita_process::OrbExec::parse_version(pkg).ok()?),
        None => None,
    };
    let direct = binary.is_none();
    let mut startup = Startup::new(NAME, [], []).ok()?.with_identity(65534, 65534);
    startup.capabilities = 0;
    startup.effective_capabilities = 0;
    startup.inheritable_capabilities = 0;
    startup.bounding_capabilities = 0;
    startup.ambient_capabilities = 0;
    let channel = Arc::new(Mutex::new(Exchange::new(monotonic_ms())));
    // A native worker owns a complete private root. Desktop job and
    // memory accounting therefore apply independently to every tab.
    if !direct {
        LEGACY_RESERVED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .ok()?;
    }
    let worker = Worker {
        channel: channel.clone(),
        bundle: bundle.clone(),
        direct,
        reported: false,
    };
    // On failure the worker drops here and releases the reservation.
    launch(
        NAME,
        String::new(),
        binary
            .as_ref()
            .map_or_else(|| bundle.as_slice(), |b| b.payload()),
        startup,
        None,
        false,
        None,
        Some(worker),
    )
    .ok()?;
    orbita_platform::log_line("desktop: v8 worker started");
    Some(Box::new(Browser(channel, limit, modules, inspector)))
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

/// Message transport for the static worker. Address checks use the actual
/// process mappings, never the SDK application buffer or a saved pointer.
pub(in crate::abi) fn direct(
    op: u64,
    address: u64,
    len: u64,
    memory: &mut impl orbita_compat::native::Host,
) -> Option<u64> {
    let rejected = Some(u64::MAX);
    if !EXECUTING.load(Ordering::Relaxed)
        || !RING3_EXEC.load(Ordering::Relaxed)
        || len == 0
        || len > nr::SCRIPT_REQUEST_LIMIT as u64
    {
        return rejected;
    }
    let mut guard = BRIDGE.lock();
    let Some(b) = guard.as_mut().filter(|b| b.owner == live_pid()) else {
        return rejected;
    };
    let Some(engine) = b.script.as_mut().filter(|w| w.direct) else {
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
                    q.close();
                    return rejected;
                }
                #[cfg(feature = "test-kit")]
                if packet.starts_with(b"OBV1") && packet.get(8) == Some(&150) {
                    orbita_platform::log_line("desktop: v8 inspector continued");
                }
                Some(packet.len() as u64)
            }
            Poll::Pending => {
                b.parked = Some(syscall::captured_frame());
                syscall::finish_ring3(0);
                None
            }
            _ => rejected,
        },
        nr::SCRIPT_WRITE if len <= nr::SCRIPT_REPLY_LIMIT as u64 => {
            let Some(bytes) = memory.read(address, len as usize) else {
                return rejected;
            };
            if !q.reply(bytes, now) {
                return rejected;
            }
            #[cfg(feature = "test-kit")]
            if bytes.starts_with(b"OBV1") && bytes.get(8) == Some(&22) {
                orbita_platform::log_line("desktop: v8 inspector pause requested");
            }
            if !engine.reported {
                orbita_platform::log_line("desktop: v8 reply committed (direct ORBIMG)");
                engine.reported = true;
            }
            Some(nr::SCRIPT_ACK)
        }
        _ => rejected,
    }
}
