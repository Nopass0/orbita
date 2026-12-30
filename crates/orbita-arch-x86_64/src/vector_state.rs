//! Activate only the x87, SSE and AVX components preserved by our gates.
//! This is a per-CPU setup step. A secondary cannot accept work until it
//! has verified the same user-visible register format as the boot CPU.

use crate::{cpu, smp_ap};
use core::arch::{
    asm,
    x86_64::{__cpuid, __cpuid_count},
};
use core::sync::atomic::{AtomicU8, Ordering};

const OSXSAVE: u64 = 1 << 18;
const XSAVE_AVX: u32 = (1 << 26) | (1 << 28);
const XCR0: u32 = 7;
const YMM_OFFSET: u32 = 576;
const YMM_SIZE: u32 = 16 * 16;
const STANDARD_SIZE: u32 = YMM_OFFSET + YMM_SIZE;

static BSP_EXTENSIONS: AtomicU8 = AtomicU8::new(0);

/// Features enabled by the kernel, as opposed to raw hardware capabilities.
pub struct Features {
    /// All sixteen 256-bit registers survive user/kernel transitions.
    pub avx: bool,
    /// The processor also supports 256-bit integer AVX2 operations.
    pub avx2: bool,
}

fn supported(max: u32, flags: u32, mask: u32, size: u32, offset: u32, attributes: u32) -> bool {
    max >= 0x0d
        && flags & XSAVE_AVX == XSAVE_AVX
        && mask & XCR0 == XCR0
        && size == YMM_SIZE
        && offset == YMM_OFFSET
        && attributes & 1 == 0 // XCR0-managed, not IA32_XSS
}

fn extensions() -> u8 {
    let features = __cpuid(1).ecx;
    let structured = __cpuid_count(7, 0).ebx;
    ((structured >> 5) & 1) as u8 // AVX2
        | (((features >> 12) & 1) << 1) as u8 // FMA
        | (((features >> 29) & 1) << 2) as u8 // F16C
}

fn can_enable() -> bool {
    let max = __cpuid(0).eax;
    if max < 0x0d {
        return false;
    }
    let flags = __cpuid(1).ecx;
    if flags & XSAVE_AVX != XSAVE_AVX {
        return false;
    }
    let mask = __cpuid_count(0x0d, 0).eax;
    let ymm = __cpuid_count(0x0d, 2);
    supported(max, flags, mask, ymm.eax, ymm.ebx, ymm.ecx)
}

/// # Safety
/// Boot-time CPL0 only, before any application state exists on this CPU.
unsafe fn configure(request: bool) -> bool {
    let original = cpu::read_cr4();
    if request && can_enable() {
        let lo: u32;
        let hi: u32;
        // SAFETY: CPUID confirmed a legal, dependency-closed XCR0 mask.
        // Do not inherit firmware's choices for AVX-512, MPX or other state.
        unsafe {
            asm!("mov cr4, {}", in(reg) original | OSXSAVE, options(nostack, preserves_flags));
            asm!("xsetbv", in("ecx") 0u32, in("eax") XCR0, in("edx") 0u32,
                 options(nostack, preserves_flags));
            asm!("xgetbv", in("ecx") 0u32, out("eax") lo, out("edx") hi,
                 options(nostack, preserves_flags));
        }
        if lo == XCR0
            && hi == 0
            && __cpuid(1).ecx & (1 << 27) != 0
            && __cpuid_count(0x0d, 0).ebx == STANDARD_SIZE
        {
            return true;
        }
    }
    // Expose the SSE fallback consistently, including on firmware that
    // enabled OSXSAVE itself. User probes must not attempt XGETBV here.
    if cpu::read_cr4() & OSXSAVE != 0 {
        // SAFETY: only OSXSAVE changes. CR4.OSFXSR remains enabled.
        unsafe {
            asm!("mov cr4, {}", in(reg) original & !OSXSAVE, options(nostack, preserves_flags));
        }
    }
    false
}

fn initialize_ap() -> bool {
    let avx = cpu::avx_enabled();
    // SAFETY: called once by the SIPI trampoline, prior to AP publication.
    let active = unsafe { configure(avx) };
    let compatible =
        active == avx && (!active || extensions() == BSP_EXTENSIONS.load(Ordering::Acquire));
    #[cfg(all(
        feature = "sha256-admission",
        target_os = "uefi",
        target_feature = "sse2"
    ))]
    if compatible {
        // SAFETY: the AP cannot handle work until this callback returns.
        unsafe { cpufeatures::orbita::register_sha256_cpu() };
    }
    compatible
}

/// Select the system format and install the admission check for every AP.
/// Setting `allow_avx` to false keeps all CPUs on the x87 and SSE baseline.
///
/// # Safety
/// Call once from the boot CPU at CPL0 after ExitBootServices and before
/// starting other CPUs or installing the application gates.
pub unsafe fn initialize(allow_avx: bool) -> Features {
    // SAFETY: required by this function's boot contract.
    let avx = unsafe { configure(allow_avx) };
    let extensions = if avx { extensions() } else { 0 };
    BSP_EXTENSIONS.store(extensions, Ordering::Release);
    smp_ap::set_user_state_init(initialize_ap);
    #[cfg(all(
        feature = "sha256-admission",
        target_os = "uefi",
        target_feature = "sse2"
    ))]
    // SAFETY: after ExitBootServices, with only the BSP active. Every
    // additional worker must pass initialize_ap before publication.
    unsafe {
        cpufeatures::orbita::register_sha256_cpu()
    };
    if avx {
        // SAFETY: configuration succeeded and the AP hook is installed.
        unsafe { cpu::publish_avx_enabled() };
    }
    Features {
        avx,
        avx2: extensions & 1 != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_legacy_sized_avx_bank_even_if_more_features_exist() {
        assert!(supported(13, XSAVE_AVX, 7, 256, 576, 0));
        assert!(supported(32, u32::MAX, 0x2e7, 256, 576, 2));
        assert_eq!(STANDARD_SIZE, 832);
    }

    #[test]
    fn never_selects_a_partial_or_supervisor_only_state() {
        for mask in 0..7 {
            assert!(!supported(13, XSAVE_AVX, mask, 256, 576, 0));
        }
        assert!(!supported(12, XSAVE_AVX, 7, 256, 576, 0));
        for flags in [0, 1 << 26, 1 << 28, 1 << 27] {
            assert!(!supported(13, flags, 7, 256, 576, 0));
        }
        assert!(!supported(13, XSAVE_AVX, 7, 256, 576, 1));
        assert!(!supported(13, XSAVE_AVX, 7, 128, 576, 0));
        assert!(!supported(13, XSAVE_AVX, 7, 256, 512, 0));
    }
}
