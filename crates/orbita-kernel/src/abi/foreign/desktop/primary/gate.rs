//! One BSP writer. Arm only between entries and consume the request once.
use core::{
    ops::Range,
    sync::atomic::{AtomicU64, Ordering},
};

const PAGE_STOP: u64 = 0x100;

pub(super) struct Window {
    root: AtomicU64,
    start: AtomicU64,
    end: AtomicU64,
    address: AtomicU64,
}

impl Window {
    pub(super) const fn new() -> Self {
        Self {
            root: AtomicU64::new(0),
            start: AtomicU64::new(0),
            end: AtomicU64::new(0),
            address: AtomicU64::new(0),
        }
    }

    pub(super) fn arm(&self, root: u64, span: &Range<u64>) -> bool {
        if root == 0
            || span.start == 0
            || span.is_empty()
            || (span.start | span.end) & 4095 != 0
            || self.root.load(Ordering::Acquire) != 0
        {
            return false;
        }
        self.start.store(span.start, Ordering::Relaxed);
        self.end.store(span.end, Ordering::Relaxed);
        self.root.store(root, Ordering::Release);
        true
    }

    pub(super) fn capture(&self, owner: u64, active: u64, address: u64, error: u64) -> Option<u64> {
        if owner == 0
            || owner != active
            || self.root.load(Ordering::Acquire) != active
            || !matches!(error, 4 | 20)
            || !(self.start.load(Ordering::Relaxed)..self.end.load(Ordering::Relaxed))
                .contains(&address)
        {
            return None;
        }
        self.address
            .compare_exchange(0, address, Ordering::Relaxed, Ordering::Relaxed)
            .ok()?;
        Some(PAGE_STOP | error)
    }

    pub(super) fn disarm(&self) -> u64 {
        self.root.store(0, Ordering::Release);
        self.address.swap(0, Ordering::Relaxed)
    }
}

pub(super) fn fault(reason: u64, address: u64, span: &Range<u64>, pc: u64) -> Option<u64> {
    if !span.contains(&address) {
        return None;
    }
    let error = reason ^ PAGE_STOP;
    match error {
        4 => Some(4),
        // A faulting x86 instruction can straddle two pages (15 bytes max).
        20 if address.checked_sub(pc)? < 15 => Some(20),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_stale_foreign_supervisor_write_and_protection_faults() {
        let window = Window::new();
        let span = 0x2000..0xa000;
        assert!(!window.arm(0, &span));
        assert!(!window.arm(1, &(0..0x3000)));
        assert!(!window.arm(1, &(0x1000..0x1000)));
        assert!(!window.arm(1, &(0x1000..0x2001)));
        assert_eq!(window.capture(1, 1, 0x2000, 20), None);
        assert!(window.arm(1, &span));
        assert!(!window.arm(2, &span));
        for (owner, active) in [(0, 0), (2, 1), (1, 2), (2, 2)] {
            assert_eq!(window.capture(owner, active, 0x2000, 4), None);
        }
        for address in [0, 0x1fff, 0xa000, u64::MAX] {
            assert_eq!(window.capture(1, 1, address, 4), None);
        }
        for error in (0..256).chain([u64::MAX]) {
            if !matches!(error, 4 | 20) {
                assert_eq!(window.capture(1, 1, 0x2000, error), None);
            }
        }
        assert_eq!(window.disarm(), 0);
        assert_eq!(window.capture(1, 1, 0x2000, 4), None);
    }

    #[test]
    fn one_stopped_frame_per_request_and_checked_instruction_boundary() {
        let window = Window::new();
        let span = 0x2000..0xa000;
        for error in [4, 20] {
            assert!(window.arm(1, &span));
            let reason = window.capture(1, 1, 0x3000, error).unwrap();
            assert_eq!(window.capture(1, 1, 0x3000, error), None);
            let address = window.disarm();
            assert_eq!(address, 0x3000);
            assert_eq!(window.disarm(), 0);
            assert_eq!(fault(reason, address, &span, address), Some(error));
            assert_eq!(fault(reason, 0, &span, address), None);
            assert_eq!(fault(error, address, &span, address), None);
            assert_eq!(fault(1, address, &span, address), None);
            assert_eq!(fault(2, address, &span, address), None);
            assert_eq!(fault(reason, address, &span, address - 14), Some(error));
            if error == 20 {
                assert_eq!(fault(reason, address, &span, address - 15), None);
                assert_eq!(fault(reason, address, &span, address + 1), None);
            }
        }
    }
}
