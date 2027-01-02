use super::*;
use DecimalCall::*;
use Value::{Int, Platform, Real};

fn activity() -> Activity {
    crate::Package::inspect(include_bytes!("../../../tests/conditions/Conditions.apk").to_vec())
        .unwrap()
        .launch()
        .unwrap()
}

fn words(value: f64) -> [Value; 2] {
    wide::words(value.to_bits() as i64)
}
fn bits(value: f32) -> Value {
    Int(value.to_bits() as i32)
}

#[test]
fn decimal_fixed_matches_java_grouping_promotion_half_up_and_signed_zero() {
    let mut b = Vec::new();
    for (value, expected) in [
        (Boxed::Float(1.05), "1.05 1.0 1.05"),
        (Boxed::Double(1.05), "1.05 1.1 1.05"),
        (Boxed::Float(2.675), "2.675 2.7 2.67"),
        (Boxed::Double(2.675), "2.675 2.7 2.68"),
        (Boxed::Float(-2.675), "-2.675 -2.7 -2.67"),
        (Boxed::Double(-0.0), "-0.0 -0.0 -0.00"),
        (Boxed::Double(0.0001234), "1.234E-4 0.0 0.00"),
        (
            Boxed::Double(f64::NEG_INFINITY),
            "-Infinity -Infinity -Infinity",
        ),
        (Boxed::Float(f32::NAN), "NaN NaN NaN"),
    ] {
        b.clear();
        b.push(value);
        let formatted =
            formatter::render("%1$s %1$.1f %1$.2f", &[Real(0)], &b, |_| Err(Bad)).unwrap();
        assert_eq!(formatted, expected);
    }
    let args = [Value::Integer(i32::MIN), Real(0), Platform("text")];
    let numbers = [Boxed::Double(-9999.9999)];
    let render = |format| {
        formatter::render(format, &args, &numbers, |v| match v {
            Platform(s) => Ok(s.into()),
            _ => Err(Bad),
        })
    };
    assert_eq!(
        render("%,d %,.2f %s %%").unwrap(),
        "-2,147,483,648 -10,000.00 text %"
    );
    assert_eq!(render("%2$.0f").unwrap(), "-10000");
    for invalid in [
        "%0$s",
        "%1$,.d",
        "%1$.2d",
        "%1$f",
        "%2$d",
        "%3$f",
        "%,s",
        "%4$s",
        "%.f",
        "%3$u",
        "%2$.99999999999f",
        "%2$.2f%",
    ] {
        assert!(render(invalid).is_err(), "{invalid}");
    }
    assert_eq!(render(&"%3$s".repeat(257)), Err(Error::Budget));
}

#[test]
fn decimal_math_matches_java_round_min_max_and_non_finite_values() {
    let mut app = activity();
    let mut b = Budget::new(&app.state).unwrap();
    let mut call = |op, args: &[Value]| app.state.decimal_call(&app.program, op, args, &mut b);
    for (n, expect) in [
        (2.5, 3),
        (-2.5, -2),
        (0.49999999999999994, 0),
        (-0.5000000000000001, -1),
        (4503599627370497.0, 4503599627370497),
        (f64::NAN, 0),
        (f64::INFINITY, i64::MAX),
        (f64::NEG_INFINITY, i64::MIN),
    ] {
        assert_eq!(call(RoundDouble, &words(n)), Ok(Value::Long(expect)));
    }
    assert_eq!(call(Log10, &words(1000.)), Ok(real(3.0)));
    assert_eq!(call(Log, &words(1.0)), Ok(real(0.0)));
    assert_eq!(call(Log, &words(0.0)), Ok(real(f64::NEG_INFINITY)));
    let Value::Long(nan) = call(Log, &words(-1.0)).unwrap() else {
        panic!()
    };
    assert!(f64::from_bits(nan as u64).is_nan());
    for [x, y] in [[0.0, -0.0], [-0.0, 0.0]] {
        assert_eq!(call(MinFloat, &[bits(x), bits(y)]), Ok(bits(-0.0)));
        assert_eq!(call(MaxFloat, &[bits(x), bits(y)]), Ok(bits(0.0)));
        let numbers = [words(x as f64), words(y as f64)].concat();
        assert_eq!(call(MinDouble, &numbers), Ok(real(-0.0)));
        assert_eq!(call(MaxDouble, &numbers), Ok(real(0.0)));
    }
    for args in [[bits(f32::NAN), bits(0.)], [bits(0.), bits(f32::NAN)]] {
        for op in [MinFloat, MaxFloat] {
            assert!(narrow(call(op, &args).unwrap()).unwrap().is_nan());
        }
    }
    for args in [[Int(0), Int(0)], [Value::High(1), Value::Low(0)]] {
        assert!(call(Log, &args).is_err());
    }
}

#[test]
fn decimal_boxing_and_array_slots_follow_budget_and_type_boundaries() {
    let mut app = activity();
    let p = &app.program;
    let s = &mut app.state;
    let mut b = Budget::new(s).unwrap();
    let boxed = s.decimal_call(p, FloatBox, &[bits(3.)], &mut b).unwrap();
    let again = s.decimal_call(p, FloatBox, &[bits(3.)], &mut b).unwrap();
    assert_ne!(boxed, again);
    let double = s.decimal_call(p, DoubleBox, &words(7.43), &mut b).unwrap();
    let array = s
        .platform(
            p,
            Call::FilledArray,
            &[boxed, double, Value::Integer(10600)],
            &mut b,
        )
        .unwrap()
        .unwrap();
    let mut args = [
        Value::UsLocale,
        Platform("%.1f lx, EV %.1f, %,d samples"),
        array,
    ];
    let result = s.decimal_call(p, Format, &args, &mut b).unwrap();
    assert_eq!(result.text(p, s).unwrap(), "3.0 lx, EV 7.4, 10,600 samples");
    assert!(b.store(array, 0, Real(4)).is_err());
    assert!(b.store(Value::StringArray(0), 0, boxed).is_err());
    args[0] = Platform("US");
    assert!(s.decimal_call(p, Format, &args, &mut b).is_err());
    args[0] = Value::RootLocale;
    args[2] = Value::StringArray(0);
    assert!(s.decimal_call(p, Format, &args, &mut b).is_err());
    for _ in b.boxed_numbers.len()..=255 {
        b.box_number(Boxed::Double(1.0)).unwrap();
    }
    assert_eq!(b.box_number(Boxed::Float(1.0)), Err(Error::Budget));
}

#[test]
fn decimal_overlapping_registers_are_read_before_write() {
    use DecimalOp::*;
    let app = activity();
    let p = &app.program;
    let mut frame = Frame::new(p, p.screens[&p.entry].create, &[Value::This, Int(0)]).unwrap();
    frame.put(3, bits(430.0));
    frame.decimal_op(Convert(0x89, 3, 3)).unwrap();
    assert_eq!(frame.read_double(3), Ok(430.0));
    frame.put_long(5, 2.5f64.to_bits() as i64).unwrap();
    frame.decimal_op(Math(3, 3, 3, 5)).unwrap();
    assert_eq!(frame.read_double(3), Ok(172.0));
    frame.decimal_op(Math(2, 4, 3, 5)).unwrap();
    assert_eq!(frame.read_double(4), Ok(430.0));
    frame.decimal_op(Convert(0x8c, 4, 4)).unwrap();
    assert_eq!(frame.get(4), Ok(bits(430.0)));
    assert!(frame.decimal_op(Math(3, 1, 4, 5)).is_err());
    frame.put_long(0, f64::NAN.to_bits() as i64).unwrap();
    frame.put_long(2, 0).unwrap();
    for gt in [true, false] {
        frame.decimal_op(Compare(gt, 5, 0, 2)).unwrap();
        assert_eq!(frame.get(5), Ok(Int(if gt { 1 } else { -1 })));
    }
}

#[test]
fn signed_altitude_activity_scales_sensor_values_and_renders_us_decimals() {
    use crate::{SensorChannels, SensorSample};
    let sample = |ms, pressure| {
        SensorSample::from_channels(
            1,
            ms,
            SensorChannels {
                pressure: Some(pressure),
                ..SensorChannels::default()
            },
        )
        .unwrap()
    };
    let make_package = || {
        crate::Package::inspect(include_bytes!("../../../tests/altitude/Altitude.apk").to_vec())
            .unwrap()
    };
    let mut package = make_package();
    package.installable().unwrap();
    assert!(package.requests_sensors());
    let mut denied = make_package().launch().unwrap();
    assert_eq!(denied.views()[0].text, "No barometer");
    assert!(!denied.sensor_changed(sample(310, 101325)).unwrap());

    package.grant_sensors(Some(sample(10, 101325).source()));
    let mut app = package.launch().unwrap();
    assert_eq!(app.views()[0].text, "Sampling pressure");
    for (ms, pa, summary, detail) in [
        (310, 101325, "0 m at 1013.3 hPa", "Low 1013.25 hPa, +0.00%"),
        (510, 85000, "1,482 m at 850.0 hPa", "Low 850.00 hPa, +0.00%"),
        (
            710,
            100000,
            "111 m at 1000.0 hPa",
            "Low 850.00 hPa, +17.65%",
        ),
        (910, 76000, "2,426 m at 760.0 hPa", "Low 760.00 hPa, +0.00%"),
    ] {
        assert!(app.sensor_changed(sample(ms, pa)).unwrap());
        assert_eq!(app.views()[0].text, summary);
        assert_eq!(app.views()[1].text, detail);
    }
}
