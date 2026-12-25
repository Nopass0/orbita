//! Cryptographically secure bytes from the kernel's seeded generator.
//!
//! The SDK never substitutes CPU instructions or weak process-local data
//! if the kernel cannot supply a complete request.

use crate::abi::{self, nr, AbiStatus, SyscallReq};
use core::mem::MaybeUninit;

/// Failure to initialize a complete destination.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The kernel predates this interface or this target has no syscall gate.
    Unsupported,
    /// The caller's output was outside its mapped region.
    InvalidBuffer,
    /// No secure source is ready or the reply did not confirm success.
    Unavailable,
}

/// Fill the entire buffer. Discard its contents on error, since earlier
/// chunks of a long request may already have been written.
pub fn fill(output: &mut [u8]) -> Result<(), Error> {
    // SAFETY: bytes and MaybeUninit<u8> have identical layout. The kernel
    // writes initialized bytes and never deinitializes existing memory.
    let output =
        unsafe { core::slice::from_raw_parts_mut(output.as_mut_ptr().cast(), output.len()) };
    fill_uninit(output)
}

/// Fill a possibly uninitialized buffer. Only `Ok(())` permits assuming
/// that all bytes are initialized.
pub fn fill_uninit(output: &mut [MaybeUninit<u8>]) -> Result<(), Error> {
    if cfg!(all(
        target_arch = "x86_64",
        any(target_os = "orbita", target_os = "none")
    )) {
        fill_with(output, abi::raw)
    } else if output.is_empty() {
        Ok(())
    } else {
        Err(Error::Unsupported)
    }
}

fn fill_with(
    output: &mut [MaybeUninit<u8>],
    mut call: impl FnMut(&mut SyscallReq) -> u64,
) -> Result<(), Error> {
    for chunk in output.chunks_mut(nr::RANDOM_MAX) {
        let mut req = SyscallReq::new(nr::RANDOM_FILL);
        req.a1 = chunk.as_mut_ptr() as u64;
        req.a2 = chunk.len() as u64;
        req.a3 = nr::RANDOM_FILL_V1;
        match call(&mut req) {
            nr::RANDOM_FILL_V1 => {}
            code if code == AbiStatus::Unsupported as u64 => return Err(Error::Unsupported),
            code if code == AbiStatus::InvalidArgument as u64 => return Err(Error::InvalidBuffer),
            _ => return Err(Error::Unavailable),
        }
    }
    Ok(())
}

/// Register the Orbita backend for `getrandom` 0.4 in the **final binary**.
/// Use once on the Orbita target with `getrandom_backend="custom"`.
/// The exported symbol spelling is defined by `getrandom` 0.4.
#[macro_export]
macro_rules! register_getrandom {
    () => {
        #[unsafe(no_mangle)]
        unsafe extern "Rust" fn __getrandom_v03_custom(
            dest: *mut u8,
            len: usize,
        ) -> ::core::result::Result<(), ::getrandom::Error> {
            if len == 0 {
                return Ok(());
            }
            // SAFETY: getrandom exclusively borrows this entire destination
            // for this call. Its contents may be uninitialized.
            let bytes = unsafe { ::core::slice::from_raw_parts_mut(dest.cast(), len) };
            $crate::sys::random::fill_uninit(bytes).map_err(|error| match error {
                $crate::sys::random::Error::Unsupported => ::getrandom::Error::UNSUPPORTED,
                $crate::sys::random::Error::InvalidBuffer => ::getrandom::Error::new_custom(1),
                $crate::sys::random::Error::Unavailable => ::getrandom::Error::new_custom(2),
            })
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_full_versioned_replies_initialize_the_output() {
        let mut bytes = [MaybeUninit::uninit(); 2 * nr::RANDOM_MAX + 1];
        let mut offset = 0;
        let base = bytes.as_mut_ptr() as u64;
        fill_with(&mut bytes, |req| {
            assert_eq!((req.nr, req.a1), (185, base + offset));
            let size = nr::random_fill_len(req.a2, req.a3, req.a4).unwrap();
            assert_eq!(size, if offset == 512 { 1 } else { 256 });
            // SAFETY: this test transport implements the validated request
            // using the exclusive chunk supplied by the SDK.
            unsafe { (req.a1 as *mut u8).write_bytes(0x42, size) };
            offset += req.a2;
            nr::RANDOM_FILL_V1
        })
        .unwrap();
        assert_eq!(offset, bytes.len() as u64);
        for byte in bytes {
            // SAFETY: the transport wrote and acknowledged every chunk above.
            assert_eq!(unsafe { byte.assume_init() }, 0x42);
        }
        assert_eq!(fill_with(&mut [], |_| unreachable!()), Ok(()));
    }

    #[test]
    fn old_kernels_unknown_replies_and_missing_entropy_fail_closed() {
        for (reply, error) in [
            (0, Error::Unavailable),
            (AbiStatus::Unsupported as u64, Error::Unsupported),
            (AbiStatus::IoError as u64, Error::Unavailable),
            (AbiStatus::InvalidArgument as u64, Error::InvalidBuffer),
            (nr::RANDOM_FILL_V1 + 1, Error::Unavailable),
        ] {
            let mut bytes = [MaybeUninit::uninit(); nr::RANDOM_MAX * 3];
            let mut calls = 0;
            let result = fill_with(&mut bytes, |_| {
                calls += 1;
                if calls == 1 {
                    nr::RANDOM_FILL_V1
                } else {
                    reply
                }
            });
            assert_eq!(result, Err(error));
            assert_eq!(calls, 2);
        }
    }

    #[test]
    #[cfg(not(any(target_os = "orbita", target_os = "none")))]
    fn never_issue_the_orbita_call_on_the_host() {
        let mut bytes = [0x93; 15];
        assert_eq!(fill(&mut bytes), Err(Error::Unsupported));
        assert_eq!(bytes, [0x93; 15]);
        assert_eq!(fill(&mut []), Ok(()));
    }
}
