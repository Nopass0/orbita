//! Only the selected foreground program can receive a single stdin transfer.
use super::*;
use crate::MouseButtons;
use compat::{InputAction, Panel};

const LINUX: &[u8] = include_bytes!("../../../../../../orbita-compat/tests/examples/hello.elf");
const WINDOWS: &[u8] = include_bytes!("../../../../../../orbita-compat/tests/examples/hello.exe");
const DIALOG: &[u8] = include_bytes!("../../../../../../orbita-compat/tests/examples/window.exe");
const SOURCE_FILE: &str = "/home/user/utility.exe";
const DATA: &str = "/home/user/!input.txt";

fn open(app: &mut Android, cx: &mut AppCx, bytes: &[u8]) {
    cx.sys.write_file(SOURCE_FILE, bytes).unwrap();
    cx.sys.write_file(DATA, b"chosen").unwrap();
    assert!(app.route(SOURCE_FILE, cx.sys));
    app.poll(cx);
    assert!(matches!(app.page, Page::Console(Panel::Review(_))));
    cx.ui.now += 1.;
}

fn tap(app: &mut Android, cx: &mut AppCx, width: u32, x: f32, y: f32) {
    let mut count = 0;
    for down in [0, 1, 0] {
        cx.ui.begin(&FrameInput {
            width,
            height: 500,
            scale: 1.,
            time: cx.ui.now + 0.1,
            mouse: Some(Vec2::new(x, y)),
            buttons: MouseButtons(down),
            ..Default::default()
        });
        let screen = cx.ui.screen();
        cx.ui.layer(1, screen);
        let Page::Console(panel) = &mut app.page else {
            panic!("missing console")
        };
        let armed = cx.ui.now >= app.armed_at;
        if let Some(action) = panel.ui(cx, screen, &mut app.scroll, app.sequence, armed) {
            count += 1;
            let compat::Action::Input(input) = action else {
                panic!("expected an input control")
            };
            app.event(cx, Event::InputConsole(input));
        }
        cx.ui.end();
    }
    assert_eq!(count, 1);
    app.event(cx, Event::RunConsole);
    assert!(!matches!(app.page, Page::Console(Panel::Running(_))));
    cx.ui.now += 1.;
}

fn choose(app: &mut Android, cx: &mut AppCx, width: u32) {
    let style = cx.ui.views.packages;
    tap(
        app,
        cx,
        width,
        width as f32 - 28.,
        500. - style.control - 33.,
    );
    assert!(matches!(app.page, Page::Console(Panel::Input(_))));
    assert!(!app.replace_review(SOURCE_FILE, cx.sys));
    app.event(cx, Event::InputConsole(InputAction::Use(99)));
    assert!(matches!(app.page, Page::Console(Panel::Input(_))));
    tap(
        app,
        cx,
        width,
        120.,
        style.control + style.gap + style.input_row * 0.5,
    );
    assert!(matches!(app.page, Page::Console(Panel::Review(_))));
}

#[test]
fn picker_and_run_are_independent_and_edit_never_reuses_a_previous_file() {
    for (width, bytes, code) in [(320, LINUX, 23), (640, WINDOWS, 27)] {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut app = Android::default();
        open(&mut app, &mut cx, bytes);
        choose(&mut app, &mut cx, width);
        app.event(&mut cx, Event::RunConsole);
        assert!(matches!(app.page, Page::Console(Panel::Running(_))));
        app.poll(&mut cx);
        assert!(matches!(&app.page, Page::Console(Panel::Done(out)) if out.output.code == code));
        assert!(cx.ui.clipboard.text().is_empty());
        cx.ui.now += 1.;
        app.event(&mut cx, Event::EditConsole);
        cx.sys.write_file(DATA, b"updated").unwrap();
        cx.ui.now += 1.;
        app.event(&mut cx, Event::RunConsole);
        assert!(matches!(app.page, Page::Console(Panel::Running(_))));
    }
}

#[test]
fn replacing_either_file_or_revoking_on_lock_cannot_send_the_changed_bytes() {
    for reason in [0, 1, 2] {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut p = Packages::default();
        open(&mut p.android, &mut cx, WINDOWS);
        choose(&mut p.android, &mut cx, 640);
        cx.focused = false;
        p.android.event(&mut cx, Event::RunConsole);
        assert!(matches!(p.android.page, Page::Console(Panel::Review(_))));
        cx.focused = true;
        match reason {
            0 => cx.sys.write_file(DATA, b"secret").unwrap(),
            1 => cx.sys.write_file(SOURCE_FILE, LINUX).unwrap(),
            _ => p.revoke_drop(),
        }
        p.android.event(&mut cx, Event::RunConsole);
        assert!(matches!(p.android.page, Page::Console(Panel::Failed(_))));
        assert!(cx.ui.clipboard.text().is_empty());
    }
}

#[test]
fn picker_cancel_preserves_the_previous_binding_but_reset_discards_it() {
    for reset in [false, true] {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut app = Android::default();
        open(&mut app, &mut cx, LINUX);
        choose(&mut app, &mut cx, 320);
        app.event(&mut cx, Event::InputConsole(InputAction::Open));
        cx.ui.now += 1.;
        let event = if reset {
            Event::InputConsole(InputAction::Clear)
        } else {
            Event::Back
        };
        app.event(&mut cx, event);
        cx.sys.write_file(DATA, b"changed").unwrap();
        cx.ui.now += 1.;
        app.event(&mut cx, Event::RunConsole);
        assert_eq!(matches!(app.page, Page::Console(Panel::Running(_))), reset);
        assert_eq!(matches!(app.page, Page::Console(Panel::Failed(_))), !reset);
    }
}

#[test]
fn input_controls_cannot_be_invoked_on_an_unfocused_review_or_a_win32_dialog() {
    for (focused, program) in [(true, DIALOG), (false, LINUX)] {
        let mut d = setup();
        let mut requests = Vec::new();
        let mut cx = context(&mut d, &mut requests);
        let mut app = Android::default();
        open(&mut app, &mut cx, program);
        cx.focused = focused;
        app.event(&mut cx, Event::InputConsole(InputAction::Open));
        assert!(matches!(app.page, Page::Console(Panel::Review(_))));
    }
}
