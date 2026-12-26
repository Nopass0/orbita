use super::*;
use crate::{
    apps::AppCx,
    shell::{Settings, Stats},
    system::ShellPort,
    ui::Ui,
};
const ORIGIN: &str = "https://example.org:8443/one";

fn setup(f: impl FnOnce(&mut AppCx)) {
    let mut ui = Ui::new();
    let mut sys = ShellPort::demo("vm", "cpu");
    let mut cx = AppCx {
        ui: &mut ui,
        sys: &mut sys,
        settings: &mut Settings::default(),
        stats: &Stats::default(),
        requests: &mut Vec::new(),
        focused: true,
        wid: 12,
    };
    f(&mut cx);
}

fn prepared(cx: &AppCx) -> Bridge {
    let mut session = Session::new(42);
    session.consent = CameraGrant::for_site(cx, ORIGIN, 6);
    session.sent = true;
    session.transfer = photo::Transfer::new(5, b"\xff\xd8\xff\xda\0\x02\x33\xff\xd9");
    Bridge {
        current: Some(Box::new(session)),
        ..Bridge::default()
    }
}

#[test]
fn late_photo_never_crosses_a_document_or_permission_boundary() {
    setup(|cx| {
        for (url, epoch) in [
            (ORIGIN, 7),
            ("https://other.example.org:8443/one", 6),
            ("https://example.org/one", 6),
            ("http://example.org:8443/one", 6),
        ] {
            let mut b = prepared(cx);
            assert!(b.ready());
            assert_eq!(b.reply(cx, url, epoch), None);
            assert!(!b.active());
            assert_eq!(b.failure().as_deref(), Some("[11,42,\"NotAllowedError\"]"));
            assert!(b.failure().is_none());
        }
        let mut b = prepared(cx);
        cx.settings.allow_camera_requests(false);
        cx.settings.allow_camera_requests(true);
        assert!(b.reply(cx, ORIGIN, 6).is_none());
        assert!(!b.ready());
        let mut b = prepared(cx);
        assert!(
            b.reply(cx, "https://example.org:8443/new#fragment", 6)
                .unwrap()
                .starts_with("[11,42,2,5,")
        );
        assert!(!b.ready());
        let mut b = prepared(cx);
        cx.focused = false;
        assert!(b.reply(cx, ORIGIN, 6).is_none());
    });
}

#[test]
fn stopping_and_reopening_the_same_token_does_not_reuse_a_device_request() {
    let mut bridge = Bridge::default();
    bridge.apply(Command::Start(1), true, false);
    let owner = bridge.current.as_ref().unwrap().owner;
    bridge.apply(
        Command::State {
            request: 1,
            enabled: true,
            video: 9,
            photo: 1,
        },
        true,
        false,
    );
    assert_eq!(bridge.current.as_ref().unwrap().video, 0);
    assert!(!bridge.ready());
    bridge.apply(Command::Stop(1), true, false);
    bridge.apply(Command::Start(1), true, false);
    assert_ne!(bridge.current.as_ref().unwrap().owner, owner);
    bridge.revoke();
    assert!(!bridge.active());
    assert!(bridge.failure().is_some());
    bridge.apply(Command::Start(2), false, true);
    assert!(!bridge.active());
    assert!(bridge.failure().is_some());
}

#[test]
fn denial_cannot_be_overridden_by_an_automatic_retry() {
    let mut bridge = Bridge::default();
    bridge.apply(Command::Start(11), true, false);
    assert!(bridge.active());
    bridge.revoke();
    assert!(bridge.failure().is_some());
    for id in 12..18 {
        bridge.apply(Command::Start(id), true, false);
        assert!(!bridge.active());
        assert!(bridge.failure().is_some());
    }
    bridge.apply(Command::Start(18), true, true);
    assert!(bridge.active());
    assert!(bridge.current.as_ref().unwrap().consent.is_none());
}
