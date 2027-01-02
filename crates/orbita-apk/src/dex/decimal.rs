//! Dalvik real-number instructions with checked register widths. The
//! platform executes the wide operations as Rust services on both targets.
use super::*;
use Error::Dex as Bad;
const MATH: &str = "Ljava/lang/Math;";
const FLOAT: &str = "Ljava/lang/Float;";
const DOUBLE: &str = "Ljava/lang/Double;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecimalCall {
    FloatBox,
    DoubleBox,
    AbsInt,
    AbsLong,
    AbsFloat,
    AbsDouble,
    MinInt,
    MaxInt,
    MinLong,
    MaxLong,
    MinFloat,
    MaxFloat,
    MinDouble,
    MaxDouble,
    RoundDouble,
    Log,
    Log10,
    ToDegrees,
    ToRadians,
    Format,
    FormatDefault,
}

impl DecimalCall {
    pub(crate) fn pairs(self) -> u8 {
        use DecimalCall::*;
        match self {
            MinDouble | MaxDouble | MinLong | MaxLong => 0b0101,
            AbsLong | AbsDouble | RoundDouble | Log | Log10 | ToDegrees | ToRadians | DoubleBox => {
                1
            }
            AbsInt | AbsFloat | MinInt | MaxInt | MinFloat | MaxFloat | FloatBox | Format
            | FormatDefault => 0,
        }
    }

    pub(super) fn object(self) -> bool {
        matches!(
            self,
            Self::FloatBox | Self::DoubleBox | Self::Format | Self::FormatDefault
        )
    }

    pub(super) fn wide(self) -> bool {
        use DecimalCall::*;
        matches!(
            self,
            AbsLong
                | AbsDouble
                | MinLong
                | MaxLong
                | MinDouble
                | MaxDouble
                | RoundDouble
                | Log
                | Log10
                | ToDegrees
                | ToRadians
        )
    }
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use DecimalCall::*;
    let operation = match (owner, name, p.descriptor.as_str(), p.count) {
        (FLOAT, "valueOf", "(F)Ljava/lang/Float;", 1) => FloatBox,
        (DOUBLE, "valueOf", "(D)Ljava/lang/Double;", 2) => DoubleBox,
        (MATH, "abs", "(I)I", 1) => AbsInt,
        (MATH, "abs", "(J)J", 2) => AbsLong,
        (MATH, "abs", "(F)F", 1) => AbsFloat,
        (MATH, "abs", "(D)D", 2) => AbsDouble,
        (MATH, "min", "(II)I", 2) => MinInt,
        (MATH, "max", "(II)I", 2) => MaxInt,
        (MATH, "min", "(JJ)J", 4) => MinLong,
        (MATH, "max", "(JJ)J", 4) => MaxLong,
        (MATH, "min", "(FF)F", 2) => MinFloat,
        (MATH, "max", "(FF)F", 2) => MaxFloat,
        (MATH, "min", "(DD)D", 4) => MinDouble,
        (MATH, "max", "(DD)D", 4) => MaxDouble,
        (MATH, "round", "(D)J", 2) => RoundDouble,
        (MATH, "log", "(D)D", 2) => Log,
        (MATH, "log10", "(D)D", 2) => Log10,
        (MATH, "toDegrees", "(D)D", 2) => ToDegrees,
        (MATH, "toRadians", "(D)D", 2) => ToRadians,
        (
            STRING,
            "format",
            "(Ljava/util/Locale;Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;",
            3,
        ) => Format,
        (STRING, "format", "(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;", 2) => {
            FormatDefault
        }
        _ => return None,
    };
    Some(Target {
        call: Call::Decimal(operation),
        argc: p.count,
        is_static: true,
        returns: true,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecimalOp {
    // Dalvik format 12x, with one or two words per operand.
    Convert(u8, u8, u8),
    // Dalvik formats 23x, 12x. Both inputs occupy register pairs.
    Math(u8, u8, u8, u8),
    Compare(bool, u8, u8, u8),
}

impl DecimalOp {
    pub(super) fn checked(self, count: u8) -> Result<Op> {
        let pair = |x: u8| x.checked_add(1).is_some_and(|hi| hi < count);
        let valid = match self {
            Self::Convert(code, dst, src) => match code {
                0x80 | 0x86 | 0x8b => pair(dst) && pair(src),
                0x83 | 0x88 | 0x89 => pair(dst) && src < count,
                0x85 | 0x8a | 0x8c => dst < count && pair(src),
                _ => false,
            },
            Self::Math(math, dst, a, b) => math <= 4 && pair(dst) && pair(a) && pair(b),
            Self::Compare(_, dst, a, b) => dst < count && pair(a) && pair(b),
        };
        valid.then_some(Op::Decimal(self)).ok_or(Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_math_requires_exact_owner_prototype_and_widths() {
        let proto = |desc: &str, count| Proto {
            descriptor: desc.into(),
            count,
        };
        let p = proto("(DD)D", 4);
        let t = resolve(MATH, "min", &p).unwrap();
        assert_eq!(t.call, Call::Decimal(DecimalCall::MinDouble));
        assert!(t.is_static && t.argc == 4 && t.returns);
        assert_eq!(DecimalCall::MinDouble.pairs(), 5);
        assert!(DecimalCall::MinDouble.wide() && !DecimalCall::MinDouble.object());
        assert!(resolve("Lmy/Math;", "min", &p).is_none());
        assert!(resolve(MATH, "min", &proto("(DD)D", 2)).is_none());
        assert!(resolve(MATH, "min", &proto("(JJ)I", 4)).is_none());
        assert!(resolve(MATH, "min", &proto("(JJ)J", 2)).is_none());
        for (ty, count, mask) in [("I", 1, 0), ("J", 2, 1), ("F", 1, 0), ("D", 2, 1)] {
            for name in ["abs", "min", "max"] {
                let unary = name == "abs";
                let desc = alloc::format!("({}){ty}", ty.repeat(if unary { 1 } else { 2 }));
                let argc = count * if unary { 1 } else { 2 };
                let t = resolve(MATH, name, &proto(&desc, argc)).unwrap();
                let Call::Decimal(op) = t.call else { panic!() };
                assert!(t.is_static && t.argc == argc && t.returns);
                assert_eq!(op.pairs(), if unary { mask } else { mask * 5 });
                assert_eq!(op.wide(), mask != 0);
                assert!(!op.object());
            }
        }
        assert!(resolve(MATH, "log", &proto("(F)F", 1)).is_none());
        assert!(resolve(DOUBLE, "valueOf", &proto("(D)Ljava/lang/Float;", 2)).is_none());
    }
}

#[cfg(any(unix, windows))]
#[test]
#[ignore = "requires the public Plant Light 1.0 APK"]
fn original_plant_light_java_and_sensor_imports_resolve_without_launch() {
    extern crate std;
    let bytes = std::fs::read(std::env::var_os("ORBITA_PLANT_LIGHT_APK").unwrap()).unwrap();
    assert_eq!(bytes.len(), 18_618);
    let java = crate::AndroidApi::inspect_java(&bytes).unwrap();
    assert_eq!(java.files, 2);
    assert_eq!(java.methods.len(), 12);
    assert_eq!(java.matched, java.methods.len(), "{:?}", java.methods);
    let android = crate::AndroidApi::inspect(&bytes).unwrap();
    let mut count = 0;
    for (name, matched) in android.methods {
        if name.starts_with("Landroid/hardware/Sensor") {
            assert!(matched, "{name}");
            count += 1;
        }
    }
    assert_eq!(count, 5);
}

#[cfg(any(unix, windows))]
#[test]
#[ignore = "requires the public LightMeter 1.0 build-1 APK"]
fn original_light_meter_java_math_and_sensor_imports_resolve_without_launch() {
    extern crate std;
    let bytes = std::fs::read(std::env::var_os("ORBITA_LIGHT_METER_APK").unwrap()).unwrap();
    assert_eq!(bytes.len(), 12433);
    let java = crate::AndroidApi::inspect_java(&bytes).unwrap();
    assert_eq!(java.files, 2);
    assert_eq!(java.methods.len(), 13);
    assert_eq!(java.matched, java.methods.len(), "{:?}", java.methods);
    let android = crate::AndroidApi::inspect(&bytes).unwrap();
    for method in [
        "Landroid/hardware/SensorManager;->getDefaultSensor(I)Landroid/hardware/Sensor;",
        "Landroid/hardware/SensorManager;->registerListener(Landroid/hardware/SensorEventListener;Landroid/hardware/Sensor;I)Z",
        "Landroid/hardware/SensorManager;->unregisterListener(Landroid/hardware/SensorEventListener;)V",
    ] {
        assert_eq!(android.methods.get(method), Some(&true), "{method}");
    }
}
