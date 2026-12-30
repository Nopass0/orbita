//! A short pending request can wake the active browser between frames.
//! Only diagnostic configurations read the clock and keep wait counters.
//! A live channel has one request in flight. No packet payload is retained.
use super::Exchange;
use core::ops::{Deref, DerefMut};

#[cfg(any(test, feature = "web-v8-wait"))]
struct Pending {
    sequence: u32,
    kind: u8,
    short: bool,
    begin: u64,
    taken: Option<u64>,
}

#[cfg(any(test, feature = "web-v8-wait"))]
#[derive(Default)]
struct Waits {
    pending: Option<Pending>,
    counts: [u64; 8],
    invalid: bool,
}

#[cfg(any(test, feature = "web-v8-wait"))]
fn header(packet: &[u8]) -> Option<(u32, u8)> {
    let bytes = packet.get(..9)?;
    let sequence = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    (bytes.starts_with(b"OBV1") && sequence != 0).then_some((sequence, bytes[8]))
}

#[cfg(any(test, feature = "web-v8-wait"))]
impl Waits {
    fn begin(&mut self, packet: &[u8], now: u64) -> bool {
        // Inspector controls, fragments and imports have different lifetimes.
        let Some((sequence, kind @ 16..=19)) = header(packet) else {
            return false;
        };
        self.invalid |= self.pending.is_some();
        let short = matches!(kind, 16 | 17) && packet.len() <= 9 + 1024;
        self.pending = Some(Pending {
            sequence,
            kind,
            short,
            begin: now,
            taken: None,
        });
        short
    }

    fn taken(&mut self, packet: &[u8], now: u64) {
        if let Some(wait) = self.pending.as_mut() {
            self.invalid |= header(packet) != Some((wait.sequence, wait.kind))
                || wait.taken.is_some()
                || now < wait.begin;
            wait.taken = Some(now);
        }
    }

    fn finish(&mut self, packet: &[u8], now: u64) {
        let Some(wait) = self.pending.take() else {
            return;
        };
        let Some(taken) = wait.taken else {
            self.invalid = true;
            return;
        };
        if self.invalid
            || now < taken
            || header(packet) != Some((wait.sequence, wait.kind | 128))
            || !matches!(packet.get(9), Some(0 | 1))
        {
            self.invalid = true;
            return;
        }
        let n = &mut self.counts;
        let slot = usize::from(wait.kind - 16);
        n[slot] = n[slot].saturating_add(1);
        n[4] = n[4].saturating_add(u64::from(wait.short));
        n[5] = n[5].saturating_add(taken - wait.begin);
        n[6] = n[6].saturating_add(now - taken);
        n[7] = n[7].max(now - wait.begin);
    }

    fn snapshot(&self) -> Option<[u64; 8]> {
        (!self.invalid && self.pending.is_none()).then_some(self.counts)
    }
}

pub(super) struct Channel {
    inner: Exchange,
    #[cfg(feature = "web-v8-wait")]
    waits: Waits,
    group: u64,
}

impl Channel {
    pub(super) fn new(inner: Exchange, group: u64) -> Self {
        Self {
            inner,
            #[cfg(feature = "web-v8-wait")]
            waits: Waits::default(),
            group,
        }
    }

    pub(super) fn accepted(&mut self, _bytes: &[u8]) {
        #[cfg(feature = "web-v8-wait")]
        self.waits.begin(_bytes, now_us());
        #[cfg(feature = "v8-callbacks")]
        if self.inner.short_callback_sequence().is_some() {
            PULSE.publish(self.group);
        }
    }

    #[cfg(feature = "web-v8-wait")]
    pub(super) fn collected(&mut self, bytes: &[u8]) {
        self.waits.taken(bytes, now_us());
    }

    #[cfg(feature = "web-v8-wait")]
    pub(super) fn delivered(&mut self, bytes: &[u8]) {
        self.waits.finish(bytes, now_us());
    }

    #[cfg(feature = "v8-callbacks")]
    pub(super) fn callback_pending(&self, sequence: u32) -> bool {
        #[cfg(feature = "web-v8-wait")]
        if self.waits.invalid {
            return false;
        }
        self.group != 0 && self.inner.short_callback_sequence() == Some(sequence)
    }

    #[cfg(feature = "web-v8-wait")]
    pub(super) fn snapshot(&self) -> Option<[u64; 8]> {
        (self.group != 0).then(|| self.waits.snapshot()).flatten()
    }
}

impl Deref for Channel {
    type Target = Exchange;
    fn deref(&self) -> &Exchange {
        &self.inner
    }
}
impl DerefMut for Channel {
    fn deref_mut(&mut self) -> &mut Exchange {
        &mut self.inner
    }
}

#[cfg(feature = "web-v8-wait")]
fn now_us() -> u64 {
    (crate::gui::now_s() * 1_000_000.) as u64
}

#[cfg(feature = "v8-callbacks")]
use core::sync::atomic::{AtomicU64, Ordering};

/// A hint, never a grant. The regular frame handles overwritten signals.
/// The sole producer is the BSP after an accepted SCRIPT_WRITE.
#[cfg(feature = "v8-callbacks")]
#[derive(Default)]
pub(crate) struct Pulse(AtomicU64);

#[cfg(feature = "v8-callbacks")]
pub(crate) static PULSE: Pulse = Pulse(AtomicU64::new(0));

#[cfg(feature = "v8-callbacks")]
impl Pulse {
    fn publish(&self, group: u64) {
        if group != 0 {
            self.0.store(group, Ordering::Release);
        }
    }
    pub(crate) fn take(&self) -> Option<u64> {
        if self.0.load(Ordering::Acquire) == 0 {
            return None;
        }
        let group = self.0.swap(0, Ordering::AcqRel);
        (group != 0).then_some(group)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const Q: &[u8] = b"OBV1\x03\0\0\0\x10";
    const A: &[u8] = b"OBV1\x03\0\0\0\x90\x01";

    #[test]
    fn only_completed_intervals_are_attributed_to_the_matching_callback() {
        let mut waits = Waits::default();
        assert!(waits.begin(Q, 100));
        assert_eq!(waits.snapshot(), None);
        waits.taken(Q, 202);
        waits.finish(A, 209);
        assert_eq!(waits.snapshot(), Some([1, 0, 0, 0, 1, 102, 7, 109]));
        let mut q = [0; 9 + 1025];
        q[..9].copy_from_slice(Q);
        assert!(!waits.begin(&q, 220));
        waits.taken(&q, 222);
        waits.finish(A, 340);
        assert_eq!(waits.snapshot(), Some([2, 0, 0, 0, 1, 104, 125, 120]));
    }

    #[test]
    fn no_pulse_for_entropy_canvas_modules_or_terminal_replies() {
        for k in [0, 1, 2, 3, 18, 19, 20, 21, 22, 255] {
            let mut q = *b"OBV1\x03\0\0\0\x10";
            q[8] = k;
            assert!(!Waits::default().begin(&q, 0));
        }
        assert!(!Waits::default().begin(b"OBV1\0\0\0\0\x10", 0));
        assert!(!Waits::default().begin(&Q[..8], 0));
        assert!(!Waits::default().begin(b"OBV2\x03\0\0\0\x10", 0));
    }

    #[test]
    fn mismatched_replayed_and_backwards_measurements_never_become_timing_data() {
        for failure in 0..8 {
            let mut w = Waits::default();
            w.begin(Q, 7);
            if failure != 0 {
                w.taken(
                    if failure == 1 { A } else { Q },
                    if failure == 2 { 6 } else { 8 },
                );
            }
            if failure == 3 {
                w.taken(Q, 9);
            }
            let mut answer = *b"OBV1\x03\0\0\0\x90\x01";
            if failure == 4 {
                answer[4] = 4;
            }
            if failure == 5 {
                answer[8] = 145;
            }
            if failure == 6 {
                answer[9] = 2;
            }
            w.finish(&answer, if failure == 7 { 7 } else { 11 });
            assert_eq!(w.snapshot(), None);
        }
    }

    #[cfg(feature = "v8-callbacks")]
    #[test]
    fn a_pulse_has_no_queue_and_is_consumed_once() {
        let pulse = Pulse::default();
        pulse.publish(0);
        assert_eq!(pulse.take(), None);
        pulse.publish(37);
        pulse.publish(48);
        assert_eq!(pulse.take(), Some(48));
        assert_eq!(pulse.take(), None);
    }
}
