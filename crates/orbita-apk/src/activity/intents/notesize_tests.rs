//! Direct services only. No APK instruction is executed on the host.
use super::*;

#[test]
fn notesize_guarded_decimal_catches_only_supported_numeric_failures() {
    use Value::{Int, Platform as S};
    let pkg =
        crate::Package::inspect(include_bytes!("../../../tests/notesize/Notesize.apk").to_vec())
            .unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.unwrap();
    let state =
        State::initial_state(&p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    let parse = |args: &[Value]| state.guarded_decimal(&p, args, &mut Budget::new(&state)?);
    for (s, n) in [
        ("-2147483648", i32::MIN),
        ("+2147483647", i32::MAX),
        ("-0", 0),
        ("00022", 22),
    ] {
        assert_eq!(parse(&[S(s)]), Ok(Some(n)));
    }
    for s in [
        "",
        "+",
        "-",
        " 18",
        "18 ",
        "1.0",
        "2147483648",
        "-2147483649",
        "bad",
        "0x12",
        "1_2",
    ] {
        assert_eq!(parse(&[S(s)]), Ok(None));
    }
    for params in [
        &[][..],
        &[S("18"), Int(10)],
        &[Int(0)],
        &[Int(1)],
        &[Value::Application],
        &[S("２２")],
    ] {
        assert!(parse(params).is_err());
    }
    let mut exhausted = Budget::new(&state).unwrap();
    exhausted.text_bytes = 2;
    assert_eq!(
        state.guarded_decimal(&p, &[S("bad")], &mut exhausted),
        Err(Error::Budget)
    );
}
