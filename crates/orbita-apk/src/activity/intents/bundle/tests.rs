use super::*;
use crate::dex::DropOp;

const ENVELOPE: &[u8] = include_bytes!("../../../../tests/envelope/Envelope.apk");

fn app() -> Activity {
    let pkg = crate::Package::inspect(ENVELOPE.to_vec()).unwrap();
    pkg.installable().unwrap();
    pkg.launch().unwrap()
}

#[test]
fn envelope_preserves_copied_scalar_extras_across_activity_boundaries() {
    let mut app = app();
    for (line, shown, count) in [("Марс 🌍", "Марс 🌍", 6), ("", "Empty note", 0)] {
        app.replace_text(1, line).unwrap();
        app.click(2).unwrap();
        assert_eq!(app.depth(), 2);
        assert_eq!(app.views()[0].text, alloc::format!("Note · {count}"));
        assert_eq!(app.views()[1].text, shown);
        app.click(2).unwrap();
        assert_eq!(app.depth(), 1);
        assert_eq!(app.views()[1].text, line);
        assert!(!app.needs_save());
    }
}

#[test]
fn received_clip_is_the_single_provided_text_and_never_the_private_clipboard() {
    let mut app = app();
    let s = &mut app.state;
    let p = &app.program;
    s.private_clip = Some("Previous private data".into());
    let b = &mut Budget::new(s).unwrap();
    let read = |s: &mut State, b: &mut Budget| {
        s.bundle_call(p, BundleOp::ReadClip, &[Value::CurrentIntent], b)
    };
    assert_eq!(read(s, b), Ok(Some(Value::Int(0))));
    s.intent = Intent::shared(p, "Новости").unwrap();
    let clip = read(s, b).unwrap().unwrap();
    assert_eq!(
        s.drop_call(p, DropOp::Count, &[clip], b),
        Ok(Some(Value::Int(1)))
    );
    let item = s
        .drop_call(p, DropOp::ItemAt, &[clip, Value::Int(0)], b)
        .unwrap()
        .unwrap();
    let text = s
        .drop_call(p, DropOp::Coerce, &[item, Value::This], b)
        .unwrap()
        .unwrap();
    assert_eq!(text.text(p, s).unwrap(), "Новости");
    assert_eq!(
        s.drop_call(p, DropOp::Uri, &[item], b),
        Ok(Some(Value::Int(0)))
    );
    assert_eq!(s.private_clip.as_deref(), Some("Previous private data"));
    assert_eq!(
        s.drop_call(p, DropOp::ItemAt, &[clip, Value::Int(1)], b),
        Err(Bad)
    );
}

#[test]
fn scalar_null_overload_mismatch_and_absence_preserve_android_defaults() {
    use BundleOp::*;
    use Value::{Int, Platform};
    let mut app = app();
    let s = &mut app.state;
    let b = &mut Budget::new(s).unwrap();
    let bundle = b.allocate_bundle(None).unwrap();
    let mut call = |op, args: &[Value]| s.bundle_call(&app.program, op, args, b);
    let key = Platform("subject");
    assert_eq!(call(Empty, &[bundle]), Err(Bad));
    assert_eq!(call(Capacity, &[bundle, Int(-1)]), Err(Bad));
    assert_eq!(call(Capacity, &[bundle, Int(i32::MAX)]), Ok(None));
    assert_eq!(call(Init, &[bundle]), Err(Bad));
    assert_eq!(call(Empty, &[bundle]), Ok(Some(Int(1))));
    assert_eq!(call(PutText, &[bundle, key, Int(0)]), Ok(None));
    assert_eq!(call(Contains, &[bundle, key]), Ok(Some(Int(1))));
    assert_eq!(call(ReadText, &[bundle, key]), Ok(Some(Int(0))));
    assert_eq!(
        call(ReadText, &[bundle, key, Platform("default")]),
        Ok(Some(Platform("default")))
    );
    assert_eq!(call(PutInt, &[bundle, key, Int(0)]), Ok(None));
    assert_eq!(call(ReadInt, &[bundle, key, Int(9)]), Ok(Some(Int(0))));
    assert_eq!(call(ReadFlag, &[bundle, key, Int(1)]), Ok(Some(Int(1))));
    assert_eq!(call(PutFlag, &[bundle, key, Int(2)]), Err(Bad));
    assert_eq!(call(PutText, &[bundle, key, Value::CameraBitmap]), Err(Bad));
    assert_eq!(call(PutText, &[bundle, key, Value::ArchiveUri]), Err(Bad));
    assert_eq!(
        call(PutText, &[bundle, key, Value::CurrentIntent]),
        Err(Bad)
    );
    assert_eq!(
        call(ReadText, &[bundle, key, Value::CurrentIntent]),
        Err(Bad)
    );
    assert_eq!(call(Remove, &[bundle, key]), Ok(None));
    assert_eq!(call(Contains, &[bundle, key]), Ok(Some(Int(0))));
    assert_eq!(call(Size, &[bundle]), Ok(Some(Int(0))));
}

#[test]
fn bundle_budget_and_failed_merges_are_atomic() {
    let app = app();
    let b = &mut Budget::new(&app.state).unwrap();
    for _ in 0..MAX_BUNDLES {
        b.allocate_bundle(Some(Values::new())).unwrap();
    }
    assert_eq!(b.allocate_bundle(None), Err(Error::Budget));
    let map = b.values(0).unwrap();
    for i in 0..MAX_EXTRAS {
        insert(map, alloc::format!("value{i}"), None).unwrap();
    }
    let value = Some(Scalar::Integer(1));
    insert(map, "value0".into(), value.clone()).unwrap();
    let before = map.clone();
    assert_eq!(
        insert(map, "extra".into(), value.clone()),
        Err(Error::Budget)
    );
    assert_eq!(
        merge(
            map,
            BTreeMap::from([("value0".into(), None), ("x".into(), value)])
        ),
        Err(Error::Budget)
    );
    assert_eq!(map, &before);
    b.text_bytes = 0;
    assert_eq!(b.copied_values(Value::Bundle(0)), Err(Error::Budget));
    assert!(Budget::new(&app.state).unwrap().values(0).is_err());
}

#[test]
fn camera_and_sticky_intents_cannot_be_mutated_or_merged_into_local_payloads() {
    use crate::dex::CameraOp;
    use BundleOp::*;
    use Value::{Int, Platform};
    let mut app = app();
    let p = &app.program;
    let s = &mut app.state;
    let b = &mut Budget::new(s).unwrap();
    assert_eq!(s.intent_extras(Value::CurrentIntent, b), Ok(Int(0)));
    let sample = Value::BatterySnapshot(Battery::new(0, BatteryStatus::Charging));
    let values = s
        .camera_call(p, CameraOp::Extras, &[sample], b)
        .unwrap()
        .unwrap();
    assert_eq!(
        s.bundle_call(p, ReadInt, &[values, Platform("level"), Int(-1)], b),
        Ok(Some(Int(0)))
    );
    assert_eq!(
        s.bundle_call(p, ReadFlag, &[values, Platform("present")], b),
        Ok(Some(Int(1)))
    );
    assert_eq!(
        s.bundle_call(p, RemoveExtra, &[sample, Platform("level")], b),
        Err(Bad)
    );
    assert_eq!(
        s.bundle_call(p, Merge, &[values, Value::CameraExtras], b),
        Err(Bad)
    );
    assert_eq!(s.intent_extras(Value::CameraIntent, b), Err(Bad));
    assert_eq!(s.intent_extras(Value::Selection, b), Err(Bad));
    let local = b.allocate_intent().unwrap();
    let Value::Intent(slot) = local else {
        unreachable!()
    };
    b.intents[usize::from(slot)] = Some(Draft::Local(Intent::new(p.entry)));
    assert_eq!(
        s.bundle_call(p, ReplaceExtras, &[local, values], b),
        Ok(Some(local))
    );
    assert_eq!(s.bundle_call(p, Clear, &[values], b), Ok(None));
    let read = s.intent_extras(local, b).unwrap();
    assert_eq!(
        s.bundle_call(p, ReadInt, &[read, Platform("scale")], b),
        Ok(Some(Int(100)))
    );
    assert_eq!(
        s.bundle_call(p, ReplaceExtras, &[local, Int(0)], b),
        Ok(Some(local))
    );
    assert_eq!(s.intent_extras(local, b), Ok(Int(0)));
    b.intents[usize::from(slot)] = Some(Draft::Capture);
    assert_eq!(s.bundle_call(p, PutExtras, &[local, values], b), Err(Bad));
    assert_eq!(s.intent_extras(local, b), Err(Bad));
}
