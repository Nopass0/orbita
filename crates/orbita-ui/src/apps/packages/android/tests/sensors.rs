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
fn android_root_back_drops_sensor_grants_and_a_relaunch_requires_new_consent() {
    for replaced in [false, true] {
        let mut desktop = setup();
        reading(&mut desktop, 1000, 430);
        let mut requests = Vec::new();
        let mut cx = context(&mut desktop, &mut requests);
        let mut packages = open(&mut cx);
        choose(&mut packages.android, &mut cx, true);
        packages.android.event(&mut cx, Event::Click(1));
        assert!(running(&mut packages).sensor_access());
        assert_eq!(running(&mut packages).views()[0].text, "Listening");
        let path = installed_path("dev.orbita.sensors").unwrap();
        if replaced {
            cx.sys.write_file(&path, APK).unwrap();
        }
        let app = &mut packages.android;
        let generation = app.sequence;
        cx.ui.active = Some(101);
        cx.ui.focus = Some(105);
        cx.ui.hide_keyboard = false;
        app.event(&mut cx, Event::Back);
        assert!(matches!(app.page, Page::Catalog(_)));
        assert_ne!(app.sequence, generation);
        assert!(app.receiver.is_none());
        assert!(cx.ui.focus.is_none() && cx.ui.active.is_none() && cx.ui.hide_keyboard);
        app.event(&mut cx, Event::Select(path));
        app.poll(&mut cx);
        cx.ui.now += 1.;
        app.event(&mut cx, Event::Confirm);
        choose(app, &mut cx, false);
        let Page::Running { activity, .. } = &app.page else {
            panic!()
        };
        assert!(!activity.sensor_access());
        app.event(&mut cx, Event::Click(1));
        assert_eq!(running(&mut packages).views()[0].text, "No sensor");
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

#[test]
fn sensor_consent_handles_all_channels_and_is_not_transferred_after_reconnect() {
    let mut d = setup();
    reading(&mut d, 1000, 430);
    d.stats.devices.sensors = Some(Snapshot {
        acceleration: Some([0, 1000, 0]),
        gyro: Some([1800, 0, 0]),
        magnetic: Some([175, 314, -190]),
        lux: Some(430),
        distance_mm: Some(900),
        humidity: Some(465),
        pressure: Some(101325),
        temperature: Some(218),
        ..Default::default()
    });
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut packages = open(&mut cx);
    assert_eq!(Android::sensor_source(&cx).unwrap().channels().count(), 8);
    choose(&mut packages.android, &mut cx, true);
    assert!(running(&mut packages).sensor_access());
    packages.android.event(&mut cx, Event::Click(1));
    d.stats.uptime = 2.;
    d.stats.devices.sensor_stamp = Some(Stamp {
        session: 2,
        ms: 2000,
    });
    let mut cx = context(&mut d, &mut requests);
    draw(&mut packages.android, &mut cx, true, false);
    assert!(!running(&mut packages).sensor_access());
    packages.android.event(&mut cx, Event::Click(1));
    assert_eq!(running(&mut packages).views()[0].text, "No sensor");
}

#[test]
fn sensor_prompt_rejects_new_channels_and_ignores_steps_keys_and_location() {
    let mut d = setup();
    reading(&mut d, 1000, 430);
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut packages = open(&mut cx);
    assert!(packages.android.sensor_prompt.is_some());
    d.stats.devices.sensors.as_mut().unwrap().gyro = Some([0; 3]);
    let mut cx = context(&mut d, &mut requests);
    draw(&mut packages.android, &mut cx, true, false);
    assert!(packages.android.sensor_prompt.is_none());
    assert!(matches!(packages.android.page, Page::Review { .. }));
    d.stats.devices.sensors = Some(Snapshot {
        button: Some((1, orbita_mobile::sensors::Button::Lock)),
        steps: Some(2900),
        position: Some(orbita_mobile::sensors::Fix {
            north: 12,
            east: 34,
            altitude_dm: 0,
        }),
        ..Default::default()
    });
    let cx = context(&mut d, &mut requests);
    assert!(Android::sensor_source(&cx).is_none());
}
