//! Same-process user execution. A runtime can supply a separate stack,
//! instruction stream and TLS pointer. SYSCALL or a timer interrupt returns
//! the registers to the runtime before interpreting the guest's syscall ABI.
//! Both user contexts have the same privileges and share an address space.

pub mod linux;

/// The user context issued SYSCALL. RCX and R11 follow the x86-64 ABI.
pub const SYSCALL: u64 = 1;
/// A quantum elapsed. Resume with all registers intact.
pub const TIMER: u64 = 2;
/// The first request moved this job to the main scheduler. Retry unchanged.
pub const RETRY: u64 = 3;

/// First byte eligible for a statically addressed executable.
pub const FIXED_BASE: u64 = 2 << 20;
/// End of the optional exclusive identity window for ET_EXEC binaries.
pub const FIXED_END: u64 = 160 << 20;

/// Start of the anonymous heap.
pub const LOW: u64 = 64 << 39;
/// Exclusive limit of user context addresses, below the canonical hole.
pub const HIGH: u64 = 112 << 39;

/// Sparse anonymous range, outside the allocator's private heap.
pub const MAP_BASE: u64 = 80 << 39;
/// Maximum number of bytes requested in one page operation.
pub const MAP_CHUNK: u64 = 2 << 20;
/// Allocate new zeroed pages. Reject any overlap.
pub const COMMIT: u64 = 1;
/// Change access on a fully committed range.
pub const PROTECT: u64 = 2;
/// Release present pages and empty intermediate tables.
pub const RELEASE: u64 = 3;
/// Duplicate a bounded range into an inactive address space owned by this runtime.
pub const COPY_RANGE: u64 = 4;
/// Swap both the sparse and fixed mappings with a numbered inactive address space.
pub const EXCHANGE: u64 = 5;
/// Release all private pages of a numbered inactive address space.
pub const DISCARD: u64 = 6;
/// Give existing target leaves the backing of an active sparse range.
/// The target keeps its own protection. Arguments are target address,
/// length and an encoded source address plus destination slot.
pub const ALIAS: u64 = 7;
/// Import already shared file pages from a parked space of this runtime.
/// The arguments match [ALIAS], but the slot names the source, not the
/// destination. Both ranges must be user-accessible. A read-only source
/// cannot back a writable target.
pub const ALIAS_FROM: u64 = 8;
/// Detach aliases in a readable, non-writable sparse range of the active
/// context. Arguments are address, length and zero. Preserve all access
/// bits and bytes. A failed request leaves all mappings unchanged.
pub const PRIVATE_COPY: u64 = 9;
/// Per-process inactive slots, numbered 1 through this inclusive bound.
/// The Linux ABI reserves the last position for image replacement.
/// Child positions are allocated only as needed, up to the process limit.
pub const PARKED_SPACES: usize = 128;
const _: () = assert!(PARKED_SPACES < 4096);

/// Validate the last page-operation argument according to the operation.
/// Only memory protection flags have a three-bit representation. Numbered
/// private copies and the reserved exec slot use the full slot range.
pub fn valid_page_argument(operation: u64, value: u64) -> bool {
    match operation {
        COMMIT | PROTECT => value <= 7,
        RELEASE | PRIVATE_COPY => value == 0,
        COPY_RANGE | EXCHANGE | DISCARD => (1..=PARKED_SPACES as u64).contains(&value),
        ALIAS => alias_source(value).is_some(),
        ALIAS_FROM => parked_alias_source(value).is_some(),
        _ => false,
    }
}

#[test]
fn slot_numbers_are_independent_of_page_protection_flags() {
    for op in [COPY_RANGE, EXCHANGE, DISCARD] {
        assert!(!valid_page_argument(op, 0));
        for slot in 1..=PARKED_SPACES as u64 {
            assert!(valid_page_argument(op, slot));
        }
        assert!(!valid_page_argument(op, PARKED_SPACES as u64 + 1));
        assert!(!valid_page_argument(op, u64::MAX));
    }
    for op in [COMMIT, PROTECT] {
        assert!(valid_page_argument(op, 7));
        assert!(!valid_page_argument(op, 8));
    }
    for op in [RELEASE, PRIVATE_COPY] {
        assert!(valid_page_argument(op, 0));
        assert!(!valid_page_argument(op, 1));
    }
    assert!(valid_page_argument(ALIAS, MAP_BASE));
    assert!(!valid_page_argument(ALIAS_FROM, MAP_BASE));
    assert!(valid_page_argument(ALIAS_FROM, MAP_BASE | PARKED_SPACES as u64));
    assert!(!valid_page_argument(u64::MAX, 0));
}

/// Pack an aligned user source and destination slot for [ALIAS].
/// Slot 0 means the currently stopped address space.
pub fn alias_argument(source: u64, slot: u32) -> Option<u64> {
    if source & 4095 != 0 || !(MAP_BASE..HIGH).contains(&source) || slot as usize > PARKED_SPACES {
        return None;
    }
    Some(source | u64::from(slot))
}

/// Decode the third argument of [ALIAS], rejecting all reserved bits.
pub fn alias_source(value: u64) -> Option<(u64, u32)> {
    let source = value & !4095;
    let slot = (value & 4095) as u32;
    alias_argument(source, slot).map(|_| (source, slot))
}

/// [ALIAS_FROM] always needs a parked source. Never interpret slot zero
/// as a fallback to the current address space.
pub fn parked_alias_source(value: u64) -> Option<(u64, u32)> {
    alias_source(value).filter(|&(_, slot)| slot != 0)
}

#[test]
fn parked_alias_rejects_active_or_out_of_range_slots() {
    assert_eq!(parked_alias_source(MAP_BASE), None);
    assert_eq!(parked_alias_source(MAP_BASE | 1), Some((MAP_BASE, 1)));
    assert_eq!(parked_alias_source(MAP_BASE | (PARKED_SPACES as u64 + 1)), None);
    assert_eq!(parked_alias_source(HIGH | 1), None);
    assert_eq!(parked_alias_source(FIXED_BASE | 1), None);
}

#[test]
fn aliases_only_name_sparse_memory_and_existing_slot_numbers() {
    for slot in 0..=PARKED_SPACES as u32 {
        let value = alias_argument(HIGH - 4096, slot).unwrap();
        assert_eq!(alias_source(value), Some((HIGH - 4096, slot)));
    }
    for address in [0, FIXED_BASE, MAP_BASE - 4096, MAP_BASE + 1, HIGH, u64::MAX] {
        assert!(alias_argument(address, 0).is_none());
    }
    assert!(alias_argument(MAP_BASE, PARKED_SPACES as u32 + 1).is_none());
    assert_eq!(parked_alias_source(MAP_BASE | 8), Some((MAP_BASE, 8)));
    assert_eq!(alias_source(MAP_BASE | 128), Some((MAP_BASE, 128)));
    assert!(alias_source(MAP_BASE | 129).is_none());
    assert!(alias_source(MAP_BASE | 0x800).is_none());
}

/// User-visible x86-64 state. The caller cannot choose the page-table root,
/// segment selectors or privileged flags. All fields accept every bit pattern.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Registers {
    /// Saved RAX.
    pub rax: u64,
    /// Saved RBX.
    pub rbx: u64,
    /// Saved RCX.
    pub rcx: u64,
    /// Saved RDX.
    pub rdx: u64,
    /// Saved RSI.
    pub rsi: u64,
    /// Saved RDI.
    pub rdi: u64,
    /// Saved RBP.
    pub rbp: u64,
    /// Saved R8.
    pub r8: u64,
    /// Saved R9.
    pub r9: u64,
    /// Saved R10.
    pub r10: u64,
    /// Saved R11.
    pub r11: u64,
    /// Saved R12.
    pub r12: u64,
    /// Saved R13.
    pub r13: u64,
    /// Saved R14.
    pub r14: u64,
    /// Saved R15.
    pub r15: u64,
    /// Saved RIP.
    pub rip: u64,
    /// Saved RFLAGS.
    pub rflags: u64,
    /// Saved RSP.
    pub rsp: u64,
    /// User-mode thread pointer (FS).
    pub fs_base: u64,
    /// Must be zero. Keeps the FX area aligned.
    pub reserved: u64,
    /// x87, SSE and MXCSR state in FXSAVE64 format.
    pub fpu: [u8; 512],
    /// Upper 128 bits of YMM0 through YMM15, in register order.
    /// Separate from FXSAVE, with no user-supplied XSAVE control fields.
    pub ymm_hi: [u8; 256],
}

/// Size of the original context with only x87 and SSE state.
pub const LEGACY_SIZE: usize = core::mem::offset_of!(Registers, ymm_hi);

/// Whether AVX instructions can be used by the current execution context.
/// Query once at initialization. OSXSAVE must be set before reading XCR0.
#[cfg(target_arch = "x86_64")]
pub fn avx_enabled() -> bool {
    const REQUIRED: u32 = (1 << 26) | (1 << 27) | (1 << 28);
    if core::arch::x86_64::__cpuid(1).ecx & REQUIRED != REQUIRED {
        return false;
    }
    let lo: u32;
    // SAFETY: CPUID confirms XSAVE, OSXSAVE, and AVX. XCR0 always exists
    // in that case, and XGETBV with ECX=0 is unprivileged.
    unsafe {
        core::arch::asm!(
            "xgetbv", in("ecx") 0u32, out("eax") lo, out("edx") _,
            options(nomem, nostack, preserves_flags)
        );
    }
    lo & 7 == 7
}

/// Architectures other than x86-64 do not expose x86 vector state.
#[cfg(not(target_arch = "x86_64"))]
pub const fn avx_enabled() -> bool {
    false
}

impl Default for Registers {
    fn default() -> Self {
        // SAFETY: only integers and bytes, explicit padding.
        let mut r: Self = unsafe { core::mem::zeroed() };
        r.rflags = 0x202;
        r.fpu[0..2].copy_from_slice(&0x037fu16.to_le_bytes());
        r.fpu[24..28].copy_from_slice(&0x1f80u32.to_le_bytes());
        r
    }
}

impl Registers {
    /// Restrict status bits and reject addresses which cannot be restored.
    /// Page ownership and residency are checked separately by the kernel.
    pub fn sanitize(&mut self) -> bool {
        if self.reserved != 0
            || !((LOW..HIGH).contains(&self.rip) || (FIXED_BASE..FIXED_END).contains(&self.rip))
            || !(LOW..=HIGH).contains(&self.rsp)
            || (self.fs_base != 0
                && !(LOW..HIGH).contains(&self.fs_base)
                && !(FIXED_BASE..FIXED_END).contains(&self.fs_base))
        {
            return false;
        }
        // Arithmetic flags + direction, bit 1 and IF. No IOPL, NT or TF.
        self.rflags = (self.rflags & 0xcd5) | 0x202;
        // Keep only guaranteed MXCSR bits before FXRSTOR.
        let mxcsr = u32::from_le_bytes(self.fpu[24..28].try_into().unwrap()) & 0xffbf;
        self.fpu[24..28].copy_from_slice(&mxcsr.to_le_bytes());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn valid() -> Registers {
        Registers {
            rip: LOW,
            rsp: LOW + 0x2000,
            ..Default::default()
        }
    }
    #[test]
    fn layout_and_startup() {
        assert_eq!(LEGACY_SIZE, 672);
        assert_eq!(core::mem::size_of::<Registers>(), 928);
        assert_eq!(core::mem::align_of::<Registers>(), 16);
        assert_eq!(Registers::default().ymm_hi, [0; 256]);
        assert_eq!(core::mem::offset_of!(Registers, fpu), 160);
        let mut r = valid();
        assert!(r.sanitize());
        assert_eq!(r.rflags, 0x202);
        assert_eq!(&r.fpu[24..28], &[0x80, 0x1f, 0, 0]);
    }
    #[test]
    fn flags_and_fx_control_are_unprivileged() {
        let mut r = valid();
        r.rflags = !0;
        r.fpu.fill(255);
        r.ymm_hi.fill(0xa5);
        assert!(r.sanitize());
        assert_eq!(r.ymm_hi, [0xa5; 256]);
        assert_eq!(r.rflags, 0xed7);
        assert_eq!(&r.fpu[24..28], &[0xbf, 0xff, 0, 0]);
        r.rflags = 0;
        assert!(r.sanitize());
        assert_eq!(r.rflags, 0x202);
    }
    #[test]
    fn rejects_invalid_canonical_ranges() {
        for bad in [0, LOW - 1, HIGH, u64::MAX] {
            assert!(
                !Registers {
                    rip: bad,
                    ..valid()
                }
                .sanitize()
            );
            if bad != 0 {
                assert!(
                    !Registers {
                        fs_base: bad,
                        ..valid()
                    }
                    .sanitize()
                )
            }
            if bad != HIGH {
                assert!(
                    !Registers {
                        rsp: bad,
                        ..valid()
                    }
                    .sanitize()
                )
            }
        }
        assert!(
            !Registers {
                reserved: 1,
                ..valid()
            }
            .sanitize()
        );
        assert!(
            Registers {
                fs_base: HIGH - 1,
                rsp: HIGH,
                ..valid()
            }
            .sanitize()
        );
    }
}
