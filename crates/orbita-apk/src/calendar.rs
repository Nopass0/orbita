//! Gregorian civil time for Android callers. The zone belongs to the user's
//! launch profile. An instant is always an absolute Unix millisecond, even
//! during the repeated local hour at the end of daylight saving time.
use crate::{Error, TimeZone};

const DAY: i64 = 86_400_000;
const EPOCH: i64 = before(1970);
const fn before(year: i32) -> i64 {
    let n = (year - 1) as i64;
    365 * n + n / 4 - n / 100 + n / 400
}

#[derive(Clone, Copy)]
pub(crate) struct Calendar {
    pub(crate) instant: i64,
    pub(crate) zone: TimeZone,
}

impl Calendar {
    /// Field numbers are those of java.util.Calendar. Avoid inferring raw
    /// offset vs DST savings from an IANA rule that exposes only their sum.
    pub(crate) fn field(self, index: i32) -> Result<i32, Error> {
        let offset = i32::from(self.zone.offset_at_ms(self.instant)) * 60_000;
        let local = self
            .instant
            .checked_add(i64::from(offset))
            .ok_or(Error::Framework)?;
        let days = local.div_euclid(DAY);
        let time = local.rem_euclid(DAY) as i32;
        // Reject dates outside the supported Gregorian era instead of
        // silently giving a proleptic result for a Julian calendar.
        if !(before(1583)..before(10_000)).contains(&(days + EPOCH)) {
            return Err(Error::Framework);
        }
        let mut year = 1583;
        let mut hi = 10_000;
        while year + 1 < hi {
            let mid = (year + hi) / 2;
            if before(mid) <= days + EPOCH {
                year = mid;
            } else {
                hi = mid;
            }
        }
        let ordinal = (days + EPOCH - before(year)) as i32;
        let feb = 28 + i32::from(before(year + 1) - before(year) == 366);
        let mut date = ordinal;
        let mut month = 0;
        for len in [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
            if date < len {
                break;
            }
            month += 1;
            date -= len;
        }
        Ok(match index {
            0 => 1, // AD
            1 => year,
            2 => month, // January == 0
            5 => date + 1,
            6 => ordinal + 1,
            7 => (days + 4).rem_euclid(7) as i32 + 1, // Sunday == 1
            8 => 1 + date / 7,
            9 => time / 43_200_000,
            10 => (time / 3_600_000) % 12,
            11 => time / 3_600_000,
            12 => time / 60_000 % 60,
            13 => time / 1000 % 60,
            14 => time % 1000,
            15 if self.zone.fixed_offset() => offset,
            16 if self.zone.fixed_offset() => 0,
            // Week numbers require the first-day/minimal-days locale rules.
            _ => return Err(Error::Framework),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fields(instant: i64, minutes: i16) -> [i32; 13] {
        let clock = Calendar {
            instant,
            zone: TimeZone::fixed(minutes).unwrap(),
        };
        [1, 2, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15].map(|id| clock.field(id).unwrap())
    }

    #[test]
    fn utc_year_boundary_and_non_hour_zones() {
        assert_eq!(
            fields(-1, 0),
            [1969, 11, 31, 365, 4, 5, 1, 11, 23, 59, 59, 999, 0]
        );
        assert_eq!(
            fields(0, 345),
            [1970, 0, 1, 1, 5, 1, 0, 5, 5, 45, 0, 0, 20_700_000]
        );
        let jan = 1_798_761_600_000; // 2027-01-01 00:00 UTC
        assert_eq!(fields(jan, -210)[..3], [2026, 11, 31]);
        assert_eq!(fields(jan - 1, 840)[..3], [2027, 0, 1]);
    }

    #[test]
    fn leap_centuries_and_explicit_limits() {
        assert_eq!(fields(951_782_400_000, 0)[..4], [2000, 1, 29, 60]);
        assert_eq!(fields(4_107_542_400_000, 0)[..4], [2100, 2, 1, 60]);
        for instant in [
            i64::MIN,
            i64::MAX,
            (before(1583) - EPOCH) * DAY - 1,
            (before(10_000) - EPOCH) * DAY,
        ] {
            assert!(
                Calendar {
                    instant,
                    zone: TimeZone::default()
                }
                .field(1)
                .is_err()
            );
        }
    }

    #[test]
    fn zone_is_resolved_at_the_saved_instant() {
        let zone = TimeZone::regional("Example/City", -300, |_, t| {
            Some(if t == 0 { 0 } else { 60 })
        })
        .unwrap();
        let mut clock = Calendar {
            instant: 946_684_800_000,
            zone,
        };
        assert_eq!(clock.field(11), Ok(0));
        clock.instant += 60_000;
        assert_eq!(clock.field(11), Ok(1));
        assert_eq!(clock.field(12), Ok(1));
        for id in [-1, 3, 4, 15, 16, 17] {
            assert_eq!(clock.field(id), Err(Error::Framework));
        }
    }
}
