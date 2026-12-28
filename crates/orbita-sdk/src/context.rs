//! Run another user ABI in the calling process. Native code executes at
//! CPL3 with the caller's privileges, under Orbita's normal timer.
use crate::abi::{call, nr};
pub use orbita_abi::context::linux::Linux;
pub use orbita_abi::context::{
    COMMIT, FIXED_BASE, FIXED_END, HIGH, LOW, MAP_BASE, MAP_CHUNK, PARKED_SPACES, PROTECT, RELEASE,
    Registers,
};

/// Return to the runtime on a syscall or at a scheduling boundary.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// The register snapshot holds the pending syscall, before dispatch.
    Syscall,
    /// Resume this context later with all registers unchanged.
    Timer,
}

/// Run until the next user SYSCALL or timer tick. Returns None if this
/// kernel or process cannot host the supplied context.
///
/// # Safety
/// The loaded instruction stream must uphold the runtime's memory safety.
/// It shares all of the process's memory and can invalidate live Rust data.
/// Use only trusted binaries. A CPU fault kills the enclosing process.
pub unsafe fn enter(regs: &mut Registers) -> Option<Stop> {
    // SAFETY: the caller accepts responsibility for the shared mappings.
    unsafe { request(regs, (0, 0)) }
}

/// Resume Linux x86-64 code and allow local OS operations to return directly
/// in ring 3. Other operations and timer boundaries stop as in [enter].
/// Older kernels refuse the extra fields before running any instruction,
/// in which case the same context can be entered in the original mode.
///
/// # Safety
/// All requirements of [enter] apply. The selected context must also use
/// the Linux syscall convention and its writable output pointers must not
/// alias any live Rust references.
pub unsafe fn enter_linux(regs: &mut Registers, labels: Linux) -> Option<Stop> {
    // SAFETY: same context and mappings in both modes.
    unsafe { request(regs, labels.words()).or_else(|| enter(regs)) }
}

unsafe fn request(regs: &mut Registers, words: (u64, u64)) -> Option<Stop> {
    use orbita_abi::context;
    // Old kernels know only the x87/SSE prefix. Never truncate a live AVX
    // context. CPUID and XGETBV stay off the successful syscall path.
    let mut size = size_of::<Registers>();
    let mut retried = false;
    loop {
        match call(
            nr::CONTEXT_RUN,
            regs as *mut _ as u64,
            size as u64,
            words.0,
            words.1,
        ) {
            context::SYSCALL => return Some(Stop::Syscall),
            context::TIMER => return Some(Stop::Timer),
            context::RETRY if !retried => retried = true,
            0 if size != context::LEGACY_SIZE
                && regs.ymm_hi == [0; 256] && !context::avx_enabled() =>
            {
                size = context::LEGACY_SIZE;
            }
            _ => return None,
        }
    }
}

/// Change one aligned range of private 4 KiB pages. Size must be positive
/// and at most MAP_CHUNK. Rights are read (1), write (2), execute (4) or
/// no user access (0). Current hardware profiles implement write and user
/// access restrictions, without independent NX or execute-only support.
///
/// # Safety
/// The caller owns this address range and must ensure no live references,
/// active stacks or running code depend on a mapping being changed.
pub unsafe fn pages(operation: u64, address: u64, len: u64, rights: u32) -> bool {
    call(nr::USER_PAGES, operation, address, len, u64::from(rights)) == 1
}

/// Copy committed pages of the calling process into an unused range at the
/// same address in a parked space. The kernel supplies all physical frames.
/// A failure does not change any pages in the active space.
pub fn copy_range(slot: u32, address: u64, len: u64) -> bool {
    call(
        nr::USER_PAGES,
        orbita_abi::context::COPY_RANGE,
        address,
        len,
        slot as u64,
    ) == 1
}

/// Share an active sparse range with a second committed range of this
/// runtime. Slot zero addresses another part of the current space. A
/// nonzero slot addresses the same virtual range in a parked child.
/// Target protections survive and its old bytes are discarded on success.
///
/// # Safety
/// Both guest address spaces must be stopped. No live Rust reference can
/// point into either range. The ranges must remain safe to alias until
/// all mappings of their common backing have been released.
pub unsafe fn alias_range(slot: u32, source: u64, target: u64, len: u64) -> bool {
    let Some(argument) = orbita_abi::context::alias_argument(source, slot) else {
        return false;
    };
    call(nr::USER_PAGES, orbita_abi::context::ALIAS, target, len, argument) == 1
}

/// Share already mapped pages of a parked source with the current root.
/// An older kernel rejects the operation without changing either mapping.
///
/// # Safety
/// The source and destination must be stopped contexts of this runtime.
/// The caller checks file identity, offset and access. For immutable file
/// data, neither mapping may be writable. Before allowing any private
/// mutation, detach the corresponding pages with [private_copy]. No live
/// Rust reference may refer to either range while changing its mapping.
pub unsafe fn alias_from(slot: u32, source: u64, target: u64, len: u64) -> bool {
    let Some(argument) = orbita_abi::context::alias_argument(source, slot) else {
        return false;
    };
    slot != 0 && call(nr::USER_PAGES, orbita_abi::context::ALIAS_FROM, target, len, argument) == 1
}

/// Make each page of a read-only sparse range private without changing its
/// contents or rights. The aligned length must be in `4096..=MAP_CHUNK`.
/// A single unshared page can be used to check support. False means no
/// changes, including on older kernels or allocation failure.
///
/// # Safety
/// The caller owns the stopped context and must have no live references,
/// active stack or running code referring to the mapping being changed.
pub unsafe fn private_copy(address: u64, len: u64) -> bool {
    call(nr::USER_PAGES, orbita_abi::context::PRIVATE_COPY, address, len, 0) == 1
}

/// Exchange both sparse and fixed mappings with a private slot, initially empty.
/// Native runtime code, stack and heap outside both windows stay mapped.
///
/// # Safety
/// No live references, other execution contexts or callbacks may refer to
/// objects in either window while its page tables are not active.
pub unsafe fn exchange(slot: u32) -> bool {
    call(
        nr::USER_PAGES,
        orbita_abi::context::EXCHANGE,
        0,
        0,
        slot as u64,
    ) == 1
}

/// Release a parked space. This cannot change the caller's active mappings.
pub fn discard(slot: u32) -> bool {
    call(
        nr::USER_PAGES,
        orbita_abi::context::DISCARD,
        0,
        0,
        slot as u64,
    ) == 1
}
