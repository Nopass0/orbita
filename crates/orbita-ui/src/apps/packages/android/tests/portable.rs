//! Verified UI routes for Windows/Linux personal copies.
use super::*;
use crate::MouseButtons;

const WIN: &[u8] = include_bytes!("../../../../../../orbita-compat/tests/examples/hello.exe");
const LINUX: &[u8] = include_bytes!("../../../../../../orbita-compat/tests/examples/hello.elf");
const DOWNLOAD: &str = "/home/user/Загрузки/hello.exe";
const INSTALLED: &str = "/home/user/Portable/hello.exe";

#[test]
fn profile_copy_and_removal_require_separate_focused_confirmation() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    cx.sys.write_file(DOWNLOAD, WIN).unwrap();
    assert!(app.route(DOWNLOAD, cx.sys));
    app.poll(&mut cx);
    app.event(&mut cx, Event::ManageConsole);
    assert!(matches!(app.page, Page::Console(compat::Panel::Review(_))));
    cx.ui.now += 1.;
    app.event(&mut cx, Event::ApplyConsole);
    assert!(cx.sys.compat_catalog().unwrap().is_empty());
    app.event(&mut cx, Event::ManageConsole);
    assert!(matches!(app.page, Page::Console(compat::Panel::Confirm(_))));
    assert!(!app.replace_review(SOURCE, cx.sys));
    app.event(&mut cx, Event::ApplyConsole);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::RunConsole);
    app.event(&mut cx, Event::Confirm);
    cx.focused = false;
    app.event(&mut cx, Event::ApplyConsole);
    assert!(cx.sys.compat_catalog().unwrap().is_empty());
    assert!(matches!(app.page, Page::Console(compat::Panel::Confirm(_))));
    cx.focused = true;
    app.event(&mut cx, Event::Back);
    assert!(matches!(app.page, Page::Console(compat::Panel::Review(_))));
    cx.ui.now += 1.;
    app.event(&mut cx, Event::ManageConsole);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::ApplyConsole);
    assert!(
        matches!(&app.page, Page::PcList(items) if items[0].installed && items[0].path == INSTALLED && items.iter().any(|x| !x.installed && x.path == DOWNLOAD))
    );
    assert_eq!(cx.sys.read_file(INSTALLED).unwrap(), WIN);
    assert_eq!(cx.sys.compat_catalog().unwrap(), ["hello.exe"]);
    cx.sys
        .write_file(DOWNLOAD, b"edited after install")
        .unwrap();
    app.event(&mut cx, Event::Select(INSTALLED.into()));
    app.poll(&mut cx);
    assert!(
        matches!(&app.page, Page::Console(compat::Panel::Review(program)) if program.change().unwrap().removing())
    );
    cx.ui.now += 1.;
    app.event(&mut cx, Event::RunConsole);
    app.poll(&mut cx);
    assert!(matches!(&app.page, Page::Console(compat::Panel::Done(out)) if out.output.code == 27));
    app.event(&mut cx, Event::Back);
    app.event(&mut cx, Event::Select(INSTALLED.into()));
    app.poll(&mut cx);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::ManageConsole);
    app.event(&mut cx, Event::ApplyConsole);
    assert_eq!(cx.sys.compat_catalog().unwrap(), ["hello.exe"]);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::ApplyConsole);
    assert!(cx.sys.compat_catalog().unwrap().is_empty());
    assert_eq!(cx.sys.read_file(DOWNLOAD).unwrap(), b"edited after install");
}

#[test]
fn a_changed_source_cannot_be_saved_from_a_pending_review() {
    let mut d = setup();
    let mut requests = Vec::new();
    let mut cx = context(&mut d, &mut requests);
    let mut app = Android::default();
    cx.sys.write_file(DOWNLOAD, WIN).unwrap();
    assert!(app.route(DOWNLOAD, cx.sys));
    app.poll(&mut cx);
    cx.ui.now += 1.;
    app.event(&mut cx, Event::ManageConsole);
    cx.sys.write_file(DOWNLOAD, LINUX).unwrap();
    cx.ui.now += 1.;
    app.event(&mut cx, Event::ApplyConsole);
    assert!(matches!(app.page, Page::Console(compat::Panel::Failed(_))));
    assert!(cx.sys.compat_catalog().unwrap().is_empty());
}

#[test]
fn profile_management_controls_work_on_both_narrow_and_wide_screens() {
    for (width, file, bytes) in [(320, "/home/user/program.elf", LINUX), (640, DOWNLOAD, WIN)] {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut app = Android::default();
        cx.sys.write_file(file, bytes).unwrap();
        assert!(app.route(file, cx.sys));
        app.poll(&mut cx);
        for (stage, x, y) in [
            (0, width as f32 - 72., 36.),
            (1, width as f32 * 0.5 + 70., 344.),
        ] {
            let mut count = 0;
            for (i, down) in [0, 1, 0, 0, 1, 0].into_iter().enumerate() {
                cx.ui.begin(&FrameInput {
                    width,
                    height: 500,
                    time: 2. + stage as f64 + i as f64 * 0.1,
                    scale: 1.,
                    mouse: Some(Vec2::new(x, y)),
                    buttons: MouseButtons(down),
                    ..Default::default()
                });
                let screen = cx.ui.screen();
                cx.ui.layer(1, screen);
                let Page::Console(panel) = &mut app.page else {
                    panic!("expected portable review")
                };
                if let Some(action) =
                    panel.ui(&mut cx, screen, &mut app.scroll, app.sequence, i >= 3)
                {
                    assert_eq!(i, 5);
                    count += 1;
                    let event = match (stage, action) {
                        (0, compat::Action::Manage) => Event::ManageConsole,
                        (1, compat::Action::Apply) => Event::ApplyConsole,
                        _ => panic!("wrong button"),
                    };
                    app.event(&mut cx, event);
                }
                cx.ui.end();
            }
            assert_eq!(count, 1, "width {width} stage {stage}");
        }
        assert_eq!(cx.sys.compat_catalog().unwrap().len(), 1);
        assert!(matches!(app.page, Page::PcList(_)));
    }
}
