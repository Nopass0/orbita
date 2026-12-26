//! End-to-end page key routing, including suspended script workers.
use super::*;
use crate::input::{Key, KeyEvent, Modifiers};

fn send(
    t: &mut Tab,
    sys: &mut Broker,
    ui: &mut Ui,
    key: Key,
    mods: Modifiers,
    active: bool,
    held: bool,
) {
    let input = FrameInput {
        time: ui.now + 0.07,
        width: 390,
        height: 750,
        scale: 1.,
        // Alt has already been released when this frame starts.
        mods: Modifiers { alt: false, ..mods },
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
    ui.keys_taken = held;
    t.ui(
        &mut AppCx {
            ui,
            sys,
            settings: &mut Settings::default(),
            stats: &Stats::default(),
            requests: &mut Vec::new(),
            focused: active,
            wid: 12,
        },
        Rect::new(0., 0., 390., 750.),
    );
    ui.end();
    drain(t, sys);
    frame(t, sys, ui, 390, None, false);
    drain(t, sys);
}

fn press(t: &mut Tab, sys: &mut Broker, ui: &mut Ui, key: Key, shift: bool) {
    send(
        t,
        sys,
        ui,
        key,
        Modifiers {
            shift,
            ..Default::default()
        },
        true,
        false,
    );
}
fn focused(t: &Tab) -> &str {
    t.forms
        .focus
        .map(|i| t.document.tree.nodes[i].get("id"))
        .unwrap_or("")
}

#[test]
fn tab_order_ignores_hidden_disabled_and_inert_nodes_reveals_links_and_edits_fields() {
    let mut t = start(
        r#"<style>input,select,button{display:block;height:36px}</style>
    <form action="/search">
      <button type=button disabled>ignore</button><div inert><input id=skip></div>
      <button style="display:none">hidden</button><input type="hidden">
      <input type=checkbox id=units name=maritime checked>
      <input type=text id=query name=station tabindex=1>
      <button type=button tabindex=-1>Skip</button>
      <select id=mode name=mode><option>Auto</option><option>Marine</option></select>
      <input id=range type=range min=10 max=20 step=2 value=14 name=level>
      <div style="height:1100px"></div>
      <a id=details href='#footer'>Details</a>
      <button id=send type=submit>Search</button><p id=footer>Foot</p>
    </form>"#,
    );
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    ui.touch = true;
    ui.look.animations = false;
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    assert_eq!(focused(&t), "");
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    assert_eq!(focused(&t), "query");
    frame_with_text(&mut t, &mut sys, &mut ui, 390, None, false, "SEA");
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    assert_eq!(focused(&t), "units");
    press(&mut t, &mut sys, &mut ui, Key::Space, false);
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    assert_eq!(focused(&t), "mode");
    press(&mut t, &mut sys, &mut ui, Key::Down, false);
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    assert_eq!(focused(&t), "range");
    press(&mut t, &mut sys, &mut ui, Key::Right, false);
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    assert_eq!(focused(&t), "details");
    assert!(
        t.scroll >= 450. && t.visible_scroll == t.scroll,
        "{} {}",
        t.scroll,
        t.visible_scroll
    );
    press(&mut t, &mut sys, &mut ui, Key::Tab, true);
    assert_eq!(focused(&t), "range");
    let top = t
        .layout
        .position(&t.document, t.forms.focus.unwrap())
        .unwrap();
    assert!(
        t.scroll == t.visible_scroll && top >= t.scroll && top - t.scroll < 40.,
        "range top={top} scroll={} visible={}",
        t.scroll,
        t.visible_scroll
    );
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    assert_eq!(focused(&t), "send");
    press(&mut t, &mut sys, &mut ui, Key::Enter, false);
    assert_eq!(
        sys.requests.first().map(String::as_str),
        Some("https://example.test/search?station=SEA&mode=Marine&level=16")
    );
}
#[test]
fn shadow_keyboard_prevention_jumps_and_mobile_text_preserve_focused_identity() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let mut t = start(
        r#"<title>Waiting</title><main id=app></main><script>
    document.addEventListener('DOMContentLoaded',()=>{
        const host=document.querySelector('main'),root=host.attachShadow({mode:'closed'});
        root.innerHTML='<button id="toggle" type="button">OK</button><input id="field"><input type="password" id="pin">';
        const b=root.firstChild,input=root.querySelector('#field');
        const ok=v=>{if(!v)throw Error('event leak')};
        let block=true, hits=0, keys=0;
        document.addEventListener('keydown',e=>{
            ok(!e.ctrlKey && !e.altKey && !e.metaKey && e.isTrusted && e.composed);
            if(e.key!=="Tab")ok(e.target===host&&!e.composedPath().includes(b));
            keys++;
        });
        b.addEventListener('keydown',e=>{
            ok(e instanceof KeyboardEvent && e.target===b && e.keyCode!==0);
            if(block && e.key==='Enter'){ok(e.cancelable);e.preventDefault();block=false;}
        });
        b.addEventListener('click',()=>{document.title='click '+(++hits)+' keys '+keys});
        input.addEventListener('input',()=>{ok(document.activeElement===host && root.activeElement===input);document.title=input.value+' '+keys});
        document.title=matchMedia('(prefers-reduced-motion: reduce)').matches?'reduced':'motion';
    });</script>"#,
    );
    let mut ui = Ui::new();
    let mut sys = Broker::default();
    ui.touch = true;
    ui.look.animations = false;
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    drain(&mut t, &mut sys);
    assert_eq!(t.document.title, "reduced");
    frame(&mut t, &mut sys, &mut ui, 390, None, false);
    send(
        &mut t,
        &mut sys,
        &mut ui,
        Key::Tab,
        Default::default(),
        false,
        false,
    );
    send(
        &mut t,
        &mut sys,
        &mut ui,
        Key::Tab,
        Default::default(),
        true,
        true,
    );
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    assert_eq!(focused(&t), "toggle");
    press(&mut t, &mut sys, &mut ui, Key::Enter, false);
    assert_eq!(t.document.title, "reduced");
    press(&mut t, &mut sys, &mut ui, Key::Enter, false);
    assert_eq!(t.document.title, "click 1 keys 3");
    assert_eq!(focused(&t), "toggle");
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    assert_eq!(focused(&t), "field");
    for (text, expected) in [("Ю", "Ю 4"), ("г", "Юг 4")] {
        frame_with_text(&mut t, &mut sys, &mut ui, 390, None, false, text);
        drain(&mut t, &mut sys);
        assert_eq!(t.document.title, expected);
        assert_eq!(focused(&t), "field");
    }
    press(&mut t, &mut sys, &mut ui, Key::Tab, false);
    assert_eq!(focused(&t), "pin");
    press(&mut t, &mut sys, &mut ui, Key::Char('a'), false);
    press(&mut t, &mut sys, &mut ui, Key::Tab, true);
    send(
        &mut t,
        &mut sys,
        &mut ui,
        Key::Char('a'),
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
        true,
        false,
    );
    frame_with_text(&mut t, &mut sys, &mut ui, 390, None, false, "Порт");
    drain(&mut t, &mut sys);
    assert_eq!(t.document.title, "Порт 6");
    assert_eq!(t.session.fault, None);
    assert_eq!(t.session.errors, 0);
    assert!(sys.requests.is_empty());
}

#[test]
fn focus_without_scrolling_moves_keyboard_to_a_distant_tab_panel() {
    let _slot = JS_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    for prevent in [true, false] {
        let html = alloc::format!(
            r##"<button id=start>Show files</button><div style="height:1200px"></div>
               <section id=files tabindex="-1">Release files</section>
               <script>
               document.querySelector("button").addEventListener("click", () => {{
                   history.pushState(null, "", "#files");
                   document.getElementById("files").focus({{preventScroll: {prevent}}});
               }});
               </script>"##
        );
        let mut tab = start(&html);
        let mut ui = Ui::new();
        ui.touch = true;
        let mut sys = Broker::default();
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        drain(&mut tab, &mut sys);
        frame(&mut tab, &mut sys, &mut ui, 390, None, false);
        let point = button(&tab, &ui, "start").center();
        click(&mut tab, &mut sys, &mut ui, 390, point);
        drain(&mut tab, &mut sys);
        for _ in 0..3 {
            frame(&mut tab, &mut sys, &mut ui, 390, None, false);
            drain(&mut tab, &mut sys);
        }
        assert_eq!(tab.session.fault, None);
        assert_eq!(tab.session.errors, 0);
        assert!(tab.url().ends_with("#files"));
        assert_eq!(focused(&tab), "files");
        assert_eq!(tab.scroll == 0., prevent, "scroll={}", tab.scroll);
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        send(&mut tab, &mut sys, &mut ui, Key::Left, alt, true, true);
        assert!(tab.url().ends_with("#files"), "shell kept the shortcut");
        send(&mut tab, &mut sys, &mut ui, Key::Left, alt, true, false);
        assert!(!tab.url().ends_with("#files"), "Back after releasing Alt");
        send(&mut tab, &mut sys, &mut ui, Key::Right, alt, true, false);
        assert!(tab.url().ends_with("#files"), "Forward after releasing Alt");
        assert!(sys.requests.is_empty());
        assert_eq!(tab.session.errors, 0);
        assert_eq!(tab.session.fault, None);
    }
}
