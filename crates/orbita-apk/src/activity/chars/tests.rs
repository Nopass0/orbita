use super::*;
use crate::dex::{ByteOp, Encoding};
use CharOp::*;
use Value::{Int, Platform};

fn launch() -> Activity {
    crate::Package::inspect(include_bytes!("../../../tests/bytes/Bytes.apk").to_vec())
        .unwrap()
        .launch()
        .unwrap()
}

fn frame(p: &Program) -> Frame {
    Frame::new(p, p.screens[&p.entry].create, &[Value::This, Int(0)]).unwrap()
}

#[test]
fn character_digit_codepoint_at_and_simple_uppercase_follow_java() {
    let mut app = launch();
    let p = &app.program;
    let s = &mut app.state;
    let mut b = Budget::new(s).unwrap();
    let mut frame = frame(p);
    let mut invoke = |op, args: &[Value]| s.char_call(p, op, args, &mut b, &mut frame);
    for base in [i32::MIN, 0, 1, 2, 8, 10, 16, 36, 37, i32::MAX] {
        for n in -1..38 {
            let Some(Int(c)) = invoke(ForDigit, &[Int(n), Int(base)]).unwrap() else {
                panic!()
            };
            if (2..=36).contains(&base) && (0..base).contains(&n) {
                assert_eq!(invoke(Digit, &[Int(c), Int(base)]), Ok(Some(Int(n))));
                let u = invoke(Upper, &[Int(c)]).unwrap().unwrap();
                assert_eq!(invoke(Digit, &[u, Int(base)]), Ok(Some(Int(n))));
            } else {
                assert_eq!(c, 0);
            }
        }
    }
    for (c, expected) in [
        ('８', 8),
        ('١', 1),
        ('F', 15),
        ('ｆ', 15),
        ('g', -1),
        ('६', 6),
        ('²', -1),
    ] {
        assert_eq!(
            invoke(Digit, &[Int(c as i32), Int(16)]),
            Ok(Some(Int(expected)))
        );
    }
    assert_eq!(
        invoke(DigitPoint, &[Int(0x1d7d7), Int(10)]),
        Ok(Some(Int(9)))
    );
    assert!(invoke(Digit, &[Int(0x1d7d7), Int(10)]).is_err());
    for c in ['0', '9', '५', '٧', '３', '۹', '𝟡'] {
        let n = c as i32;
        assert!(is_digit(n));
        assert_eq!(invoke(IsDigitPoint, &[Int(n)]), Ok(Some(Int(1))));
        if n <= 0xffff {
            assert_eq!(invoke(IsDigit, &[Int(n)]), Ok(Some(Int(1))));
        } else {
            assert!(invoke(IsDigit, &[Int(n)]).is_err());
        }
    }
    for n in [
        -1,
        0xd800,
        0x110000,
        'a' as i32,
        '²' as i32,
        'Ⅵ' as i32,
        '３' as i32 + 7,
    ] {
        assert!(!is_digit(n));
        assert_eq!(invoke(IsDigitPoint, &[Int(n)]), Ok(Some(Int(0))));
    }
    assert_eq!(invoke(Upper, &[Int('ß' as i32)]), Ok(Some(Int(0xdf))));
    assert_eq!(invoke(Upper, &[Int('я' as i32)]), Ok(Some(Int('Я' as i32))));
    for (i, expect) in [0x41, 0x1f642, 0xde42, 0x42].into_iter().enumerate() {
        assert_eq!(
            invoke(CodePointAt, &[Platform("A🙂B"), Int(i as i32)]),
            Ok(Some(Int(expect)))
        );
    }
    for i in [-1, 4, i32::MAX] {
        assert!(invoke(CodePointAt, &[Platform("A🙂B"), Int(i)]).is_err());
    }
    for (point, count) in [(-1, 1), (0xffff, 1), (0x10000, 2), (0x110000, 2)] {
        assert_eq!(invoke(Count, &[Int(point)]), Ok(Some(Int(count))));
    }
    assert!(invoke(ToChars, &[Int(-1)]).is_err());
    assert!(invoke(ToChars, &[Int(0x110000)]).is_err());
}

#[test]
fn char_arrays_check_bounds_type_and_aliases_before_publishing_a_string() {
    let mut app = launch();
    let p = &app.program;
    let s = &mut app.state;
    let mut b = Budget::new(s).unwrap();
    let mut f = frame(p);
    let chars = b.new_chars(Int(3)).unwrap();
    let bytes = b.new_bytes(Int(1)).unwrap();
    b.put_char(chars, Int(0), Int(0x10041)).unwrap();
    assert_eq!(b.get_char(chars, Int(0)), Ok(Int(0x41)));
    assert!(b.get_byte(chars, Int(0)).is_err());
    assert!(b.put_char(bytes, Int(0), Int(40)).is_err());
    assert!(b.array_arguments((0, 0, 1), &[bytes]).is_err());
    assert!(b.array_arguments((0, 0, 1), &[chars]).is_ok());
    assert!(b.array_arguments((0, 1, 1), &[Int(0)]).is_err());
    assert!(b.array_arguments((1, 0, 0), &[chars]).is_err());
    for at in [-1, 2, 3, i32::MAX] {
        assert!(
            s.char_call(
                p,
                WriteChars,
                &[Int(0x1f642), chars, Int(at)],
                &mut b,
                &mut f
            )
            .is_err()
        );
        assert_eq!(b.get_char(chars, Int(2)), Ok(Int(0)));
    }
    assert_eq!(
        s.char_call(
            p,
            WriteChars,
            &[Int(0x1f642), chars, Int(1)],
            &mut b,
            &mut f
        ),
        Ok(Some(Int(2)))
    );
    assert_eq!(b.get_char(chars, Int(1)), Ok(Int(0xd83d)));
    assert_eq!(b.get_char(chars, Int(2)), Ok(Int(0xde42)));
    let pending = b.new_string().unwrap();
    f.put(0, pending);
    f.put(1, pending);
    assert!(
        s.char_call(
            p,
            InitRange,
            &[pending, chars, Int(1), Int(1)],
            &mut b,
            &mut f
        )
        .is_err()
    );
    assert_eq!(f.get(0), Ok(pending));
    assert_eq!(
        s.char_call(p, Init, &[pending, chars], &mut b, &mut f),
        Ok(None)
    );
    assert_eq!(f.get(0), f.get(1));
    b.put_char(chars, Int(0), Int(0x42)).unwrap();
    assert_eq!(f.get(1).unwrap().string_ref(p, s).unwrap(), "A🙂");
    assert!(b.new_chars(Int(8193)).is_err());
    assert!(b.new_chars(Int(-1)).is_err());
}

#[test]
fn char_url_decoder_recycles_only_dead_registers_and_never_refunds_work() {
    let mut app = launch();
    let p = &app.program;
    let s = &mut app.state;
    let mut b = Budget::new(s).unwrap();
    let mut caller = frame(p);
    let mut inner = frame(p);
    let held = b.new_bytes(Int(1)).unwrap();
    b.put_byte(held, Int(0), Int(7)).unwrap();
    caller.put(1, held);
    let held_chars = b.new_chars(Int(1)).unwrap();
    b.put_char(held_chars, Int(0), Int(90)).unwrap();
    caller.result = Some(held_chars);
    let mut encoded = Vec::new();
    let text = "https://example.org/search?query=Орбита🙂&list=12345";
    for c in text.chars() {
        let before = b.text_bytes;
        b.prepare_primitive(
            Op::NewChars(0, 1),
            &inner,
            core::slice::from_ref(&caller),
            true,
        );
        let pair = s
            .char_call(p, ToChars, &[Int(c as i32)], &mut b, &mut inner)
            .unwrap()
            .unwrap();
        inner.put(1, pair);
        let value = b.new_string().unwrap();
        inner.put(0, value);
        s.char_call(p, Init, &[value, pair], &mut b, &mut inner)
            .unwrap();
        let value = inner.get(0).unwrap();
        b.prepare_primitive(
            Op::NewBytes(1, 0),
            &inner,
            core::slice::from_ref(&caller),
            true,
        );
        let bytes = s
            .byte_call(
                p,
                ByteOp::Encode(Encoding::Charset),
                &[value, Value::Utf8],
                &mut b,
                &mut inner,
            )
            .unwrap()
            .unwrap();
        let Value::Bytes(id) = bytes else { panic!() };
        inner.put(1, bytes);
        encoded.extend_from_slice(b.bytes(id).unwrap());
        assert!(b.text_bytes < before);
    }
    assert_eq!(encoded, text.as_bytes());
    assert_eq!(b.bytes.len() + b.chars.len(), 16);
    assert_eq!(b.get_byte(held, Int(0)), Ok(Int(7)));
    assert_eq!(b.get_char(held_chars, Int(0)), Ok(Int(90)));
    b.prepare_primitive(Op::NewBytes(1, 0), &inner, &[], false);
    assert_eq!(b.new_bytes(Int(1)), Err(Error::Budget));
    b.prepare_primitive(Op::NewChars(1, 0), &inner, &[], false);
    assert_eq!(b.new_chars(Int(1)), Err(Error::Budget));
    b.text_bytes = 0;
    b.prepare_primitive(Op::NewChars(1, 0), &inner, &[caller], true);
    assert_eq!(b.new_chars(Int(1)), Err(Error::Budget));
}

#[test]
fn character_index_of_uses_utf16_offsets_and_root_casing_uses_only_the_locale_token() {
    let mut app = launch();
    let p = &app.program;
    let s = &mut app.state;
    let mut b = Budget::new(s).unwrap();
    let mut f = frame(p);
    let text = Platform("a🙂Б🙂z");
    for (op, needle, from, expected) in [
        (IndexPointFrom, Int('🙂' as i32), -1, 1),
        (IndexPointFrom, Int(0xde42), 2, 2),
        (IndexPointFrom, Int('🙂' as i32), 2, 4),
        (IndexPointFrom, Int(0x110000), 0, -1),
        (IndexTextFrom, Platform("🙂"), 2, 4),
        (IndexTextFrom, Platform("Б🙂"), 2, 3),
        (IndexTextFrom, Platform("Б🙂"), 4, -1),
        (IndexTextFrom, Platform(""), 2, 2),
        (IndexTextFrom, Platform(""), i32::MAX, 7),
        (IndexTextFrom, Platform("a"), i32::MAX, -1),
    ] {
        assert_eq!(
            s.char_call(p, op, &[text, needle, Int(from)], &mut b, &mut f),
            Ok(Some(Int(expected)))
        );
    }
    assert_eq!(
        s.char_call(p, IndexPoint, &[text, Int('Б' as i32)], &mut b, &mut f),
        Ok(Some(Int(3)))
    );
    for fake in [Platform("ROOT"), Int(0), Value::Utf8] {
        assert!(
            s.char_call(p, LowerRoot, &[text, fake], &mut b, &mut f)
                .is_err()
        );
    }
    for (op, input, expected) in [
        (LowerRoot, "YT.БЕЛЫЙ.İ", "yt.белый.i\u{307}"),
        (LowerRoot, "ΟΣ", "ος"),
        (UpperRoot, "straße", "STRASSE"),
    ] {
        let result = s
            .char_call(p, op, &[Platform(input), Value::RootLocale], &mut b, &mut f)
            .unwrap()
            .unwrap();
        assert_eq!(result.string_ref(p, s).unwrap(), expected);
    }
}
