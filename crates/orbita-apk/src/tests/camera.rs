use super::*;
use alloc::vec;

fn start() -> Activity {
    let pkg = Package::inspect(include_bytes!("../../tests/camera/Camera.apk").to_vec())
        .unwrap()
        .with_language("en");
    pkg.launch().unwrap()
}

#[test]
fn camera_d8_requires_consent_then_returns_a_single_confirmed_thumbnail() {
    let mut app = start();
    assert_eq!(app.camera_request(), None);
    assert_eq!(app.views()[2].kind, Widget::ImageView);
    app.click(1).unwrap();
    assert_eq!(app.camera_request(), Some(CameraRequest::Permission(31)));
    assert!(app.camera_result(None).is_err());
    assert!(app.click(1).is_err());
    app.camera_permission(true).unwrap();
    assert_eq!(app.camera_request(), Some(CameraRequest::Capture(32)));
    assert!(app.camera_permission(true).is_err());
    let photo = CameraThumbnail::new(2, 1, vec![0xff1234ab, 0xff5678cd]).unwrap();
    app.camera_result(Some(photo)).unwrap();
    assert!(app.camera_result(None).is_err());
    let image = app.camera_image(app.views()[2].identity()).unwrap();
    assert_eq!(image.dimensions(), (2, 1));
    assert_eq!(&**image.pixels(), &[0xff1234ab, 0xff5678cd]);
    assert_eq!(app.views()[0].text, "Photo · 2 × 1");
    app.revoke_camera();
    assert!(app.camera_image(app.views()[2].identity()).is_none());
    app.click(1).unwrap();
    assert_eq!(app.camera_request(), Some(CameraRequest::Permission(31)));
}

#[test]
fn denied_cancelled_and_revoked_camera_intents_never_deliver_pixels() {
    let mut app = start();
    assert!(app.camera_permission(true).is_err());
    app.click(1).unwrap();
    app.camera_permission(false).unwrap();
    assert_eq!(app.views()[0].text, "Camera access denied");
    assert_eq!(app.camera_request(), None);
    assert!(app.camera_image(app.views()[2].identity()).is_none());
    app.click(1).unwrap();
    app.camera_permission(true).unwrap();
    app.camera_result(None).unwrap();
    assert_eq!(app.views()[0].text, "Shot cancelled");
    app.click(1).unwrap();
    app.camera_permission(true).unwrap();
    app.revoke_camera();
    assert!(
        app.camera_result(CameraThumbnail::new(1, 1, vec![0xff102030]))
            .is_err()
    );
    assert!(app.camera_image(app.views()[2].identity()).is_none());
    app.click(1).unwrap();
    assert_eq!(app.camera_request(), Some(CameraRequest::Permission(31)));
}

#[test]
fn camera_permissions_are_declared_and_bounds_are_exact() {
    let mut pkg =
        Package::inspect(include_bytes!("../../tests/camera/Camera.apk").to_vec()).unwrap();
    pkg.program.as_mut().unwrap().camera_declared = false;
    let mut activity = pkg.launch().unwrap();
    assert!(activity.click(1).is_err());
    assert_eq!(activity.camera_request(), None);
    for (w, h, n) in [(0, 1, 0), (1, usize::MAX, 0), (257, 1, 257), (1, 1, 2)] {
        assert!(CameraThumbnail::new(w, h, vec![0xff221100; n]).is_none());
    }
    assert!(CameraThumbnail::new(1, 1, vec![0]).is_none());
}
