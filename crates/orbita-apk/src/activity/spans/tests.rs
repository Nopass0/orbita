use super::*;

fn tint() -> Activity {
    let apk = include_bytes!("../../../tests/tint/Tint.apk");
    let package = crate::Package::inspect(apk.to_vec()).unwrap();
    package.installable().unwrap();
    package.launch().unwrap()
}

#[test]
fn apk_toast_colors_are_snapshots_of_the_signed_tint_button() {
    let mut app = tint();
    assert!(app.take_toast().is_none());
    for _ in 0..2 {
        app.click(1).unwrap();
        let toast = app.take_toast().unwrap();
        assert_eq!(toast.text, "Мята · Терракота");
        assert!(toast.long);
        assert_eq!(toast.colors.len(), 2);
        for (span, (expected, argb)) in toast
            .colors
            .iter()
            .zip([("Мята", 0xff66e9ca), ("Терракота", 0xffffad79)])
        {
            assert_eq!(&toast.text[span.start..span.end], expected);
            assert_eq!(span.argb, argb);
        }
        assert!(app.take_toast().is_none());
    }
}

#[test]
fn span_boundaries_follow_utf16_and_do_not_split_surrogates() {
    let text = "аб🌍б";
    assert_eq!(boundary(text, -1), Err(Bad));
    assert_eq!(boundary(text, 0), Ok(0));
    assert_eq!(boundary(text, 2), Ok(4));
    assert_eq!(boundary(text, 3), Err(Bad));
    assert_eq!(boundary(text, 4), Ok(8));
    assert_eq!(boundary(text, 5), Ok(10));
    assert_eq!(boundary(text, 6), Err(Bad));
    assert_eq!(boundary(text, i32::MAX), Err(Bad));
}

#[test]
fn spans_reject_foreign_objects_and_preserve_order_and_copies() {
    use SpanOp::*;
    use Value::Int;
    let a = tint();
    let s = &a.state;
    let p = &a.program;
    let b = &mut Budget::new(s).unwrap();
    let first = b.styles.new_string().unwrap();
    let other = b.styles.new_string().unwrap();
    let color = b.styles.new_color().unwrap();
    let mut call = |op, args: &[Value]| s.span_call(p, op, args, b);
    assert_eq!(call(Text, &[first, Value::Platform("O🌍X")]), Ok(None));
    assert_eq!(
        call(Set, &[first, color, Int(1), Int(3), Int(0x21)]),
        Err(Bad)
    );
    assert_eq!(call(Color, &[color, Int(-6543)]), Ok(None));
    assert_eq!(call(Color, &[color, Int(7)]), Err(Bad));
    assert_eq!(call(Foreground, &[color]), Ok(Some(Int(-6543))));
    assert_eq!(call(Start, &[first, color]), Ok(Some(Int(-1))));
    assert_eq!(
        call(Set, &[first, Value::ArchiveUri, Int(0), Int(1), Int(0x21)]),
        Err(Bad)
    );
    assert_eq!(
        call(Set, &[first, color, Int(1), Int(2), Int(0x21)]),
        Err(Bad)
    );
    assert_eq!(
        call(Set, &[first, color, Int(3), Int(1), Int(0x21)]),
        Err(Bad)
    );
    assert_eq!(
        call(Set, &[first, color, Int(1), Int(3), Int(0x21)]),
        Ok(None)
    );
    assert_eq!(call(Start, &[first, color]), Ok(Some(Int(1))));
    assert_eq!(call(End, &[first, color]), Ok(Some(Int(3))));
    assert_eq!(call(Text, &[other, first]), Ok(None));
    assert_eq!(
        call(Set, &[first, color, Int(0), Int(4), Int(0x12)]),
        Ok(None)
    );
    assert_eq!(call(Flags, &[other, color]), Ok(Some(Int(0x21))));
    assert_eq!(call(Flags, &[first, color]), Ok(Some(Int(0x12))));
    assert_eq!(call(Remove, &[first, color]), Ok(None));
    assert_eq!(call(End, &[first, color]), Ok(Some(Int(-1))));
    assert_eq!(call(End, &[other, color]), Ok(Some(Int(3))));
}
