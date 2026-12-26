use super::*;
use crate::{
    FrameInput,
    input::MouseButtons,
    shell::{Settings, Stats},
    system::ShellPort,
};

const APK: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/camera/Camera.apk");
const SOURCE: &str = "/home/user/Загрузки/Camera.apk";

fn jpeg() -> Vec<u8> {
    let avi = include_bytes!("../../../video/spiral.avi");
    let pos = avi.windows(4).position(|w| w == b"movi").unwrap() + 4;
    let n = u32::from_le_bytes(avi[pos + 4..pos + 8].try_into().unwrap()) as usize;
    avi[pos + 8..pos + 8 + n].to_vec()
}

fn exercise(sensor: Option<Vec<u8>>, f: impl FnOnce(&mut Android, &mut AppCx)) {
    let mut sys = ShellPort::demo("VM", "CPU");
    assert!(sys.set_camera_input(sensor));
    let mut cx = AppCx {
        ui: &mut Ui::new(),
        sys: &mut sys,
        settings: &mut Settings::default(),
        stats: &Stats::default(),
        requests: &mut Vec::new(),
        focused: true,
        wid: 173,
    };
    cx.ui.touch = true;
    cx.sys.write_file(SOURCE, APK).unwrap();
    let mut packages = Packages::new(Some(SOURCE), cx.sys);
    let app = &mut packages.android;
    app.poll(&mut cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.event(&mut cx, Event::Confirm);
    }
    cx.ui.now += 1.;
    assert!(matches!(app.page, Page::Running { .. }));
    app.event(&mut cx, Event::Click(1));
    assert_eq!(
        activity(app).camera_request(),
        Some(CameraRequest::Permission(31))
    );
    draw(app, &mut cx, 0.05, 0., false);
    f(app, &mut cx);
}

fn activity(app: &Android) -> &Activity {
    let Page::Running { activity, .. } = &app.page else {
        panic!("Activity terminated")
    };
    activity
}

fn draw(app: &mut Android, cx: &mut AppCx, dt: f64, x: f32, down: bool) {
    cx.ui.begin(&FrameInput {
        width: 480,
        height: 880,
        scale: 1.,
        time: cx.ui.now + dt,
        mouse: Some(Vec2::new(x, 828.)),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..FrameInput::default()
    });
    app.ui(cx, Rect::new(0., 0., 480., 880.), false);
    cx.ui.end();
}

fn tap(app: &mut Android, cx: &mut AppCx, allow: bool) {
    let x = if allow { 350. } else { 130. };
    for down in [false, true, false] {
        draw(app, cx, 0.6, x, down);
    }
    draw(app, cx, 0.1, x, false);
}

#[test]
fn camera_requires_explicit_separate_consent_and_displays_the_confirmed_pixels() {
    exercise(Some(jpeg()), |app, cx| {
        draw(app, cx, 0.1, 350., true);
        draw(app, cx, 1., 350., false);
        assert!(app.camera.grant.is_none());
        assert!(app.camera.dialog.as_ref().unwrap().preview.is_none());
        tap(app, cx, true);
        assert_eq!(
            activity(app).camera_request(),
            Some(CameraRequest::Capture(32))
        );
        assert!(app.camera.dialog.as_ref().unwrap().preview.is_some());
        assert!(app.camera.display.is_none());
        tap(app, cx, true);
        let frozen = app
            .camera
            .dialog
            .as_ref()
            .unwrap()
            .photo
            .as_ref()
            .unwrap()
            .pixels();
        assert!(app.camera.display.is_none());
        tap(app, cx, true);
        assert!(app.camera.dialog.is_none());
        let target = activity(app).views()[2].identity();
        let photo = activity(app).camera_image(target).unwrap();
        assert!(Arc::ptr_eq(&frozen, &photo.pixels()));
        assert_eq!(photo.dimensions(), (192, 108));
        assert!(activity(app).views()[0].text.contains("192 × 108"));
        cx.focused = false;
        draw(app, cx, 0.1, 0., false);
        assert!(activity(app).camera_image(target).is_none());
        assert!(app.camera.grant.is_none() && app.camera.display.is_none());
    });
}

#[test]
fn identical_sensor_frames_reuse_the_live_preview_only_until_shutter() {
    exercise(Some(jpeg()), |app, cx| {
        tap(app, cx, true);
        let dialog = app.camera.dialog.as_ref().unwrap();
        let initial = Arc::clone(&dialog.preview.as_ref().unwrap().1);
        let expiry = dialog.deadline;
        for _ in 0..8 {
            draw(app, cx, 0.9, 350., false);
        }
        let latest = app.camera.dialog.as_ref().unwrap();
        assert!(latest.deadline > expiry);
        assert!(Arc::ptr_eq(&initial, &latest.preview.as_ref().unwrap().1));
        assert!(latest.job.is_none() && latest.last_jpeg.is_some());
        tap(app, cx, true);
        let frozen = app.camera.dialog.as_ref().unwrap();
        assert!(frozen.last_jpeg.is_none());
        assert!(!Arc::ptr_eq(&initial, &frozen.preview.as_ref().unwrap().1));
    });
}

#[test]
fn camera_denial_policy_change_and_sensor_errors_never_return_an_image() {
    for input in [None, Some(alloc::vec![0, 1, 2])] {
        exercise(input, |app, cx| {
            tap(app, cx, true);
            assert!(app.camera.display.is_none() && app.camera.grant.is_none());
            assert!(activity(app).camera_request().is_none());
        });
    }
    exercise(Some(jpeg()), |app, cx| {
        tap(app, cx, false);
        assert!(app.camera.grant.is_none());
        assert!(activity(app).camera_request().is_none());
    });
    exercise(Some(jpeg()), |app, cx| {
        tap(app, cx, true);
        tap(app, cx, true);
        cx.settings.allow_camera_requests(false);
        cx.settings.allow_camera_requests(true);
        tap(app, cx, true);
        assert!(activity(app).camera_request().is_none());
        assert!(app.camera.grant.is_none() && app.camera.display.is_none());
    });
}

#[test]
fn camera_replacement_and_cancelled_sensor_replies_cannot_cross_sessions() {
    exercise(Some(jpeg()), |app, cx| {
        tap(app, cx, true);
        let first = app.camera.dialog.as_ref().unwrap().owner;
        tap(app, cx, false);
        assert!(app.camera.grant.is_none() && app.camera.dialog.is_none());
        cx.ui.now += 1.;
        app.event(cx, Event::Click(1));
        draw(app, cx, 0.1, 0., false);
        tap(app, cx, true);
        let next = app.camera.dialog.as_ref().unwrap().owner;
        assert_ne!(first, next);
        tap(app, cx, true);
        cx.sys
            .write_file("/home/user/Android/dev.orbita.camera.apk", b"changed")
            .unwrap();
        draw(app, cx, 0.7, 350., true);
        assert!(matches!(app.page, Page::Failed(Error::Storage)));
        assert!(app.camera.grant.is_none() && app.camera.display.is_none());
    });
}
