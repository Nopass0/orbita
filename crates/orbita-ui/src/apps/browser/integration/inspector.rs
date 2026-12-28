//! Trusted actions must neither click through nor reset the document.
use super::*;
use crate::input::{Key, KeyEvent, Modifiers};

fn press(t: &mut Tab, sys: &mut Broker, ui: &mut Ui, width: u32, key: Key, chord: bool) {
    let mods = Modifiers {
        ctrl: chord,
        shift: chord && !matches!(key, Key::F(10) | Key::Char('l')),
        ..Default::default()
    };
    let input = FrameInput {
        time: ui.now + 0.08,
        width,
        height: 750,
        scale: 1.,
        // Simulate a quick chord between repaints.
        mods: Modifiers::default(),
        keys: vec![
            KeyEvent {
                key,
                down: true,
                mods,
            },
            KeyEvent {
                key,
                down: false,
                mods,
            },
        ],
        ..Default::default()
    };
    ui.begin(&input);
    t.ui(
        &mut AppCx {
            ui,
            sys,
            settings: &mut Settings::default(),
            stats: &Stats::default(),
            requests: &mut Vec::new(),
            focused: true,
            wid: 12,
        },
        Rect::new(0., 0., width as f32, 750.),
    );
    ui.end();
    drain(t, sys);
    frame(t, sys, ui, width, None, false);
    drain(t, sys);
}

#[test]
fn inspector_on_a_fresh_tab_keeps_the_first_request_but_has_no_page_realm() {
    let _slot = JS_SLOT.lock().unwrap();
    for width in [390, 1024] {
        let mut tab = Tab::blank(44);
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.look.animations = false;
        ui.touch = width < 500;
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        press(&mut tab, &mut sys, &mut ui, width, Key::F(12), false);
        assert!(tab.inspector.is_some());
        for shortcut in ['j', 'c', 'm', 'y', 'e'] {
            press(&mut tab, &mut sys, &mut ui, width, Key::Char(shortcut), true);
            assert!(tab.inspector.is_some());
            assert!(ui.focus.is_none());
            assert_eq!(tab.url(), location::HOME);
            assert!(!tab.session.enabled);
            assert!(sys.script_origins.is_empty());
            assert!(sys.requests.is_empty());
            assert!(tab.resources.network.rows.is_empty());
        }
        press(&mut tab, &mut sys, &mut ui, width, Key::Escape, false);
        assert!(tab.inspector.is_none());
        press(&mut tab, &mut sys, &mut ui, width, Key::Char('e'), true);
        assert!(tab.inspector.is_some());
        tab.prefs.scripts = false;
        tab.prefs.record = false;
        press(&mut tab, &mut sys, &mut ui, width, Key::Char('l'), true);
        let address_focus = ui.focus.expect("Ctrl+L must focus the address");
        tab.address = crate::ui::TextEdit::new(BASE);
        press(&mut tab, &mut sys, &mut ui, width, Key::Enter, false);
        let table_focus = ui.focus.expect("first Network table takes focus after Enter");
        assert_ne!(table_focus, address_focus);
        press(&mut tab, &mut sys, &mut ui, width, Key::F(6), false);
        assert_eq!(ui.focus, Some(table_focus));
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        assert_eq!(sys.requests.first().map(String::as_str), Some(BASE));
        assert!(tab.inspector.is_some());
        assert!(tab.resources.network.rows.iter().any(|row| row.url == BASE));
        tab.navigate(location::HOME, &mut sys);
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        assert!(tab.inspector.is_some());
        assert!(tab.resources.network.rows.is_empty());
        assert!(tab.session.console.rows.is_empty());
        press(&mut tab, &mut sys, &mut ui, width, Key::F(12), false);
        assert!(tab.inspector.is_none());
    }
}

#[test]
fn inspector_pick_does_not_click_the_page_and_console_uses_the_live_realm() {
    let _slot = JS_SLOT.lock().unwrap();
    for width in [390, 1024] {
        let mut tab = start(
            r#"
        <style>body{margin:0} button {display:block;width:172px;height:64px;color:#345678}</style>
        <button id='element' onclick="document.title='unwanted'">Tap</button>
        <script>
          var launches=(globalThis.launches||0)+1;
          document.title='ready';
          const entry={a:4,get secret(){throw Error('do not call')}};
          console.log("record",entry);
          console.warn("warning");
          fetch('/observed/click').then(()=>console.info("received"));
        </script>"#,
        );
        let mut ui = Ui::new();
        ui.touch = width < 500;
        ui.look.animations = false;
        let mut sys = Broker::default();
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        drain(&mut tab, &mut sys);
        assert_eq!(tab.document.title, "ready");
        assert!(
            tab.session
                .console
                .rows
                .iter()
                .any(|line| line.level == 0 && line.text.contains("secret: Getter"))
        );
        assert!(
            tab.session
                .console
                .rows
                .iter()
                .any(|line| line.level == 3 && line.text == "warning")
        );
        assert!(
            tab.session
                .console
                .rows
                .iter()
                .any(|line| line.level == 1 && line.text == "received")
        );
        let request = tab.resources.network.rows.back().unwrap();
        assert_eq!(
            (request.verb, request.kind, request.status, request.bytes),
            ("GET", "Fetch", 200, 2)
        );
        let available = tab.document.view;
        press(&mut tab, &mut sys, &mut ui, width, Key::Char('c'), true);
        assert!(tab.inspector.is_some());
        if width < 500 {
            assert!(tab.document.view.height < available.height);
        } else {
            assert!(tab.document.view.width < available.width);
        }
        let p = button(&tab, &ui, "element").center();
        click(&mut tab, &mut sys, &mut ui, width, p);
        drain(&mut tab, &mut sys);
        assert_eq!(tab.document.title, "ready");
        press(&mut tab, &mut sys, &mut ui, width, Key::Char('j'), true);
        frame_with_text(
            &mut tab,
            &mut sys,
            &mut ui,
            width,
            None,
            false,
            "document.title=$0.id+' '+launches; 4+3",
        );
        press(&mut tab, &mut sys, &mut ui, width, Key::Enter, false);
        assert_eq!(
            tab.document.title, "element 1",
            "{:?}, {}",
            tab.session.fault, width
        );
        assert!(
            tab.session
                .console
                .rows
                .iter()
                .any(|line| line.level == 5 && line.text == "7")
        );
        press(&mut tab, &mut sys, &mut ui, width, Key::F(12), false);
        assert!(tab.inspector.is_none());
        assert_eq!(tab.document.view.width, available.width);
        assert_eq!(tab.document.view.height, available.height);
        click(&mut tab, &mut sys, &mut ui, width, p);
        drain(&mut tab, &mut sys);
        assert_eq!(tab.document.title, "unwanted");
        tab.navigate("orbita:home", &mut sys);
        assert!(tab.session.console.rows.is_empty() && tab.resources.network.rows.is_empty());
    }
}

#[test]
fn inspector_only_evaluates_when_scripting_is_allowed_and_drops_pending_actions() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut sys = Broker::default();
    let mut tab = start("<p>Hello</p>");
    assert!(!tab.session.enabled);
    assert!(tab.session.evaluate("document.title=String(2**6)", None));
    drain(&mut tab, &mut sys);
    assert_eq!(tab.document.title, "64");
    assert!(tab.session.evaluate("document.title='stale'", None));
    tab.navigate("orbita:home", &mut sys);
    drain(&mut tab, &mut sys);
    assert!(tab.document.title.is_empty());
    tab.prefs.scripts = false;
    tab.accept(b"<p>Read only</p>".to_vec(), "text/html")
        .unwrap();
    assert!(!tab.session.evaluate("document.title='forbidden'", None));
    assert!(!tab.session.enabled);
}

#[test]
fn sources_reload_step_break_and_resume_an_external_script_in_both_layouts() {
    let _slot = JS_SLOT.lock().unwrap();
    for width in [390, 1024] {
        let mut tab = start("<script>document.title='before'</script>");
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = width < 500;
        ui.look.animations = false;
        frame(&mut tab, &mut sys, &mut ui, width, None, false);
        drain(&mut tab, &mut sys);
        assert!(tab.session.recording.is_none());
        press(&mut tab, &mut sys, &mut ui, width, Key::Char('y'), true);
        assert_eq!(tab.document.title, "before");
        assert!(sys.requests.is_empty());
        press(&mut tab, &mut sys, &mut ui, width, Key::F(8), false);
        let at = |line| Some(orbita_js::Point { source: 1, line });
        assert_eq!(
            tab.session.paused_at(),
            at(2),
            "{:?} {:?}",
            sys.requests,
            tab.session.fault
        );
        assert_eq!(
            tab.session.recording.as_ref().unwrap().programs[0]
                .text
                .as_ref(),
            JS
        );
        assert!(!tab.session.evaluate("document.title='bad'", None));
        let workers = sys.workers;
        for _ in 0..30 {
            assert!(!tab.poll(&mut sys));
        }
        assert_eq!(workers, sys.workers);
        press(&mut tab, &mut sys, &mut ui, width, Key::F(10), true);
        assert_eq!(tab.session.paused_at(), at(3));
        press(&mut tab, &mut sys, &mut ui, width, Key::Down, false);
        press(&mut tab, &mut sys, &mut ui, width, Key::Down, false);
        press(&mut tab, &mut sys, &mut ui, width, Key::F(9), false);
        assert_eq!(
            tab.session
                .recording
                .as_ref()
                .unwrap()
                .controls
                .points()
                .next(),
            at(5)
        );
        assert!(!sys.requests.iter().any(|u| u.ends_with("/temperature")));
        press(&mut tab, &mut sys, &mut ui, width, Key::F(8), false);
        assert_eq!(tab.session.paused_at(), at(5));
        assert_eq!(tab.session.trace().unwrap().frames[0].line, 5);
        press(&mut tab, &mut sys, &mut ui, width, Key::F(7), false);
        press(&mut tab, &mut sys, &mut ui, width, Key::Down, false);
        press(&mut tab, &mut sys, &mut ui, width, Key::Escape, false);
        assert_eq!(tab.session.paused_at(), at(5));
        assert!(tab.inspector.is_some());
        assert_ne!(tab.document.title, "Ready 6");
        press(&mut tab, &mut sys, &mut ui, width, Key::F(12), false);
        assert!(tab.session.paused_at().is_none() && tab.session.recording.is_none());
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.document.title, "Ready 6");
        assert_eq!(
            sys.requests
                .iter()
                .filter(|u| u.ends_with("/temperature"))
                .count(),
            1
        );
        assert_eq!(
            sys.requests
                .iter()
                .filter(|u| u.ends_with("/lesson"))
                .count(),
            1
        );
    }
}

#[test]
fn source_debugger_does_not_replay_after_navigation_or_pause_an_unrelated_page() {
    let _slot = JS_SLOT.lock().unwrap();
    let mut tab = start("<script>debugger;fetch('/temperature');</script>");
    let mut sys = Broker::default();
    tab.session.recording = Some(script::Recording::reload(BASE, None, false));
    drain(&mut tab, &mut sys);
    assert!(tab.session.paused_at().is_some());
    tab.navigate("orbita:home", &mut sys);
    drain(&mut tab, &mut sys);
    assert!(tab.session.paused_at().is_none() && tab.session.recording.is_none());
    assert!(sys.requests.is_empty());

    let mut tab = start("<script>debugger;document.title='done';</script>");
    tab.session.recording = Some(script::Recording::reload(
        "https://example.test/other",
        None,
        true,
    ));
    drain(&mut tab, &mut sys);
    assert!(tab.session.paused_at().is_none() && tab.session.recording.is_none());
    assert_eq!(tab.document.title, "done");
}
