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
