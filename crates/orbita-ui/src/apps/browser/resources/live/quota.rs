//! A per-document sliding window independent of the finite resource
//! budget. Reserve the entire permitted body before starting a GET.
//! Aborted or failed transfers never earn an immediate refund.
use alloc::collections::VecDeque;
const CALLS: usize = 160;
const BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Quota {
    entries: VecDeque<(u64, usize)>,
    charged: usize,
    earliest: u64,
}
impl Quota {
    pub(super) fn reserve(&mut self, now: u64, cap: usize) -> bool {
        while self
            .entries
            .front()
            .is_some_and(|(t, _)| now.saturating_sub(*t) >= 60_000)
        {
            if let Some((_, n)) = self.entries.pop_front() {
                self.charged -= n;
            }
        }
        if now < self.earliest || self.entries.len() >= CALLS || cap > BYTES - self.charged {
            return false;
        }
        self.entries.push_back((now, cap));
        self.charged += cap;
        self.earliest = now.saturating_add(120);
        true
    }
    pub(super) fn received(&mut self, size: usize) {
        if let Some((_, n)) = self.entries.back_mut() {
            let refund = n.saturating_sub(size);
            *n -= refund;
            self.charged -= refund;
        }
    }
}

#[test]
fn hls_live_request_and_byte_windows_survive_bursts_and_cancellation() {
    let mut q = Quota::default();
    for n in 0..16 {
        assert!(q.reserve(n * 160, 1024 * 1024));
        assert!(!q.reserve(n * 160 + 80, 1));
    }
    assert!(!q.reserve(59_999, 1));
    assert!(q.reserve(60_000, 1024 * 1024));
    let mut q = Quota::default();
    for n in 0..CALLS {
        assert!(q.reserve(n as u64 * 150, 1024 * 1024));
        q.received(1);
    }
    assert!(!q.reserve(59_999, 1));
    assert!(q.reserve(60_000, 1024 * 1024));
}
