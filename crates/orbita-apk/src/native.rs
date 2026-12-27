//! Native x86-64 activity code. The only input to the compiler is the
//! verifier's linked methods. Neither an APK nor an application can supply
//! code bytes, jump addresses, service numbers or a host pointer.
use crate::{
    Error, Result,
    dex::{MAX_REGISTERS, Method},
};
use Error::State as Bad;
use alloc::vec::Vec;

mod emit;
#[cfg(test)]
mod aarch64;

#[cfg(target_os = "uefi")]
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

#[cfg(target_os = "uefi")]
pub(crate) use platform::begin;
#[cfg(target_os = "uefi")]
pub use platform::{Factory, register};

#[cfg(test)]
mod tests;

/// One array of integers and opaque, event-local identities. The user
/// process never receives the address of an object in Orbita.
pub type Slots = [u64; MAX_REGISTERS];

/// Start of a verified native continuation. RDI addresses the scratch
/// array, R8D counts remaining operations and R9 is the maximum integer tag.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Byte offset from this image's executable mapping.
    pub offset: u32,
    /// Maximum number of operations including the next service call.
    pub steps: u32,
}

/// Machine registers captured at a terminating SYSCALL.
#[derive(Clone, Copy, Debug)]
pub struct Trap {
    /// Offset just after the trapping instruction, relative to the image.
    pub next: u64,
    /// RAX, an index into the current method's service sites.
    pub service: u64,
    /// R8, the remaining operation count.
    pub steps: u64,
}

/// Independent address space for one activity event. A backend must accept
/// no other syscall ABI while these instructions own the CPU.
pub trait Executor {
    /// Run until an Orbita service, a fault, or a watchdog stop. Copy back
    /// the register slots only for a normal service trap.
    fn enter(&mut self, entry: Entry, slots: &mut Slots) -> Result<Trap>;
}

/// Position-independent RX bytes and the trusted reverse map of the
/// permitted service locations. All jump displacements stay in this image.
pub struct Image {
    code: Vec<u8>,
    methods: Vec<Vec<Site>>,
}

#[derive(Clone, Copy)]
struct Site {
    start: u32,
    // Zero for a computation, branch or move that never calls Orbita.
    resume: u32,
}

// The first two instructions sequences are failure returns, reachable by
// fixed relative branches. A service always has a nonzero, method-local ID.
const INVALID: u32 = 0;
const GATE_LEN: u32 = 9;
const EXHAUSTED: u32 = GATE_LEN;
const TRAP_END: u32 = GATE_LEN - 2;
const LIMIT: usize = 4 * 1024 * 1024;

impl Image {
    /// Executable text. Do not map the metadata or any part of the DEX.
    pub fn code(&self) -> &[u8] {
        &self.code
    }

    pub(crate) fn compile(methods: &[Option<Method>]) -> Result<Self> {
        let mut code = Vec::new();
        emit::gate(&mut code, 0);
        emit::gate(&mut code, u32::MAX);
        let mut sites = Vec::with_capacity(methods.len());
        for body in methods {
            sites.push(match body {
                Some(method) => emit::method(&mut code, method)?,
                None => Vec::new(),
            });
        }
        Ok(Self {
            code,
            methods: sites,
        })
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
