//! Direct services on the signed resource table. No application instruction
//! is executed on the host.
use super::*;

const TONES: i32 = 0x7f01_0000;

#[test]
fn string_array_copies_are_mutable_independent_localized_and_event_scoped() {
    use Call::ResourceStringArray as Get;
    use Value::{Int, Resources};
    for (language, labels) in [
        ("en", ["Dark", "Black", "Light"]),
        ("ja-JP", ["ダーク", "ブラック", "ライト"]),
    ] {
        let pkg =
            crate::Package::inspect(include_bytes!("../../../tests/palette/Palette.apk").to_vec())
                .unwrap()
                .with_language(language);
        pkg.installable().unwrap();
        let p = &pkg.program.unwrap();
        let mut s =
            State::initial_state(p, Intent::new(p.entry), Preferences::default(), None, None)
                .unwrap();
        let mut b = Budget::new(&s).unwrap();
        let args = [Resources, Int(TONES)];
        for bad in [
            [Value::This, Int(TONES)],
            [Resources, Int(0x0101_0000)],
            [Resources, Int(0x7f03_0000)],
            [Resources, Int(TONES + 1)],
            [Resources, Value::Integer(TONES)],
        ] {
            assert!(s.platform(p, Get, &bad, &mut b).is_err());
        }
        assert!(b.arrays.is_empty());
        let first = s.platform(p, Get, &args, &mut b).unwrap().unwrap();
        let second = s.platform(p, Get, &args, &mut b).unwrap().unwrap();
        assert_eq!(first, Value::ResourceArray(0));
        assert_eq!(second, Value::ResourceArray(1));
        for (i, label) in labels.into_iter().enumerate() {
            let value = b.resource_item(0, Int(i as i32)).unwrap();
            assert_eq!(value.text(p, &s).unwrap(), label);
        }
        for index in [Int(-1), Int(3), Value::This] {
            assert!(b.resource_item(0, index).is_err());
        }
        for bad in [first, Int(42), Value::Integer(1), Value::Resources] {
            assert!(b.store(first, 0, bad).is_err());
        }
        assert!(b.store(first, 3, Value::Platform("Custom")).is_err());
        b.store(first, 0, Value::Platform("Custom")).unwrap();
        assert_eq!(
            b.resource_item(0, Int(0)).unwrap(),
            Value::Platform("Custom")
        );
        b.store(first, 0, Int(0)).unwrap();
        assert_eq!(b.resource_item(0, Int(0)).unwrap(), Int(0));
        assert_eq!(
            b.resource_item(1, Int(0)).unwrap().text(p, &s).unwrap(),
            labels[0]
        );
        for _ in 2..platform::ARRAY_COUNT {
            s.platform(p, Get, &args, &mut b).unwrap();
        }
        assert_eq!(s.platform(p, Get, &args, &mut b), Err(Error::Budget));
        drop(b);
        let mut next = Budget::new(&s).unwrap();
        assert!(next.resource_item(0, Int(0)).is_err());
        s.platform(p, Get, &args, &mut next).unwrap();
        assert_eq!(
            next.resource_item(0, Int(0)).unwrap().text(p, &s).unwrap(),
            labels[0]
        );
    }
}
