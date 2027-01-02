//! Native x86-64 and AArch64 activity code. The only input to the compiler is the
//! verifier's linked methods. Neither an APK nor an application can supply
//! code bytes, jump addresses, service numbers or a host pointer.
use crate::{
    Error, Result,
    dex::{MAX_REGISTERS, Method},
};
use Error::State as Bad;
#[cfg(test)]
use alloc::sync::Arc;
use alloc::vec::Vec;

#[cfg(any(test, all(target_os = "none", target_arch = "aarch64")))]
mod aarch64;
#[cfg(not(all(target_os = "none", target_arch = "aarch64")))]
mod emit;
#[cfg(all(target_os = "none", target_arch = "aarch64"))]
use aarch64 as emit;

/// Upper bound on an activity entry. Every branch target charges one
/// operation, including backward branches and calls into Orbita.
pub const MAX_EVENT_STEPS: u32 = crate::activity::STEPS as u32;

#[cfg(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64")))]
mod platform {
    use super::*;
    use alloc::boxed::Box;

    /// A trusted kernel constructor for one isolated event executor.
    pub type Factory = fn(&Image) -> Result<Box<dyn Executor>>;

    static BACKEND: spin::Once<Factory> = spin::Once::new();

    /// Install the kernel entry point once, before the GUI can launch an APK.
    pub fn register(f: Factory) {
        BACKEND.call_once(|| f);
    }

    pub(crate) fn begin(image: &Image) -> Result<Box<dyn Executor>> {
        (BACKEND.get().ok_or(Bad)?)(image)
    }
}

#[cfg(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64")))]
pub(crate) use platform::begin;
#[cfg(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64")))]
pub use platform::{Factory, register};

#[cfg(all(
    test,
    feature = "stream-launch",
    feature = "storage",
    target_os = "linux",
    target_arch = "x86_64"
))]
pub(crate) mod signed_host;
#[cfg(test)]
mod tests;

/// One array of integers and opaque, event-local identities. The user
/// process never receives the address of an object in Orbita.
pub type Slots = [u64; MAX_REGISTERS];

/// Start of a verified native continuation. RDI or X0 addresses the scratch
/// array, R8D or W8 counts remaining operations and R9 or X9 bounds integers.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Byte offset from this image's executable mapping.
    pub offset: u32,
    /// Maximum number of operations including the next service call.
    pub steps: u32,
}

/// Machine registers captured at a terminating SYSCALL or SVC.
#[derive(Clone, Copy, Debug)]
pub struct Trap {
    /// Offset just after the trapping instruction, relative to the image.
    pub next: u64,
    /// RAX or X10, an index into the current method's service sites.
    pub service: u64,
    /// R8 or X8, the remaining operation count.
    pub steps: u64,
}

pub use crate::dex::Clock;

/// Independent address space for one activity event. A backend must accept
/// no other syscall ABI while these instructions own the CPU.
pub trait Executor {
    /// Opaque identity of the actual calling thread within this event. An
    /// unavailable identity cannot satisfy an application's thread check.
    /// The token stays in the backend and the trusted service layer.
    fn thread_id(&self) -> Option<core::num::NonZeroU64> {
        None
    }

    /// Number of processors available to this event. Missing platform
    /// information cannot be replaced by the host's processor count.
    fn available_processors(&self) -> Option<core::num::NonZeroU32> {
        None
    }

    /// Sample the requested native clock in nanoseconds. An unavailable
    /// source must fail the service, never supply a guessed timestamp.
    fn clock_ns(&self, _source: Clock) -> Option<u64> {
        None
    }

    /// Run until an Orbita service, a fault, or a watchdog stop. Copy back
    /// the register slots only for a normal service trap.
    fn enter(&mut self, entry: Entry, slots: &mut Slots) -> Result<Trap>;
}

/// Position-independent RX bytes and the trusted reverse map of the
/// permitted service locations. All jump displacements stay in this image.
pub struct Image {
    code: Vec<u8>,
    methods: Vec<Vec<Site>>,
    #[cfg(test)]
    reservation: Arc<()>,
    #[cfg(test)]
    pub(crate) starts: core::sync::atomic::AtomicUsize,
}

#[derive(Clone, Copy)]
struct Site {
    start: u32,
    // Zero for a computation, branch or move that never calls Orbita.
    resume: u32,
}

// The first two instructions sequences are failure returns, reachable by
// fixed relative branches. A service always has a nonzero, method-local ID.
#[cfg(not(all(target_os = "none", target_arch = "aarch64")))]
const INVALID: u32 = 0;
const GATE_LEN: u32 = emit::GATE_LEN;
const EXHAUSTED: u32 = GATE_LEN;
const TRAP_END: u32 = emit::TRAP_END;
const LIMIT: usize = 4 * 1024 * 1024;

impl Image {
    /// Executable text. Do not map the metadata or any part of the DEX.
    pub fn code(&self) -> &[u8] {
        &self.code
    }

    // Capacities, including the two production Vec headers. Exclude
    // allocator bookkeeping and the test-only executor diagnostics.
    #[cfg(all(test, feature = "stream-launch", target_os = "linux"))]
    pub(crate) fn retained_bytes(&self) -> usize {
        core::mem::size_of_val(&self.code)
            + core::mem::size_of_val(&self.methods)
            + self.code.capacity()
            + self.methods.capacity() * core::mem::size_of::<Vec<Site>>()
            + self
                .methods
                .iter()
                .map(|m| m.capacity() * core::mem::size_of::<Site>())
                .sum::<usize>()
    }

    pub(crate) fn compile(methods: &[Option<Method>]) -> Result<Self> {
        Self::compile_with(methods, &[])
    }

    // Preserve every existing method number and trap PC. The additional
    // methods are in the very same process and share its single fuel budget.
    pub(crate) fn compile_with(
        methods: &[Option<Method>],
        tail: &[Option<Method>],
    ) -> Result<Self> {
        Self::compile_linked(methods, tail, &[])
    }

    // The callback follows the provider tail so that enabling it leaves
    // every existing trusted method number and return site unchanged.
    pub(crate) fn compile_linked(
        methods: &[Option<Method>],
        tail: &[Option<Method>],
        callbacks: &[Option<Method>],
    ) -> Result<Self> {
        let mut code = Vec::new();
        emit::gate(&mut code, 0);
        emit::gate(&mut code, u32::MAX);
        let count = methods
            .len()
            .checked_add(tail.len())
            .and_then(|n| n.checked_add(callbacks.len()))
            .ok_or(Bad)?;
        let mut sites = Vec::with_capacity(count);
        for body in methods.iter().chain(tail).chain(callbacks) {
            sites.push(match body {
                Some(method) => emit::method(&mut code, method)?,
                None => Vec::new(),
            });
        }
        Ok(Self {
            code,
            methods: sites,
            #[cfg(test)]
            reservation: Arc::new(()),
            #[cfg(test)]
            starts: core::sync::atomic::AtomicUsize::new(0),
        })
    }

    // Host-only protocol test. Accept a predeclared service at the exact
    // entry PC. Refuse every scalar instruction, branch and ordinary move.
    #[cfg(test)]
    pub(crate) fn test_service_at(&self, entry: Entry) -> Result<Trap> {
        let (index, site) = self
            .methods
            .iter()
            .flat_map(|m| m.iter().enumerate())
            .find(|(_, s)| s.start == entry.offset && s.resume != 0)
            .ok_or(Bad)?;
        Ok(Trap {
            next: u64::from(site.resume),
            service: index as u64 + 1,
            steps: u64::from(entry.steps.checked_sub(1).ok_or(Bad)?),
        })
    }

    // The host interpreter never enters ring 3. Model its exclusive executor
    // per image so independent tests can run in parallel.
    #[cfg(test)]
    pub(crate) fn test_reserve(&self) -> Result<Arc<()>> {
        let lease = Arc::clone(&self.reservation);
        if Arc::strong_count(&lease) != 2 {
            return Err(Bad);
        }
        self.starts
            .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        Ok(lease)
    }

    fn site(&self, method: usize, ip: usize) -> Result<&Site> {
        self.methods.get(method).and_then(|v| v.get(ip)).ok_or(Bad)
    }

    pub(crate) fn run(
        &self,
        executor: &mut dyn Executor,
        method: usize,
        ip: usize,
        slots: &mut Slots,
        steps: &mut usize,
    ) -> Result<usize> {
        let entry = Entry {
            offset: self.site(method, ip)?.start,
            steps: u32::try_from(*steps).map_err(|_| Bad)?,
        };
        let trap = executor.enter(entry, slots)?;
        if trap.service == u64::from(u32::MAX)
            && trap.next == u64::from(EXHAUSTED + TRAP_END)
            && trap.steps == u64::from(u32::MAX)
        {
            return Err(Error::Budget);
        }
        let index = usize::try_from(trap.service)
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or(Bad)?;
        let site = self.site(method, index)?;
        if site.resume == 0
            || trap.next != u64::from(site.resume)
            || trap.steps >= u64::from(entry.steps)
        {
            return Err(Bad);
        }
        *steps = trap.steps as usize;
        Ok(index)
    }
}

/// Test the two production assemblers on self-contained scalar bodies.
/// The images stay in ordinary Rust vectors and are dropped here.
#[cfg(all(test, any(unix, windows)))]
pub(crate) fn static_scalar_sizes(body: Method) -> (usize, usize) {
    use crate::dex::Op;
    let expected: Vec<_> = body
        .ops
        .iter()
        .map(|op| matches!(op, Op::WideReturn(_) | Op::Return(_)))
        .collect();
    method_sizes(body, expected)
}

#[cfg(all(test, any(unix, windows)))]
pub(crate) fn method_sizes(body: Method, expected: Vec<bool>) -> (usize, usize) {
    let mut arm = Vec::new();
    aarch64::gate(&mut arm, 0);
    aarch64::gate(&mut arm, u32::MAX);
    let sites = aarch64::method(&mut arm, &body).unwrap();
    let image = Image::compile(&[Some(body)]).unwrap();
    for table in [&sites, &image.methods[0]] {
        assert_eq!(table.len(), expected.len());
        for (site, &service) in table.iter().zip(&expected) {
            assert_eq!(site.resume != 0, service);
        }
    }
    (
        image.code.len() - 2 * GATE_LEN as usize,
        arm.len() - 2 * aarch64::GATE_LEN as usize,
    )
}
