//! Gregorian calendar for the PL031 unsigned seconds register.

/// UTC date and time, seconds range 1970-01-01 to 2106-02-07.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    /// Gregorian year.
    pub year: i32,
    /// Month number, 1–12.
    pub month: u8,
    /// Day of the month, 1–31.
    pub day: u8,
    /// Monday is 0.
    pub weekday: u8,
    /// 24-hour clock.
    pub hour: u8,
    /// Minute within the hour.
    pub minute: u8,
    /// Second within the minute.
    pub second: u8,
}

/// Invert the civil-day calculation used in orbita-abi. All supported
/// years belong to positive March-based 400-year eras.
pub fn utc(seconds: u32) -> Date {
    let days = seconds / 86_400;
    let civil = days + 719_468;
    let era = civil / 146_097;
    let rem = civil % 146_097;
    let year = (rem - rem / 1460 + rem / 36524 - rem / 146_096) / 365;
    let yday = rem - (365 * year + year / 4 - year / 100);
    let m = (5 * yday + 2) / 153;
    let d = yday - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    Date {
        year: (era * 400 + year + u32::from(month <= 2)) as i32,
        month: month as u8,
        day: d as u8,
        weekday: ((days + 3) % 7) as u8,
        hour: ((seconds / 3600) % 24) as u8,
        minute: ((seconds / 60) % 60) as u8,
        second: (seconds % 60) as u8,
    }
}

/// Nanosecond readings from the ARM generic timer. A PL031, when present,
/// supplies one UTC anchor. WFI does not suspend this board or its timer.
pub struct Counter {
    origin: u64,
    hz: u64,
    utc: Option<u32>,
}

impl Counter {
    /// Capture the early boot counter, its frequency and optional PL031 UTC.
    pub fn new(origin: u64, hz: u64, utc: Option<u32>) -> Self {
        Self { origin, hz, utc }
    }

    /// Elapsed nanoseconds, only for ordered, representable samples.
    pub fn elapsed_ns(&self, ticks: u64) -> Option<u64> {
        let delta = u128::from(ticks.checked_sub(self.origin)?);
        u64::try_from((delta * 1_000_000_000).checked_div(u128::from(self.hz))?).ok()
    }

    /// Advance UTC at timer resolution, never substituting uptime for UTC.
    pub fn unix_ns(&self, ticks: u64) -> Option<u64> {
        (u64::from(self.utc?) * 1_000_000_000).checked_add(self.elapsed_ns(ticks)?)
    }
}

#[cfg(test)]
mod counter_tests {
    use super::Counter;

    #[test]
    fn counter_scales_long_intervals_without_overflow_or_epoch_fallback() {
        let origin = 7_000_000_007;
        let hz = 62_500_000;
        let timer = Counter::new(origin, hz, Some(1_783_023_006));
        let late = origin + 365 * 86_400 * hz + 1;
        assert_eq!(timer.elapsed_ns(late), Some(31_536_000_000_000_016));
        assert_eq!(timer.unix_ns(late), Some(1_814_559_006_000_000_016));
        let no_rtc = Counter::new(origin, hz, None);
        assert_eq!(no_rtc.elapsed_ns(origin + 1), Some(16));
        assert_eq!(no_rtc.unix_ns(origin), None);
        assert_eq!(timer.elapsed_ns(origin - 1), None);
        assert_eq!(Counter::new(0, 0, None).elapsed_ns(1), None);
        assert_eq!(timer.elapsed_ns(u64::MAX), None);
        let limit = Counter::new(0, 1_000_000_000, Some(1));
        assert_eq!(limit.unix_ns(u64::MAX), None);
    }
}
