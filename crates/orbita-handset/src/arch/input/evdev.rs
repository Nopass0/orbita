//! Transport-independent evdev buffering on the boot CPU. Only the keyboard
//! reads ahead. A tablet uses the same report parser directly from VirtIO.

// virtio-drivers 0.14 posts one descriptor per event, 32 in total.
const DEVICE_EVENTS: usize = 32;
const CAPACITY: usize = 8 * DEVICE_EVENTS;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct Event {
    pub event_type: u16,
    pub code: u16,
    pub value: u32,
}

impl Event {
    fn sync(self) -> bool {
        self.event_type == 0 && self.code == 0
    }

    fn erase(&mut self) {
        // SAFETY: this is our own aligned slot, never a DMA buffer. Keep the
        // overwrite even if the next event will immediately reuse the slot.
        unsafe { core::ptr::write_volatile(self, Self::default()) }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    Pending,
    Staged(Event),
    Complete,
    Reset,
}

// All keyboard positions recognized by panel::scan fit in this mask. A
// repeat or break from a key held across unlock still identifies that key.
#[derive(Default)]
pub(super) struct Pressed(u128);

impl Pressed {
    pub(super) fn accept(&mut self, code: u16, value: u32) -> bool {
        let Some(bit) = 1u128.checked_shl(u32::from(code)) else {
            return false;
        };
        let held = self.0 & bit != 0;
        match value {
            1 => self.0 |= bit,
            0 if held => self.0 &= !bit,
            2 if held => {}
            _ => return false,
        }
        true
    }
}

pub(super) struct Reports {
    events: [Event; CAPACITY],
    head: usize,
    len: usize,
    report: [Event; 32],
    used: usize,
    discard: bool,
}

impl Default for Reports {
    fn default() -> Self {
        Self {
            events: [Event::default(); CAPACITY],
            head: 0,
            len: 0,
            report: [Event::default(); 32],
            used: 0,
            discard: false,
        }
    }
}

impl Reports {
    // Never pop a descriptor we cannot store. The fixed budget also bounds
    // work when the host fills released descriptors as fast as we read.
    pub(super) fn prefetch(&mut self, mut pop: impl FnMut() -> Option<Event>) {
        for _ in 0..DEVICE_EVENTS.min(CAPACITY - self.len) {
            let Some(e) = pop() else { break };
            self.events[(self.head + self.len) % CAPACITY] = e;
            self.len += 1;
        }
    }

    fn dequeue(&mut self) -> Option<Event> {
        if self.len == 0 {
            return None;
        }
        let e = self.events[self.head];
        self.events[self.head].erase();
        self.head = (self.head + 1) % CAPACITY;
        self.len -= 1;
        Some(e)
    }

    pub(super) fn next(&mut self, pop: impl FnOnce() -> Option<Event>) -> Option<Step> {
        let e = self.dequeue().or_else(pop)?;
        Some(if e.sync() {
            if core::mem::take(&mut self.discard) {
                Step::Reset
            } else if self.used != 0 {
                Step::Complete
            } else {
                Step::Pending
            }
        } else if self.discard {
            Step::Pending
        } else if self.used == self.report.len() || (e.event_type == 0 && e.code == 3) {
            // SYN_DROPPED and oversized packets invalidate the entire report.
            self.clear_report();
            self.discard = true;
            Step::Pending
        } else {
            self.report[self.used] = e;
            self.used += 1;
            Step::Staged(e)
        })
    }

    pub(super) fn report(&self) -> &[Event] {
        &self.report[..self.used]
    }

    pub(super) fn clear_report(&mut self) {
        for e in &mut self.report[..self.used] {
            e.erase();
        }
        self.used = 0;
    }

    // Also drain the maximum number of events already posted at the boundary.
    // If the last report straddles the change, reject its tail through SYN.
    pub(super) fn change_surface(&mut self, mut pop: impl FnMut() -> Option<Event>) {
        self.discard |= self.used != 0;
        self.clear_report();
        while let Some(e) = self.dequeue() {
            self.discard = !e.sync();
        }
        for _ in 0..DEVICE_EVENTS {
            let Some(e) = pop() else { break };
            self.discard = !e.sync();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::{MotionBatch, scan};
    use std::vec::Vec;

    const SYN: Event = Event {
        event_type: 0,
        code: 0,
        value: 0,
    };
    const DROP: Event = Event { code: 3, ..SYN };

    fn key(code: u16, value: u32) -> Event {
        Event {
            event_type: 1,
            code,
            value,
        }
    }

    fn expect_key(reports: &mut Reports, event: Event) {
        assert_eq!(reports.next(|| None), Some(Step::Staged(event)));
        assert_eq!(reports.next(|| None), Some(Step::Complete));
        assert_eq!(reports.report(), &[event]);
        reports.clear_report();
    }

    #[test]
    fn address_burst_spanning_multiple_device_queues_keeps_every_edge() {
        // http://10.0.2.2:49217/choices.apk + Enter, US evdev positions.
        let mut edges = Vec::new();
        for code in [
            35, 20, 20, 25, 39, 53, 53, 2, 11, 52, 11, 52, 3, 52, 3, 39, 5, 10, 3, 2, 8, 53, 46,
            35, 24, 23, 46, 18, 31, 52, 30, 25, 37, 28,
        ] {
            if code == 39 {
                edges.push(key(42, 1));
            }
            edges.extend([key(code, 1), key(code, 0)]);
            if code == 39 {
                edges.push(key(42, 0));
            }
        }
        let stream: Vec<_> = edges.iter().flat_map(|&e| [e, SYN]).collect();
        assert!(stream.len() > DEVICE_EVENTS);
        let mut reports = Reports::default();
        // One long composition. Several callbacks end halfway through a report.
        for batch in stream.chunks(17) {
            let mut device = batch.iter().copied();
            reports.prefetch(|| device.next());
            assert!(device.next().is_none());
            assert!(reports.report().is_empty());
        }
        let mut pressed = Pressed::default();
        for e in edges {
            expect_key(&mut reports, e);
            assert!(pressed.accept(e.code, e.value));
            if e.code == 39 {
                assert_ne!(pressed.0 & (1 << 42), 0);
            }
        }
        assert_eq!(pressed.0, 0);
        assert!(reports.next(|| None).is_none());
        assert!(
            reports
                .events
                .iter()
                .chain(&reports.report)
                .all(|e| *e == SYN)
        );
    }

    #[test]
    fn full_fifo_leaves_descriptors_for_later_and_wraps_in_order() {
        let mut reports = Reports::default();
        let mut events = (0..).flat_map(|n| [key(30, n), SYN]);
        for batch in 1..=CAPACITY / DEVICE_EVENTS {
            reports.prefetch(|| events.next());
            assert_eq!(reports.len, DEVICE_EVENTS * batch);
        }
        reports.prefetch(|| panic!("no room for another event"));
        for n in 0..CAPACITY as u32 {
            expect_key(&mut reports, key(30, n));
            if n < CAPACITY as u32 / 2 {
                reports.prefetch(|| events.next());
            }
        }
        assert_eq!(reports.len, 0);
    }

    #[test]
    fn split_report_keeps_its_button_until_sync_and_skips_empty_reports() {
        let mut reports = Reports::default();
        let mut motion = MotionBatch::default();
        assert!(!motion.present(true, false));
        let release = key(0x110, 0);
        let point = Event {
            event_type: 3,
            code: 0,
            value: 400,
        };
        assert_eq!(reports.next(|| Some(SYN)), Some(Step::Pending));
        assert_eq!(reports.next(|| Some(point)), Some(Step::Staged(point)));
        let Some(Step::Staged(e)) = reports.next(|| Some(release)) else {
            panic!()
        };
        assert!(motion.defer_button(true, e.event_type, e.code));
        assert!(reports.next(|| None).is_none());
        assert_eq!(reports.next(|| Some(SYN)), Some(Step::Complete));
        assert_eq!(reports.report(), &[point, release]);
        reports.clear_report();
        assert!(reports.report().is_empty());
    }

    #[test]
    fn invalid_reports_discard_through_sync_then_accept_a_fresh_key() {
        for fault in [DROP, key(30, 1)] {
            let mut reports = Reports::default();
            for _ in 0..if fault == DROP { 1 } else { 32 } {
                assert!(matches!(
                    reports.next(|| Some(key(42, 1))),
                    Some(Step::Staged(_))
                ));
            }
            let mut device = [fault, key(30, 0), SYN, key(31, 1), SYN].into_iter();
            reports.prefetch(|| device.next());
            assert_eq!(reports.next(|| None), Some(Step::Pending));
            assert!(reports.report.iter().all(|e| *e == SYN));
            assert_eq!(reports.next(|| None), Some(Step::Pending));
            assert_eq!(reports.next(|| None), Some(Step::Reset));
            expect_key(&mut reports, key(31, 1));
        }
    }

    #[test]
    fn changing_surface_scrubs_software_and_device_tails_even_between_reports() {
        let mut reports = Reports::default();
        let mut pending = [key(42, 1), SYN, key(39, 1), SYN].into_iter();
        reports.prefetch(|| pending.next());
        assert!(matches!(reports.next(|| None), Some(Step::Staged(_))));
        let mut device = [key(39, 0), SYN, key(42, 0)].into_iter();
        reports.change_surface(|| device.next());
        assert!(
            reports
                .events
                .iter()
                .chain(&reports.report)
                .all(|e| *e == SYN)
        );
        assert_eq!(reports.len, 0);
        assert_eq!(reports.next(|| Some(key(30, 1))), Some(Step::Pending));
        assert_eq!(reports.next(|| Some(SYN)), Some(Step::Reset));
        let mut calls = 0;
        reports.change_surface(|| {
            calls += 1;
            Some(SYN)
        });
        assert_eq!(calls, DEVICE_EVENTS);
        let mut fresh = [key(31, 1), SYN].into_iter();
        reports.prefetch(|| fresh.next());
        expect_key(&mut reports, key(31, 1));
    }

    #[test]
    fn only_a_fresh_make_enables_repeats_and_release_after_reset() {
        for code in (0..=u16::MAX).filter(|k| scan(*k, true).is_some()) {
            let mut pressed = Pressed::default();
            assert!(!pressed.accept(code, 2));
            assert!(!pressed.accept(code, 0));
            assert!(pressed.accept(code, 1));
            assert!(pressed.accept(code, 2));
            assert!(!pressed.accept(code, 3));
            assert!(pressed.accept(code, 0));
            assert_eq!(pressed.0, 0);
        }
    }
}
