use super::*;
use crate::{FrameInput, MouseButtons, Vec2, ui::Ui};

const HTML: &str = r#"<p id="name" data-menu="tools">Name</p>
<button id="more" data-popup="tools">More</button>
<button id="ok" accesskey="Escape">OK</button>
<menu id="tools">
  <button id="add" icon="i-plus" data-en="Add">Добавить</button>
  <button id="skip" data-action="ok">Hidden</button>
  <button id="sub" data-action="subtract">− 100</button>
</menu>"#;
const CSS: &str = r#"#tools { width: 180px; }
#skip { display: none; }
#sub { icon: i-minus; color: var(--danger); }
menu button { icon-color: var(--accent-text); }"#;
const ACTIONS: &[&str] = &["ok", "subtract", "add"];

fn make() -> (NativeView, Ui) {
    let mut ui = Ui::new();
    ui.look.animations = false;
    (NativeView::parse(&packet(HTML, CSS, ACTIONS)).unwrap(), ui)
}

fn step(view: &mut NativeView, ui: &mut Ui, x: f32, y: f32, button: u8, keys: &[Key]) {
    let keys = keys.iter().map(|&key| {
        let mut k = down(key);
        k.mods.shift = key == Key::F(10);
        k
    }).collect();
    ui.begin(&FrameInput {
        width: 320, height: 180, scale: 1., time: ui.now + 0.1,
        mouse: Some(Vec2::new(x, y)), buttons: MouseButtons(button), keys, ..Default::default()
    });
    ui.route_popup_keyboard();
    let body = ui.screen();
    let mut sys = crate::system::NullSystem;
    let mut cx = AppCx {
        ui, sys: &mut sys, focused: true, wid: 42,
        requests: &mut Vec::new(), settings: &mut Default::default(), stats: &Default::default(),
    };
    if view.resources.panel {
        view.draw_titlebar(&mut cx, Rect::new(0., 0., 320., 40.));
        view.draw_panel(&mut cx, Rect::new(0., 40., 320., 140.));
    } else {
        view.draw(&mut cx, body);
    }
    ui.draw_popup();
    ui.end();
}

#[test]
fn one_media_node_accepts_registered_shortcuts_and_its_menu_without_a_tab_stop() {
    let html = r#"<video id="media" data-menu="tools" data-action="images.toggle" accesskey="Space">
<menu id="tools">
  <button id="zoom" data-action="images.in">+</button>
</menu>"#;
    let css = ":root { padding: 0px; gap: 0px; }\n#media { height: 1px; object-fit: contain; }";
    let mut view = NativeView::parse(&packet(html, css, PHOTO_ACTIONS)).unwrap();
    let mut ui = Ui::new();
    ui.look.animations = false;
    let image = Arc::new(BitmapWallpaper::from_rgb24(16, 9, &[128; 16 * 9 * 3]).unwrap());
    assert!(view.present_frame(image));
    assert_eq!(view.intrinsic_media_size(), Some((16, 9)));
    step(&mut view, &mut ui, 12., 12., 0, &[Key::Space]);
    assert_eq!(view.take_action(), Some(1));
    assert_eq!(view.focused, None);
    step(&mut view, &mut ui, 12., 12., 0, &[Key::F(10)]);
    assert_eq!(ui.popup.as_ref().unwrap().items.len(), 1);
    step(&mut view, &mut ui, 12., 12., 0, &[Key::Down, Key::Enter]);
    assert_eq!(view.take_action(), Some(2));
    assert_eq!(view.take_action(), None);

    let duplication = r#"<button id="zoom2" data-action="images.out" accesskey="Space">-</button>"#;
    for invalid in [
        html.replace("images.toggle", "unregistered"),
        html.replace(" data-action=\"images.toggle\"", ""),
        html.replace("Space", "Unknown"),
        html.replace("video", "progress"),
        alloc::format!("{html}\n{duplication}"),
        alloc::format!("{duplication}\n{html}"),
    ] {
        assert!(!view.replace_design(&invalid, css), "{invalid}");
    }
    step(&mut view, &mut ui, 12., 12., 0, &[Key::Space]);
    assert_eq!(view.take_action(), Some(1));
}

#[test]
fn menu_buttons_are_typed_scoped_and_outside_layout() {
    let (mut view, mut ui) = make();
    step(&mut view, &mut ui, 280., 30., MouseButtons::RIGHT, &[]);
    let popup = ui.popup.as_ref().unwrap();
    assert_eq!(popup.min_w, 180.);
    assert_eq!(popup.items.len(), 2);
    assert_eq!(popup.items[0].icon, Some(crate::icons::Icon::IPlus));
    assert_eq!(popup.items[1].icon, Some(crate::icons::Icon::IMinus));
    assert_eq!(popup.items[1].color, Some(ui.theme.danger));
    assert_eq!(popup.items[1].icon_color, Some(ui.theme.accent_text));
    assert_eq!(view.content_h, 164.);
    assert_eq!(view.take_action(), None);
    // The popup has shifted left from the pointer at the right edge.
    for button in [0, MouseButtons::LEFT, 0, 0] {
        step(&mut view, &mut ui, 166., 86., button, &[]);
    }
    assert!(ui.popup.is_none());
    let mut mailbox = crate::view_updates::Mailbox::default();
    mailbox.poll_timed(true, Some(0.1), || view.take_action());
    assert_eq!(orbita_abi::view_action::decode(mailbox.take(120).unwrap()), Some((1, None)));
    assert_eq!(view.take_action(), None);
}

#[test]
fn keyboard_focus_wraps_rows_skips_disabled_and_escape_never_triggers_underlying_key() {
    let (mut view, mut ui) = make();
    step(&mut view, &mut ui, 0., 0., 0, &[Key::Tab, Key::F(10)]);
    assert!(ui.popup.is_some());
    step(&mut view, &mut ui, 0., 0., 0, &[Key::Escape]);
    assert!(ui.popup.is_none());
    assert_eq!(view.take_action(), None);
    assert_eq!(view.focused, Some(0));
    view.enabled("add", false);
    step(&mut view, &mut ui, 0., 0., 0, &[Key::Tab, Key::Space]);
    assert!(ui.popup.as_ref().unwrap().items[0].disabled);
    step(&mut view, &mut ui, 0., 0., 0, &[Key::Down, Key::Up, Key::Enter]);
    assert_eq!(view.take_action(), Some(2));
    step(&mut view, &mut ui, 0., 0., 0, &[Key::Tab, Key::Tab]);
    assert_eq!(view.focused, Some(0));
}

#[test]
fn invalid_edit_preserves_menu_but_new_layout_cancels_pending_choice() {
    let (mut view, mut ui) = make();
    for b in [MouseButtons::LEFT, 0] {
        step(&mut view, &mut ui, 90., 80., b, &[]);
    }
    assert!(ui.popup.is_some());
    assert!(!view.replace_design(&HTML.replace("subtract", "unknown"), CSS));
    step(&mut view, &mut ui, 0., 0., 0, &[]);
    assert!(ui.popup.is_some());
    assert!(view.replace_design(&HTML.replace("subtract", "ok"), CSS));
    step(&mut view, &mut ui, 0., 0., 0, &[Key::Down, Key::Enter]);
    assert!(ui.popup.is_none());
    assert_eq!(view.take_action(), None);
}

#[test]
fn external_click_cancels_without_click_through_and_unmounted_windows_leave_no_popup() {
    let (mut view, mut ui) = make();
    step(&mut view, &mut ui, 24., 30., MouseButtons::RIGHT, &[]);
    for b in [0, MouseButtons::LEFT, 0] { step(&mut view, &mut ui, 270., 130., b, &[]); }
    assert!(ui.popup.is_none());
    assert_eq!(view.take_action(), None);
    step(&mut view, &mut ui, 24., 30., MouseButtons::RIGHT, &[]);
    assert!(ui.popup.is_some());
    ui.begin(&FrameInput { width: 320, height: 180, scale: 1., ..Default::default() });
    ui.draw_popup();
    assert!(ui.popup.is_none());
}

#[test]
fn hosted_titlebar_uses_the_same_popup_and_typed_action_queue() {
    #[derive(Debug, Copy, Clone, PartialEq)]
    enum Action { Zoom }
    let html = r#"<row id="titlebar">
      <slot id="address">
      <button id="more" data-popup="tools" icon="i-tune">Tools</button>
    </row>
    <slot id="workspace">
    <menu id="tools">
      <button id="zoom" icon="i-plus">Zoom in</button>
    </menu>"#;
    let mut panel = orbita_sdk::view::HostedWindow::<NativeView, _>::mount(
        html, "#more { width: 40px; }", &[("zoom", Action::Zoom)], &[], true,
    ).unwrap();
    let mut ui = Ui::new();
    for b in [MouseButtons::LEFT, 0] { step(&mut panel, &mut ui, 300., 18., b, &[]); }
    assert_eq!(panel.take(), None);
    assert!(ui.popup.is_some());
    step(&mut panel, &mut ui, 0., 0., 0, &[Key::Enter]);
    assert_eq!(panel.take(), Some(Action::Zoom));
    assert_eq!(panel.take(), None);

    // An inactive window only gains focus after both the titlebar and panel
    // have been drawn. The first right-click must still open its menu.
    ui.begin(&FrameInput {
        time: ui.now + 0.1, width: 320, height: 180, scale: 1.,
        mouse: Some(Vec2::new(300., 18.)), buttons: MouseButtons(MouseButtons::RIGHT),
        ..Default::default()
    });
    let mut sys = crate::system::NullSystem;
    let mut cx = AppCx {
        ui: &mut ui, sys: &mut sys, focused: false, wid: 42,
        requests: &mut Vec::new(), settings: &mut Default::default(), stats: &Default::default(),
    };
    panel.draw_titlebar(&mut cx, Rect::new(0., 0., 320., 40.));
    panel.draw_panel(&mut cx, Rect::new(0., 40., 320., 140.));
    ui.draw_popup();
    ui.end();
    assert!(ui.popup.is_some());
    step(&mut panel, &mut ui, 0., 0., 0, &[Key::Escape]);
    assert_eq!(panel.take(), None);
}

#[test]
fn meter_fills_remaining_height_and_eight_rows_fit_near_the_bottom_edge() {
    let mut html = String::from(r#"<p id="name">Name</p>
<meter id="chart" data-menu="tools" source="frames" data-watch="name">
<menu id="tools">
"#);
    for i in 0..8 {
        html.push_str(&alloc::format!("<button id=\"n{i}\" data-action=\"ok\">OK {i}</button>\n"));
    }
    html.push_str("</menu>");
    let mut view = NativeView::parse(&packet(&html, "#tools {width:420px;}", ACTIONS)).unwrap();
    let mut ui = Ui::new();
    step(&mut view, &mut ui, 250., 145., MouseButtons::RIGHT, &[]);
    assert_eq!(ui.popup.as_ref().unwrap().items.len(), 8);
    // The last row must be clickable even on a 320×180 logical viewport.
    for b in [0, MouseButtons::LEFT, 0, 0] { step(&mut view, &mut ui, 25., 155., b, &[]); }
    assert_eq!(view.take_action(), Some(1));
}

#[cfg(feature = "system")]
#[test]
fn packaged_template_uses_desktop_keyboard_routing_on_the_image() {
    use crate::{Desktop, apps::App};
    let view = with_image(
        include_str!("../../../../../../sdk/ui-template/ui/layout.html"),
        include_str!("../../../../../../sdk/ui-template/ui/style.css"),
        &["climb", "descend", "reset"], "alpine",
        include_bytes!("../../../../../../sdk/ui-template/assets/alpine.png"),
    );
    let mut desktop = Desktop::new(crate::system::DemoSystem::boxed());
    desktop.settings.look.animations = false;
    desktop.open_native("orbit-note");
    desktop.windows.last_mut().unwrap().app = App::Native(view);
    let mut open = down(Key::F(10));
    open.mods.shift = true;
    for (frame, keys) in [
        alloc::vec![down(Key::Tab)],
        alloc::vec![open],
        alloc::vec![down(Key::Down), down(Key::Enter)],
    ].into_iter().enumerate() {
        desktop.frame(&FrameInput {
            width: 1440, height: 900, scale: 1.5, time: 1. + frame as f64 * 0.1,
            keys, ..Default::default()
        });
        assert_eq!(desktop.ui.popup.is_some(), frame == 1);
    }
    let App::Native(view) = &mut desktop.windows.last_mut().unwrap().app else { panic!() };
    assert_eq!(view.focused, Some(0));
    assert_eq!(view.take_action(), Some(2));
    assert_eq!(view.take_action(), None);
}

#[test]
fn malformed_or_unbounded_menus_are_rejected() {
    let mut excessive = String::new();
    for i in 0..9 {
        excessive.push_str(&alloc::format!("<button id=\"n{i}\" data-action=\"ok\">OK</button>\n"));
    }
    for html in [
        HTML.replace("data-menu=\"tools\"", "data-menu=\"name\""),
        HTML.replace("data-popup=\"tools\"", "data-popup=\"tools\" data-action=\"add\""),
        HTML.replace("id=\"add\"", "id=\"add\" data-menu=\"tools\""),
        HTML.replace("id=\"add\"", "id=\"add\" accesskey=\"a\""),
        HTML.replace("i-plus", "unknown"),
        HTML.replace("subtract", "unknown"),
        HTML.replace("</menu>", ""),
        HTML.replace("</menu>", &alloc::format!("{excessive}</menu>")),
        HTML.replace("</menu>", "<menu id=\"empty\">\n</menu>\n</menu>"),
    ] {
        assert!(NativeView::parse(&packet(&html, "", ACTIONS)).is_none(), "{html}");
    }
    for css in ["#tools {width:421px;}", "menu {width:1px;}", "menu button {display:none;}"] {
        assert!(NativeView::parse(&packet(HTML, css, ACTIONS)).is_none());
    }
}
