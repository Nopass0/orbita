//! Call the same Intent service used by native callbacks. The signed
//! activities supply a real Program and State, not these new call sequences.
use super::*;
use Navigation::*;
use Value::{Int, Platform as S, This};

const VIEW: Value = S("android.intent.action.VIEW");
const ALBUM: &[u8] = include_bytes!("../../../../tests/album/Album.apk");
const SENDER: &[u8] = include_bytes!("../../../../tests/shareout/ShareOut.apk");

struct Event {
    app: Activity,
    b: Budget,
}

impl Event {
    fn new(bytes: &[u8]) -> Self {
        let app = crate::Package::inspect(bytes.to_vec())
            .unwrap()
            .launch()
            .unwrap();
        let b = Budget::new(&app.state).unwrap();
        Self { app, b }
    }

    fn intent(&mut self) -> Value {
        self.b.allocate_intent().unwrap()
    }

    fn call(&mut self, op: Navigation, args: &[Value]) -> Result<Option<Value>> {
        self.app
            .state
            .navigate(&self.app.program, op, args, &mut self.b)
    }

    fn uri(&mut self, url: &'static str) -> Value {
        self.call(ParseUri, &[S(url)]).unwrap().unwrap()
    }
}

#[test]
fn copied_view_keeps_its_own_url_until_chooser_start() {
    let mut e = Event::new(ALBUM);
    let (a, b) = (e.intent(), e.intent());
    let first = e.uri("https://example.org/");
    let second = e.uri("http://example.org/path?x=1");
    assert_eq!(e.call(InitView, &[a, VIEW, first]), Ok(None));
    assert_eq!(e.call(AddCategory, &[a, S(BROWSABLE)]), Ok(Some(a)));
    assert_eq!(e.call(Copy, &[b, a]), Ok(None));
    assert_eq!(e.call(SetData, &[a, second]), Ok(Some(a)));
    let sheet = e.call(CreateChooser, &[b, Int(0)]).unwrap().unwrap();
    assert_eq!(e.call(Start, &[This, sheet]), Err(Bad));
    e.b.gesture = true;
    assert_eq!(e.call(Start, &[This, sheet]), Ok(None));
    assert_eq!(e.call(SetData, &[b, second]), Ok(Some(b)));
    assert!(!e.b.gesture);
    assert!(
        matches!(&e.app.state.pending, Some(Action::View(url)) if &**url == "https://example.org/")
    );
}

#[test]
fn browsable_before_view_requires_a_new_foreground_gesture() {
    let mut e = Event::new(ALBUM);
    let a = e.intent();
    assert_eq!(e.call(InitEmpty, &[a]), Ok(None));
    for _ in 0..2 {
        assert_eq!(e.call(AddCategory, &[a, S(BROWSABLE)]), Ok(Some(a)));
    }
    assert_eq!(e.call(SetAction, &[a, S(share::SEND)]), Err(Bad));
    assert_eq!(e.call(SetAction, &[a, VIEW]), Ok(Some(a)));
    assert_eq!(e.call(Start, &[This, a]), Err(Bad));
    let url = e.uri("https://example.org/");
    assert_eq!(e.call(SetData, &[a, url]), Ok(Some(a)));
    assert_eq!(e.call(Start, &[This, a]), Err(Bad));
    e.b.gesture = true;
    e.b.watching = true;
    assert_eq!(e.call(Start, &[This, a]), Err(Bad));
    e.b.watching = false;
    e.b.configuration = Some(false);
    assert_eq!(e.call(Start, &[This, a]), Err(Bad));
    e.b.configuration = None;
    e.b.selected = true;
    assert_eq!(e.call(Start, &[This, a]), Err(Bad));
    e.b.selected = false;
    assert!(e.app.state.pending.is_none());
    assert_eq!(e.call(Start, &[This, a]), Ok(None));
    assert!(!e.b.gesture);
}

#[test]
fn copy_and_category_reject_bad_web_targets_before_and_after_mutation() {
    let mut e = Event::new(ALBUM);
    let (a, b) = (e.intent(), e.intent());
    assert_eq!(e.call(InitAction, &[a, VIEW]), Ok(None));
    for raw in [
        "content://orbita.local/a",
        "file:///a",
        "https://name@example.org/",
        "https://example.org/#a",
    ] {
        let bad = e.uri(raw);
        assert_eq!(e.call(SetData, &[a, bad]), Ok(Some(a)));
        assert_eq!(e.call(AddCategory, &[a, S(BROWSABLE)]), Err(Bad));
        assert_eq!(e.call(Copy, &[b, a]), Err(Bad));
    }
    assert_eq!(e.call(InitAction, &[b, VIEW]), Ok(None));
    assert_eq!(e.call(AddCategory, &[b, S(BROWSABLE)]), Ok(Some(b)));
    for i in 0..4 {
        assert_eq!(e.call(SetData, &[b, Value::Uri(i)]), Err(Bad));
    }
    assert_eq!(e.call(Start, &[This, b]), Err(Bad));
    assert!(e.app.state.pending.is_none());
}

#[test]
fn web_scope_blocks_mime_and_grant_changes_in_both_directions() {
    let mut e = Event::new(ALBUM);
    let (a, b, c) = (e.intent(), e.intent(), e.intent());
    let url = e.uri("https://example.org/");
    assert_eq!(e.call(InitAction, &[a, VIEW]), Ok(None));
    assert_eq!(e.call(Copy, &[b, a]), Ok(None));
    assert_eq!(e.call(SetDataType, &[a, url, S(APK_MIME)]), Ok(Some(a)));
    assert_eq!(e.call(AddCategory, &[a, S(BROWSABLE)]), Err(Bad));
    assert_eq!(e.call(Copy, &[c, a]), Err(Bad));
    assert_eq!(e.call(SetData, &[a, url]), Ok(Some(a)));
    assert_eq!(e.call(Copy, &[c, a]), Ok(None));
    let folder = Value::Document(documents::Folder::Root);
    for i in [b, c] {
        assert_eq!(e.call(AddFlags, &[i, Int(1)]), Err(Bad));
        assert_eq!(e.call(SetData, &[i, Value::ArchiveUri]), Err(Bad));
        assert_eq!(e.call(SetDataType, &[i, url, S(APK_MIME)]), Err(Bad));
        assert_eq!(
            e.call(SetDataType, &[i, folder, S("vnd.android.document/root")]),
            Err(Bad)
        );
        assert_eq!(
            e.call(SetPackage, &[i, S("com.android.documentsui")]),
            Err(Bad)
        );
        assert_eq!(e.call(Resolve, &[i, Value::PackageManager]), Err(Bad));
    }
}

#[test]
fn only_exact_categories_on_their_own_action_and_within_budget() {
    let mut e = Event::new(ALBUM);
    let (a, b, c) = (e.intent(), e.intent(), e.intent());
    assert_eq!(e.call(InitAction, &[a, VIEW]), Ok(None));
    assert_eq!(e.call(InitAction, &[b, S(content::ACTION)]), Ok(None));
    assert_eq!(e.call(InitAction, &[c, S(share::SEND)]), Ok(None));
    assert_eq!(e.call(AddCategory, &[b, S(content::OPENABLE)]), Ok(Some(b)));
    for i in [b, c] {
        assert_eq!(e.call(AddCategory, &[i, S(BROWSABLE)]), Err(Bad));
    }
    for value in [
        S("android.intent.category.BROWSABLE "),
        S(content::OPENABLE),
        S("BROWSABLE"),
        Int(0),
    ] {
        assert_eq!(e.call(AddCategory, &[a, value]), Err(Bad));
    }
    assert_eq!(e.call(AddCategory, &[a, S(BROWSABLE), Int(0)]), Err(Bad));
    e.b.text_bytes = BROWSABLE.len() - 1;
    assert_eq!(e.call(AddCategory, &[a, S(BROWSABLE)]), Err(Error::Budget));
}

#[test]
fn copied_plain_send_freezes_text_and_still_requires_consent_path() {
    let mut e = Event::new(SENDER);
    let (a, b) = (e.intent(), e.intent());
    let key = S(share::EXTRA_TEXT);
    assert_eq!(e.call(InitAction, &[a, S(share::SEND)]), Ok(None));
    assert_eq!(e.call(PutText, &[a, key, S("first")]), Ok(Some(a)));
    assert_eq!(e.call(Copy, &[b, a]), Ok(None));
    assert_eq!(e.call(PutText, &[a, key, S("changed")]), Ok(Some(a)));
    e.b.gesture = true;
    assert_eq!(e.call(Start, &[This, b]), Err(Bad));
    assert_eq!(e.call(SetType, &[b, S(share::PLAIN)]), Ok(Some(b)));
    assert_eq!(e.call(SetType, &[b, S("text/html")]), Err(Bad));
    assert_eq!(e.call(PutText, &[b, key, S("bad\nline")]), Err(Bad));
    let sheet = e.call(CreateChooser, &[b, Int(0)]).unwrap().unwrap();
    e.app.state.intent.incoming_text = true;
    assert_eq!(e.call(Start, &[This, sheet]), Err(Bad));
    e.app.state.intent.incoming_text = false;
    assert_eq!(e.call(Start, &[This, sheet]), Ok(None));
    assert_eq!(e.call(PutText, &[b, key, S("later")]), Ok(Some(b)));
    assert!(!e.b.gesture);
    assert!(
        matches!(&e.app.state.pending, Some(Action::ShareText(text)) if text.as_str() == "first")
    );
}

#[test]
fn copy_rejects_addressed_send_capabilities_bad_slots_and_nested_choosers() {
    let mut e = Event::new(SENDER);
    let (a, b, c) = (e.intent(), e.intent(), e.intent());
    let url = e.uri("https://example.org/");
    assert_eq!(e.call(InitAction, &[a, S(share::SEND)]), Ok(None));
    assert_eq!(e.call(SetData, &[a, url]), Ok(Some(a)));
    assert_eq!(e.call(Copy, &[b, a]), Err(Bad));
    assert_eq!(
        e.call(SetClassName, &[a, S("dev.orbita"), S("dev.orbita.Test")]),
        Ok(Some(a))
    );
    assert_eq!(e.call(Copy, &[b, a]), Err(Bad));
    assert_eq!(e.call(InitView, &[c, VIEW, url]), Ok(None));
    let sheet = e.call(CreateChooser, &[c, Int(0)]).unwrap().unwrap();
    for source in [
        b,
        sheet,
        Value::CurrentIntent,
        Value::Selection,
        Value::ArchiveUri,
        Value::Intent(255),
    ] {
        assert_eq!(e.call(Copy, &[b, source]), Err(Bad));
    }
    assert_eq!(e.call(Copy, &[b, c, c]), Err(Bad));
    assert_eq!(e.call(Copy, &[Value::Intent(255), c]), Err(Bad));
    assert_eq!(e.call(Copy, &[b, c]), Ok(None));
    assert_eq!(e.call(Copy, &[b, c]), Err(Bad));
    assert_eq!(e.call(Copy, &[c, c]), Err(Bad));
    assert_eq!(e.b.allocate_intent(), Err(Error::Budget));
}

#[test]
fn get_content_provider_can_return_a_single_document_without_broader_access() {
    let mut e = Event::new(ALBUM);
    let i = e.intent();
    let code = Int(105);
    assert_eq!(e.call(InitAction, &[i, S(content::ACTION)]), Ok(None));
    assert_eq!(e.call(AddCategory, &[i, S(content::OPENABLE)]), Ok(Some(i)));
    assert_eq!(e.call(SetType, &[i, S("*/*")]), Ok(Some(i)));
    let hint = S("android.intent.extra.ALLOW_MULTIPLE");
    let advanced = S("android.content.extra.SHOW_ADVANCED");
    for key in [hint, advanced] {
        for flag in [Int(1), Int(0), Int(1)] {
            assert_eq!(e.call(PutFlag, &[i, key, flag]), Ok(Some(i)));
        }
        for bad in [Int(-1), Int(2), S("true")] {
            assert_eq!(e.call(PutFlag, &[i, key, bad]), Err(Bad));
        }
        assert!(e.call(PutInt, &[i, key, Int(1)]).is_err());
    }
    for key in [
        S("android.intent.extra.STREAM"),
        S("android.intent.extra.ALLOW_MULTIPLE "),
        S("x"),
    ] {
        assert!(e.call(PutFlag, &[i, key, Int(1)]).is_err());
    }
    assert!(e.call(AddFlags, &[i, Int(3)]).is_err());
    assert!(e.call(StartForResult, &[This, i, code]).is_err());
    assert!(e.app.media_request().is_none());
    e.b.gesture = true;
    assert_eq!(e.call(StartForResult, &[This, i, code]), Ok(None));
    assert!(!e.b.gesture);
    assert!(e.call(StartForResult, &[This, i, code]).is_err());
    let request = e.app.media_request().unwrap();
    assert_eq!(request.mime(), "*/*");
    assert_eq!(request.code, 105);
    assert!(!request.accepts(APK_MIME));
    assert!(e.b.transfer.is_none());
    e.app.revoke_media();
    assert!(
        e.app
            .media_result(Some(("text/plain", b"revoked".to_vec())))
            .is_err()
    );
}

#[test]
fn document_chooser_preferences_consume_the_event_text_budget() {
    let mut e = Event::new(ALBUM);
    let i = e.intent();
    e.call(InitAction, &[i, S(content::ACTION)]).unwrap();
    e.b.text_bytes = 1;
    assert_eq!(
        e.call(
            PutFlag,
            &[i, S("android.intent.extra.ALLOW_MULTIPLE"), Int(1)]
        ),
        Err(Error::Budget)
    );
}
