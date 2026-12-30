//! Dispatch for the exact SHA-256 request on Orbita's x86-64 SSE2 firmware.
//! Keep probing locally until the kernel controls CPU admission. A single
//! differing result permanently restores local detection on every core.

mod census {
    use core::sync::atomic::{AtomicU8, Ordering};

    const PORTABLE: u8 = 1;
    const HARDWARE: u8 = 2;

    pub(super) struct Processors(AtomicU8);

    impl Processors {
        pub(super) const fn new() -> Self {
            Self(AtomicU8::new(0))
        }

        pub(super) fn include(&self, supported: bool) {
            let bit = if supported { HARDWARE } else { PORTABLE };
            self.0.fetch_or(bit, Ordering::AcqRel);
        }

        #[inline]
        pub(super) fn select(&self, local: impl FnOnce() -> bool) -> bool {
            match self.0.load(Ordering::Acquire) {
                HARDWARE => true,
                PORTABLE => false,
                _ => local(),
            }
        }
    }
}

#[cfg(not(test))]
static CPUS: census::Processors = census::Processors::new();

#[cfg(not(test))]
fn local() -> bool {
    // SAFETY: CPUID is available on x86-64. Check the maximum leaf before
    // checking the SHA feature on leaf 7. This never requires XGETBV.
    #[allow(unused_unsafe)]
    let max_leaf = unsafe { core::arch::x86_64::__cpuid(0) }.eax;
    if max_leaf < 7 {
        return false;
    }
    #[allow(unused_unsafe)]
    let (basic, extended) = unsafe {
        (
            core::arch::x86_64::__cpuid(1),
            core::arch::x86_64::__cpuid_count(7, 0),
        )
    };
    // Match the sha2 request in x86.rs: SSE2, SSSE3, SSE4.1 and SHA.
    basic.edx & (1 << 26) != 0
        && basic.ecx & (1 << 9) != 0
        && basic.ecx & (1 << 19) != 0
        && extended.ebx & (1 << 29) != 0
}

/// Record this processor's own CPUID result. No caller-supplied feature bits.
///
/// # Safety
/// First call on the boot CPU after leaving firmware services and before
/// starting secondary processors. Every other CPU must call this function
/// before accepting any work using this library. The hardware feature set
/// of a running CPU must be stable. No unregistered execution context may
/// observe the shared selection after the first call.
#[cfg(not(test))]
pub unsafe fn register_sha256_cpu() {
    CPUS.include(local());
}

/// Internal entry for the exact four-feature request in RustCrypto sha2.
#[doc(hidden)]
#[inline]
#[cfg(not(test))]
pub fn sha256_available() -> bool {
    CPUS.select(local)
}

#[cfg(test)]
mod tests {
    use super::census::Processors;

    #[test]
    fn unregistered_and_mixed_processors_always_request_the_local_result() {
        for first in [false, true] {
            let processors = Processors::new();
            for detected in [false, true] {
                assert_eq!(processors.select(|| detected), detected);
            }
            processors.include(first);
            processors.include(!first);
            for next in [false, true, true, false] {
                processors.include(next);
                for detected in [false, true] {
                    assert_eq!(processors.select(|| detected), detected);
                }
            }
        }
    }

    #[test]
    fn homogeneous_cpus_skip_new_probes_even_for_the_portable_backend() {
        for supported in [false, true] {
            let processors = Processors::new();
            for _ in 0..64 {
                processors.include(supported);
                assert_eq!(processors.select(|| panic!("repeated CPUID")), supported);
            }
        }
    }
}
