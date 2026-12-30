//! Route through Desktop to cover shortcut precedence and tab lifetime.
use super::*;
use crate::{FrameInput, KeyEvent, Modifiers, apps::App, system::ShellPort};

fn terminal(d: &Desktop) -> &TerminalApp {
    let App::Terminal(t) = &d.windows[0].app else {
        panic!("expected a terminal")
    };
    t
}

fn desktop() -> Desktop {
    let mut d = Desktop::new(alloc::boxed::Box::new(ShellPort::demo("test", "gpu")));
    d.settings.look.animations = false;
    d.open(AppKind::Terminal, None);
    for _ in 0..3 {
        press(&mut d, None, "", false, false);
    }
    d
}

fn press(d: &mut Desktop, key: Option<Key>, text: &str, ctrl: bool, shift: bool) {
    let mods = Modifiers {
        ctrl,
        shift,
        ..Default::default()
    };
    d.frame(&FrameInput {
        width: 980,
        height: 704,
        scale: 1.,
        time: d.ui.now + 0.2,
        text: text.into(),
        keys: key
            .into_iter()
            .map(|key| KeyEvent {
                key,
                down: true,
                mods,
            })
            .collect(),
        mods,
        ..Default::default()
    });
}

fn shortcut(d: &mut Desktop, key: Key) {
    press(d, Some(key), "", true, false);
}
fn command(d: &mut Desktop, text: &str) {
    press(d, Some(Key::Enter), text, false, false);
}

#[test]
fn guide_shortcuts_preserve_the_current_draft_and_page_per_tab() {
    let mut d = desktop();
    let page = |d: &Desktop| {
        let session = terminal(d);
        assert!(session.guide.is_some());
        session
            .lines
            .iter()
            .rev()
            .find(|l| l.tone == Tone::Heading)
            .unwrap()
            .text
            .clone()
    };
    let next = |d: &mut Desktop, key: Key| {
        let mods = Modifiers {
            alt: true,
            ..Default::default()
        };
        d.frame(&FrameInput {
            width: 980,
            height: 704,
            scale: 1.,
            time: d.ui.now + 0.2,
            keys: alloc::vec![KeyEvent { key, mods, down: true }],
            mods,
            ..Default::default()
        });
    };
    press(&mut d, None, "echo черновик", false, false);
    press(&mut d, Some(Key::F(1)), "", false, false);
    let start = page(&d);
    assert!(start.contains("1/"));
    next(&mut d, Key::Right);
    let second = page(&d);
    assert!(second.contains("2/"));
    assert_eq!(terminal(&d).input.text, "echo черновик");
    shortcut(&mut d, Key::Char('t'));
    assert!(terminal(&d).guide.is_none());
    command(&mut d, "help fetch");
    assert!(page(&d).contains("1/1"));
    assert!(terminal(&d).lines.iter().any(|l| l.text.starts_with("fetch save")));
    shortcut(&mut d, Key::Tab);
    assert_eq!(page(&d), second);
    next(&mut d, Key::Left);
    assert_eq!(page(&d), start);
    press(&mut d, Some(Key::Escape), "", false, false);
    assert!(terminal(&d).guide.is_none());
    assert_eq!(terminal(&d).input.text, "echo черновик");
    assert_eq!(terminal(&d).history.listing("").matches("help").count(), 1);
}

#[test]
fn closing_a_workspace_terminal_preserves_the_launching_shell() {
    let mut d = desktop();
    let parent = d.focused;
    let child = d.mount_workspace(9, "terminal", None).unwrap();
    press(&mut d, None, "", false, false);
    assert_eq!(d.focused, Some(child));
    shortcut(&mut d, Key::Char('w'));
    press(&mut d, None, "", false, false);
    assert_eq!(d.focused, parent);
    assert!(!d.windows.iter().any(|w| w.id == child && !w.closing));
}

#[test]
fn closing_a_child_window_does_not_replay_ctrl_w_on_the_terminal() {
    let mut d = desktop();
    let term = d.focused;
    press(&mut d, None, "echo pending", false, false);
    d.open(AppKind::Calculator, None);
    shortcut(&mut d, Key::Char('w'));
    press(&mut d, None, "", false, false);
    assert_eq!(d.focused, term);
    assert!(!d.windows[0].closing);
    assert_eq!(terminal(&d).input.text, "echo pending");
}

#[test]
fn switch_and_close_tabs_without_touching_other_cwd_history_or_draft() {
    let mut d = desktop();
    command(&mut d, "cd /home");
    press(&mut d, None, "echo тест", false, false);
    shortcut(&mut d, Key::Char('t'));
    assert_eq!(terminal(&d).directory(), "/home");
    assert!(terminal(&d).input.text.is_empty());
    command(&mut d, "cd /");
    command(&mut d, "pwd");
    assert_eq!(terminal(&d).lines.last().unwrap().text, "/");
    shortcut(&mut d, Key::Tab);
    assert_eq!(terminal(&d).input.text, "echo тест");
    press(&mut d, Some(Key::Up), "", false, false);
    assert_eq!(terminal(&d).input.text, "cd /home");
    press(&mut d, Some(Key::Down), "", false, false);
    press(&mut d, Some(Key::Tab), "", true, true);
    command(&mut d, "exit");
    assert_eq!(terminal(&d).sessions.len(), 1);
    assert_eq!(terminal(&d).input.text, "echo тест");
    assert_eq!(terminal(&d).directory(), "/home");
    shortcut(&mut d, Key::Char('t'));
    shortcut(&mut d, Key::Char('w'));
    assert_eq!(d.windows.len(), 1);
    assert!(!d.windows[0].closing);
    assert_eq!(terminal(&d).input.text, "echo тест");
    press(&mut d, Some(Key::Char('n')), "", true, true);
    assert_eq!(d.windows.len(), 2);
    assert!(matches!(&d.windows[1].app,App::Terminal(t) if t.directory()=="/home"));
}

#[test]
fn finding_and_copying_unicode_from_output_never_executes_the_draft() {
    let mut d = desktop();
    command(&mut d, "echo Первая Строка");
    press(&mut d, None, "echo второй", false, false);
    let count = terminal(&d).lines.len();
    press(&mut d, Some(Key::Char('f')), "", true, true);
    press(&mut d, None, "строка", false, false);
    assert_eq!(terminal(&d).find.hits.len(), 2);
    assert_eq!(terminal(&d).find.pos, 1);
    press(&mut d, Some(Key::Enter), "", false, false);
    assert_eq!(terminal(&d).find.pos, 0);
    press(&mut d, Some(Key::F(3)), "", false, true);
    assert_eq!(terminal(&d).find.pos, 1);
    press(&mut d, Some(Key::Char('c')), "", true, true);
    assert_eq!(d.ui.clipboard.text(), "Строка");
    shortcut(&mut d, Key::Char('='));
    assert_eq!(terminal(&d).zoom, 10);
    press(&mut d, Some(Key::Escape), "", false, false);
    assert!(!terminal(&d).find.open);
    assert_eq!(terminal(&d).lines.len(), count);
    assert_eq!(terminal(&d).input.text, "echo второй");
    command(&mut d, "");
    assert_eq!(terminal(&d).lines.last().unwrap().text, "второй");
}

#[test]
fn extremely_long_output_has_a_utf8_byte_budget() {
    let mut session = TerminalApp::new(&mut ShellPort::demo("test", "gpu"));
    session.lines.push(Line {
        text: "😀я".repeat(180_000),
        tone: Tone::Normal,
        cwd: String::new(),
    });
    session.trim_scrollback();
    assert_eq!(session.lines.len(), 1);
    assert!(session.lines[0].text.len() <= 1024 * 1024);
    assert!(session.lines[0].text.ends_with("😀я"));
    assert!(session.lines[0].text.starts_with('…'));
    assert_eq!(short_path("/home/username"), "/home/username");
}

#[test]
fn schema_rejects_unregistered_keys_and_retains_state_on_live_reload() {
    let html = include_str!("../../../../../assets/apps/terminal/v1/layout.html");
    let css = include_str!("../../../../../assets/apps/terminal/v1/style.css");
    assert!(design::Design::parse(&html.replace("paste", "run"), css).is_err());
    assert!(design::Design::parse(html, &css.replace("bar;", "bad;")).is_err());
    let mut d = desktop();
    shortcut(&mut d, Key::Char('t'));
    press(&mut d, None, "draft", false, false);
    let v = design::Design::parse(
        html,
        &css.replace("bar;", "block;")
            .replace("header;", "separate;"),
    )
    .unwrap();
    d.ui.views.terminal = v;
    press(&mut d, None, "", false, false);
    assert_eq!(d.ui.views.terminal.cursor, 1);
    assert_eq!(terminal(&d).sessions.len(), 2);
    assert_eq!(terminal(&d).input.text, "draft");
}


#[test]
fn java_in_terminal_uses_the_current_tab_and_preserves_shell_redirection() {
    let mut d = desktop();
    let jar = include_bytes!("../../../../orbita-jvm/tests/examples/orbit.jar");
    d.sys.write_file("/home/user/orbit.jar", jar).unwrap();
    command(&mut d, "java -jar orbit.jar 20");
    press(&mut d, None, "", false, false);
    assert!(terminal(&d).lines.iter().any(|line| line.text == "F(20) = 6765"));
    command(&mut d, "java -jar orbit.jar 12 > answer");
    assert_eq!(d.sys.read_file("/home/user/answer").unwrap(), b"F(12) = 144\n");
    command(&mut d, "java -jar orbit.jar bad");
    press(&mut d, None, "", false, false);
    assert!(terminal(&d).lines.iter().any(|line| line.tone == Tone::Error));
}

#[test]
fn java_ctrl_c_cancels_the_originating_tab_before_worker_dispatch() {
    let mut d = desktop();
    let jar = include_bytes!("../../../../orbita-jvm/tests/examples/orbit.jar");
    d.sys.write_file("/home/user/orbit.jar", jar).unwrap();
    {
        let App::Terminal(t) = &mut d.windows[0].app else { panic!() };
        assert!(t.begin_program(d.sys.as_mut(), d.settings.language, "java -jar orbit.jar 20"));
        assert!(t.program.is_some());
    }
    shortcut(&mut d, Key::Char('c'));
    assert!(terminal(&d).program.is_none());
    assert!(!terminal(&d).lines.iter().any(|line| line.text == "F(20) = 6765"));
    assert_eq!(d.sys.exec("echo $?").lines, ["130"]);
}


#[test]
fn compat_two_interactive_formats_and_program_exit_status() {
    let mut d = desktop();
    for (name, bytes, expected, status) in [
        ("hello.orbimg", &include_bytes!("../../../../../assets/test-kit/hello.orbimg")[..], "Hello from Linux", "23"),
        ("hello.exe", &include_bytes!("../../../../orbita-compat/tests/examples/hello.exe")[..], "Hello from Windows", "27"),
    ] {
        d.sys.write_file(&format!("/home/user/{name}"), bytes).unwrap();
        command(&mut d, &format!("compat run {name}"));
        press(&mut d, None, "", false, false);
        assert!(terminal(&d).lines.iter().any(|line| line.text == expected));
        assert_eq!(d.sys.exec("echo $?").lines, [status]);
    }
}

#[test]
fn compat_ctrl_c_cancels_before_worker_dispatch() {
    let mut d = desktop();
    let exe = include_bytes!("../../../../orbita-compat/tests/examples/hello.exe");
    d.sys.write_file("/home/user/hello.exe", exe).unwrap();
    {
        let App::Terminal(t) = &mut d.windows[0].app else { panic!() };
        assert!(t.begin_program(d.sys.as_mut(), d.settings.language, "compat run hello.exe"));
        assert!(t.program.is_some());
    }
    shortcut(&mut d, Key::Char('c'));
    assert!(terminal(&d).program.is_none());
    assert!(!terminal(&d).lines.iter().any(|line| line.text == "Hello from Windows"));
    assert_eq!(d.sys.exec("echo $?").lines, ["130"]);
}

#[test]
fn compat_redirect_belongs_to_the_open_tab_and_is_cancelled_before_close_animation() {
    let mut d = desktop();
    let exe = include_bytes!("../../../../orbita-compat/tests/examples/hello.exe");
    d.sys.write_file("/home/user/hello.exe", exe).unwrap();
    command(&mut d,"compat run hello.exe > result");
    press(&mut d,None,"",false,false);
    assert_eq!(d.sys.read_file("/home/user/result").unwrap(),b"Hello from Windows\r\n");
    assert_eq!(d.sys.exec("echo $?").lines,["27"]);
    let line="compat run hello.exe > cancelled";
    for cancel in [true,false] {
        let App::Terminal(t) = &mut d.windows[0].app else {panic!()};
        assert!(t.begin_program(d.sys.as_mut(),d.settings.language,line));
        assert!(t.program.is_some());
        if cancel {
            shortcut(&mut d,Key::Char('c'));
        } else {
            d.settings.look.animations=true;
            d.close(d.windows[0].id);
            assert!(d.windows[0].closing);
            assert!(terminal(&d).program.is_none());
        }
        press(&mut d,None,"",false,false);
        assert!(d.sys.read_file("/home/user/cancelled").is_err());
    }
}

#[test]
fn script_question_waits_for_a_physical_reply_in_the_originating_tab() {
    for key in [Key::Enter, Key::Escape, Key::F(8)] {
        let mut d = desktop();
        d.sys.write_file("/ask", b"if yad --question --no-markup --default-cancel --text=Continue?; then\necho yes > /answer\nelse\necho no > /answer\nfi\n").unwrap();
        command(&mut d, "sh /ask");
        assert!(terminal(&d).awaiting_answer());
        assert!(terminal(&d).lines.iter().any(|row| row.text.contains("Continue?") && row.tone == Tone::Normal));
        press(&mut d, None, "y", false, false);
        assert!(d.sys.read_file("/answer").is_err());
        assert!(terminal(&d).awaiting_answer());
        press(&mut d, None, "", false, false);
        press(&mut d, Some(key), "", false, false);
        if key == Key::F(8) {
            assert!(terminal(&d).awaiting_answer());
            d.frame(&FrameInput {
                width: 980,
                height: 704,
                scale: 1.,
                time: d.ui.now + 0.2,
                keys: alloc::vec![KeyEvent { key, down: false, mods: Modifiers::default() }],
                ..Default::default()
            });
        }
        assert!(!terminal(&d).awaiting_answer());
        let expected = if key == Key::F(8) { "yes" } else { "no" };
        assert_eq!(d.sys.read_file("/answer").unwrap(), expected.as_bytes());
    }
}

#[test]
fn closing_a_tab_discards_a_pending_script_without_executing_either_branch() {
    let mut d = desktop();
    d.sys.write_file("/ask", b"if yad --question --no-markup --default-cancel --text=Continue?; then\necho yes > /answer\nelse\necho no > /answer\nfi\n").unwrap();
    shortcut(&mut d, Key::Char('t'));
    command(&mut d, "sh /ask");
    assert!(terminal(&d).awaiting_answer());
    shortcut(&mut d, Key::Char('w'));
    assert!(!terminal(&d).awaiting_answer());
    assert!(d.sys.read_file("/answer").is_err());
}

#[test]
fn switching_tabs_breaks_a_pending_press() {
    let mut d = desktop();
    command(
        &mut d,
        "yad --question --no-markup --default-cancel --text=Continue?",
    );
    assert!(terminal(&d).awaiting_answer());
    press(&mut d, None, "", false, false);
    press(&mut d, Some(Key::F(8)), "", false, false);
    shortcut(&mut d, Key::Char('t'));
    assert!(!terminal(&d).awaiting_answer());
    shortcut(&mut d, Key::Char('w'));
    assert!(terminal(&d).awaiting_answer());
    d.frame(&FrameInput {
        width: 980,
        height: 704,
        scale: 1.,
        time: d.ui.now + 0.2,
        keys: alloc::vec![KeyEvent {
            key: Key::F(8),
            down: false,
            mods: Modifiers::default()
        }],
        ..Default::default()
    });
    assert!(terminal(&d).awaiting_answer());
    press(&mut d, Some(Key::Escape), "", false, false);
    assert!(!terminal(&d).awaiting_answer());
}
