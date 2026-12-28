use super::*;
use Navigation::*;
use Value::{Int, Platform as S, This};

fn sender() -> Activity {
    let bytes = include_bytes!("../../../../tests/shareout/ShareOut.apk");
    crate::Package::inspect(bytes.to_vec())
        .unwrap()
        .launch()
        .unwrap()
}

fn new_send(app: &mut Activity, b: &mut Budget) -> Value {
    let i = b.allocate_intent().unwrap();
    assert_eq!(
        app.state
            .navigate(&app.program, InitAction, &[i, S(SEND)], b),
        Ok(None)
    );
    i
}

fn completed(app: &mut Activity, b: &mut Budget) -> Value {
    let i = new_send(app, b);
    let mut call = |op, args: &[Value]| app.state.navigate(&app.program, op, args, b);
    assert_eq!(call(SetType, &[i, S(PLAIN)]), Ok(Some(i)));
    assert_eq!(call(PutText, &[i, S(EXTRA_TEXT), S("first")]), Ok(Some(i)));
    i
}

#[test]
fn send_needs_exact_type_one_text_key_and_bounded_plain_text() {
    let mut app = sender();
    let mut b = Budget::new(&app.state).unwrap();
    b.gesture = true;
    let i = new_send(&mut app, &mut b);
    let state = &mut app.state;
    state.inputs.push(Arc::from("X".repeat(257)));
    state.inputs.push(Arc::from("界".repeat(171)));
    let long = state.inputs.len() as u16 - 2;
    let mut call = |op, args: &[Value]| state.navigate(&app.program, op, args, &mut b);
    for mime in [
        "text/*",
        "text/html",
        "text/plain; charset=utf-8",
        "image/jpeg",
        "*/*",
    ] {
        assert_eq!(call(SetType, &[i, S(mime)]), Err(Bad));
    }
    for value in [
        Int(0),
        Int(1),
        Value::ArchiveUri,
        Value::CameraBitmap,
        Value::CurrentIntent,
        Value::Input(long),
        Value::Input(long + 1),
        S(""),
        S(" "),
        S("a\nb"),
        S("a\u{202e}b"),
        S("a\u{2066}b"),
        S("\u{061c}"),
        S("\u{2028}"),
    ] {
        for op in [PutText, PutSequence] {
            assert_eq!(call(op, &[i, S(EXTRA_TEXT), value]), Err(Bad));
        }
    }
    for key in [
        "android.intent.extra.SUBJECT",
        "android.intent.extra.STREAM",
        "text",
    ] {
        assert_eq!(call(PutText, &[i, S(key), S("data")]), Err(Bad));
    }
    assert_eq!(call(PutInt, &[i, S(EXTRA_TEXT), Int(1)]), Err(Bad));
    assert_eq!(call(PutFlag, &[i, S(EXTRA_TEXT), Int(1)]), Err(Bad));
    assert_eq!(call(CreateChooser, &[i, Int(0)]), Err(Bad));
    assert_eq!(call(PutText, &[i, S(EXTRA_TEXT), S("note")]), Ok(Some(i)));
    assert_eq!(call(Start, &[This, i]), Err(Bad));
    assert_eq!(call(SetType, &[i, S(PLAIN)]), Ok(Some(i)));
    assert_eq!(call(Start, &[This, i]), Ok(None));
    assert!(!b.gesture);
}

#[test]
fn text_chooser_requires_a_complete_source_and_freezes_its_payload_at_start() {
    let mut app = sender();
    let mut b = Budget::new(&app.state).unwrap();
    let i = completed(&mut app, &mut b);
    b.gesture = true;
    let web = b.allocate_intent().unwrap();
    let mut call = |op, args: &[Value]| app.state.navigate(&app.program, op, args, &mut b);
    assert_eq!(
        call(InitAction, &[web, S("android.intent.action.VIEW")]),
        Ok(None)
    );
    for invalid in [
        Int(0),
        web,
        Value::CurrentIntent,
        Value::CameraIntent,
        Value::Intent(18),
    ] {
        assert_eq!(call(CreateChooser, &[invalid, Int(0)]), Err(Bad));
    }
    for title in [i, Int(1), S("bad\nlabel"), Value::ArchiveUri] {
        assert_eq!(call(CreateChooser, &[i, title]), Err(Bad));
    }
    let chooser = call(CreateChooser, &[i, S("app label")]).unwrap().unwrap();
    assert_ne!(chooser, i);
    assert_eq!(call(CreateChooser, &[chooser, Int(0)]), Err(Bad));
    assert_eq!(
        call(PutText, &[chooser, S(EXTRA_TEXT), S("other")]),
        Err(Bad)
    );
    assert_eq!(call(AddFlags, &[chooser, Int(1)]), Err(Bad));
    assert_eq!(call(SetPackage, &[chooser, S("dev.orbita.echo")]), Err(Bad));
    assert_eq!(
        call(PutSequence, &[i, S(EXTRA_TEXT), S("second")]),
        Ok(Some(i))
    );
    assert_eq!(call(Start, &[This, chooser]), Ok(None));
    assert_eq!(call(PutText, &[i, S(EXTRA_TEXT), S("third")]), Ok(Some(i)));
    assert_eq!(call(Start, &[This, i]), Err(Bad));
    assert!(matches!(&app.state.pending, Some(Action::ShareText(t)) if t.as_str() == "second"));
}

#[test]
fn explicit_targets_data_and_grants_never_fall_back_to_the_picker() {
    let mut app = sender();
    let mut b = Budget::new(&app.state).unwrap();
    let i = completed(&mut app, &mut b);
    let explicit = new_send(&mut app, &mut b);
    b.gesture = true;
    let mut call = |op, args: &[Value]| app.state.navigate(&app.program, op, args, &mut b);
    let uri = call(ParseUri, &[S("https://example.org/")])
        .unwrap()
        .unwrap();
    let package = S("dev.orbita.echo");
    let component = S("dev.orbita.echo.EchoActivity");
    assert_eq!(call(SetClassName, &[i, package, component]), Err(Bad));
    assert_eq!(call(SetPackage, &[i, package]), Err(Bad));
    assert_eq!(call(AddFlags, &[i, Int(1)]), Err(Bad));
    assert_eq!(call(SetData, &[i, uri]), Err(Bad));
    assert_eq!(call(SetDataType, &[i, uri, S(PLAIN)]), Err(Bad));
    assert_eq!(
        call(SetAction, &[i, S("android.intent.action.VIEW")]),
        Err(Bad)
    );
    assert_eq!(
        call(SetClassName, &[explicit, package, component]),
        Ok(Some(explicit))
    );
    assert_eq!(call(SetType, &[explicit, S(PLAIN)]), Err(Bad));
    assert_eq!(
        call(PutText, &[explicit, S(EXTRA_TEXT), S("data")]),
        Err(Bad)
    );
    assert_eq!(call(SetData, &[explicit, uri]), Ok(Some(explicit)));
    assert_eq!(
        call(Start, &[This, explicit]),
        Err(Error::TargetUnavailable)
    );
    assert_eq!(
        call(CreateChooser, &[explicit, Int(0)]),
        Err(Error::TargetUnavailable)
    );
    assert!(app.state.pending.is_none());
}

#[test]
fn send_has_no_ambient_authority_or_callback_reentry() {
    let mut app = sender();
    for case in 0..8 {
        let mut b = Budget::new(&app.state).unwrap();
        let i = completed(&mut app, &mut b);
        let mut state = app.state.clone();
        b.gesture = true;
        match case {
            0 => b.gesture = false,
            1 => b.watching = true,
            2 => b.configuration = Some(true),
            3 => b.selected = true,
            4 => state.intent.incoming_text = true,
            5 => state.intent.link = Some(Arc::from("dev.app://callback")),
            6 => state.created = false,
            _ => state.camera.pending = Some(CameraRequest::Capture(1)),
        }
        assert_eq!(
            state.navigate(&app.program, Start, &[This, i], &mut b),
            Err(Bad)
        );
        assert!(state.pending.is_none());
    }
}

#[test]
fn send_charges_the_callers_budget_and_snapshots_only_a_char_sequence() {
    let mut app = sender();
    app.replace_text(0, "typed").unwrap();
    let edit = Value::Editable(app.views()[0].identity());
    let mut b = Budget::new(&app.state).unwrap();
    let i = b.allocate_intent().unwrap();
    let call =
        |s: &mut State, op, args: &[Value], b: &mut Budget| s.navigate(&app.program, op, args, b);
    let s = &mut app.state;
    assert_eq!(call(s, InitEmpty, &[i], &mut b), Ok(None));
    assert_eq!(call(s, SetAction, &[i, S(SEND)], &mut b), Ok(Some(i)));
    assert_eq!(call(s, SetType, &[i, S(PLAIN)], &mut b), Ok(Some(i)));
    let args = [i, S(EXTRA_TEXT), edit];
    assert_eq!(call(s, PutText, &args, &mut b), Err(Bad));
    assert_eq!(call(s, PutSequence, &args, &mut b), Ok(Some(i)));
    b.text_bytes = EXTRA_TEXT.len();
    assert_eq!(call(s, PutSequence, &args, &mut b), Err(Error::Budget));
    for _ in 1..MAX_INTENTS {
        call(s, CreateChooser, &[i, Int(0)], &mut b).unwrap();
    }
    assert_eq!(
        call(s, CreateChooser, &[i, Int(0)], &mut b),
        Err(Error::Budget)
    );
    b.gesture = true;
    assert_eq!(call(s, Start, &[This, i], &mut b), Ok(None));
    assert!(matches!(&s.pending, Some(Action::ShareText(t)) if t.as_str() == "typed"));
}
