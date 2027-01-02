use super::*;
use orbita_mobile::haptics::{Action, Device, Hub};

const HAPTICS: &[u8] = include_bytes!("../../../../../../orbita-apk/tests/haptics/Haptics.apk");
const SOURCE: &str = "/home/user/Haptics.apk";

fn start(desktop: &mut Desktop, requests: &mut Vec<Request>, motor: Option<Device>) -> Android {
    desktop.sys.write_file(SOURCE, HAPTICS).unwrap();
    desktop.stats.devices.vibrator = motor;
    let mut app = Android::default();
    let mut cx = context(desktop, requests);
    assert!(app.route(SOURCE, cx.sys));
    app.poll(&mut cx);
    for _ in 0..2 {
        cx.ui.now += 1.;
        app.sync_display(&cx, Rect::new(0., 0., 360., 480.));
        app.event(&mut cx, Event::Confirm);
    }
    cx.ui.now += 1.;
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(Android::vibration_available(&cx, activity), motor.is_some());
    cx.settings.dnd = true;
    assert!(!Android::vibration_available(&cx, activity));
    cx.settings.dnd = false;
    cx.ui.sensors.preferences.haptics = false;
    assert!(!Android::vibration_available(&cx, activity));
    cx.ui.sensors.preferences.haptics = true;
    assert_eq!(
        activity.views()[0].text,
        if motor.is_some() {
            "Vibrator ready"
        } else {
            "No vibrator"
        }
    );
    app
}

fn ready() -> (Hub, Device) {
    let mut hub = Hub::default();
    hub.poll(0, |_| true);
    hub.input(0, b"OHR1\x01\0\0\0\x01\x02\0\0");
    let device = hub.device(0).unwrap();
    (hub, device)
}

#[test]
fn android_root_back_revokes_pending_and_live_motors_in_the_same_frame() {
    for started in [false, true] {
        let mut desktop = setup();
        let mut requests = Vec::new();
        let (_, device) = ready();
        let mut app = start(&mut desktop, &mut requests, Some(device));
        let mut cx = context(&mut desktop, &mut requests);
        let owner = (cx.wid, app.sequence);
        app.event(&mut cx, Event::Click(1));
        app.haptics_ui(&mut cx);
        if started {
            cx.ui.sensors.haptics.finish(1, Some(cx.wid), Some(device), |_, action| {
                matches!(action, Action::Pulse { .. })
            });
            assert!(cx.ui.sensors.haptics.owns(owner));
            app.haptics_ui(&mut cx);
        }
        app.event(&mut cx, Event::Back);
        let mut commands = Vec::new();
        cx.ui.sensors.haptics.finish(2, Some(cx.wid), Some(device), |_, action| {
            commands.push(action);
            true
        });
        if started {
            assert_eq!(commands, [Action::Cancel]);
        } else {
            assert!(commands.is_empty());
        }
        assert!(!cx.ui.sensors.haptics.owns(owner));
        assert!(matches!(app.page, Page::Catalog(_)));
    }
}

#[test]
fn signed_haptics_reach_the_native_channel_once_then_stop_on_cancel() {
    let mut desktop = setup();
    let mut requests = Vec::new();
    let (mut hub, device) = ready();
    let mut app = start(&mut desktop, &mut requests, Some(device));
    let mut cx = context(&mut desktop, &mut requests);
    let mut commands = Vec::new();
    for (now, button) in [(1, 1), (5, 2)] {
        app.sync_display(&cx, Rect::new(0., 0., 360., 480.));
        app.event(&mut cx, Event::Click(button));
        app.haptics_ui(&mut cx);
        cx.ui
            .sensors
            .haptics
            .finish(now, Some(cx.wid), Some(device), |motor, action| {
                hub.submit(now, motor, action, |bytes| {
                    commands.push(bytes.to_vec());
                    true
                })
            });
    }
    assert_eq!(
        commands,
        [
            b"OHV1\x02\0\0\0\x50\0\x96\x01".to_vec(),
            b"OHV1\x03\0\0\0\0\0\0\x02".to_vec()
        ]
    );
    cx.ui
        .sensors
        .haptics
        .finish(6, Some(cx.wid), Some(device), |_, _| panic!());
}

#[test]
fn signed_haptics_drop_requests_on_focus_loss_replacement_and_hotplug() {
    let mut desktop = setup();
    let mut requests = Vec::new();
    let (_, motor) = ready();
    let mut app = start(&mut desktop, &mut requests, None);
    let area = Rect::new(0., 0., 360., 480.);
    {
        let mut cx = context(&mut desktop, &mut requests);
        app.event(&mut cx, Event::Click(1));
        app.haptics_ui(&mut cx);
        cx.ui
            .sensors
            .haptics
            .finish(0, Some(cx.wid), Some(motor), |_, _| panic!());
    }
    desktop.stats.devices.vibrator = Some(motor);
    let mut cx = context(&mut desktop, &mut requests);
    app.sync_display(&cx, area);
    app.event(&mut cx, Event::Click(3));
    let Page::Running { activity, .. } = &app.page else {
        panic!()
    };
    assert_eq!(activity.views()[0].text, "Vibrator ready");
    app.event(&mut cx, Event::Click(1));
    cx.focused = false;
    app.haptics_ui(&mut cx);
    cx.focused = true;
    app.haptics_ui(&mut cx);
    cx.ui
        .sensors
        .haptics
        .finish(1, Some(cx.wid), Some(motor), |_, _| panic!());

    app.event(&mut cx, Event::Click(1));
    app.haptics_ui(&mut cx);
    cx.ui
        .sensors
        .haptics
        .finish(2, Some(cx.wid), Some(motor), |_, action| {
            matches!(action, Action::Pulse { .. })
        });
    assert!(cx.ui.sensors.haptics.owns((cx.wid, app.sequence)));
    let path = installed_path("dev.orbita.haptics").unwrap();
    cx.sys.write_file(&path, HAPTICS).unwrap();
    app.sync_display(&cx, area);
    app.haptics_ui(&mut cx);
    let mut stop = None;
    cx.ui
        .sensors
        .haptics
        .finish(3, Some(cx.wid), Some(motor), |_, action| {
            stop = Some(action);
            true
        });
    assert_eq!(stop, Some(Action::Cancel));
    app.event(&mut cx, Event::Click(1));
    app.haptics_ui(&mut cx);
    cx.ui
        .sensors
        .haptics
        .finish(4, Some(cx.wid), Some(motor), |_, _| panic!());
}
