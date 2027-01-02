use super::*;
use crate::input::MouseButtons;
use orbita_mobile::sensors::{Snapshot, Stamp};

const APK: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/sensors/Sensors.apk");
const SRC: &str = "/home/user/Загрузки/Sensors.apk";

fn reading(d: &mut Desktop, t: u64, lux: u32) {
    d.stats.uptime = t as f64 / 1000.;
    d.stats.devices.sensor_stamp = Some(Stamp { session: 1, ms: t });
    d.stats.devices.sensors = Some(Snapshot {
        acceleration: Some([0, 1000, 0]),
        lux: Some(lux),
        ..Default::default()
    });
}

fn open(cx: &mut AppCx) -> Packages {
    cx.sys.write_file(SRC, APK).unwrap();
    let mut packages = Packages::new(Some(SRC), cx.sys);
    let app = &mut packages.android;
    app.poll(cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.event(cx, Event::Confirm);
    }
    packages
}

fn running(p: &mut Packages) -> &mut Activity {
    let Page::Running { activity, .. } = &mut p.android.page else {
        panic!("expected live screen")
    };
    activity
}

fn draw(app: &mut Android, cx: &mut AppCx, allow: bool, down: bool) {
    cx.ui.begin(&FrameInput {
        width: 480,
        height: 880,
        time: cx.ui.now + 0.35,
        scale: 1.,
        mouse: Some(Vec2::new(if allow { 350. } else { 130. }, 828.)),
        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
        ..Default::default()
    });
    app.ui(cx, Rect::new(0., 0., 480., 880.), false);
    cx.ui.end();
}

fn choose(app: &mut Android, cx: &mut AppCx, allow: bool) {
    assert!(app.sensor_prompt.is_some());
    assert!(matches!(app.page, Page::Review { .. }));
    for down in [false, false, true, false] {
        draw(app, cx, allow, down);
    }
    cx.ui.now += 1.;
}

#[test]
fn sensor_consent_binds_the_verified_window_and_callbacks_stop_on_blur() {
    let mut d = setup();
    reading(&mut d, 1000, 430);
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = open(&mut cx);
    choose(&mut app.android, &mut cx, true);
    assert!(running(&mut app).sensor_access());
    app.android.event(&mut cx, Event::Click(1));
    assert_eq!(running(&mut app).views()[0].text, "Listening");
    reading(&mut d, 2000, 555);
    let mut cx = context(&mut d, &mut requests);
    draw(&mut app.android, &mut cx, true, false);
    assert_eq!(running(&mut app).views()[0].text, "Light 555 lx");
    app.revoke_drop();
    assert!(!running(&mut app).sensor_access());
    reading(&mut d, 3000, 333);
    let mut cx = context(&mut d, &mut requests);
    draw(&mut app.android, &mut cx, true, false);
    assert_eq!(running(&mut app).views()[0].text, "Light 555 lx");
}

#[test]
fn sensor_prompt_cannot_be_approved_after_replacement_or_from_a_held_press() {
    for replace in [true, false] {
        let mut d = setup();
        reading(&mut d, 1000, 430);
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut app = open(&mut cx);
        assert!(app.android.sensor_prompt.is_some());
        for down in [true, true, false] {
            draw(&mut app.android, &mut cx, true, down);
        }
        assert!(app.android.sensor_prompt.is_some());
        if replace {
            let path = installed_path("dev.orbita.sensors").unwrap();
            cx.sys.write_file(&path, APK).unwrap();
        } else {
            cx.focused = false;
        }
        draw(&mut app.android, &mut cx, true, false);
        assert!(app.android.sensor_prompt.is_none());
        if replace {
            assert!(matches!(app.android.page, Page::Failed(Error::Changed)));
        } else {
            assert!(matches!(app.android.page, Page::Review { .. }));
        }
    }
}

#[test]
fn sensors_unavailable_on_denial_missing_timestamp_or_expired_hardware() {
    for state in 0..4 {
        let mut d = setup();
        reading(&mut d, 1000, 430);
        match state {
            1 => d.stats.devices.sensor_stamp = None,
            2 => d.stats.uptime = 3.0,
            3 => d.stats.devices.sensors = None,
            _ => (),
        }
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut app = open(&mut cx);
        if state == 0 {
            choose(&mut app.android, &mut cx, false);
        }
        assert!(app.android.sensor_prompt.is_none());
        assert!(!running(&mut app).sensor_access());
        cx.ui.now += 1.;
        app.android.event(&mut cx, Event::Click(1));
        assert_eq!(running(&mut app).views()[0].text, "No sensor");
    }
}

#[test]
fn sensor_callbacks_revalidate_the_installed_apk_before_each_delivery() {
    let mut d = setup();
    reading(&mut d, 0, 430);
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = open(&mut cx);
    choose(&mut app.android, &mut cx, true);
    app.android.event(&mut cx, Event::Click(2));
    let path = installed_path("dev.orbita.sensors").unwrap();
    cx.sys.write_file(&path, APK).unwrap();
    reading(&mut d, 1000, 430);
    let mut cx = context(&mut d, &mut requests);
    draw(&mut app.android, &mut cx, true, false);
    assert!(matches!(app.android.page, Page::Failed(Error::Changed)));
}
