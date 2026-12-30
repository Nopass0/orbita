//! Numeric-only, bounded input observation for a presented USB source.
//! No key, text, window object, timestamp or clipboard state is retained.
use core::fmt;

// Observe at most this many normal scheduler turns, including delivery.
// No extra wake-up, wait, synthetic key, or timestamp.
const FIRST_TURNS: u8 = 128;

#[derive(Default)]
pub(super) struct Probe {
    claimed: bool,
    owner: Option<u32>,
    events: u16,
    delivered: u16,
    first_turns: u8,
}

pub(super) struct Pending {
    pid: u32,
    queued: usize,
    frames: u64,
    shown: bool,
    receivers: bool,
}

impl Probe {
    /// Compare individual deliveries to a bounded number of observed
    /// actions. Collect no keys or timings, even if delivery fails.
    pub(super) fn progress(
        &mut self,
        presented: Option<u32>,
        source: Option<(u32, usize)>,
        keyboard: bool,
        keys: usize,
    ) -> Option<impl fmt::Display> {
        let (pid, pending) = source?;
        if !keyboard || Some(pid) != presented || self.owner != Some(pid)
            || !(1..=31).contains(&pending) || self.events >= 128
        {
            return None;
        }
        self.events += 1;
        self.delivered += u16::from(keys == 1);
        self.first_turns = if self.events == 1 && keys == 1 { FIRST_TURNS } else { 0 };
        let events = self.events;
        (events >= 2 && (events.is_power_of_two() || (124..=126).contains(&events)))
            .then_some(Progress(pid, events, self.delivered))
    }

    /// Emit at most one receipt for the first delivered stroke. Losing
    /// the bridge owner or seeing another key disarms this observation.
    pub(super) fn first_read(
        &mut self,
        presented: Option<u32>,
        source: Option<(u32, usize)>,
        inspect: impl FnOnce() -> Option<bool>,
    ) -> Option<impl fmt::Display> {
        if self.first_turns == 0 {
            return None;
        }
        let pid = self.owner?;
        if presented != Some(pid) || source.map(|s| s.0) != Some(pid) {
            self.first_turns = 0;
            return None;
        }
        self.first_turns -= 1;
        let focused = inspect()?;
        self.first_turns = 0;
        Some(FirstRead(pid, focused))
    }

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
        self.owner = Some(pid);
        let (shown, receivers) = target();
        Some(Pending { pid, queued, frames, shown, receivers })
    }
}

struct FirstRead(u32, bool);

impl fmt::Display for FirstRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "usb-first-read: pid={} focused={}", self.0, u8::from(self.1))
    }
}

struct Progress(u32, u16, u16);

impl fmt::Display for Progress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "usb-strokes: pid={} events={} delivered={}", self.0, self.1, self.2)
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

    fn delivered(keys: usize) -> Probe {
        let mut probe = Probe::default();
        probe.prepare(Some(7), Some((7, 1)), 2, true, || (true, true)).unwrap();
        assert!(probe.progress(Some(7), Some((7, 1)), true, keys).is_none());
        probe
    }

    #[test]
    fn first_read_is_optional_and_bounded_even_if_no_second_key_follows() {
        for focused in [true, false] {
            let mut probe = delivered(1);
            for _ in 1..FIRST_TURNS {
                assert!(probe.first_read(Some(7), Some((7, 0)), || None).is_none());
            }
            let row = format!("{}", probe.first_read(Some(7), Some((7, 0)), || Some(focused)).unwrap());
            assert_eq!(row, format!("usb-first-read: pid=7 focused={}", u8::from(focused)));
            assert!(probe.first_read(Some(7), Some((7, 0)), || panic!()).is_none());
        }
        let mut late = delivered(1);
        for _ in 0..FIRST_TURNS {
            assert!(late.first_read(Some(7), Some((7, 0)), || None).is_none());
        }
        assert!(late.first_read(Some(7), Some((7, 0)), || panic!()).is_none());
    }

    #[test]
    fn an_unconfirmed_delivery_a_second_key_or_owner_loss_ends_first_read_tracking() {
        for mut probe in [Probe::default(), delivered(0), delivered(2)] {
            assert!(probe.first_read(Some(7), Some((7, 1)), || panic!()).is_none());
        }
        let mut next = delivered(1);
        assert!(next.progress(Some(7), Some((7, 1)), true, 1).is_some());
        assert!(next.first_read(Some(7), Some((7, 0)), || panic!()).is_none());
        for (owner, source) in [
            (None, Some((7, 0))),
            (Some(7), None),
            (Some(8), Some((7, 0))),
            (Some(7), Some((8, 0))),
            (Some(8), Some((8, 0))),
        ] {
            let mut probe = delivered(1);
            assert!(probe.first_read(owner, source, || panic!()).is_none());
            assert!(probe.first_read(Some(7), Some((7, 0)), || panic!()).is_none());
        }
    }

    #[test]
    fn only_a_finite_number_of_counts_for_the_first_observed_owner() {
        let mut probe = Probe::default();
        assert!(probe.progress(Some(7), Some((7, 1)), true, 1).is_none());
        probe.prepare(Some(7), Some((7, 1)), 2, true, || (true, true)).unwrap();
        let mut logs = 0;
        for n in 1..=257 {
            for (owner, source, key) in [(7, 8, true), (8, 8, true), (7, 7, false)] {
                assert!(probe.progress(Some(owner), Some((source, 1)), key, 1).is_none());
            }
            let row = probe.progress(Some(7), Some((7, 2)), true, usize::from(n != 3));
            if [2, 4, 8, 16, 32, 64, 124, 125, 126, 128].contains(&n) {
                assert_eq!(format!("{}", row.unwrap()), format!(
                    "usb-strokes: pid=7 events={n} delivered={}", n - i32::from(n >= 3),
                ));
                logs += 1;
            } else {
                assert!(row.is_none());
            }
        }
        assert_eq!(logs, 10);
    }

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
