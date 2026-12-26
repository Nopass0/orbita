//! A link can create a new document only in response to a real action.
//! The original document, unsaved data and private state must survive.
mod context;
use super::super::tabs::links::Destination;
use super::*;
use crate::{
    apps::{AppKind, Request},
    input::Modifiers,
};

fn follow(t: Tab, sys: &mut Broker, ui: &mut Ui, focused: bool) -> (BrowserApp, Vec<Request>) {
    let mut app = BrowserApp::new(None, sys);
    app.tabs[0] = t;
    let mut requests = Vec::new();
    app.follow_child(&mut AppCx {
        ui,
        sys,
        settings: &mut Settings::default(),
        stats: &Stats::default(),
        requests: &mut requests,
        focused,
        wid: 12,
    });
    (app, requests)
}

#[test]
fn popup_requires_native_activation_and_only_opens_one_same_origin_tab() {
    let _slot = JS_SLOT.lock().unwrap();
    for width in [390, 1024] {
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = width < 500;
        ui.look.animations = false;
        let mut t = start(
            r#"
          <style>button{display:block;width:168px;height:48px}</style>
          <button id='blocked' onclick="window.open('https://elsewhere.example/remote');window.open('file:///note');window.open('orbita:history');">Blocked</button>
          <button id='open' onclick="window.open('/answer#sample');window.open('/other');document.title=String(opener===null)">New tab</button>
          <script>
            window.open('/unsolicited');
            document.querySelector('#open').click();
            document.title='ready';
          </script>"#,
        );
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        drain(&mut t, &mut sys);
        assert!(t.child.is_none());
        assert_eq!(t.document.title, "ready", "{:?}", t.session.fault);
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        let p = button(&t, &ui, "blocked").center();
        click(&mut t, &mut sys, &mut ui, width, p);
        drain(&mut t, &mut sys);
        assert!(t.child.is_none());
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        let p = button(&t, &ui, "open").center();
        click(&mut t, &mut sys, &mut ui, width, p);
        drain(&mut t, &mut sys);
        assert!(t.child.is_some(), "{:?}", t.session.fault);
        assert_eq!(t.document.title, "true");
        let (app, requests) = follow(t, &mut sys, &mut ui, true);
        assert_eq!((app.tabs.len(), app.active), (2, 1));
        assert_eq!(app.tabs[0].url(), BASE);
        assert_eq!(app.tabs[1].url(), "https://example.test/answer#sample");
        assert!(requests.is_empty());
        assert_eq!(sys.requests, ["https://example.test/answer"]);
    }
}

#[test]
fn background_and_hidden_documents_cannot_open_children() {
    let mut sys = Broker::default();
    let mut ui = Ui::new();
    let mut t = start("<p>document</p>");
    for target in [
        "orbita:history",
        "servo:https://elsewhere.test/",
        "file:///home/test",
        "/home/user",
        "data:text/html,hello",
        "http://example.test/",
    ] {
        assert!(!t.child(target.into(), Destination::Window));
    }
    t.session.hidden = true;
    assert!(!t.child(BASE.into(), Destination::Foreground));
    t.session.hidden = false;
    assert!(t.child(BASE.into(), Destination::Foreground));
    assert!(!t.child(BASE.into(), Destination::Foreground));
    let (app, requests) = follow(t, &mut sys, &mut ui, false);
    assert_eq!(app.tabs.len(), 1);
    assert!(requests.is_empty() && sys.requests.is_empty());
    assert!(app.tabs[0].child.is_none());
}

fn point(
    t: &mut Tab,
    sys: &mut Broker,
    ui: &mut Ui,
    position: Vec2,
    modifier: Modifiers,
    button: u8,
) {
    for buttons in [button, 0] {
        let input = FrameInput {
            time: ui.now + 0.1,
            width: 980,
            height: 750,
            scale: 1.,
            mouse: Some(position),
            buttons: MouseButtons(buttons),
            mods: modifier,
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
            Rect::new(0., 0., 980., 750.),
        );
        ui.end();
        drain(t, sys);
    }
}

#[test]
fn modified_left_and_middle_click_keep_the_opener_and_respect_cancellation() {
    let _slot = JS_SLOT.lock().unwrap();
    for (button_code, ctrl, shift, private, expected) in [
        (
            MouseButtons::LEFT,
            false,
            false,
            false,
            Destination::Foreground,
        ),
        (
            MouseButtons::LEFT,
            true,
            false,
            false,
            Destination::Background,
        ),
        (
            MouseButtons::LEFT,
            true,
            true,
            false,
            Destination::Foreground,
        ),
        (
            MouseButtons::MIDDLE,
            false,
            false,
            false,
            Destination::Background,
        ),
        (
            MouseButtons::MIDDLE,
            false,
            true,
            false,
            Destination::Foreground,
        ),
        (MouseButtons::LEFT, false, true, false, Destination::Window),
        (
            MouseButtons::LEFT,
            false,
            true,
            true,
            Destination::Foreground,
        ),
    ] {
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.look.animations = false;
        let mut t = start(
            r#"
          <style>a{display:block;width:195px;height:55px}</style>
          <a href="/cancel" target="_blank" id="cancel">Cancel</a>
          <a href="/answer" target="_blank" id="open">Launch</a>
          <script>
            function handle(e){
              document.title=[e.type,e.button,+e.ctrlKey,+e.shiftKey].join(' ');
              if(e.target.id==='cancel') e.preventDefault();
            }
            document.addEventListener('click',handle);
            document.addEventListener('auxclick',handle);
          </script>"#,
        );
        t.private = private;
        frame(&mut t, &mut sys, &mut ui, 980, None, false);
        drain(&mut t, &mut sys);
        let mods = Modifiers {
            ctrl,
            shift,
            ..Default::default()
        };
        frame(&mut t, &mut sys, &mut ui, 980, None, false);
        let cancel = button(&t, &ui, "cancel").center();
        point(&mut t, &mut sys, &mut ui, cancel, mods, button_code);
        assert!(t.child.is_none() && sys.requests.is_empty());
        let pressed = if button_code == MouseButtons::LEFT {
            "click 0"
        } else {
            "auxclick 1"
        };
        assert_eq!(
            t.document.title,
            alloc::format!("{pressed} {} {}", u8::from(ctrl), u8::from(shift))
        );
        frame(&mut t, &mut sys, &mut ui, 980, None, false);
        let p = button(&t, &ui, "open").center();
        point(&mut t, &mut sys, &mut ui, p, mods, button_code);
        assert!(t.child.is_some());
        let (app, requests) = follow(t, &mut sys, &mut ui, true);
        assert_eq!(app.tabs[0].url(), BASE);
        if expected == Destination::Window {
            assert!(
                matches!(requests.as_slice(),[Request::Open(AppKind::Browser,Some(target))] if target=="https://example.test/answer")
            );
            assert_eq!(app.tabs.len(), 1);
            assert!(sys.requests.is_empty());
        } else {
            assert!(requests.is_empty());
            assert_eq!(app.tabs.len(), 2);
            assert_eq!(app.active, usize::from(expected == Destination::Foreground));
            assert_eq!(app.tabs[1].private, private);
            assert_eq!(sys.requests, ["https://example.test/answer"]);
        }
    }
}

#[test]
fn picture_in_picture_resolves_on_host_ack_and_keeps_the_movie_paused() {
    let _slot = JS_SLOT.lock().unwrap();
    for width in [390, 1024] {
        let mut sys = Broker::default();
        let mut ui = Ui::new();
        ui.touch = width < 500;
        ui.look.animations = false;
        let mut t = start(
            r#"
          <style>video{display:block;width:200px;height:120px}button{display:block;width:195px;height:55px}</style>
          <video id="film" src="/test.mov" controls></video>
          <button id="raise">Raise</button><button id="lower">Lower</button>
          <script>
            const film=document.querySelector('#film');
            let trace='';
            film.addEventListener('loadedmetadata',()=>{
                film.requestPictureInPicture().catch(e=>document.title=e.name);
            });
            film.addEventListener('enterpictureinpicture',e=>{
                if(e.pictureInPictureWindow instanceof PictureInPictureWindow) trace+='entered ';
            });
            film.addEventListener('leavepictureinpicture',()=>{trace+='left '});
            document.querySelector('#raise').addEventListener('click',async()=>{
                try{
                    const w=await film.requestPictureInPicture();
                    document.title=trace+String(w.width>0 && w.height>0 &&
                      document.pictureInPictureEnabled && document.pictureInPictureElement===film);
                }catch(e){document.title=e.name}
            });
            document.querySelector('#lower').addEventListener('click',async()=>{
                await document.exitPictureInPicture();
                document.title=trace+String(document.pictureInPictureElement===null);
            });
          </script>"#,
        );
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        drain(&mut t, &mut sys);
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        drain(&mut t, &mut sys);
        assert!(t.pip_node().is_none());
        assert_eq!(t.document.title, "NotAllowedError", "{:?}", t.session.fault);
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        let p = button(&t, &ui, "raise").center();
        click(&mut t, &mut sys, &mut ui, width, p);
        drain(&mut t, &mut sys);
        assert_eq!(t.document.title, "entered true", "{:?}", t.session.fault);
        let (key, w, h) = t.pip_node().unwrap();
        assert!(w > 0 && h > 0);
        let Some(resources::Surface::Movie(clip)) = t.resources.surfaces.get(&key) else {
            panic!()
        };
        assert!(clip.muted() && !clip.playing());
        frame(&mut t, &mut sys, &mut ui, width, None, false);
        let p = button(&t, &ui, "lower").center();
        click(&mut t, &mut sys, &mut ui, width, p);
        drain(&mut t, &mut sys);
        assert!(t.pip_node().is_none());
        assert_eq!(
            t.document.title, "entered left true",
            "{:?}",
            t.session.fault
        );
        assert_eq!(sys.requests, ["https://example.test/test.mov"]);
    }
}
