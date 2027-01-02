//! An immutable launch-time copy of the active Orbita clock profile.
//! The APK only receives an opaque object. The read-only rule lookup and
//! its static city identifier stay in the native service.
use alloc::{borrow::Cow, format};

const START: i64 = 946_684_800_000; // 2000-01-01 00:00 UTC
const END: i64 = 4_133_980_800_000; // 2101-01-01 00:00 UTC

#[derive(Clone, Copy)]
struct Region {
    name: &'static str,
    lookup: fn(&str, u32) -> Option<i16>,
}

/// The system's selected UTC offset and optional IANA rules. The default
/// profile corresponds to an unconfigured desktop or phone.
#[derive(Clone, Copy, Default)]
pub struct TimeZone {
    offset: i16,
    region: Option<Region>,
}

impl TimeZone {
    /// Create a fixed-offset profile in minutes east of UTC.
    pub fn fixed(offset: i16) -> Option<Self> {
        (-840..=840).contains(&offset).then_some(Self {
            offset,
            region: None,
        })
    }

    /// Bind a read-only city lookup. Its UTC input is measured in minutes
    /// from the start of the Orbita transition database (2000–2100).
    pub fn regional(
        name: &'static str,
        offset: i16,
        lookup: fn(&str, u32) -> Option<i16>,
    ) -> Option<Self> {
        let mut profile = Self::fixed(offset)?;
        if name.len() > 32
            || name.split('/').any(|part| {
                part.is_empty()
                    || !part
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'+'))
            })
        {
            return None;
        }
        Self::fixed(lookup(name, 0)?)?;
        profile.region = Some(Region { name, lookup });
        Some(profile)
    }

    /// Android identifier for this launch's region or custom GMT offset.
    pub fn id(self) -> Cow<'static, str> {
        if let Some(region) = self.region {
            return Cow::Borrowed(region.name);
        }
        if self.offset == 0 {
            return Cow::Borrowed("GMT");
        }
        let sign = if self.offset < 0 { '-' } else { '+' };
        let offset = self.offset.unsigned_abs();
        Cow::Owned(format!("GMT{sign}{:02}:{:02}", offset / 60, offset % 60))
    }

    pub(crate) fn fixed_offset(self) -> bool {
        self.region.is_none()
    }

    /// Selected fixed UTC offset, also used outside the rule database.
    pub fn fallback_minutes(self) -> i16 {
        self.offset
    }

    /// Evaluate rules at a UTC instant in Unix milliseconds. Repeated local
    /// hours and non-hour shifts need no local-time rounding or inference.
    pub fn offset_at_ms(self, utc_ms: i64) -> i16 {
        let Some(region) = self.region else {
            return self.offset;
        };
        if !(START..END).contains(&utc_ms) {
            return self.offset;
        }
        let minute = ((utc_ms - START) / 60_000) as u32;
        (region.lookup)(region.name, minute)
            .filter(|n| (-840..=840).contains(n))
            .unwrap_or(self.offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_and_unconfigured_time_zones() {
        let blank = TimeZone::default();
        assert_eq!(blank.id(), "GMT");
        assert_eq!(blank.offset_at_ms(0), 0);
        for (minutes, id) in [
            (-840, "GMT-14:00"),
            (-210, "GMT-03:30"),
            (345, "GMT+05:45"),
            (840, "GMT+14:00"),
        ] {
            let zone = TimeZone::fixed(minutes).unwrap();
            assert_eq!(zone.id(), id);
            assert_eq!(zone.offset_at_ms(i64::MIN), minutes);
            assert_eq!(zone.offset_at_ms(i64::MAX), minutes);
        }
        for bad in [-841, 841] {
            assert!(TimeZone::fixed(bad).is_none());
        }
    }

    #[test]
    fn rule_boundaries_and_fallbacks() {
        fn rules(id: &str, minute: u32) -> Option<i16> {
            if id != "America/New_York" {
                return None;
            }
            match minute {
                1 => None,
                2 => Some(-900),
                13_771_140..14_113_800 => Some(-240),
                _ => Some(-300),
            }
        }
        let zone = TimeZone::regional("America/New_York", 180, rules).unwrap();
        assert_eq!(zone.id(), "America/New_York");
        for (instant, offset) in [
            (i64::MIN, 180),
            (START - 1, 180),
            (START, -300),
            (START + 60_000, 180),
            (START + 120_000, 180),
            (1_772_953_199_999, -300),
            (1_772_953_200_000, -240),
            (1_793_512_799_999, -240),
            (1_793_512_800_000, -300),
            (END - 1, -300),
            (END, 180),
            (i64::MAX, 180),
        ] {
            assert_eq!(zone.offset_at_ms(instant), offset);
        }
        assert!(TimeZone::regional("Unknown", 0, rules).is_none());
        for id in ["", "../city", "A//B", "A/B\n", "/A", "x/"] {
            assert!(TimeZone::regional(id, 0, |_, _| Some(0)).is_none());
        }
        assert!(TimeZone::regional("A/B", 0, |_, _| Some(841)).is_none());
    }
}

impl crate::Package {
    /// Supply an immutable default timezone and an optional read-only IANA
    /// lookup. Only approved Date, Calendar and TimeZone methods see these
    /// rules. A DEX program never receives the callback or any host pointer.
    pub fn with_time_zone(
        mut self,
        zone: TimeZone,
        lookup: Option<fn(&str) -> Option<TimeZone>>,
    ) -> Self {
        if let Ok(program) = &mut self.program {
            program.zone = zone;
            program.zone_lookup = lookup;
        }
        self
    }
}
