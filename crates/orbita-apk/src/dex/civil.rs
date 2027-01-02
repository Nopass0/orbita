//! Exact java.util time signatures. Statements are rejected if their
//! invocation form, result class or long register layout does not agree.
use super::{Call, Proto, Target};

pub(super) const DATE: &str = "Ljava/util/Date;";
pub(super) const GREGORIAN: &str = "Ljava/util/GregorianCalendar;";
const CALENDAR: &str = "Ljava/util/Calendar;";
const ZONE: &str = "Ljava/util/TimeZone;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimeKind {
    Date,
    Calendar,
    Zone,
}

impl TimeKind {
    pub(super) fn field(ty: &str) -> Option<Self> {
        match ty {
            DATE => Some(Self::Date),
            CALENDAR | GREGORIAN => Some(Self::Calendar),
            ZONE => Some(Self::Zone),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Options {
    Default,
    Zone,
    Locale,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CivilOp {
    DateNow,
    DateInit,
    DateMillis,
    DateSet,
    DateBefore,
    DateAfter,
    DateCompare,
    DateEquals,
    ZoneDefault,
    ZoneNamed,
    ZoneId,
    ZoneOffset,
    RawOffset,
    CalendarNew(Options),
    GregorianInit(Options),
    Get,
    Millis,
    SetMillis,
    GetDate,
    SetDate,
    GetZone,
    SetZone,
    Compare,
    Before,
    After,
}

impl CivilOp {
    pub(crate) fn pairs(self) -> u8 {
        use CivilOp::*;
        match self {
            DateInit | DateSet | ZoneOffset | SetMillis => 0b10,
            _ => 0,
        }
    }
    pub(super) fn wide(self) -> bool {
        matches!(self, Self::DateMillis | Self::Millis)
    }
    pub(super) fn object(self) -> bool {
        use CivilOp::*;
        matches!(
            self,
            ZoneDefault | ZoneNamed | ZoneId | CalendarNew(_) | GetDate | GetZone
        )
    }
    fn static_call(self) -> bool {
        matches!(
            self,
            Self::ZoneDefault | Self::ZoneNamed | Self::CalendarNew(_)
        )
    }
    pub(super) fn accepts(self, code: u8) -> bool {
        if self.static_call() {
            matches!(code, 0x71 | 0x77)
        } else if matches!(
            self,
            Self::DateNow | Self::DateInit | Self::GregorianInit(_)
        ) {
            matches!(code, 0x70 | 0x76)
        } else {
            matches!(code, 0x6e | 0x74)
        }
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use CivilOp::*;
    use Options::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (DATE, "<init>", "()V") => DateNow,
        (DATE, "<init>", "(J)V") => DateInit,
        (DATE, "getTime", "()J") => DateMillis,
        (DATE, "setTime", "(J)V") => DateSet,
        (DATE, "before", "(Ljava/util/Date;)Z") => DateBefore,
        (DATE, "after", "(Ljava/util/Date;)Z") => DateAfter,
        (DATE, "compareTo", "(Ljava/util/Date;)I") => DateCompare,
        (DATE, "equals", "(Ljava/lang/Object;)Z") => DateEquals,
        (ZONE, "getDefault", "()Ljava/util/TimeZone;") => ZoneDefault,
        (ZONE, "getTimeZone", "(Ljava/lang/String;)Ljava/util/TimeZone;") => ZoneNamed,
        (ZONE, "getID", "()Ljava/lang/String;") => ZoneId,
        (ZONE, "getOffset", "(J)I") => ZoneOffset,
        (ZONE, "getRawOffset", "()I") => RawOffset,
        (CALENDAR | GREGORIAN, "getInstance", "()Ljava/util/Calendar;") => CalendarNew(Default),
        (CALENDAR | GREGORIAN, "getInstance", "(Ljava/util/TimeZone;)Ljava/util/Calendar;") => {
            CalendarNew(Zone)
        }
        (CALENDAR | GREGORIAN, "getInstance", "(Ljava/util/Locale;)Ljava/util/Calendar;") => {
            CalendarNew(Locale)
        }
        (
            CALENDAR | GREGORIAN,
            "getInstance",
            "(Ljava/util/TimeZone;Ljava/util/Locale;)Ljava/util/Calendar;",
        ) => CalendarNew(Both),
        (GREGORIAN, "<init>", "()V") => GregorianInit(Default),
        (GREGORIAN, "<init>", "(Ljava/util/TimeZone;)V") => GregorianInit(Zone),
        (GREGORIAN, "<init>", "(Ljava/util/Locale;)V") => GregorianInit(Locale),
        (GREGORIAN, "<init>", "(Ljava/util/TimeZone;Ljava/util/Locale;)V") => GregorianInit(Both),
        (CALENDAR | GREGORIAN, "get", "(I)I") => Get,
        (CALENDAR | GREGORIAN, "getTimeInMillis", "()J") => Millis,
        (CALENDAR | GREGORIAN, "setTimeInMillis", "(J)V") => SetMillis,
        (CALENDAR | GREGORIAN, "getTime", "()Ljava/util/Date;") => GetDate,
        (CALENDAR | GREGORIAN, "setTime", "(Ljava/util/Date;)V") => SetDate,
        (CALENDAR | GREGORIAN, "getTimeZone", "()Ljava/util/TimeZone;") => GetZone,
        (CALENDAR | GREGORIAN, "setTimeZone", "(Ljava/util/TimeZone;)V") => SetZone,
        (CALENDAR | GREGORIAN, "compareTo", "(Ljava/util/Calendar;)I") => Compare,
        (CALENDAR | GREGORIAN, "before", "(Ljava/lang/Object;)Z") => Before,
        (CALENDAR | GREGORIAN, "after", "(Ljava/lang/Object;)Z") => After,
        _ => return None,
    };
    let is_static = op.static_call();
    Some(Target {
        call: Call::Civil(op),
        argc: p.count + u8::from(!is_static),
        is_static,
        returns: !p.descriptor.ends_with('V'),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signatures_and_invoke_forms_are_bound() {
        for (owner, name, desc, argc, invoke) in [
            (DATE, "<init>", "(J)V", 2, 0x70),
            (ZONE, "getOffset", "(J)I", 2, 0x6e),
            (
                CALENDAR,
                "getInstance",
                "(Ljava/util/TimeZone;)Ljava/util/Calendar;",
                1,
                0x71,
            ),
            (GREGORIAN, "getTime", "()Ljava/util/Date;", 0, 0x6e),
            (GREGORIAN, "<init>", "(Ljava/util/Locale;)V", 1, 0x70),
        ] {
            let p = Proto {
                descriptor: desc.into(),
                count: argc,
            };
            let t = resolve(owner, name, &p).unwrap();
            let Call::Civil(op) = t.call else { panic!() };
            assert_eq!(t.argc, argc + u8::from(invoke != 0x71));
            for code in 0x6e..=0x72 {
                assert_eq!(op.accepts(code), code == invoke);
                assert_eq!(op.accepts(code + 6), code == invoke);
            }
            assert!(resolve("Ldemo/Date;", name, &p).is_none());
            assert!(
                resolve(
                    owner,
                    name,
                    &Proto {
                        descriptor: alloc::string::String::from(desc) + "V",
                        count: argc
                    }
                )
                .is_none()
            );
        }
    }
}
