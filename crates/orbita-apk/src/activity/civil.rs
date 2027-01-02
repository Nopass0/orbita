//! Date and Calendar objects are owned by one Activity. Slots reachable
//! through fields survive the next event. Never recycle a live register
//! during an event, including a nested callback or a constructor.
use super::*;
use crate::{
    TimeZone,
    calendar::Calendar,
    dex::{CivilOp, Clock, TimeKind, TimeOptions},
};

#[derive(Clone, Copy)]
pub(super) struct Zone {
    rule: TimeZone,
    alias: Option<&'static str>,
}

impl Zone {
    fn new(rule: TimeZone) -> Self {
        Self { rule, alias: None }
    }

    fn named(p: &Program, name: &str) -> Result<Self> {
        if let Some(alias) = ["GMT", "UTC", "Etc/GMT", "Etc/UTC"]
            .into_iter()
            .find(|id| *id == name)
        {
            return Ok(Self {
                rule: TimeZone::default(),
                alias: Some(alias),
            });
        }
        if name == p.zone.id() {
            return Ok(Self::new(p.zone));
        }
        if let Some(minutes) = custom_offset(name) {
            return Ok(Self::new(TimeZone::fixed(minutes).ok_or(Error::Framework)?));
        }
        let zone = p
            .zone_lookup
            .and_then(|find| find(name))
            .ok_or(Error::Framework)?;
        if zone.id() != name {
            return Err(Bad);
        }
        Ok(Self::new(zone))
    }
}

// Android accepts GMT+5, GMT-0330 and GMT+05:45. Apply the same bounds
// as Orbita. Unknown regions are not silently converted to GMT.
fn custom_offset(name: &str) -> Option<i16> {
    let (sign, body) = name.strip_prefix("GMT")?.as_bytes().split_first()?;
    let factor = match sign {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    fn number(s: &[u8]) -> Option<i16> {
        if !(1..=2).contains(&s.len()) || !s.iter().all(u8::is_ascii_digit) {
            return None;
        }
        Some(s.iter().fold(0, |n, b| n * 10 + i16::from(*b - b'0')))
    }
    let (h, m) = match body {
        [_] | [_, _] => (number(body)?, 0),
        [_, b':', _, _] | [_, _, b':', _, _] => (
            number(&body[..body.len() - 3])?,
            number(&body[body.len() - 2..])?,
        ),
        [_, _, _] | [_, _, _, _] => (
            number(&body[..body.len() - 2])?,
            number(&body[body.len() - 2..])?,
        ),
        _ => return None,
    };
    if m >= 60 || h * 60 + m > 840 {
        return None;
    }
    Some((h * 60 + m) * factor)
}

#[derive(Clone, Copy)]
pub(super) enum Object {
    Pending(TimeKind),
    Date(i64),
    Calendar(i64, Zone),
    Zone(Zone),
}

impl Object {
    fn kind(self) -> TimeKind {
        match self {
            Self::Pending(kind) => kind,
            Self::Date(_) => TimeKind::Date,
            Self::Calendar(..) => TimeKind::Calendar,
            Self::Zone(_) => TimeKind::Zone,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Clocks(Vec<Object>);

impl Clocks {
    pub(super) fn mark(&self, fields: &[Value]) -> Result<u64> {
        let mut mask = 0;
        for &v in fields {
            if let Value::Time(k, i) = v {
                self.read(v, k)?;
                mask |= 1u64.checked_shl(i.into()).ok_or(Bad)?;
            }
        }
        Ok(mask)
    }
    fn insert(&mut self, o: Object, budget: &mut Budget) -> Result<Value> {
        let i = budget.clocks.trailing_ones() as usize;
        if i >= 64 {
            return Err(Error::Limit);
        }
        if i == self.0.len() {
            self.0.push(o);
        } else {
            *self.0.get_mut(i).ok_or(Bad)? = o;
        }
        budget.clocks |= 1u64 << i;
        Ok(Value::Time(o.kind(), i as u8))
    }
    pub(super) fn reserve(&mut self, kind: TimeKind, budget: &mut Budget) -> Result<Value> {
        if kind == TimeKind::Zone {
            return Err(Bad);
        }
        self.insert(Object::Pending(kind), budget)
    }
    fn slot(&self, v: Value, k: TimeKind) -> Result<usize> {
        let Value::Time(actual, i) = v else {
            return Err(Bad);
        };
        let i = usize::from(i);
        if actual != k || self.0.get(i).ok_or(Bad)?.kind() != k {
            return Err(Bad);
        }
        Ok(i)
    }
    fn store(&mut self, v: Value, value: Object, init: bool) -> Result<()> {
        let i = self.slot(v, value.kind())?;
        if matches!(self.0[i], Object::Pending(_)) != init {
            return Err(Bad);
        }
        self.0[i] = value;
        Ok(())
    }
    pub(super) fn read(&self, v: Value, k: TimeKind) -> Result<Object> {
        let obj = self.0[self.slot(v, k)?];
        if matches!(obj, Object::Pending(_)) {
            return Err(Bad);
        }
        Ok(obj)
    }
    fn date(&self, v: Value) -> Result<i64> {
        let Object::Date(n) = self.read(v, TimeKind::Date)? else {
            return Err(Bad);
        };
        Ok(n)
    }
    fn cal(&self, v: Value) -> Result<(i64, Zone)> {
        let Object::Calendar(n, z) = self.read(v, TimeKind::Calendar)? else {
            return Err(Bad);
        };
        Ok((n, z))
    }
    fn zone(&self, v: Value) -> Result<Zone> {
        let Object::Zone(z) = self.read(v, TimeKind::Zone)? else {
            return Err(Bad);
        };
        Ok(z)
    }
    fn options(&self, p: &Program, options: TimeOptions, args: &[Value]) -> Result<Zone> {
        match (options, args) {
            (TimeOptions::Default, []) | (TimeOptions::Locale, [Value::Locale]) => {
                Ok(Zone::new(p.zone))
            }
            (TimeOptions::Zone, [zone]) | (TimeOptions::Both, [zone, Value::Locale]) => {
                self.zone(*zone)
            }
            _ => Err(Bad),
        }
    }
}

fn now(b: &Budget) -> Result<i64> {
    let Value::Long(n) = b.time(Clock::Unix, true, &[])? else {
        return Err(Bad);
    };
    Ok(n)
}

impl State {
    pub(super) fn civil(
        &mut self,
        p: &Program,
        op: CivilOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use CivilOp::*;
        let arena = &mut self.clocks;
        let value = match (op, args) {
            (DateNow, [v]) => {
                arena.store(*v, Object::Date(now(b)?), true)?;
                return Ok(None);
            }
            (DateInit | DateSet, [v, lo, hi]) => {
                arena.store(*v, Object::Date(wide::value(&[*lo, *hi])?), op == DateInit)?;
                return Ok(None);
            }
            (DateMillis, [v]) => Value::Long(arena.date(*v)?),
            (DateBefore | DateAfter | DateCompare | DateEquals, [v, other]) => {
                let x = arena.date(*v)?;
                if op == DateEquals && !matches!(other, Value::Time(TimeKind::Date, _)) {
                    return Ok(Some(Value::Int(0)));
                }
                let y = arena.date(*other)?;
                Value::Int(match op {
                    DateBefore => i32::from(x < y),
                    DateAfter => i32::from(x > y),
                    DateCompare => x.cmp(&y) as i32,
                    _ => i32::from(x == y),
                })
            }
            (ZoneDefault, []) => arena.insert(Object::Zone(Zone::new(p.zone)), b)?,
            (ZoneNamed, [name]) => {
                let name = name.text(p, self)?;
                if name.len() > 64 {
                    return Err(Error::Limit);
                }
                self.clocks
                    .insert(Object::Zone(Zone::named(p, &name)?), b)?
            }
            (ZoneId, [v]) => {
                let z = arena.zone(*v)?;
                let text = z
                    .alias
                    .map(alloc::borrow::Cow::Borrowed)
                    .unwrap_or_else(|| z.rule.id());
                b.charge(text.len())?;
                self.keep_text(&text, &mut b.live)?
            }
            (ZoneOffset, [v, lo, hi]) => {
                let t = wide::value(&[*lo, *hi])?;
                Value::Int(i32::from(arena.zone(*v)?.rule.offset_at_ms(t)) * 60_000)
            }
            (RawOffset, [v]) => {
                let zone = arena.zone(*v)?.rule;
                if !zone.fixed_offset() {
                    return Err(Error::Framework);
                }
                Value::Int(i32::from(zone.fallback_minutes()) * 60_000)
            }
            (CalendarNew(options), a) => {
                let z = arena.options(p, options, a)?;
                arena.insert(Object::Calendar(now(b)?, z), b)?
            }
            (GregorianInit(options), [v, a @ ..]) => {
                let z = arena.options(p, options, a)?;
                arena.store(*v, Object::Calendar(now(b)?, z), true)?;
                return Ok(None);
            }
            (Get, [v, index]) => {
                let (instant, z) = arena.cal(*v)?;
                Value::Int(
                    Calendar {
                        instant,
                        zone: z.rule,
                    }
                    .field(index.int()?)?,
                )
            }
            (Millis, [v]) => Value::Long(arena.cal(*v)?.0),
            (GetDate, [v]) => arena.insert(Object::Date(arena.cal(*v)?.0), b)?,
            (GetZone, [v]) => arena.insert(Object::Zone(arena.cal(*v)?.1), b)?,
            (SetDate | SetZone | SetMillis, [v, a @ ..]) => {
                let (n, z) = arena.cal(*v)?;
                let replacement = match (op, a) {
                    (SetDate, [date]) => Object::Calendar(arena.date(*date)?, z),
                    (SetZone, [zone]) => Object::Calendar(n, arena.zone(*zone)?),
                    (SetMillis, pair) => Object::Calendar(wide::value(pair)?, z),
                    _ => return Err(Bad),
                };
                arena.store(*v, replacement, false)?;
                return Ok(None);
            }
            (Compare | Before | After, [v, other]) => {
                let x = arena.cal(*v)?.0;
                if op != Compare && !matches!(other, Value::Time(TimeKind::Calendar, _)) {
                    return Ok(Some(Value::Int(0)));
                }
                let y = arena.cal(*other)?.0;
                Value::Int(match op {
                    Before => i32::from(x < y),
                    After => i32::from(x > y),
                    _ => x.cmp(&y) as i32,
                })
            }
            _ => return Err(Bad),
        };
        Ok(Some(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{Entry, Executor, Slots, Trap};
    struct Sample;
    impl Executor for Sample {
        fn enter(&mut self, _: Entry, _: &mut Slots) -> Result<Trap> {
            panic!("a host test does not execute guest instructions")
        }
        fn clock_ns(&self, clock: Clock) -> Option<u64> {
            assert_eq!(clock, Clock::Unix);
            Some(1_234_567_890)
        }
    }

    fn meridian() -> Activity {
        let pkg =
            crate::Package::inspect(include_bytes!("../../tests/meridian/Meridian.apk").to_vec())
                .unwrap();
        pkg.installable().unwrap();
        pkg.with_language("en")
            .with_time_zone(TimeZone::fixed(-210).unwrap(), None)
            .launch()
            .unwrap()
    }

    #[test]
    fn meridian_original_clicks_retain_calendar_and_copy_dates() {
        let mut app = meridian();
        assert_eq!(app.views()[0].text, "Departure time");
        // No wall clock supplied. An event cannot commit an incomplete Calendar.
        assert_eq!(app.click(1), Err(Error::Framework));
        let p = &app.program;
        for (i, (row, want)) in [
            (1, "2024-2-29   23:30"),
            (2, "2024-3-1   5:15"),
            (3, "2024-2-29   20:0"),
        ]
        .into_iter()
        .cycle()
        .take(225)
        .enumerate()
        {
            let target = app.views[row].object;
            let state = &mut app.state;
            let mut b = Budget::new(state).unwrap();
            b.gesture = true;
            if i == 0 {
                b.executor = Some(alloc::boxed::Box::new(Sample));
            }
            let listener = state.object(target).unwrap().listener.as_ref().unwrap();
            let frame = listener.frame(p, state, target, &mut b).unwrap();
            state.run(p, frame, &mut b).unwrap();
            let (views, _) = state.visible(p).unwrap();
            assert_eq!(views[0].text, want);
            assert!(state.clocks.0.len() <= 5);
        }
    }

    #[test]
    fn offset_parser_is_bounded_and_keeps_minutes() {
        for (name, want) in [
            ("GMT-3", -180),
            ("GMT+05:45", 345),
            ("GMT-0330", -210),
            ("GMT+1400", 840),
            ("GMT+1:05", 65),
        ] {
            assert_eq!(custom_offset(name), Some(want));
        }
        for bad in [
            "UTC+1",
            "GMT+1401",
            "GMT-20",
            "GMT-08:7",
            "GMT+12:60",
            "GMT1234",
            "GMT-+1",
            "GMT+5:aa",
            "GMT+é",
            "GMT+1.00",
        ] {
            assert_eq!(custom_offset(bad), None);
        }
    }

    #[test]
    fn receiver_state_word_layout_and_allocations_are_checked() {
        use CivilOp::*;
        let mut app = meridian();
        let s = &mut app.state;
        let p = &app.program;
        let mut b = Budget::new(s).unwrap();
        let v = s.clocks.reserve(TimeKind::Date, &mut b).unwrap();
        assert!(s.clocks.mark(&[v]).is_err());
        let [lo, hi] = wide::words(-12345);
        assert!(s.civil(p, DateSet, &[v, lo, hi], &mut b).is_err());
        assert!(s.civil(p, DateInit, &[v, hi, lo], &mut b).is_err());
        b.executor = Some(alloc::boxed::Box::new(Sample));
        assert_eq!(s.civil(p, DateNow, &[v], &mut b), Ok(None));
        assert!(s.civil(p, DateInit, &[v, lo, hi], &mut b).is_err());
        assert_eq!(
            s.civil(p, DateMillis, &[v], &mut b),
            Ok(Some(Value::Long(1234)))
        );
        assert_eq!(s.civil(p, DateSet, &[v, lo, hi], &mut b), Ok(None));
        assert_eq!(
            s.civil(p, DateMillis, &[v], &mut b),
            Ok(Some(Value::Long(-12345)))
        );
        assert!(s.civil(p, Millis, &[v], &mut b).is_err());
        assert!(
            s.civil(p, CalendarNew(TimeOptions::Locale), &[v], &mut b)
                .is_err()
        );
        let zone = s.civil(p, ZoneDefault, &[], &mut b).unwrap().unwrap();
        assert_eq!(
            s.civil(p, ZoneOffset, &[zone, lo, hi], &mut b),
            Ok(Some(Value::Int(-12_600_000)))
        );
        assert_eq!(
            s.civil(p, RawOffset, &[zone], &mut b),
            Ok(Some(Value::Int(-12_600_000)))
        );
        assert!(
            s.civil(p, CalendarNew(TimeOptions::Zone), &[v], &mut b)
                .is_err()
        );
        let cal = s.clocks.reserve(TimeKind::Calendar, &mut b).unwrap();
        assert!(s.civil(p, GetDate, &[cal], &mut b).is_err());
        assert_eq!(
            s.civil(
                p,
                GregorianInit(TimeOptions::Both),
                &[cal, zone, Value::Locale],
                &mut b
            ),
            Ok(None)
        );
        assert_eq!(s.civil(p, SetMillis, &[cal, lo, hi], &mut b), Ok(None));
        assert_eq!(
            s.civil(p, Millis, &[cal], &mut b),
            Ok(Some(Value::Long(-12345)))
        );
        assert_eq!(
            s.civil(p, Get, &[cal, Value::Int(1)], &mut b),
            Ok(Some(Value::Int(1969)))
        );
        assert_eq!(s.civil(p, SetMillis, &[cal, hi, lo], &mut b), Err(Bad));
        assert_eq!(
            s.civil(p, Millis, &[cal], &mut b),
            Ok(Some(Value::Long(-12345)))
        );
        while b.clocks != u64::MAX {
            s.clocks.reserve(TimeKind::Date, &mut b).unwrap();
        }
        assert_eq!(s.clocks.reserve(TimeKind::Date, &mut b), Err(Error::Limit));
        let mut next = Budget::new(s).unwrap();
        assert!(s.clocks.reserve(TimeKind::Date, &mut next).is_ok());
    }
}
