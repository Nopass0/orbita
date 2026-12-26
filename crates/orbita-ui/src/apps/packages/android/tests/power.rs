use super::*;

#[test]
fn android_battery_manager_reads_the_cached_sample_and_clears_on_disconnect() {
    let src = "/home/user/charge.apk";
    let apk = include_bytes!("../../../../../../orbita-apk/tests/charge/Charge.apk");
    let mut desktop = setup();
    desktop.sys.write_file(src, apk).unwrap();
    desktop.stats.devices.battery = orbita_mobile::Battery::from_cbc("1,62,4100", true);
    let mut requests = Vec::new();
    let mut app = Android::default();
    let area = Rect::new(0., 0., 330., 480.);
    {
        let mut cx = context(&mut desktop, &mut requests);
        assert!(app.route(src, cx.sys));
        app.poll(&mut cx);
        for _ in 0..2 {
            cx.ui.now += 1.;
            app.sync_display(&cx, area);
            app.event(&mut cx, Event::Confirm);
        }
        let Page::Running { activity, .. } = &app.page else {
            panic!()
        };
        assert_eq!(activity.views()[0].text, "Battery 62%\nCharging");
    }
    for (battery, text) in [
        (
            orbita_mobile::Battery::from_firmware(0, 1234, -1),
            "Battery 0%\nDischarging",
        ),
        (None, "No battery"),
        (
            orbita_mobile::Battery::from_firmware(100, 9999, 0),
            "Battery 100%\nIdle",
        ),
    ] {
        desktop.stats.devices.battery = battery;
        let cx = context(&mut desktop, &mut requests);
        app.sync_display(&cx, area);
        let Page::Running { activity, .. } = &mut app.page else {
            panic!()
        };
        activity.click(1).unwrap();
        assert_eq!(activity.views()[0].text, text);
    }
}
