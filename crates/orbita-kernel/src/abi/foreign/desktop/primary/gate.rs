//! One BSP writer. Arm only between entries and consume the request once.
use core::{
    ops::Range,
    sync::atomic::{AtomicU64, Ordering},
};

const PAGE_STOP: u64 = 0x100;

/// One stopped entry only. A successful first probe can cover the first
/// arm, never a second arm or a return from user mode or a resolver.
pub(super) struct CheckedRoot {
    root: u64,
    first: bool,
}

impl CheckedRoot {
    pub(super) fn begin(probe: impl FnOnce() -> Option<u64>) -> Option<Self> {
        let root = probe()?;
        (root != 0).then_some(Self {
            root,
            first: cfg!(feature = "test-compact-owner"),
        })
    }

    pub(super) fn before_arm(&mut self, probe: impl FnOnce() -> Option<u64>) -> Option<u64> {
        (core::mem::take(&mut self.first) || self.matches(probe())).then_some(self.root)
    }

    pub(super) fn matches(&self, current: Option<u64>) -> bool {
        current == Some(self.root)
    }
}

pub(super) struct Window {
    root: AtomicU64,
    start: AtomicU64,
    end: AtomicU64,
    #[cfg(feature = "test-demand-stack")]
    stack_start: AtomicU64,
    #[cfg(feature = "test-demand-stack")]
    stack_end: AtomicU64,
    address: AtomicU64,
}

impl Window {
    pub(super) const fn new() -> Self {
        Self {
            root: AtomicU64::new(0),
            start: AtomicU64::new(0),
            end: AtomicU64::new(0),
            #[cfg(feature = "test-demand-stack")]
            stack_start: AtomicU64::new(0),
            #[cfg(feature = "test-demand-stack")]
            stack_end: AtomicU64::new(0),
            address: AtomicU64::new(0),
        }
    }

    #[cfg(test)]
    fn arm(&self, root: u64, span: &Range<u64>) -> bool {
        self.arm_regions(root, Some(span), None)
    }

    // One owner and one stop slot for both ranges. Never turn the gap
    // between executable bytes and the stack into a capturable interval.
    pub(super) fn arm_regions(
        &self,
        root: u64,
        image: Option<&Range<u64>>,
        stack: Option<&Range<u64>>,
    ) -> bool {
        let invalid =
            |r: &Range<u64>| r.start == 0 || r.is_empty() || (r.start | r.end) & 4095 != 0;
        if root == 0
            || (image.is_none() && stack.is_none())
            || (!cfg!(feature = "test-demand-stack") && stack.is_some())
            || image.is_some_and(invalid)
            || stack.is_some_and(invalid)
            || image
                .zip(stack)
                .is_some_and(|(a, b)| a.start < b.end && b.start < a.end)
            || self.root.load(Ordering::Acquire) != 0
        {
            return false;
        }
        self.start
            .store(image.map_or(0, |r| r.start), Ordering::Relaxed);
        self.end
            .store(image.map_or(0, |r| r.end), Ordering::Relaxed);
        #[cfg(feature = "test-demand-stack")]
        {
            self.stack_start
                .store(stack.map_or(0, |r| r.start), Ordering::Relaxed);
            self.stack_end
                .store(stack.map_or(0, |r| r.end), Ordering::Relaxed);
        }
        self.root.store(root, Ordering::Release);
        true
    }

    pub(super) fn capture(&self, owner: u64, active: u64, address: u64, error: u64) -> Option<u64> {
        if owner == 0 || owner != active || self.root.load(Ordering::Acquire) != active {
            return None;
        }
        let image = matches!(error, 4 | 20)
            && (self.start.load(Ordering::Relaxed)..self.end.load(Ordering::Relaxed))
                .contains(&address);
        #[cfg(feature = "test-demand-stack")]
        let stack = matches!(error, 4 | 6)
            && (self.stack_start.load(Ordering::Relaxed)..self.stack_end.load(Ordering::Relaxed))
                .contains(&address);
        #[cfg(not(feature = "test-demand-stack"))]
        let stack = false;
        if !image && !stack {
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

pub(super) fn fault_in(
    reason: u64,
    address: u64,
    image: Option<&Range<u64>>,
    stack: Option<&Range<u64>>,
    pc: u64,
) -> Option<u64> {
    if cfg!(feature = "test-demand-stack") && stack.is_some_and(|s| s.contains(&address)) {
        let error = reason ^ PAGE_STOP;
        return matches!(error, 4 | 6).then_some(error);
    }
    fault(reason, address, image?, pc)
}

fn fault(reason: u64, address: u64, span: &Range<u64>, pc: u64) -> Option<u64> {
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
    fn only_the_first_arm_can_reuse_a_successful_check() {
        assert!(CheckedRoot::begin(|| None).is_none());
        assert!(CheckedRoot::begin(|| Some(0)).is_none());
        for invalid in [None, Some(0), Some(2)] {
            let mut checks = 0;
            let mut current = || {
                checks += 1;
                Some(1)
            };
            let mut entry = CheckedRoot::begin(&mut current).unwrap();
            assert_eq!(entry.before_arm(&mut current), Some(1));
            assert_eq!(
                checks,
                if cfg!(feature = "test-compact-owner") {
                    1
                } else {
                    2
                }
            );
            assert!(!entry.matches(invalid));
            assert!(entry.matches(Some(1)));
            assert_eq!(entry.before_arm(|| Some(1)), Some(1));
            assert_eq!(entry.before_arm(|| invalid), None);
        }
    }

    #[test]
    fn image_only_does_not_admit_a_write_or_an_absent_envelope() {
        let window = Window::new();
        let image = 0x2000..0x6000;
        assert!(!window.arm_regions(1, None, None));
        assert!(window.arm_regions(1, Some(&image), None));
        let reason = window.capture(1, 1, image.start, 4).unwrap();
        let address = window.disarm();
        assert_eq!(fault_in(reason, address, Some(&image), None, 0), Some(4));
        assert_eq!(
            fault_in(PAGE_STOP | 6, address, Some(&image), None, 0),
            None
        );
    }

    #[cfg(feature = "test-demand-stack")]
    #[test]
    fn private_stack_and_image_never_share_access_or_capture_the_gap() {
        let window = Window::new();
        let image = 0x2000..0x6000;
        let stack = 0xa000..0xe000;
        for bad in [0..4096, 0xa000..0xa000, 0xa001..0xe000, 0x5000..0xb000] {
            assert!(!window.arm_regions(1, Some(&image), Some(&bad)));
        }
        assert!(window.arm_regions(1, Some(&image), Some(&stack)));
        for at in [0, 0x1fff, 0x6000, 0x8000, 0x9fff, 0xe000, u64::MAX] {
            for e in [4, 6, 20] {
                assert_eq!(window.capture(1, 1, at, e), None);
            }
        }
        assert_eq!(window.capture(1, 1, image.start, 6), None);
        for e in (0..256).chain([u64::MAX]) {
            if !matches!(e, 4 | 6) {
                assert_eq!(window.capture(1, 1, stack.start, e), None);
            }
        }
        assert_eq!(window.capture(1, 2, stack.start, 6), None);
        let reason = window.capture(1, 1, stack.end - 1, 6).unwrap();
        assert_eq!(window.capture(1, 1, image.start, 4), None);
        let address = window.disarm();
        assert_eq!(
            fault_in(reason, address, Some(&image), Some(&stack), 0),
            Some(6)
        );
        assert_eq!(fault_in(reason, address, Some(&image), None, 0), None);
        assert_eq!(
            fault_in(PAGE_STOP | 20, address, None, Some(&stack), address),
            None
        );
        assert_eq!(window.capture(1, 1, address, 6), None);

        assert!(window.arm_regions(2, None, Some(&stack)));
        assert_eq!(window.capture(2, 2, image.start, 4), None);
        assert!(window.capture(2, 2, stack.start, 4).is_some());
        assert_eq!(window.disarm(), stack.start);
        assert!(window.arm(2, &image));
        assert_eq!(window.capture(2, 2, stack.start, 6), None);
        assert_eq!(window.disarm(), 0);
    }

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
