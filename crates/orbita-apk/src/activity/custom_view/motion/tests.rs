use super::*;
use TouchAction::*;

const APK: &[u8] = include_bytes!("../../../../tests/touch/Touch.apk");
const START: u32 = 0xffffcb78;
const ACTIVE: u32 = 0xff45e5c0;
const INK: u32 = 0xff91a6ff;

fn launch() -> (Activity, usize) {
    let mut package = crate::Package::inspect(APK.to_vec()).unwrap();
    package.installable().unwrap();
    package.set_viewport(Viewport::from_window(240., 650., 1., true));
    let app = package.launch().unwrap();
    let id = app.views()[2].identity();
    assert!(app.accepts_touch(id));
    (app, id)
}

fn pixels(app: &Activity, id: usize) -> Arc<Vec<u32>> {
    let image = app.drawing_image(id).unwrap();
    assert_eq!(image.dimensions(), (240, 252));
    image.pixels()
}

#[test]
fn signed_ink_view_consumes_one_gesture_and_coalesces_two_post_requests() {
    let (mut app, id) = launch();
    let first = pixels(&app, id);
    assert_eq!(first[126 * 240 + 120], START);
    assert_eq!(app.posted_view(), None);
    assert!(app.touch(id, Down, [0.25, 0.25]).unwrap());
    assert!(app.touch_captured(id));
    let down = pixels(&app, id);
    assert_eq!(down[63 * 240 + 60], ACTIVE);
    assert!(!app.touch(id, Down, [0.75, 0.75]).unwrap());
    assert!(app.touch(id, Move, [0.25, 0.25]).unwrap());
    assert!(Arc::ptr_eq(&down, &pixels(&app, id)));
    assert!(app.touch(id, Move, [0.75, 0.25]).unwrap());
    let moved = pixels(&app, id);
    assert_eq!(moved[63 * 240 + 180], ACTIVE);
    assert_eq!(moved[63 * 240 + 120], INK);
    assert!(app.touch(id, Up, [0.75, 0.75]).unwrap());
    assert!(!app.touch_captured(id));
    assert_eq!(app.posted_view(), Some(id));
    assert!(Arc::ptr_eq(&moved, &pixels(&app, id)));
    assert!(!app.draw_posted(id + 1).unwrap());
    assert!(app.draw_posted(id).unwrap());
    assert!(!app.draw_posted(id).unwrap());
    let up = pixels(&app, id);
    assert_eq!(up[126 * 240 + 180], INK);
    assert_eq!(up[189 * 240 + 180], START);
    app.click(3).unwrap();
    assert_eq!(app.posted_view(), Some(id));
    assert!(app.draw_posted(id).unwrap());
    assert!(first == pixels(&app, id));
}

#[test]
fn touch_rejects_invalid_coordinates_foreign_surfaces_and_hidden_input() {
    let (mut app, id) = launch();
    let first = pixels(&app, id);
    for bad in [f32::NAN, f32::NEG_INFINITY, -0.001, 1., f32::INFINITY] {
        assert!(app.touch(id, Down, [bad, 0.5]).is_err());
        assert!(app.touch(id, Down, [0.5, bad]).is_err());
    }
    for action in [Up, Move, Cancel] {
        assert!(!app.touch(id, action, [0.5, 0.5]).unwrap());
    }
    assert!(Arc::ptr_eq(&first, &pixels(&app, id)));
    assert!(app.touch(id, Down, [0.125, 0.125]).unwrap());
    assert!(!app.touch(id + 1, Up, [0.5, 0.5]).unwrap());
    assert!(app.touch_captured(id));
    assert!(app.touch(id, Cancel, [f32::NAN, f32::NAN]).unwrap());
    assert!(!app.touch_captured(id));
    assert!(first == pixels(&app, id));
    assert!(app.touch(id, Down, [0.125, 0.5]).unwrap());
    app.pause().unwrap();
    assert!(!app.touch_captured(id));
    assert!(!app.touch(id, Down, [0.5, 0.5]).unwrap());
    app.resume_foreground().unwrap();
    assert!(!app.touch(id, Move, [0.5, 0.5]).unwrap());
    app.state.pending = Some(intents::Action::Finish);
    assert!(!app.touch(id, Down, [0.5, 0.5]).unwrap());
}

#[test]
fn resize_preserves_relative_point_and_posted_frames_wait_for_foreground() {
    let (mut app, id) = launch();
    assert!(app.touch(id, Down, [0.75, 0.25]).unwrap());
    assert!(app.touch(id, Up, [0.75, 0.25]).unwrap());
    assert_eq!(app.posted_view(), Some(id));
    app.pause().unwrap();
    assert_eq!(app.posted_view(), None);
    assert!(!app.draw_posted(id).unwrap());
    app.resume_foreground().unwrap();
    assert!(app.draw_posted(id).unwrap());
    assert_eq!(pixels(&app, id)[63 * 240 + 180], START);
    app.set_viewport(Viewport::from_window(160., 610., 1., true));
    assert!(!app.touch(id, Down, [0.5, 0.5]).unwrap());
    assert!(app.configuration_changed().unwrap());
    let image = app.drawing_image(id).unwrap();
    assert_eq!(image.dimensions(), (160, 252));
    assert_eq!(image.pixels()[63 * 160 + 120], START);
}

#[test]
fn motion_fields_reject_wrong_receivers_and_unknown_pointer_indices() {
    let held = Value::Motion(Down, [2.25f32.to_bits(), 95.5f32.to_bits()]);
    for member in [MotionRead::Id, MotionRead::IndexedX, MotionRead::IndexedY] {
        for invalid in [Value::Int(-1), Value::Int(1), Value::This] {
            assert!(read(member, &[held, invalid]).is_err());
        }
        assert!(read(member, &[held, Value::Int(0)]).is_ok());
        assert!(read(member, &[held]).is_err());
    }
    assert!(read(MotionRead::X, &[Value::Object(0)]).is_err());
    assert!(read(MotionRead::Y, &[Value::Int(0)]).is_err());
    assert_eq!(read(MotionRead::Action, &[held]), Ok(Value::Int(0)));
}
