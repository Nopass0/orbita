//! Foreground DEX can propose text. The picker and the recipient's confirmation
//! remain separate, and both installed files must survive the handoff.
use super::*;
use crate::{apps::SharedText, input::MouseButtons};

const SOURCE_APK: &[u8] =
    include_bytes!("../../../../../../orbita-apk/tests/shareout/ShareOut.apk");
const RECEIVER_APK: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/relay/Relay.apk");
const SENDER: &str = "dev.orbita.shareout";
const RECIPIENT: &str = "dev.orbita.relay";
const TEXT: &str = "private line";

fn launch(cx: &mut AppCx, line: &str) -> Android {
    for bytes in [SOURCE_APK, RECEIVER_APK] {
        let p = Package::inspect(bytes.to_vec()).unwrap();
        cx.sys.android_apply(Operation::Install, &p).unwrap();
    }
    cx.ui.clipboard.set_text("untouched").unwrap();
    let mut sender = Android::default();
    assert!(sender.route(&installed_path(SENDER).unwrap(), cx.sys));
    sender.poll(cx);
    cx.ui.now += 1.;
    sender.event(cx, Event::Confirm);
    cx.ui.now += 1.;
    sender.event(cx, Event::Input(0, line.into()));
    assert!(matches!(sender.page, Page::Running { .. }));
    assert!(cx.requests.is_empty());
    sender
}

fn offer(cx: &mut AppCx, line: &str) -> SharedText {
    let mut sender = launch(cx, line);
    sender.event(cx, Event::Click(2));
    sender.event(cx, Event::Click(1)); // The second tap cannot issue another request.
    assert_eq!(cx.requests.len(), 1);
    assert!(!format!("{:?}", cx.requests).contains(line));
    let Some(Request::ShareText(request)) = cx.requests.pop() else {
        panic!("no picker request")
    };
    assert_eq!(request.as_str(), line);
    assert_eq!(cx.ui.clipboard.text(), "untouched");
    request
}

fn select(cx: &mut AppCx, request: SharedText) -> Option<Packages> {
    let path = installed_path(RECIPIENT).unwrap();
    let stamp = cx.sys.share_snapshot(&path).unwrap();
    Packages::receive_text(&path, stamp, request, cx.sys)
}

fn draw(receiver: &mut Android, cx: &mut AppCx, size: (u32, u32), elapsed: f64, down: bool) {
    let (width, height) = size;
    cx.ui.begin(&FrameInput {
        width,
        height,
        time: cx.ui.now + elapsed,
        scale: 1.,
        mouse: Some(Vec2::new(width as f32 * 0.7, height as f32 - 42.)),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
    receiver.ui(cx, Rect::new(0., 0., width as f32, height as f32), false);
    cx.ui.end();
}

#[test]
fn android_outgoing_text_cannot_start_in_background_or_from_a_replaced_sender() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut sender = launch(&mut cx, TEXT);
    cx.focused = false;
    sender.event(&mut cx, Event::Click(1));
    assert!(cx.requests.is_empty());
    cx.focused = true;
    cx.sys
        .write_file(&installed_path(SENDER).unwrap(), b"changed")
        .unwrap();
    sender.event(&mut cx, Event::Click(1));
    assert!(matches!(sender.page, Page::Failed(Error::Changed)));
    assert!(cx.requests.is_empty());
    assert_eq!(cx.ui.clipboard.text(), "untouched");
}

#[test]
fn android_outgoing_text_rechecks_both_packages_on_selection_review_and_send() {
    for case in 0..4 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let text = offer(&mut cx, TEXT);
        let changed = installed_path(if case == 3 { RECIPIENT } else { SENDER }).unwrap();
        if case == 0 {
            cx.sys.write_file(&changed, b"replaced").unwrap();
            assert!(select(&mut cx, text).is_none());
            continue;
        }
        let mut target = select(&mut cx, text).unwrap();
        if case == 1 {
            cx.sys.write_file(&changed, b"replaced").unwrap();
        }
        target.android.poll(&mut cx);
        if case >= 2 {
            draw(&mut target.android, &mut cx, (480, 880), 1., false);
            assert!(matches!(target.android.page, Page::TextShare(_)));
            cx.sys.write_file(&changed, b"replaced").unwrap();
            target.android.event(&mut cx, Event::ShareText);
        }
        assert!(matches!(target.android.page, Page::Failed(Error::Changed)));
        assert_eq!(cx.ui.clipboard.text(), "untouched");
        assert!(cx.requests.is_empty());
    }
}

#[test]
fn android_outgoing_text_needs_a_full_review_and_a_fresh_tap() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let text = "x".repeat(96);
    let request = offer(&mut cx, &text);
    let mut target = select(&mut cx, request).unwrap();
    let receiver = &mut target.android;
    receiver.poll(&mut cx);
    // A press started while opening the dialog cannot become a confirmation.
    draw(receiver, &mut cx, (480, 880), 0.1, true);
    draw(receiver, &mut cx, (480, 880), 1., false);
    assert!(matches!(receiver.page, Page::TextShare(_)));
    draw(receiver, &mut cx, (300, 320), 0.7, false);
    receiver.event(&mut cx, Event::ShareText);
    assert!(matches!(receiver.page, Page::TextShare(_)));
    draw(receiver, &mut cx, (480, 880), 0.7, false);
    cx.focused = false;
    receiver.event(&mut cx, Event::ShareText);
    assert!(matches!(receiver.page, Page::TextShare(_)));
    cx.focused = true;
    draw(receiver, &mut cx, (480, 880), 0.7, true);
    draw(receiver, &mut cx, (480, 880), 0.7, false);
    let Page::Running { activity, .. } = &receiver.page else {
        panic!("the recipient needs a separate Send tap")
    };
    assert_eq!(activity.views()[0].text, format!("Note\n{text}"));
    assert_eq!(cx.ui.clipboard.text(), "untouched");
}

#[test]
fn android_outgoing_text_is_discarded_on_cancel_and_lock() {
    for step in 0..3 {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let request = offer(&mut cx, TEXT);
        let mut receiver = select(&mut cx, request).unwrap();
        if step > 0 {
            receiver.android.poll(&mut cx);
            draw(&mut receiver.android, &mut cx, (480, 880), 1., false);
        }
        if step == 2 {
            receiver.android.event(&mut cx, Event::Back);
        } else {
            receiver.revoke_text();
        }
        receiver.android.event(&mut cx, Event::ShareText);
        assert!(matches!(
            receiver.android.page,
            Page::Hidden | Page::Catalog(_)
        ));
        assert_eq!(cx.ui.clipboard.text(), "untouched");
        assert!(cx.requests.is_empty());
    }
}
