//! Numeric-only, one-shot input observation for a presented USB source.
//! No key, text, window object, timestamp or clipboard state is retained.
use core::fmt;

#[derive(Default)]
pub(super) struct Probe {
    claimed: bool,
}

pub(super) struct Pending {
    pid: u32,
    queued: usize,
    frames: u64,
    shown: bool,
    receivers: bool,
}

impl Probe {
    pub(super) fn prepare(
        &mut self,
        presented: Option<u32>,
        source: Option<(u32, usize)>,
        frames: u64,
        keyboard: bool,
        target: impl FnOnce() -> (bool, bool),
    ) -> Option<Pending> {
        let (pid, queued) = source?;
        if self.claimed || !keyboard || frames == 0 || pid == 0 || presented != Some(pid)
            || !(1..=31).contains(&queued)
        {
            return None;
        }
        self.claimed = true;
        let (shown, receivers) = target();
        Some(Pending { pid, queued, frames, shown, receivers })
    }
}

struct Receipt {
    before: Pending,
    delivered: bool,
    parked: bool,
    protocol: u64,
}

impl Pending {
    /// Called only after the real authenticated turn returns successfully.
    pub(super) fn finish(self, keys: usize, parked: bool, protocol: u64) -> impl fmt::Display {
        Receipt { before: self, delivered: keys == 1, parked, protocol }
    }
}

impl fmt::Display for Receipt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let before = &self.before;
        write!(f,
            "usb-key: pid={} queued={} shown={} receivers={} delivered={} frames={} parked={} protocol={}",
            before.pid, before.queued, u8::from(before.shown), u8::from(before.receivers),
            u8::from(self.delivered), before.frames, u8::from(self.parked), self.protocol,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn require_a_live_matching_presented_owner_and_a_real_queued_key() {
        let mut probe = Probe::default();
        for (presented, source, frames, keyboard) in [
            (None, Some((8, 1)), 1, true),
            (Some(8), None, 1, true),
            (Some(0), Some((0, 1)), 1, true),
            (Some(8), Some((7, 1)), 1, true),
            (Some(8), Some((8, 0)), 1, true),
            (Some(8), Some((8, 32)), 1, true),
            (Some(8), Some((8, 1)), 0, true),
            (Some(8), Some((8, 1)), 1, false),
        ] {
            assert!(probe.prepare(presented, source, frames, keyboard, || panic!()).is_none());
        }
        let first = probe.prepare(Some(8), Some((8, 31)), 4, true, || (true, true)).unwrap();
        assert_eq!(format!("{}", first.finish(1, false, 2)),
            "usb-key: pid=8 queued=31 shown=1 receivers=1 delivered=1 frames=4 parked=0 protocol=2");
        assert!(probe.prepare(Some(8), Some((8, 1)), 5, true, || panic!()).is_none());
    }

    #[test]
    fn no_retry_when_the_initial_event_has_no_live_receiver_or_no_delivery() {
        for target in [(false, false), (true, false), (true, true)] {
            let mut probe = Probe::default();
            let first = probe.prepare(Some(9), Some((9, 1)), 1, true, || target).unwrap();
            assert_eq!(format!("{}", first.finish(0, true, 0)), format!(
                "usb-key: pid=9 queued=1 shown={} receivers={} delivered=0 frames=1 parked=1 protocol=0",
                u8::from(target.0), u8::from(target.1),
            ));
            assert!(probe.prepare(Some(9), Some((9, 1)), 2, true, || panic!()).is_none());
        }
    }
}
