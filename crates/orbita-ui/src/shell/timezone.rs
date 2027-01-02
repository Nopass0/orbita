//! UTC conversion for the system clock, calendar and scheduled display effects.
//! The read-only index and transition lists are produced by scripts/bake-timezones.py.
//! The database stores civil offsets at each UTC boundary, including non-hour shifts.
use super::{Desktop, Settings, chrome};
use crate::system::WallClock;
use alloc::{format, string::String};
use orbita_abi::appearance::Language;

type Entry = (&'static str, &'static str, &'static str, usize, usize);
const REGIONS: &[Entry] = include!("../../../../assets/timezones/zones.in");
const RULES: &[u8] = include_bytes!("../../../../assets/timezones/rules.bin");
const ENTRY: usize = 6;

/// Location in the bundled time zone database. Store its IANA name for persistence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region(u16);

impl Region {
    /// Look up an IANA identifier such as Europe/Moscow.
    pub fn find(name: &str) -> Option<Self> {
        let id = REGIONS.binary_search_by_key(&name, |e| e.0).ok()?;
        Some(Self(id as u16))
    }

    /// Each location has its own identity, even when rules are shared.
    pub fn all() -> impl ExactSizeIterator<Item = Self> {
        (0..REGIONS.len() as u16).map(Self)
    }

    /// Stable case-sensitive name used by terminal commands and preferences.
    pub fn name(self) -> &'static str {
        REGIONS[usize::from(self.0)].0
    }

    /// City or territory name for the selected interface language.
    pub fn label(self, lang: Language) -> &'static str {
        let (_, ru, en, ..) = REGIONS[usize::from(self.0)];
        if lang == Language::English { en } else { ru }
    }

    fn rules(self) -> &'static [u8] {
        let (_, _, _, start, count) = REGIONS[usize::from(self.0)];
        &RULES[start * ENTRY..(start + count) * ENTRY]
    }

    /// Signed UTC offset in minutes for a valid UTC datetime in 2000–2100.
    /// UTC input makes repeated local times during autumn transitions unambiguous.
    pub fn offset(self, utc: WallClock) -> Option<i16> {
        Some(self.at(minute(utc)?))
    }

    pub(crate) fn at(self, date: u32) -> i16 {
        let rules = self.rules();
        let (mut left, mut right) = (0, rules.len() / ENTRY);
        while left + 1 < right {
            let mid = (left + right) / 2;
            let i = mid * ENTRY;
            let start = u32::from_le_bytes(rules[i..i + 4].try_into().unwrap());
            if start <= date {
                left = mid;
            } else {
                right = mid;
            }
        }
        let i = left * ENTRY + 4;
        i16::from_le_bytes([rules[i], rules[i + 1]])
    }
}

/// Convert to UTC minutes since the first instant covered by the database.
pub(crate) fn minute(c: WallClock) -> Option<u32> {
    if !(2000..=2100).contains(&c.year)
        || !(1..=12).contains(&c.month)
        || !(1..=chrome::month_days(c.year, c.month)).contains(&c.day)
        || c.hour > 23
        || c.minute > 59
        || c.second > 59
    {
        return None;
    }
    // 2000 is a leap year. 2100 is not, and is the last supported year.
    let years = (c.year - 2000) as u32;
    let mut days = years * 365 + years.div_ceil(4) + u32::from(c.day) - 1;
    for m in 1..c.month {
        days += u32::from(chrome::month_days(c.year, m));
    }
    Some(days * 1440 + u32::from(c.hour) * 60 + u32::from(c.minute))
}

/// Daily interval of local minutes, including its start and excluding its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NightHours {
    start: u16,
    end: u16,
}

impl Default for NightHours {
    fn default() -> Self {
        Self {
            start: 21 * 60,
            end: 7 * 60,
        }
    }
}

impl NightHours {
    /// Create a non-empty interval. Both minutes must be within a single day.
    pub fn new(start: u16, end: u16) -> Option<Self> {
        (start < 1440 && end < 1440 && start != end).then_some(Self { start, end })
    }

    /// Beginning of the filter period, in minutes after local midnight.
    pub fn start(self) -> u16 {
        self.start
    }

    /// End of the filter period, in minutes after local midnight.
    pub fn end(self) -> u16 {
        self.end
    }

    /// True during the scheduled period, including periods that cross midnight.
    pub fn includes(self, local: u16) -> bool {
        local < 1440
            && if self.start < self.end {
                (self.start..self.end).contains(&local)
            } else {
                local >= self.start || local < self.end
            }
    }
}

impl Settings {
    pub(crate) fn android_named_zone(name: &str) -> Option<orbita_apk::TimeZone> {
        let region = Region::find(name)?;
        orbita_apk::TimeZone::regional(region.name(), region.at(0), |id, minute| {
            Some(Region::find(id)?.at(minute))
        })
    }

    /// Snapshot the active session for an explicit native APK launch. The
    /// process retains no reference to the desktop or mutable preferences.
    pub fn android_time_zone(&self) -> orbita_apk::TimeZone {
        use orbita_apk::TimeZone;
        self.region
            .and_then(|region| {
                TimeZone::regional(region.name(), self.utc_offset, |id, minute| {
                    Some(Region::find(id)?.at(minute))
                })
            })
            .or_else(|| TimeZone::fixed(self.utc_offset))
            .unwrap_or_default()
    }

    /// Apply the selected location's rules to a UTC instant. Outside the
    /// database range, use the manually configured fallback offset.
    pub fn offset_at(&self, utc: WallClock) -> i16 {
        self.region
            .and_then(|z| z.offset(utc))
            .unwrap_or(self.utc_offset)
    }

    /// Convert the UTC RTC to the clock shown on the desktop and phone.
    pub fn local_clock(&self, utc: WallClock) -> WallClock {
        chrome::local_time(utc, self.offset_at(utc))
    }
}

impl Desktop {
    fn scheduled(&self) -> Option<(NightHours, bool)> {
        let period = self.settings.night_hours?;
        let now = self.sys.clock()?;
        minute(now)?;
        let clock = self.settings.local_clock(now);
        let local = u16::from(clock.hour) * 60 + u16::from(clock.minute);
        Some((period, period.includes(local)))
    }

    pub(super) fn effective_warmth(&mut self) -> u8 {
        let scheduled = self.scheduled();
        if self.night_override != scheduled {
            self.night_override = None;
        }
        let on = match scheduled {
            Some((_, active)) => active ^ self.night_override.is_some(),
            None => self.settings.night_hours.is_none(),
        };
        if on { self.settings.warmth } else { 0 }
    }

    pub(super) fn toggle_night_light(&mut self) {
        if let Some(scheduled) = self.scheduled() {
            self.night_override = (self.night_override != Some(scheduled)).then_some(scheduled);
            if self.settings.warmth == 0 {
                self.settings.warmth = self.last_warmth;
                self.night_override = (!scheduled.1).then_some(scheduled);
            }
            return;
        }
        // A machine without a valid clock can still use the manual filter.
        self.settings.night_hours = None;
        self.night_override = None;
        if self.settings.warmth > 0 {
            self.last_warmth = self.settings.warmth;
            self.settings.warmth = 0;
        } else {
            self.settings.warmth = self.last_warmth;
        }
    }
}

pub(crate) fn hh_mm(m: u16) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

fn parse_time(s: &str) -> Option<u16> {
    let (h, m) = s.split_once(':')?;
    if h.is_empty()
        || h.len() > 2
        || m.len() != 2
        || !h.bytes().chain(m.bytes()).all(|v| v.is_ascii_digit())
    {
        return None;
    }
    let hour = h.parse::<u16>().ok()?;
    let minute = m.parse::<u16>().ok()?;
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

pub(super) fn night_command(
    s: &mut Settings,
    arg: &str,
    mut rest: core::str::SplitWhitespace<'_>,
) -> String {
    let help = "night 0..100 | night schedule 21:00 07:00 | night manual";
    if arg == "schedule" {
        let Some(start) = rest.next().and_then(parse_time) else {
            return help.into();
        };
        let Some(end) = rest.next().and_then(parse_time) else {
            return help.into();
        };
        let Some(hours) = NightHours::new(start, end) else {
            return help.into();
        };
        if rest.next().is_some() {
            return help.into();
        }
        s.night_hours = Some(hours);
        if s.warmth == 0 {
            s.warmth = 45;
        }
    } else if rest.next().is_some() {
        return help.into();
    } else if arg == "manual" {
        s.night_hours = None;
    } else if let Ok(level @ 0..=100) = arg.parse() {
        s.warmth = level;
        s.night_hours = None;
    } else if !arg.is_empty() {
        return help.into();
    }
    if let Some(hours) = s.night_hours {
        format!(
            "night {}% {}–{}",
            s.warmth,
            hh_mm(hours.start),
            hh_mm(hours.end)
        )
    } else {
        format!("night {}%", s.warmth)
    }
}

pub(super) fn zone_command(s: &mut Settings, arg: &str, extra: bool) -> String {
    let help = "timezone Europe/Moscow | timezone -720..840 | timezone UTC";
    if extra {
        return help.into();
    }
    if let Some(zone) = Region::find(arg) {
        s.region = Some(zone);
    } else if arg == "UTC" {
        s.region = None;
        s.utc_offset = 0;
    } else if let Ok(n @ -720..=840) = arg.parse() {
        s.region = None;
        s.utc_offset = n;
    } else if !arg.is_empty() {
        return help.into();
    }
    s.region.map_or_else(
        || format!("UTC offset {} min", s.utc_offset),
        |r| format!("timezone {}", r.name()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::profile;
    #[cfg(feature = "system")]
    use alloc::vec::Vec;

    fn at(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> WallClock {
        WallClock {
            year,
            month,
            day,
            hour,
            minute,
            ..Default::default()
        }
    }

    #[test]
    fn android_zone_is_a_snapshot_of_the_active_profile() {
        let mut settings = Settings::default();
        let blank = settings.android_time_zone();
        assert_eq!(blank.id(), "GMT");
        assert_eq!(blank.offset_at_ms(0), 0);
        Desktop::shell_command(&mut settings, "timezone 345");
        let fixed = settings.android_time_zone();
        Desktop::shell_command(&mut settings, "timezone America/New_York");
        let ny = settings.android_time_zone();
        assert_eq!(ny.id(), "America/New_York");
        for (utc, ms) in [
            (at(2024, 2, 29, 0, 30), 1_709_166_600_000),
            (at(2026, 3, 8, 6, 59), 1_772_953_199_999),
            (at(2026, 3, 8, 7, 0), 1_772_953_200_000),
            (at(2026, 11, 1, 5, 59), 1_793_512_799_999),
            (at(2026, 11, 1, 6, 0), 1_793_512_800_000),
            (at(2101, 1, 1, 0, 0), 4_133_980_800_000),
        ] {
            assert_eq!(ny.offset_at_ms(ms), settings.offset_at(utc));
        }
        for region in Region::all() {
            settings.region = Some(region);
            let zone = settings.android_time_zone();
            assert_eq!(zone.id(), region.name());
            assert_eq!(zone.offset_at_ms(946_684_800_000), region.at(0));
        }
        assert_eq!(fixed.id(), "GMT+05:45");
        assert_eq!(fixed.offset_at_ms(1_772_953_200_000), 345);
        assert_eq!(blank.offset_at_ms(1_772_953_200_000), 0);
        assert_eq!(ny.offset_at_ms(1_772_953_200_000), -240);
    }

    #[test]
    fn every_bundled_rule_is_bounded_sorted_and_searchable() {
        assert_eq!(RULES.len() % ENTRY, 0);
        assert!(Region::all().len() >= 418);
        for region in Region::all() {
            assert_eq!(Region::find(region.name()), Some(region));
            assert!(region.name().len() <= 32);
            let mut last = None;
            for rule in region.rules().chunks_exact(ENTRY) {
                let start = u32::from_le_bytes(rule[..4].try_into().unwrap());
                let offset = i16::from_le_bytes([rule[4], rule[5]]);
                assert!((-720..=840).contains(&offset));
                if let Some((date, previous)) = last {
                    assert!(start > date);
                    assert_eq!(region.at(start - 1), previous);
                } else {
                    assert_eq!(start, 0);
                }
                assert_eq!(region.at(start), offset);
                last = Some((start, offset));
            }
            assert!(last.is_some());
        }
    }

    #[test]
    fn real_spring_gap_repeated_hour_and_partial_offsets() {
        let ny = Region::find("America/New_York").unwrap();
        let mut s = Settings {
            region: Some(ny),
            ..Settings::default()
        };
        let before = s.local_clock(at(2026, 3, 8, 6, 59));
        let after = s.local_clock(at(2026, 3, 8, 7, 0));
        assert_eq!(
            (before.hour, before.minute, after.hour, after.minute),
            (1, 59, 3, 0)
        );
        assert_eq!(
            s.local_clock(at(2026, 11, 1, 5, 20)),
            s.local_clock(at(2026, 11, 1, 6, 20))
        );
        assert_eq!(s.offset_at(at(2026, 11, 1, 5, 59)), -240);
        assert_eq!(s.offset_at(at(2026, 11, 1, 6, 0)), -300);
        s.region = Region::find("Australia/Lord_Howe");
        assert_eq!(s.offset_at(at(2026, 1, 1, 0, 0)), 660);
        assert_eq!(s.offset_at(at(2026, 7, 1, 0, 0)), 630);
        s.region = Region::find("Asia/Kathmandu");
        let date = s.local_clock(at(2024, 2, 28, 18, 15));
        assert_eq!((date.day, date.hour, date.minute), (29, 0, 0));
        assert_eq!(s.offset_at(at(2101, 1, 1, 0, 0)), s.utc_offset);
        for bad in [
            at(1999, 12, 31, 23, 59),
            at(2100, 2, 29, 1, 42),
            at(2026, 1, 32, 0, 0),
            at(2026, 2, 1, 24, 0),
        ] {
            assert!(ny.offset(bad).is_none());
        }
        assert_eq!(minute(at(2000, 1, 1, 0, 0)), Some(0));
        assert_eq!(minute(at(2100, 1, 1, 0, 0)), Some(36525 * 1440));
    }

    #[test]
    fn local_schedule_crosses_midnight_and_ignores_invalid_commands() {
        let mut s = Settings::default();
        Desktop::shell_command(&mut s, "timezone Europe/Moscow");
        Desktop::shell_command(&mut s, "night schedule 21:30 06:15");
        assert_eq!(s.region.unwrap().name(), "Europe/Moscow");
        assert_eq!(s.offset_at(at(2026, 7, 1, 12, 0)), 180);
        let h = s.night_hours.unwrap();
        assert_eq!(s.warmth, 45);
        assert!(h.includes(1290) && h.includes(0) && h.includes(374));
        assert!(!h.includes(1289) && !h.includes(375));
        let short = NightHours::new(5, 45).unwrap();
        assert!(short.includes(5) && !short.includes(45));
        for command in [
            "night schedule 24:00 02:10",
            "night schedule 20:10 20:10",
            "night schedule 2:1 13:00",
            "night schedule 12:11 13:00 extra",
            "night 7 1",
            "timezone ../bad",
            "timezone 841",
        ] {
            let before = s;
            Desktop::shell_command(&mut s, command);
            assert_eq!(before, s);
        }
        let data = profile::encode(&s);
        let mut target = Settings::default();
        assert!(profile::restore(&mut target, &data));
        assert_eq!(target, s);
        for (pos, value) in [(24, b'!'), (57, 255), (59, 255)] {
            let mut invalid = data.to_vec();
            invalid[pos] = value;
            let (body, trailer) = invalid.split_at_mut(profile::SIZE - 4);
            trailer.copy_from_slice(&crate::gfx::bitmap::crc32(body).to_le_bytes());
            assert!(!profile::restore(&mut target, &invalid));
            assert_eq!(s, target);
        }
        Desktop::shell_command(&mut s, "night 70");
        Desktop::shell_command(&mut s, "timezone -120");
        assert_eq!(
            (s.night_hours, s.warmth, s.region, s.utc_offset),
            (None, 70, None, -120)
        );
    }

    #[cfg(feature = "system")]
    #[test]
    fn center_temporary_override_expires_at_the_next_local_boundary() {
        use crate::system::ShellPort;
        use alloc::boxed::Box;
        use core::sync::atomic::{AtomicU8, Ordering};
        static HOUR: AtomicU8 = AtomicU8::new(12);
        let mut port = ShellPort::demo("test", "cpu");
        port.set_clock(|| Some(at(2026, 10, 26, HOUR.load(Ordering::Relaxed), 0)));
        let mut d = Desktop::new(Box::new(port));
        d.settings.region = Region::find("Europe/Moscow");
        d.settings.warmth = 71;
        d.settings.night_hours = Some(NightHours::default());
        let mut values = Vec::new();
        values.push(d.effective_warmth());
        d.toggle_night_light();
        values.push(d.effective_warmth());
        HOUR.store(18, Ordering::Relaxed);
        values.push(d.effective_warmth());
        d.toggle_night_light();
        values.push(d.effective_warmth());
        HOUR.store(4, Ordering::Relaxed);
        values.push(d.effective_warmth());
        assert_eq!(values, [0, 71, 71, 0, 0]);
        assert_eq!(d.night_override, None);
    }
}
