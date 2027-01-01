//! Pace status labels independently of disk transfers or the input loop.

/// A single in-flight read, starting with the zero labels from the scene.
///
/// A caller supplies the latest sample after each bounded transfer. Samples
/// which arrive within one display interval replace intermediate values
/// without creating text, queuing a timer or requesting another redraw.
pub struct ReadingProgress {
    hz: u8,
    last_ms: u64,
    percent: u8,
}

impl Default for ReadingProgress {
    fn default() -> Self {
        Self {
            hz: 60,
            last_ms: 0,
            percent: 0,
        }
    }
}

impl ReadingProgress {
    /// Use the shell's configured animation rate for subsequent updates.
    pub fn set_rate(&mut self, hz: u8) {
        self.hz = match hz {
            30 | 60 | 90 | 120 => hz,
            _ => 60,
        };
    }

    /// Return whether to update the read-only progress labels now.
    ///
    /// Elapsed time is relative to the current job. A whole second or a
    /// completed transfer always reaches the scene at the next opportunity.
    /// The result never controls reading, validation or application dispatch.
    pub fn publish(&mut self, elapsed_ms: u64, percent: u8) -> bool {
        let second = elapsed_ms / 1000 != self.last_ms / 1000;
        if !second && self.percent == percent {
            return false;
        }
        if !second
            && percent < 100
            && elapsed_ms >= self.last_ms
            && (elapsed_ms - self.last_ms) * u64::from(self.hz) < 1000
        {
            // Same integer second bounds the subtraction to 999 ms.
            return false;
        }
        self.last_ms = elapsed_ms;
        self.percent = percent;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_transfer_uses_latest_progress_and_finishes_in_this_turn() {
        let mut p = ReadingProgress::default();
        let mut sent = [0; 6];
        let mut count = 0;
        for sample in 0..=100 {
            if p.publish(sample, sample as u8) {
                sent[count] = sample;
                count += 1;
            }
        }
        assert_eq!(count, 6);
        assert_eq!(sent, [17, 34, 51, 68, 85, 100]);
        assert!(!p.publish(100, 100));
        assert!(ReadingProgress::default().publish(0, 100));
    }

    #[test]
    fn no_progress_does_not_redraw_until_the_clock_label_changes() {
        let mut p = ReadingProgress::default();
        assert!(!p.publish(980, 0));
        assert!(p.publish(999, 1));
        assert!(p.publish(1000, 1));
        assert!(!p.publish(1001, 2));
        assert!(p.publish(1017, 2));
        assert!(!p.publish(1700, 2));
        assert!(p.publish(2000, 18));
        assert!(p.publish(2001, 100));
    }

    #[test]
    fn rate_changes_apply_without_resetting_job_progress() {
        for (hz, period) in [(0, 17), (30, 34), (60, 17), (90, 12), (120, 9), (255, 17)] {
            let mut p = ReadingProgress::default();
            p.set_rate(hz);
            assert!(!p.publish(period - 1, 8));
            assert!(p.publish(period, 9));
            p.set_rate(120);
            assert!(!p.publish(period + 8, 10));
            assert!(p.publish(period + 9, 11));
        }
    }

    #[test]
    fn both_a_rewound_clock_and_the_last_tick_allow_fresh_values() {
        let mut p = ReadingProgress::default();
        assert!(p.publish(u64::MAX - 1, 50));
        assert!(!p.publish(u64::MAX, 51));
        assert!(p.publish(53, 51));
        assert!(p.publish(52, 60));
        assert!(p.publish(52, 100));
    }
}
