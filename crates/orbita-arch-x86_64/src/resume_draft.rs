//! Host-testable return-frame validation for a cooperative ring-3 pilot.
//!
//! Not connected to the syscall or fault path. A future caller must use the
//! active session's trusted mapping, save complete guest CPU state before
//! entering general Rust code, and preserve the existing synchronous ABI.

use core::{num::NonZeroU64, ops::Range};
use crate::gdt::{USER_CODE64_SELECTOR, USER_DATA_SELECTOR};

// The pilot uses a four-level page table and only lower-half mappings.
const LOW_CANON_END: u64 = 1 << 47;
// Condition status and the guest direction flag; debug/privileged controls
// are deliberately not part of this cooperative pilot.
const STATUS_FLAGS: u64 = (1 << 0) | (1 << 2) | (1 << 4) | (1 << 6)
    | (1 << 7) | (1 << 10) | (1 << 11);
const REQUIRED_FLAGS: u64 = (1 << 1) | (1 << 9);

/// The kernel-validated return words in x86-64 privilege-transition order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct ReturnFrame {
    rip: u64,
    cs: u64,
    flags: u64,
    rsp: u64,
    ss: u64,
}

impl ReturnFrame {
    /// Get RIP, CS, flags, RSP and SS in x86-64 return-frame order.
    ///
    /// These are data only; they cannot be used to switch address spaces.
    pub const fn words(self) -> [u64; 5] {
        [self.rip, self.cs, self.flags, self.rsp, self.ss]
    }
}

/// Why a cooperative return cannot be prepared.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResumeError {
    /// Not the active execution generation, or no saved return.
    NotSuspended,
    /// The kernel-provided regions overlap or are outside the pilot's user range.
    Regions,
    /// The instruction pointer is not inside the executable user region.
    Rip,
    /// The stack cursor is not within its own writable region.
    Rsp,
}

/// Trusted executable and stack mapping bounds for one execution generation.
pub struct UserRegions {
    code: Range<u64>,
    stack: Range<u64>,
}

impl UserRegions {
    /// Record separate lower-half code and stack ranges from the page mapper.
    ///
    /// Verifying these numbers does not itself inspect page-table permissions.
    /// The calling kernel must ensure that the ranges reflect actual mappings.
    pub fn new(code: Range<u64>, stack: Range<u64>) -> Result<Self, ResumeError> {
        let valid = |r: &Range<u64>| r.start != 0 && r.start < r.end && r.end <= LOW_CANON_END;
        if !valid(&code) || !valid(&stack)
            || (code.start < stack.end && stack.start < code.end)
        {
            return Err(ResumeError::Regions);
        }
        Ok(Self { code, stack })
    }

    /// Validate captured RIP/RSP and construct a ring-3-only return frame.
    ///
    /// An empty downward-growing stack may point at its upper boundary, but
    /// the frame cannot resume at a noncanonical address. Selectors come
    /// from the kernel GDT, not from the captured user execution state.
    pub fn frame(&self, rip: u64, rsp: u64, flags: u64) -> Result<ReturnFrame, ResumeError> {
        if !self.code.contains(&rip) {
            return Err(ResumeError::Rip);
        }
        if rsp <= self.stack.start || rsp > self.stack.end || rsp >= LOW_CANON_END {
            return Err(ResumeError::Rsp);
        }
        Ok(ReturnFrame {
            rip,
            cs: u64::from(USER_CODE64_SELECTOR),
            flags: (flags & STATUS_FLAGS) | REQUIRED_FLAGS,
            rsp,
            ss: u64::from(USER_DATA_SELECTOR),
        })
    }
}

/// One suspended return tied to the kernel's execution generation.
pub struct SuspendedReturn {
    owner: NonZeroU64,
    frame: Option<ReturnFrame>,
}

impl SuspendedReturn {
    /// Save a validated frame for an active generation, without entering it.
    pub const fn new(owner: NonZeroU64, frame: ReturnFrame) -> Self {
        Self { owner, frame: Some(frame) }
    }

    /// Consume the frame only for its owning generation.
    ///
    /// A request for another owner must not consume the suspended frame.
    pub fn take(&mut self, owner: NonZeroU64) -> Result<ReturnFrame, ResumeError> {
        if owner != self.owner {
            return Err(ResumeError::NotSuspended);
        }
        self.frame.take().ok_or(ResumeError::NotSuspended)
    }

    /// Discard a frame after exit, fault or cancellation, even if never resumed.
    pub fn invalidate(&mut self) {
        self.frame = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_uses_known_user_selectors_and_only_supported_flags() {
        let regions = UserRegions::new(0x4000..0x5000, 0x8000..0x9000).unwrap();
        let frame = regions.frame(0x42ff, 0x9000, u64::MAX).unwrap();
        assert_eq!(frame.words(), [0x42ff, 0x2b, STATUS_FLAGS | REQUIRED_FLAGS, 0x9000, 0x23]);
        assert_eq!(regions.frame(0x42ff, 0x8ffe, 0).unwrap().words()[2], REQUIRED_FLAGS);
        assert_eq!(core::mem::size_of::<ReturnFrame>(), 5 * 8);
    }

    #[test]
    fn verifies_separate_code_and_stack_bounds_without_a_cpu_switch() {
        let regions = UserRegions::new(0x4000..0x5000, 0x8000..0x9000).unwrap();
        assert_eq!(regions.frame(0x5000, 0x9000, 0), Err(ResumeError::Rip));
        assert_eq!(regions.frame(0x42ff, 0x8000, 0), Err(ResumeError::Rsp));
        assert_eq!(regions.frame(0x42ff, 0x9001, 0), Err(ResumeError::Rsp));
        assert!(matches!(UserRegions::new(0x4000..0x6000, 0x5000..0x7000), Err(ResumeError::Regions)));
        let upper = UserRegions::new(0x4000..0x5000, LOW_CANON_END-8192..LOW_CANON_END).unwrap();
        assert_eq!(upper.frame(0x4000, LOW_CANON_END, 0), Err(ResumeError::Rsp));
    }

    #[test]
    fn consumes_a_return_once_and_keeps_unrelated_generations_separate() {
        let first = NonZeroU64::new(9).unwrap();
        let next = NonZeroU64::new(10).unwrap();
        let regions = UserRegions::new(0x4000..0x5000, 0x8000..0x9000).unwrap();
        let frame = regions.frame(0x4000, 0x9000, 0).unwrap();
        let mut saved = SuspendedReturn::new(first, frame);
        assert_eq!(saved.take(next), Err(ResumeError::NotSuspended));
        assert_eq!(saved.take(first), Ok(frame));
        assert_eq!(saved.take(first), Err(ResumeError::NotSuspended));
        let mut cancelled = SuspendedReturn::new(first, frame);
        cancelled.invalidate();
        assert_eq!(cancelled.take(first), Err(ResumeError::NotSuspended));
    }
}
