use super::*;
use Navigation::*;
use Value::{Int, Platform as S, This};

fn activity() -> Activity {
    let bytes = include_bytes!("../../../../tests/album/Album.apk");
    crate::Package::inspect(bytes.to_vec())
        .unwrap()
        .launch()
        .unwrap()
}

const VIEW: Value = S("android.intent.action.VIEW");

#[test]
fn chooser_rechecks_the_current_web_target_and_freezes_only_on_start() {
    let mut app = activity();
    let mut b = Budget::new(&app.state).unwrap();
    let source = b.allocate_intent().unwrap();
    let mut call = |op, args: &[Value]| app.state.navigate(&app.program, op, args, &mut b);
    let first = call(ParseUri, &[S("https://example.org/")])
        .unwrap()
        .unwrap();
    let other = call(ParseUri, &[S("http://example.org/path?q=1")])
        .unwrap()
        .unwrap();
    let file = call(ParseUri, &[S("content://orbita.local/selection.apk")])
        .unwrap()
        .unwrap();
    assert_eq!(call(InitView, &[source, VIEW, first]), Ok(None));
    let sheet = call(CreateChooser, &[source, S("Name")]).unwrap().unwrap();
    assert_eq!(call(Start, &[This, sheet]), Err(Bad));
    assert_eq!(call(CreateChooser, &[sheet, Int(0)]), Err(Bad));
    assert_eq!(call(AddFlags, &[sheet, Int(1)]), Err(Bad));
    assert_eq!(call(SetData, &[sheet, other]), Err(Bad));
    assert_eq!(call(SetData, &[source, file]), Ok(Some(source)));
    b.gesture = true;
    let mut call = |op, args: &[Value]| app.state.navigate(&app.program, op, args, &mut b);
    assert_eq!(call(Start, &[This, sheet]), Err(Bad));
    assert_eq!(call(SetData, &[source, other]), Ok(Some(source)));
    assert!(call(StartForResult, &[This, sheet, Int(1)]).is_err());
    assert_eq!(call(Start, &[This, sheet]), Ok(None));
    assert_eq!(call(SetData, &[source, first]), Ok(Some(source)));
    assert!(!b.gesture);
    assert!(
        matches!(&app.state.pending, Some(Action::View(url)) if &**url == "http://example.org/path?q=1")
    );
}

#[test]
fn chooser_rejects_non_web_authority_fragments_credentials_and_incomplete_requests() {
    for url in [
        "file:///home/user/secret",
        "content://orbita.local/selection",
        "data:text/plain,a",
        "https://",
        "https://name@host.invalid/",
        "https://host.invalid/#fragment",
        "http://a.invalid/a b",
        "https://a.invalid/\\b",
    ] {
        let intent = Draft::Web {
            scope: WebScope::Plain,
            view: true,
            data: Some(Arc::from(url)),
        };
        assert!(intent.chooser_kind().is_err(), "{url}");
    }
    for draft in [
        Draft::Web {
            scope: WebScope::Plain,
            view: false,
            data: Some(Arc::from("https://example.org/")),
        },
        Draft::Web {
            scope: WebScope::Plain,
            view: true,
            data: None,
        },
        Draft::Archive { bound: true },
        Draft::Local(Intent::new(0)),
        Draft::Media(None),
        Draft::Media(Some(APK_MIME)),
        Draft::Media(Some("image/unknown")),
        Draft::Media(Some("*/* ")),
    ] {
        assert!(draft.chooser_kind().is_err());
    }
    for mime in ["*/*", "text/*", "application/pdf"] {
        assert!(matches!(
            Draft::Media(Some(mime)).chooser_kind(),
            Ok(Kind::Media)
        ));
    }
    let long = alloc::format!("https://example.org/{}", "x".repeat(2000));
    let intent = Draft::Web {
        scope: WebScope::Plain,
        view: true,
        data: Some(Arc::from(long)),
    };
    assert!(matches!(intent.chooser_kind(), Ok(Kind::Link)));
    let oversized = alloc::format!("https://example.org/{}", "x".repeat(2048));
    let intent = Draft::Web {
        scope: WebScope::Plain,
        view: true,
        data: Some(Arc::from(oversized)),
    };
    assert!(intent.chooser_kind().is_err());
}

#[test]
fn chooser_never_turns_a_media_request_into_an_archive_or_a_camera_grant() {
    let mut app = activity();
    let mut b = Budget::new(&app.state).unwrap();
    b.gesture = true;
    let source = b.allocate_intent().unwrap();
    let mut call = |op, args: &[Value]| app.state.navigate(&app.program, op, args, &mut b);
    assert_eq!(call(InitAction, &[source, S(content::ACTION)]), Ok(None));
    assert_eq!(call(CreateChooser, &[source, Int(0)]), Err(Bad));
    assert_eq!(call(SetType, &[source, S("image/*")]), Ok(Some(source)));
    assert_eq!(call(SetType, &[source, S("*/*")]), Ok(Some(source)));
    let sheet = call(CreateChooser, &[source, Int(0)]).unwrap().unwrap();
    assert_eq!(call(Start, &[This, sheet]), Err(Bad));
    assert_eq!(call(SetType, &[sheet, S("image/*")]), Err(Bad));
    assert_eq!(call(SetType, &[source, S(APK_MIME)]), Ok(Some(source)));
    assert_eq!(call(StartForResult, &[This, sheet, Int(5)]), Err(Bad));
    assert_eq!(call(SetType, &[source, S("video/mp4")]), Ok(Some(source)));
    assert_eq!(call(StartForResult, &[This, sheet, Int(-1)]), Err(Bad));
    let Value::Intent(index) = source else {
        panic!()
    };
    let slot = usize::from(index);
    let original = b.intents[slot].replace(Draft::Capture);
    assert_eq!(
        app.state
            .start_for_result(&app.program, &mut b, sheet, Int(5)),
        Err(Bad)
    );
    assert!(app.camera_request().is_none() && app.media_request().is_none() && b.gesture);
    b.intents[slot] = original;
    app.state
        .start_for_result(&app.program, &mut b, sheet, Int(5))
        .unwrap();
    assert_eq!(app.media_request().unwrap().mime(), "video/mp4");
    assert!(!b.gesture && app.camera_request().is_none());
}

#[test]
fn camera_chooser_requires_a_foreground_gesture_and_a_fresh_result_callback() {
    let mut app = activity();
    let mut b = Budget::new(&app.state).unwrap();
    let source = b.allocate_intent().unwrap();
    assert_eq!(
        app.state.navigate(
            &app.program,
            InitAction,
            &[source, S("android.media.action.IMAGE_CAPTURE")],
            &mut b
        ),
        Ok(None)
    );
    let sheet = app
        .state
        .navigate(&app.program, CreateChooser, &[source, Int(0)], &mut b)
        .unwrap()
        .unwrap();
    let mut start = |b: &mut Budget| app.state.start_for_result(&app.program, b, sheet, Int(22));
    assert_eq!(start(&mut b), Err(Bad));
    b.gesture = true;
    b.selected = true;
    assert_eq!(start(&mut b), Err(Bad));
    b.selected = false;
    b.watching = true;
    assert_eq!(start(&mut b), Err(Bad));
    b.watching = false;
    assert_eq!(start(&mut b), Ok(()));
    assert!(!b.gesture);
    assert_eq!(start(&mut b), Err(Bad));
    assert_eq!(app.camera_request(), Some(CameraRequest::Capture(22)));
}
