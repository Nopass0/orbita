//! Relative deadlines from the existing saved-wait census. The observation
//! uses one monotonic sample for every process in the family. No descriptor,
//! user address, wall clock, timer contents or scheduler state is queried.
use crate::time::Instant;
use core::fmt;

pub(super) struct Sample {
    now: Instant,
    elapsed_ms: u64,
    leader: Option<Instant>,
    primary: Option<Instant>,
    first: Option<Instant>,
    due: usize,
    timed: usize,
}

impl Sample {
    pub(super) fn new(start: Instant, now: Instant) -> Self {
        Self {
            now,
            elapsed_ms: now
                .saturating_duration_since(start)
                .as_millis()
                .min(u64::MAX as u128) as u64,
            leader: None,
            primary: None,
            first: None,
            due: 0,
            timed: 0,
        }
    }

    pub(super) fn record(&mut self, primary: bool, leader: bool, deadline: Instant) {
        self.timed += 1;
        self.due += usize::from(deadline <= self.now);
        self.first = Some(self.first.map_or(deadline, |old| old.min(deadline)));
        if primary {
            self.primary = Some(self.primary.map_or(deadline, |old| old.min(deadline)));
            if leader {
                self.leader = Some(deadline);
            }
        }
    }

    fn remaining(&self, at: Option<Instant>) -> u64 {
        at.map_or(0, |at| {
            at.saturating_duration_since(self.now)
                .as_nanos()
                .div_ceil(1_000_000)
                .min(u64::MAX as u128) as u64
        })
    }
}

impl fmt::Display for Sample {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{}/{}/{}/{}/{}",
            self.elapsed_ms,
            self.remaining(self.leader),
            self.remaining(self.primary),
            self.remaining(self.first),
            self.due,
            self.timed
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{prelude::*, time::Duration};

    #[test]
    fn startup_clock_follows_the_same_deadlines_while_the_entire_family_waits() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let sample = |now| {
            let mut clock = Sample::new(start, now);
            clock.record(false, true, after(3));
            clock.record(true, false, after(8));
            clock.record(true, true, after(90_000));
            clock.record(false, false, after(14));
            clock.to_string()
        };
        assert_eq!(sample(after(1)), "1/89999/7/2/0/4");
        assert_eq!(sample(after(3)), "3/89997/5/0/1/4");
        assert_eq!(sample(after(11)), "11/89989/0/0/2/4");
        assert_eq!(sample(after(90_000)), "90000/0/0/0/4/4");
    }

    #[test]
    fn startup_clock_counts_a_future_nanosecond_separately_from_a_due_wait() {
        let now = Instant::now();
        let mut sample = Sample::new(now, now);
        assert_eq!(sample.to_string(), "0/0/0/0/0/0");
        sample.record(false, true, now + Duration::from_nanos(1));
        assert_eq!(sample.to_string(), "0/0/0/1/0/1");
        sample.record(true, false, now + Duration::from_nanos(1_000_001));
        assert_eq!(sample.to_string(), "0/0/2/1/0/2");
    }
}
