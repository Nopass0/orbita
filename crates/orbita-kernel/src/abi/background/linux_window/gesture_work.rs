//! Diagnostic counts for a single released button on the live display.
//! The clock is sampled only while one of the first two gestures is pending.
use core::fmt;

#[derive(Default)]
pub(super) struct Meter(Option<Window>);

struct Window {
    release: u64,
    first: u64,
    last: u64,
    waiting: bool,
    turns: u64,
    parked: u64,
    work: u64,
    idle_gap: u64,
    ready_gap: u64,
    longest: u64,
}

impl Meter {
    pub(super) fn begin(&mut self, release: u64, clock: fn() -> u64) -> bool {
        if !(1..=2).contains(&release) || self.0.take().is_some() {
            // Do not associate an overlapping input with an older receipt.
            return false;
        }
        let first = clock();
        self.0 = Some(Window {
            release,
            first,
            last: first,
            waiting: false,
            turns: 0,
            parked: 0,
            work: 0,
            idle_gap: 0,
            ready_gap: 0,
            longest: 0,
        });
        true
    }

    pub(super) fn before(&self, clock: fn() -> u64) -> Option<u64> {
        self.0.as_ref().map(|_| clock())
    }

    pub(super) fn after(&mut self, start: Option<u64>, parked: bool, clock: fn() -> u64) {
        let Some(s) = self.0.as_mut() else { return };
        let Some(start) = start else {
            self.0 = None;
            return;
        };
        let end = clock();
        if s.last > start || start > end {
            self.0 = None;
            return;
        }
        if s.turns == 0 {
            s.first = start;
            s.last = start;
        }
        let gap = start - s.last;
        if s.waiting {
            s.idle_gap += gap;
        } else {
            s.ready_gap += gap;
        }
        let elapsed = end - start;
        s.work += elapsed;
        s.longest = s.longest.max(elapsed);
        s.last = end;
        s.waiting = parked;
        s.parked += u64::from(parked);
        s.turns += 1;
    }

    pub(super) fn finish(&mut self, release: u64) -> Option<impl fmt::Display + use<>> {
        self.0
            .take()
            .filter(|s| s.release == release && s.turns != 0)
    }
}

impl fmt::Display for Window {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "turns={} parked={} span_us={} work_us={} idle_gap_us={} ready_gap_us={} longest_us={}",
            self.turns,
            self.parked,
            self.last - self.first,
            self.work,
            self.idle_gap,
            self.ready_gap,
            self.longest
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_clock_without_a_gesture_and_consumption_is_once_only() {
        let mut m = Meter::default();
        assert!(!m.begin(0, || panic!()));
        assert!(!m.begin(3, || panic!()));
        assert_eq!(m.before(|| panic!()), None);
        m.after(None, false, || panic!());
        assert!(m.begin(1, || 10));
        let start = m.before(|| 11);
        m.after(start, false, || 17);
        assert!(m.finish(1).is_some());
        assert!(m.finish(1).is_none());
        assert_eq!(m.before(|| panic!()), None);
    }

    #[test]
    fn gaps_follow_the_previous_turn_and_wall_time_is_partitioned() {
        let mut m = Meter::default();
        assert!(m.begin(2, || 100));
        m.after(Some(100), true, || 121);
        m.after(Some(137), false, || 155);
        m.after(Some(181), false, || 221);
        assert_eq!(
            m.finish(2).unwrap().to_string(),
            "turns=3 parked=1 span_us=121 work_us=79 idle_gap_us=16 ready_gap_us=26 longest_us=40"
        );
    }

    #[test]
    fn missing_turn_wrong_owner_and_interruption_cannot_publish() {
        let mut m = Meter::default();
        assert!(m.begin(1, || 9));
        assert!(m.finish(1).is_none());
        assert!(m.begin(1, || 9));
        m.after(Some(9), true, || 14);
        assert!(m.finish(2).is_none());
        assert!(m.finish(1).is_none());
        assert!(m.begin(1, || 9));
        m.after(Some(9), true, || 12);
        assert!(!m.begin(2, || panic!()));
        assert!(m.finish(1).is_none());
        assert!(m.finish(2).is_none());
    }

    #[test]
    fn bad_clock_rejects_the_entire_interval() {
        for bad in [None, Some(7), Some(14)] {
            let mut m = Meter::default();
            assert!(m.begin(1, || 8));
            m.after(bad, true, || 13);
            assert!(m.finish(1).is_none());
        }
    }
}
