//! Trusted actions must neither click through nor reset the document.
use super::*;
use crate::input::{Key, KeyEvent, Modifiers};

fn press(t: &mut Tab, sys: &mut Broker, ui: &mut Ui, width: u32, key: Key, chord: bool) {
    let mods = Modifiers {
        ctrl: chord,
        shift: chord,
        ..Default::default()
    };
    let input = FrameInput {
        time: ui.now + 0.08,
        width,
        height: 750,
        scale: 1.,
        mods,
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
