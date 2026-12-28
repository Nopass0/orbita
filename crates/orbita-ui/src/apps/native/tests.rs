use super::*;
mod menus;

const PHOTO_ACTIONS: &[&str] = &[
    "images.toggle", "images.in", "images.out", "images.fit", "images.left",
    "images.right", "images.up", "images.down", "images.folder", "images.rotate",
];

fn put(packet: &mut Vec<u8>, s: &str) {
    packet.extend_from_slice(&(s.len() as u32).to_le_bytes());
    packet.extend_from_slice(s.as_bytes());
}

#[test]
fn fixed_window_flag_is_explicit_and_unknown_flags_are_rejected() {
    let old = packet("<p id=\"n\">0</p>", "", &[]);
    assert!(!NativeView::parse(&old).unwrap().fixed_size);
    let mut new = Vec::from(*b"OV02\x01");
    new.extend_from_slice(&old[4..]);
    assert!(NativeView::parse(&new).unwrap().fixed_size);
    new[4] = 3;
    assert!(NativeView::parse(&new).is_none());
}

fn packet(layout: &str, css: &str, actions: &[&str]) -> Vec<u8> {
    let mut p = Vec::from(*b"OV01");
    put(&mut p, "Test");
    put(&mut p, layout);
    put(&mut p, css);
    p.push(actions.len() as u8);
    for a in actions { put(&mut p, a); }
    p
}

fn frame(view: &mut NativeView, ui: &mut crate::ui::Ui, input: crate::FrameInput) {
    focused_frame(view, ui, input, true);
}

fn focused_frame(view: &mut NativeView, ui: &mut crate::ui::Ui, input: crate::FrameInput, focused: bool) {
    ui.begin(&crate::FrameInput {
        width: 320, height: 140, scale: 1., ..input
    });
    let body = ui.screen();
    let mut sys = crate::system::NullSystem;
    view.draw(&mut AppCx {
        ui, sys: &mut sys, focused, wid: 42,
        requests: &mut Vec::new(), settings: &mut Default::default(), stats: &Default::default(),
    }, body);
    ui.end();
}

#[test]
fn frame_input_requires_an_explicit_unpadded_standalone_view() {
    const VIDEO: &str = "<video id=\"media\">";
    const CSS: &str = ":root { padding: 0px; gap: 0px; }\n#media { height: 140px; object-fit: contain; }";
    let interactive = |layout: &str, css: &str, actions: &[&str]| {
        let mut input = Vec::from(*b"OV02\x02");
        input.extend_from_slice(&packet(layout, css, actions)[4..]);
        NativeView::parse(&input)
    };
    let mut view = interactive(VIDEO, CSS, &[]).unwrap();
    assert!(!view.fixed_size && view.interactive_frame());
    for edit in [CSS.replace("contain", "cover"), CSS.replace("padding: 0px", "padding: 2px")] {
        assert!(interactive(VIDEO, &edit, &[]).is_none());
        assert!(!view.replace_design(VIDEO, &edit));
    }
    let extra = "<video id=\"media\">\n<p id=\"other\">Extra</p>";
    assert!(interactive(extra, CSS, &[]).is_none());
    assert!(!view.replace_design(extra, CSS));
    assert!(interactive(VIDEO, CSS, &["player.tap"]).is_none());
    assert!(interactive("<button id=\"other\">Extra</button>", "", &[]).is_none());
    assert!(view.replace_design(VIDEO, CSS) && view.nodes[0].frame_input);
    let mut old = NativeView::parse(&packet(VIDEO, CSS, &[])).unwrap();
    assert!(old.replace_design(VIDEO, CSS) && !old.interactive_frame());
    let mut ui = crate::ui::Ui::new();
    ui.look.animations = false;
    let mut click = |view: &mut NativeView, x, y, focused| {
        for buttons in [0, 1, 0] {
            focused_frame(view, &mut ui, crate::FrameInput {
                mouse: Some(crate::Vec2::new(x, y)), buttons: crate::MouseButtons(buttons),
                ..Default::default()
            }, focused);
        }
        let mut mailbox = crate::view_updates::Mailbox::default();
        mailbox.poll(true, || view.take_action());
        assert!(view.events.is_empty());
        mailbox.take(1)
    };
    assert_eq!(click(&mut view, 160., 70., true), None);
    let picture = Arc::new(BitmapWallpaper::from_rgb24(80, 40, &[0; 80 * 40 * 3]).unwrap());
    assert!(view.present_frame(picture.clone()) && old.present_frame(picture));
    assert_eq!(click(&mut old, 160., 70., true), None);
    assert_eq!(click(&mut view, 160., 70., false), None);
    // 2:1 source in 320x140 view. The two 20px pillarboxes are inert.
    for x in [0., 19., 300., 319.] { assert_eq!(click(&mut view, x, 75., true), None); }
    for (x, y, px, py) in [(21., 1., 0, 0), (160., 70., 40, 20), (299., 139., 79, 39)] {
        let raw = click(&mut view, x, y, true).unwrap();
        assert_eq!(orbita_abi::view_action::decode_frame_click(raw), Some((px, py)));
        assert!(orbita_abi::view_action::decode(raw).is_none());
    }
}

#[test]
fn shrinking_window_keeps_bottom_button_reachable() {
    let layout = "<p id=\"desc\">Long row</p>\n<button id=\"ok\">Ok</button>";
    let mut view = NativeView::parse(&packet(layout, "#desc { height: 100px; }", &["ok"])).unwrap();
    let mut ui = crate::ui::Ui::new();
    ui.look.animations = false;
    let mut input = crate::FrameInput { mouse: Some(crate::Vec2::new(80., 100.)), ..Default::default() };
    frame(&mut view, &mut ui, input.clone());
    input.wheel.y = 100.;
    frame(&mut view, &mut ui, input.clone());
    input.wheel.y = 0.;
    input.buttons = crate::MouseButtons(crate::MouseButtons::LEFT);
    frame(&mut view, &mut ui, input.clone());
    input.buttons = crate::MouseButtons::default();
    frame(&mut view, &mut ui, input);
    assert_eq!(view.take_action(), Some(1));
}

#[test]
fn label_transition_keeps_requesting_frames_until_finished() {
    let mut view = NativeView::parse(&packet(
        "<p id=\"total\">0</p>", "#total { transition-duration: 160ms; }", &[],
    )).unwrap();
    let mut ui = crate::ui::Ui::new();
    view.text("total", "1".into());
    for (time, expected) in [(1., true), (1.05, true), (1.2, false)] {
        frame(&mut view, &mut ui, crate::FrameInput { time, ..Default::default() });
        assert_eq!(ui.anims.take_active(), expected, "t={time}");
    }
}

const TINY_PNG: [u8; 69] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
    8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 218, 99, 248, 207,
    192, 0, 0, 3, 1, 1, 0, 247, 3, 65, 67, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[test]
fn handlers_must_be_registered_by_name_or_button_id() {
    for attrs in ["", " onclick=\"go()\"", " data-action=\"go\""] {
        let html = alloc::format!("<button id=\"go\"{attrs}>Go</button>");
        assert!(NativeView::parse(&packet(&html, "", &["go"])).is_some());
        assert!(NativeView::parse(&packet(&html, "", &["other"])).is_none());
    }
    assert!(NativeView::parse(&packet(r#"<button id="go" onclick="go(1)">Go</button>"#, "", &["go"])).is_none());
}

#[test]
fn only_registered_actions_and_bounded_styles_are_accepted() {
    let mut packet = Vec::from(*b"OV01");
    let mut put = |s: &str| {
        packet.extend_from_slice(&(s.len() as u32).to_le_bytes());
        packet.extend_from_slice(s.as_bytes());
    };
    put("Test");
    put(r#"<button id="go" data-action="run">Go</button>"#);
    put("#go { height: 40px; }");
    packet.push(0);
    assert!(NativeView::parse(&packet).is_none());
    packet.pop();
    packet.extend_from_slice(&[1, 3, 0, 0, 0, b'r', b'u', b'n']);
    let mut view = NativeView::parse(&packet).unwrap();
    view.text("go", "Next".into());
    assert_eq!(view.nodes[0].label, "Next");
    for i in 0..packet.len() { assert!(NativeView::parse(&packet[..i]).is_none()); }
    assert_eq!(unit("999px", "px", 240), None);
}

#[test]
fn dotted_action_names_are_accepted_for_registered_controls() {
    let view = NativeView::parse(&packet(
        "<button id=\"go\" data-action=\"calculator.submit\">=</button>",
        "",
        &["calculator.submit"],
    ))
    .unwrap();
    assert_eq!(view.nodes[0].action, Some(1));
    let rejected = NativeView::parse(&packet(
        "<button id=\"go\" data-action=\"calculator.submit\">=</button>",
        "",
        &["calculator submit"],
    ));
    assert!(rejected.is_none());
}

#[test]
fn row_container_groups_buttons() {
    let layout = "<row id=\"keys\">\n\
        <button id=\"one\" data-action=\"one\">1</button>\n\
        <button id=\"two\" data-action=\"two\">2</button>\n\
        </row>";
    let view = NativeView::parse(&packet(layout, "", &["one", "two"])).unwrap();
    assert_eq!(view.nodes.len(), 2);
    assert_eq!(view.nodes[0].id, "one");
    assert_eq!(view.nodes[0].action, Some(1));
    assert_eq!(view.nodes[0].row, Some(0));
    assert_eq!(view.nodes[1].id, "two");
    assert_eq!(view.nodes[1].action, Some(2));
    assert_eq!(view.nodes[1].row, Some(0));
}

#[test]
fn malformed_or_nested_rows_are_rejected() {
    let cases = [
        "<row id=\"r\">\n<button id=\"a\" data-action=\"x\">1</button>",
        "</row>\n<p id=\"a\">A</p>",
        "<row id=\"r\">\n<button id=\"a\" data-action=\"x\">1</button>\n</row>\n</row>",
        "<row id=\"r\">\n<row id=\"s\">\n<p id=\"a\">A</p>\n</row>\n</row>",
        "<row id=\"r\">\n<p id=\"a\">A</p>\n</row>\n<row id=\"r\">\n<p id=\"b\">B</p>\n</row>",
        "<row id=\"a\">\n<p id=\"a\">A</p>\n</row>",
    ];
    for layout in cases {
        assert!(NativeView::parse(&packet(layout, "", &["x"])).is_none(), "{layout}");
    }
}

#[test]
fn text_style_properties_are_parsed_and_bounded() {
    let view = NativeView::parse(&packet(
        "<p id=\"a\">A</p>",
        "#a { text-align: right; padding: 12px; font-family: mono; }",
        &[],
    )).unwrap();
    assert_eq!(view.nodes[0].align, 1.0);
    assert_eq!(view.nodes[0].padding, 12.0);
    assert!(view.nodes[0].mono);
    for (value, align) in [("left", 0.0), ("center", 0.5), ("right", 1.0)] {
        let css = alloc::format!("#a {{ text-align: {value}; }}");
        let v = NativeView::parse(&packet("<p id=\"a\">A</p>", &css, &[])).unwrap();
        assert_eq!(v.nodes[0].align, align);
    }
    let sans = NativeView::parse(&packet(
        "<p id=\"a\">A</p>", "#a { font-family: sans; padding: 64px; }", &[],
    )).unwrap();
    assert!(!sans.nodes[0].mono);
    assert_eq!(sans.nodes[0].padding, 64.0);
    let rejected = [
        "#a { text-align: justify; }",
        "#a { padding: 65px; }",
        "#a { padding: -1px; }",
        "#a { font-family: serif; }",
        "#a { unknown: 1px; }",
        "#missing { text-align: left; }",
    ];
    for css in rejected {
        assert!(NativeView::parse(&packet("<p id=\"a\">A</p>", css, &[])).is_none(), "{css}");
    }
}

#[test]
fn text_updates_label_changed_flag_and_skips_images() {
    let mut p = packet("<h1 id=\"title\">Calc</h1>\n<img id=\"pic\" src=\"p\">", "", &[]);
    put(&mut p, "p");
    p.extend_from_slice(&(TINY_PNG.len() as u32).to_le_bytes());
    p.extend_from_slice(&TINY_PNG);
    let mut view = NativeView::parse(&p).unwrap();
    assert!(!view.nodes[0].changed);
    view.text("title", "Calc".into());
    assert_eq!(view.nodes[0].label, "Calc");
    assert!(!view.nodes[0].changed);
    view.text("title", "Next".into());
    assert_eq!(view.nodes[0].label, "Next");
    assert!(view.nodes[0].changed);
    view.text("pic", "Changed".into());
    assert_eq!(view.nodes[1].label, "");
    assert!(!view.nodes[1].changed);
}

fn with_image(layout: &str, css: &str, actions: &[&str], name: &str, png: &[u8]) -> NativeView {
    let mut data = packet(layout, css, actions);
    put(&mut data, name);
    data.extend_from_slice(&(png.len() as u32).to_le_bytes());
    data.extend_from_slice(png);
    NativeView::parse(&data).unwrap()
}

#[test]
fn large_window_or_hidpi_keeps_image_visible() {
    let mut view = with_image(r#"<img id="pic" src="logo">"#, "#pic { height:208px; }", &[], "logo", &TINY_PNG);
    let mut ui = crate::ui::Ui::new();
    for (width, scale) in [(360, 1.), (700, 1.), (720, 2.)] {
        ui.begin(&crate::FrameInput { width, height: 800, scale, ..Default::default() });
        let body = ui.screen();
        view.draw(&mut AppCx {
            ui: &mut ui, sys: &mut crate::system::NullSystem, focused: true, wid: 42,
            requests: &mut Vec::new(), settings: &mut Default::default(), stats: &Default::default(),
        }, body);
        assert_eq!(ui.p.frame().previews.len(), 1, "width={width}, scale={scale}");
        ui.end();
    }
}

#[test]
fn opaque_native_window_no_longer_captures_the_background_when_settled() {
    use crate::{apps::{App, AppKind}, Desktop, FrameInput, gfx::Kind};
    let mut desktop = Desktop::new(alloc::boxed::Box::new(crate::system::NullSystem));
    let rect = Rect::new(120., 200., 360., 420.);
    let id = desktop.open_at(AppKind::Native, None, rect, false);
    let window = desktop.windows.iter_mut().find(|w| w.id == id).unwrap();
    let App::Native(view) = &mut window.app else { unreachable!() };
    *view = NativeView::parse(&packet("<p id=\"name\">Orbita</p>", ":root { background:var(--surface-base); }", &[])).unwrap();
    let mut input = FrameInput { width: 1280, height: 800, scale: 1., time: 1., ..Default::default() };
    let count = |desktop: &mut Desktop, input: &FrameInput| {
        desktop.frame(input).instances.iter()
            .filter(|i| i.params[0] == Kind::Backdrop as u32 as f32 && i.rect == [rect.x, rect.y, rect.w, rect.h])
            .count()
    };
    assert_eq!(count(&mut desktop, &input), 0);
    let App::Native(view) = &mut desktop.windows.iter_mut().find(|w| w.id == id).unwrap().app else { unreachable!() };
    assert!(view.replace_design("<p id=\"name\">Orbita</p>", ""));
    input.time = 2.;
    assert_eq!(count(&mut desktop, &input), 1);
}

#[test]
fn packaged_scenes_fit_default_window_and_register_each_action() {
    macro_rules! check {
        ($name:literal, $actions:expr, $labels:expr $(, $image:literal, $png:expr)? ) => {{
            let layout = include_str!(concat!("../../../../../", $name, "/ui/layout.html"));
            let css = include_str!(concat!("../../../../../", $name, "/ui/style.css"));
            let actions = $actions;
            #[allow(unused_mut)]
            let mut data = packet(layout, css, actions);
            $(
                put(&mut data, $image);
                data.extend_from_slice(&($png.len() as u32).to_le_bytes());
                data.extend_from_slice($png);
            )?
            let mut view = NativeView::parse(&data).expect($name);
            assert_eq!(view.title, "Test");
            assert_eq!(view.original_design(), (layout, css));
            view.layout(360.);
            assert!(view.content_h <= 420. - crate::shell::WINDOW_BAR_H, "{} {}", $name, view.content_h);
            for id in $labels {
                assert!(view.has_label(id), "{} {id}", $name);
            }
            for (idx, name) in actions.iter().enumerate() {
                let action = idx as u64 + 1;
                let button = view.nodes.iter().find(|n| n.action == Some(action)).expect(name);
                assert!(!button.rect.is_empty() || button.tag == "menuitem", "{} {name}", $name);
            }
            view
        }};
    }
    check!("examples/sdk-demos/about", &["about.refresh", "about.save"],
        ["system", "renderer", "cpu", "memory", "network", "status"], "logo",
        include_bytes!("../../../../../examples/sdk-demos/about/assets/logo.png"));
    let mut calculator = check!("apps/calculator", &[
        "calculator.clear", "calculator.backspace", "calculator.group.open", "calculator.group.close",
        "calculator.digit.7", "calculator.digit.8", "calculator.digit.9", "calculator.divide",
        "calculator.digit.4", "calculator.digit.5", "calculator.digit.6", "calculator.multiply",
        "calculator.digit.1", "calculator.digit.2", "calculator.digit.3", "calculator.subtract",
        "calculator.digit.0", "calculator.decimal.comma", "calculator.decimal.point", "calculator.add",
        "calculator.history.older", "calculator.history.newer", "calculator.copy", "calculator.submit",
        "calculator.mode", "calculator.fn1", "calculator.fn2", "calculator.fn3", "calculator.functions",
    ], ["expression", "result", "status"]);
    calculator.keyboard(&crate::FrameInput {
        text: "(3+4)*2".into(), keys: alloc::vec![down(Key::Enter)], ..Default::default()
    }, 374.);
    for code in [3, 15, 20, 9, 4, 12, 14, 24] { assert_eq!(calculator.take_action(), Some(code)); }
    assert_eq!(calculator.take_action(), None);
    assert!(calculator.paste_keys("1.0+2,0"));
    assert_eq!(calculator.events.iter().map(|e|e.word).collect::<Vec<_>>(), [13, 19, 17, 20, 14, 18, 17]);
    calculator.events.clear();
    let mut copy = down(Key::Char('c'));
    copy.mods.ctrl = true;
    calculator.keyboard(&crate::FrameInput {
        text: "=".into(), keys: alloc::vec![down(Key::Up), down(Key::Down), copy, down(Key::Escape)],
        ..Default::default()
    }, 374.);
    assert_eq!(calculator.events.iter().map(|e|e.word).collect::<Vec<_>>(), [24, 21, 22, 23, 1]);
    check!("examples/sdk-demos/monitor", &["monitor.refresh", "monitor.toggle", "monitor.save"],
        ["uptime", "cpu", "renderer", "memory", "network", "updates", "status", "key-toggle"]);
    let mut files = check!("examples/sdk-demos/files", &["files.home", "files.up", "files.root", "files.refresh",
        "files.entry.0", "files.entry.1", "files.entry.2", "files.entry.3",
        "files.entry.4", "files.entry.5", "files.entry.6", "files.entry.7", "files.previous", "files.next",
        "files.open", "files.explorer", "files.terminal"],
        ["path", "status", "preview", "page", "entry0", "entry1", "entry2", "entry3", "entry4", "entry5", "entry6", "entry7"]);
    files.keyboard(&crate::FrameInput { text: "]1[oet".into(), ..Default::default() }, 374.);
    for code in [14, 5, 13, 15, 16, 17] { assert_eq!(files.take_action(), Some(code)); }
    assert_eq!(files.take_action(), None);
    // A single click on the first toolbar button opens the full SDK view.
    let mut ui = crate::ui::Ui::new();
    for buttons in [0, 1, 0] {
        frame(&mut files, &mut ui, crate::FrameInput {
            mouse: Some(crate::Vec2::new(64., 31.)),
            buttons: crate::MouseButtons(buttons), ..Default::default()
        });
    }
    assert_eq!(files.take_action(), Some(16));
    assert_eq!(files.take_action(), None);
    check!("examples/sdk-demos/settings", &["night", "day", "dock", "bottom", "grid", "list", "white", "accent",
        "on", "off", "audio", "mute", "wall", "all", "language"], ["title"]);
    let photo = NativeView::parse(&packet(include_str!("../../../../../apps/images/ui/layout.html"),
        include_str!("../../../../../apps/images/ui/style.css"), PHOTO_ACTIONS)).unwrap();
    assert!(photo.accepts_frame());
    assert!(!photo.has_label("photo"));
    let mut error = NativeView::parse(&packet(include_str!("../../../../../apps/images/ui/error.html"),
        include_str!("../../../../../apps/images/ui/error.css"), &["images.folder", "close"])).unwrap();
    assert!(error.has_label("photo"));
    error.keyboard(&crate::FrameInput {
        text: "f".into(), keys: alloc::vec![down(Key::Enter)], ..Default::default()
    }, 400.);
    assert_eq!(error.events.iter().map(|e|e.word).collect::<Vec<_>>(), [1, 2]);
    check!("sdk/ui-template", &["climb", "descend", "reset"], ["altitude", "lower"],
        "alpine", include_bytes!("../../../../../sdk/ui-template/assets/alpine.png"));
}

#[test]
fn progress_clicks_reach_the_wait_mailbox_with_the_registered_action_and_fraction() {
    let bar = "<progress id=\"p\" data-action=\"video.seek\">";
    let css = ":root { padding: 20px; } #p { height: 20px; }";
    assert!(NativeView::parse(&packet(bar, css, &["other"])).is_none());
    let mut view = NativeView::parse(&packet(bar, css, &["other", "video.seek"])).unwrap();
    let mut ui = crate::ui::Ui::new();
    let mut mailbox = crate::view_updates::Mailbox::default();
    for (x, value) in [(20., 0), (90., 250), (160., 500), (299., 1000)] {
        for buttons in [0, 1, 0] {
            frame(&mut view, &mut ui, crate::FrameInput {
                mouse: Some(crate::Vec2::new(x, 30.)),
                buttons: crate::MouseButtons(buttons), ..Default::default()
            });
        }
        mailbox.poll_timed(true, Some(0.1), || view.take_action());
        let raw = mailbox.take(120).unwrap();
        assert_eq!(orbita_abi::view_action::decode(raw), Some((1, Some(value))));
        assert_eq!(view.take_action(), None);
    }
    assert!(view.replace_design("<progress id=\"p\">", css));
    for buttons in [0, 1, 0] {
        frame(&mut view, &mut ui, crate::FrameInput {
            mouse: Some(crate::Vec2::new(160., 30.)),
            buttons: crate::MouseButtons(buttons), ..Default::default()
        });
    }
    assert_eq!(view.take_action(), None);
}

#[test]
fn dragging_progress_previews_locally_commits_once_outside_and_escape_cancels() {
    let mut view = NativeView::parse(&packet(
        "<progress id=\"p\" data-action=\"seek\">", "#p { height: 20px; }", &["seek"])).unwrap();
    let mut ui = crate::ui::Ui::new();
    for (x, held, cancel, target) in [
        (85., true, false, None), (211., true, false, None), (318., false, false, Some(1000)),
        (200., true, false, None), (4., false, false, Some(0)),
        (220., true, false, None), (235., true, true, None), (260., false, false, None),
    ] {
        frame(&mut view, &mut ui, crate::FrameInput {
            mouse: Some(crate::Vec2::new(x, 30.)),
            buttons: crate::MouseButtons(u8::from(held) as _),
            keys: if cancel { alloc::vec![down(Key::Escape)] } else { Vec::new() },
            ..Default::default()
        });
        assert_eq!(view.take_action(), target.and_then(|v| orbita_abi::view_action::progress(1, v)));
        assert!(view.events.is_empty());
    }
}

#[test]
fn image_menu_accepts_prior_eight_actions_and_rotation_but_rejects_ten() {
    let layout = include_str!("../../../../../apps/images/ui/layout.html");
    let css = include_str!("../../../../../apps/images/ui/style.css");
    let original = layout.lines()
        .filter(|line| !line.contains("images.rotate"))
        .collect::<Vec<_>>().join("\n")
        .replace(" ondblclick=\"images.toggle()\"", "");
    let previous = &PHOTO_ACTIONS[..PHOTO_ACTIONS.len() - 1];
    assert!(NativeView::parse(&packet(&original, css, previous)).is_some());
    assert!(NativeView::parse(&packet(layout, css, PHOTO_ACTIONS)).is_some());

    let mut actions = PHOTO_ACTIONS.to_vec();
    actions.push("images.extra");
    let larger = layout.replace("</menu>",
        "<button id=\"extra\" data-action=\"images.extra\">Extra</button>\n</menu>");
    assert!(NativeView::parse(&packet(&larger, css, &actions)).is_none());
}

#[test]
fn interactive_window_gets_room_for_controls_within_the_display() {
    let mut view = Vec::from(*b"OV02");
    view.extend_from_slice(&packet(r#"<video id="media">"#,
        ":root { padding: 0px; gap: 0px; } #media { height: 140px; object-fit: contain; }", &[])[4..]);
    for (width, height) in [(1920, 1080), (800, 600), (480, 1040)] {
        let mut d = crate::Desktop::new(alloc::boxed::Box::new(crate::system::NullSystem));
        d.settings.look.animations = false;
        let input = crate::FrameInput { width, height, scale: 1., time: 1., ..Default::default() };
        d.frame(&input);
        let mut client = NativeView::parse(&view).unwrap();
        d.open_native_view("canvas", client.interactive_frame());
        let image = BitmapWallpaper::from_rgb24(80, 50, &[0; 80*50*3]).unwrap();
        assert!(client.dock_frame().is_none());
        let submitted = Arc::new(image);
        assert!(client.present_frame(submitted.clone()));
        assert!(Arc::ptr_eq(&client.dock_frame().unwrap().1, &submitted));
        d.windows[0].app = crate::apps::App::Native(client);
        d.frame(&crate::FrameInput {time: 1.3,..input});
        let r = d.windows[0].rect;
        assert!(r.x >= 0. && r.right() <= width as f32 && r.y >= 0. && r.bottom() <= height as f32, "{r:?}");
        if width >= 1280 { assert!(r.w >= 700. && r.w <= 740., "{r:?}"); }
    }
}

#[test]
fn desktop_frames_keep_their_texture_owner_and_first_pixel_dimensions() {
    let mut packet = Vec::from(*b"OV02\x02");
    for s in ["Window", r#"<video id="media">"#,
        ":root { padding: 0px; gap: 0px; } #media { height: 550px; object-fit: contain; }"] {
        put(&mut packet, s);
    }
    packet.push(0);
    for (name, width, height) in [("telegram", 720, 500), ("wayland", 960, 600)] {
        let mut d = crate::Desktop::new(alloc::boxed::Box::new(crate::system::NullSystem));
        d.settings.look.animations = false;
        let input = crate::FrameInput { width: 1920, height: 1080, scale: 1., time: 1., ..Default::default() };
        d.frame(&input);
        let mut owners = Vec::new();
        for index in 0..2 {
            let client = NativeView::parse(&packet).unwrap();
            d.open_native_view(name, client.interactive_frame());
            d.windows[index].app = crate::apps::App::Native(client);
            let mut last = None;
            for step in 0u8..3 {
                let mut pixels = alloc::vec![step.min(1); width * height * 3];
                if step == 2 { pixels[width * 9 + 12] = 21; }
                let image = Arc::new(BitmapWallpaper::from_rgb24(width as u64, height as u64, &pixels).unwrap());
                let crate::apps::App::Native(view) = &mut d.windows[index].app else { unreachable!() };
                assert!(view.present_frame(image.clone()));
                let time = 2. + index as f64 + f64::from(step) / 3.;
                let frame = d.frame(&crate::FrameInput { time, ..input.clone() });
                let stream = frame.previews.iter().find(|p| p.stream.is_some() && Arc::ptr_eq(&p.image, &image)).unwrap();
                assert_eq!(&stream.card[2..], &[width as i32, height as i32]);
                assert_eq!(frame.window_change.is_some(), step == 2);
                assert_eq!(stream.radius, 0);
                if let Some((owner, seq)) = last {
                    assert_eq!(stream.stream, owner);
                    assert_ne!(stream.identity, seq);
                } else {
                    owners.push(stream.stream.unwrap());
                }
                last = Some((stream.stream, stream.identity));
            }
        }
        assert_ne!(owners[0], owners[1]);
    }
}

#[test]
fn standalone_media_sizes_only_the_initial_window_and_respects_custom_layouts() {
    use crate::{Desktop, apps::{App, AppKind}, shell::WINDOW_BAR_H};
    let layout = include_str!("../../../../../apps/images/ui/layout.html");
    let css = include_str!("../../../../../apps/images/ui/style.css");
    let photo = Arc::new(BitmapWallpaper::from_rgb24(16, 9, &[0; 16 * 9 * 3]).unwrap());
    let input = crate::FrameInput { width: 1920, height: 1080, scale: 1., time: 1., ..Default::default() };
    for restored in [false, true] {
        let mut d = Desktop::new(alloc::boxed::Box::new(crate::system::NullSystem));
        d.settings.look.animations = false;
        d.frame(&input);
        let custom = Rect::new(50., 170., 820., 611.);
        if restored {
            d.open_at(AppKind::Photos, None, custom, false);
        } else {
            d.open_native("images");
        }
        let before = d.windows[0].rect;
        let mut view = NativeView::parse(&packet(layout, css, PHOTO_ACTIONS)).unwrap();
        assert_eq!(view.intrinsic_media_size(), None);
        assert!(view.present_frame(photo.clone()));
        assert_eq!(view.intrinsic_media_size(), Some((16, 9)));
        d.windows[0].app = App::Native(view);
        d.frame(&input);
        // Use the live Photos launch width. Fitting the first 16:9 surface
        // keeps this origin and width, even when the default size changes.
        let expected = if restored {
            custom
        } else {
            let height = WINDOW_BAR_H + crate::math::round(before.w * 9. / 16.);
            assert!(height < before.h);
            Rect::new(before.x, before.y, before.w, height)
        };
        assert_eq!(d.windows[0].rect, expected);
        let App::Native(view) = &mut d.windows[0].app else { unreachable!() };
        assert!(view.present_frame(Arc::new(BitmapWallpaper::from_rgb24(1, 1, &[0; 3]).unwrap())));
        d.frame(&input);
        assert_eq!(d.windows[0].rect, expected);
    }
    for edit in [css.replace("contain", "cover"), css.replace("padding: 0px", "padding: 3px")] {
        let mut d = Desktop::new(alloc::boxed::Box::new(crate::system::NullSystem));
        d.settings.look.animations = false;
        d.frame(&input);
        d.open_native("images");
        let before = d.windows[0].rect;
        let mut view = NativeView::parse(&packet(layout, &edit, PHOTO_ACTIONS)).unwrap();
        assert!(view.present_frame(photo.clone()));
        assert_eq!(view.intrinsic_media_size(), None);
        d.windows[0].app = App::Native(view);
        d.frame(&input);
        assert_eq!(d.windows[0].rect, before);
        let App::Native(view) = &mut d.windows[0].app else { unreachable!() };
        assert!(view.replace_design(layout, css));
        assert_eq!(view.intrinsic_media_size(), Some((16, 9)));
        d.frame(&input);
        assert_eq!(d.windows[0].rect, before);
    }
}

#[test]
fn packaged_video_keeps_its_frame_and_timeline_through_a_live_edit() {
    let layout = include_str!("../../../../../apps/video/ui/layout.html");
    let css = include_str!("../../../../../apps/video/ui/style.css");
    let mut view = NativeView::parse(&packet(layout, css, &[
        "video.previous", "video.back", "video.toggle", "video.forward", "video.next",
        "video.repeat", "video.folder", "video.seek", "video.volume", "video.mute",
        "video.step-back", "video.step-next", "video.quieter", "video.louder", "video.start", "video.end",
        "video.speed", "video.normal",
    ])).unwrap();
    assert!(view.accepts_frame());
    assert!(!view.has_label("media"));
    for id in ["track", "format", "position", "duration", "toggle", "repeat", "progress", "volume", "mute", "speed"] {
        assert!(view.has_label(id), "{id}");
    }
    view.layout(680.);
    assert!(view.content_h <= 540. - crate::shell::WINDOW_BAR_H);
    assert_eq!(view.nodes.iter().filter(|n| n.action.is_some() && !n.rect.is_empty()).count(), 16);
    assert_eq!(view.nodes.iter().find(|n| n.tag == "video").unwrap().action, Some(3));

    // A space character and its physical key often arrive in the same frame.
    let mut launcher = down(Key::Space);
    launcher.mods.ctrl = true;
    view.keyboard(&crate::FrameInput {
        text: "[]rom ,.jkls".into(),
        keys: alloc::vec![down(Key::Left), down(Key::Space), down(Key::Right), down(Key::Up), down(Key::Down), launcher],
        ..Default::default()
    }, 496.);
    assert_eq!(view.events.iter().map(|e|e.word).collect::<Vec<_>>(), [1, 5, 6, 7, 10, 11, 12, 2, 3, 4, 17, 2, 3, 4, 14, 13]);

    let frame = Arc::new(BitmapWallpaper::from_rgb24(2, 1, &[1, 2, 3, 4, 5, 6]).unwrap());
    assert!(view.present_frame(frame.clone()));
    assert_eq!(view.intrinsic_media_size(), None);
    view.text("progress", "525".into());
    assert!(!view.replace_design(&layout.replace(layout.lines().next().unwrap(), "<p id=\"media\">X</p>"), css));
    assert!(view.replace_design(layout, "#progress { height: 14px; }"));
    let media = view.nodes.iter().find(|n| n.id == "media").unwrap();
    assert!(Arc::ptr_eq(&frame, &media.image.as_ref().unwrap().1));
    assert_eq!(view.nodes.iter().find(|n| n.id == "progress").unwrap().label, "525");
}

#[test]
fn numeric_paste_is_atomic_opt_in_and_cannot_be_rebound_by_markup() {
    let html = r#"<button id="a" accesskey="1" data-paste="keys">1</button>
<button id="b" accesskey="2">2</button>"#;
    let mut view = NativeView::parse(&packet(html, "", &["a", "b"])).unwrap();
    for text in ["", "12", "1x", "1=", "1\n1", "111111111111111111111111111111111"] {
        assert!(!view.paste_keys(text));
        assert!(view.events.is_empty());
    }
    assert!(!view.replace_design(&html.replace("id=\"a\"", "id=\"a\" data-action=\"b\""), ""));
    assert!(!view.replace_design(&html.replace("accesskey=\"2\"", "accesskey=\"2\" data-paste=\"keys\""), ""));
    assert!(view.replace_design(&html.replace(" data-paste=\"keys\"", ""), ""));
    assert!(!view.paste_keys("1"));
    assert!(view.replace_design(html, ""));
    assert!(view.paste_keys(&"1".repeat(31)));
    assert!(!view.paste_keys("11"));
    assert_eq!(view.events.len(), 31);
    assert!(view.paste_keys("1"));
    assert_eq!(view.events.len(), 32);
}

#[test]
fn all_hosted_windows_mount_and_keep_their_design_after_a_bad_edit() {
    use crate::apps::{App, AppKind};
    let mut ui = crate::ui::Ui::new();
    for kind in [AppKind::Files, AppKind::Settings, AppKind::Browser, AppKind::Editor,
                 AppKind::Terminal, AppKind::Calculator] {
        let mut app = App::hosted(kind, &mut crate::system::NullSystem);
        let scene = app.panel_mut().expect(kind.key());
        let (layout, css) = scene.original_design();
        let (layout, css) = (String::from(layout), String::from(css));
        assert!(!scene.replace_design(&layout, "#missing { height: 12px; }"));
        assert!(scene.replace_design(&layout, &css));
        for (w, h) in [(360, 240), (900, 560)] {
            ui.begin(&crate::FrameInput { width: w, height: h, scale: 1., ..Default::default() });
            let area = ui.screen();
            app.ui(&mut AppCx {
                ui: &mut ui, sys: &mut crate::system::NullSystem, focused: true, wid: 42,
                requests: &mut Vec::new(), settings: &mut Default::default(), stats: &Default::default(),
            }, area);
            ui.end();
        }
    }
}

#[test]
fn metrics_must_watch_real_labels_and_cannot_be_patched_as_text() {
    let layout = r#"<p id="updates">0</p>
<meter id="graph" source="frames" data-watch="updates">"#;
    let mut view = NativeView::parse(&packet(layout, "", &[])).unwrap();
    assert_eq!(view.label_ids().collect::<Vec<_>>(), ["updates"]);
    assert!(!view.replace_design(&layout.replace("frames", "files"), ""));
    assert!(!view.replace_design(&layout.replace("data-watch=\"updates\"", "data-watch=\"none\""), ""));
    let mut ui = crate::ui::Ui::new();
    frame(&mut view, &mut ui, Default::default());
    view.text("updates", "1".into());
    frame(&mut view, &mut ui, Default::default());
}

#[test]
fn host_monitor_timer_pauses_resumes_and_refreshes_independently() {
    use crate::apps::sdk_monitor::MonitorApp;
    let mut app = MonitorApp::new();
    let mut ui = crate::ui::Ui::new();
    let mut tick = |time, key: &str| {
        ui.begin(&crate::FrameInput {
            width: 720, height: 520, scale: 1., time, text: key.into(), ..Default::default()
        });
        let area = ui.screen();
        app.ui(&mut AppCx {
            ui: &mut ui, sys: &mut crate::system::NullSystem, focused: true, wid: 10,
            requests: &mut Vec::new(), settings: &mut Default::default(), stats: &Default::default(),
        }, area);
        ui.end();
        app.panel.nodes.iter().find(|n| n.id == "updates").unwrap().label.clone()
    };
    assert_eq!(tick(1., ""), "Обновлений · 0");
    assert_eq!(tick(2., "p"), "Обновлений · 1");
    assert_eq!(tick(2.1, ""), "Обновлений · 1");
    assert_eq!(tick(12., "r"), "Обновлений · 1");
    assert_eq!(tick(12.1, ""), "Обновлений · 2");
    assert_eq!(tick(14., "p"), "Обновлений · 2");
    assert_eq!(tick(14.1, ""), "Обновлений · 2");
    assert_eq!(tick(15.2, ""), "Обновлений · 3");
}

#[test]
fn hosted_calculator_keeps_precision_and_history_through_live_edits() {
    use crate::{FrameInput, apps::calculator::CalculatorApp};
    let mut app = CalculatorApp::hosted();
    let mut ui = crate::ui::Ui::new();
    let calc_frame = |app: &mut CalculatorApp, ui: &mut crate::ui::Ui, input: FrameInput| {
        ui.begin(&FrameInput { width: 360, height: 374, scale: 1., ..input });
        let area = ui.screen();
        app.ui(&mut AppCx {
            ui, sys: &mut crate::system::NullSystem, focused: true, wid: 42,
            requests: &mut Vec::new(), settings: &mut Default::default(), stats: &Default::default(),
        }, area);
        ui.end();
    };
    calc_frame(&mut app, &mut ui, FrameInput { text: "0.123456789012345678901234+1,2".into(),
        keys: alloc::vec![down(Key::Enter)], ..Default::default() });
    let (html, css) = app.panel.original_design();
    let (html, css) = (String::from(html), alloc::format!("{css}\n#result {{ font-size: 33px; }}"));
    assert!(app.panel.replace_design(&html, &css));
    for key in [Key::Escape, Key::Up, Key::Char('c')] {
        let mut k = down(key);
        k.mods.ctrl = k.key == Key::Char('c');
        calc_frame(&mut app, &mut ui, FrameInput { keys: alloc::vec![k], ..Default::default() });
    }
    assert_eq!(ui.clipboard.text(), "1.323456789012345678901234");
    assert_eq!(app.panel.nodes.iter().find(|n| n.id == "result").unwrap().label, ui.clipboard.text());
}

fn down(key: Key) -> crate::KeyEvent {
    crate::KeyEvent { key, down: true, mods: Default::default() }
}

#[test]
fn hot_reload_is_atomic_keeps_dynamic_labels_and_reuses_bitmaps() {
    let html = "<p id=\"n\" data-en=\"Name\">Имя</p>\n<img id=\"photo\" src=\"logo\">\n<button id=\"go\">Go</button>";
    let mut view = with_image(html, "", &["go"], "logo", &TINY_PNG);
    view.layout(360.);
    view.text("n", "Имя".into());
    view.keyboard(&crate::FrameInput { keys: alloc::vec![down(Key::Tab)], ..Default::default() }, 48.);
    let scroll = view.scroll;
    assert!(scroll > 0.);
    let original_image = view.nodes[1].image.as_ref().unwrap().1.clone();
    for (bad, css) in [
        (html, "#go { color:var(--unknown); }"),
        ("<p id=\"n\">Removed button</p>", ""),
        ("<p id=\"n\">A</p>\n<button id=\"go\" data-action=\"extra\">X</button>", ""),
        ("<img id=\"n\" src=\"logo\">\n<button id=\"go\">Go</button>", ""),
        (html, "#go { flex-grow:0; }"),
    ] {
        assert!(!view.replace_design(bad, css));
        assert_eq!(view.focused, Some(2));
        assert_eq!(view.width, Some(360.));
        assert_eq!(view.scroll, scroll);
    }
    let new = "<button id=\"go\">Start</button>\n<p id=\"n\" data-en=\"Text\">Текст</p>\n<img id=\"logo\" src=\"logo\">";
    assert!(view.replace_design(new, "button { color: var(--ink); }"));
    assert_eq!(view.focused, Some(0));
    assert_eq!(view.nodes[0].label, "Start");
    assert_eq!(view.nodes[1].label, "Имя");
    assert!(view.nodes[1].english.is_none());
    assert_eq!(view.scroll, scroll);
    assert!(Arc::ptr_eq(&original_image, &view.nodes[2].image.as_ref().unwrap().1));
    assert_eq!(view.original_design(), (html, ""));
    assert!(view.replace_design(html, ""));
}

#[test]
fn variable_width_rows_and_theme_follow_current_window() {
    use crate::tokens::{DARK, LIGHT};
    let layout = "<row id=\"line\">\n<p id=\"a\">A</p>\n<p id=\"b\">B</p>\n<p id=\"c\">C</p>\n</row>";
    let css = ":root { padding:10px; gap: 2px; background:var(--surface-base); }
        #line { gap:10px; } p { height:20px; color:var(--ink-muted); }
        #b { display:none; } #c { flex-grow:2; height:32px; }";
    let mut view = NativeView::parse(&packet(layout, css, &[])).unwrap();
    view.layout(330.);
    assert_eq!(view.nodes[0].rect, Rect::new(10., 10., 100., 20.));
    assert_eq!(view.nodes[2].rect, Rect::new(120., 10., 200., 32.));
    assert_eq!(view.content_h, 52.);
    view.layout(630.);
    assert_eq!(view.nodes[0].rect.w, 200.);
    assert_eq!(view.nodes[2].rect.w, 400.);
    for t in [DARK, LIGHT] {
        assert_eq!(view.background(&t), Some(t.surface_base));
        assert_eq!(view.nodes[2].color.unwrap().resolve(&t), t.ink_muted);
    }
}

#[test]
fn key_navigation_skips_hidden_controls_and_filters_desktop_chords() {
    let layout = "<button id=\"a\" accesskey=\"a\">A</button>\n<button id=\"b\" accesskey=\"b\">B</button>\n<button id=\"c\">C</button>";
    let mut view = NativeView::parse(&packet(layout, "#b { display:none; }", &["a", "b", "c"])).unwrap();
    view.layout(360.);
    let mut reverse = down(Key::Tab);
    reverse.mods.shift = true;
    let mut ctrl_tab = down(Key::Tab);
    ctrl_tab.mods.ctrl = true;
    view.keyboard(&crate::FrameInput {
        text: "ba".into(), keys: alloc::vec![reverse, ctrl_tab, down(Key::Space), down(Key::Tab), down(Key::Enter)],
        ..Default::default()
    }, 80.);
    assert_eq!(view.events.iter().map(|e|e.word).collect::<Vec<_>>(), [1, 3, 1]);
    assert_eq!(view.focused, Some(0));
    for bad in ["abc", "Tab", " ", ""] {
        assert!(!view.replace_design(&layout.replace("accesskey=\"a\"", &alloc::format!("accesskey=\"{bad}\"")), ""));
    }
    assert!(!view.replace_design(&layout.replace("accesskey=\"a\"", "accesskey=\"b\""), ""));
    view.keyboard(&crate::FrameInput { text: "a".repeat(100), ..Default::default() }, 80.);
    assert_eq!(view.events.len(), 32);
}

#[test]
fn panel_rejects_actions_outside_its_contract_or_loss_of_workspace() {
    use crate::apps::{App, AppKind};
    for kind in [AppKind::Editor, AppKind::Terminal] {
        let mut app = App::hosted(kind, &mut crate::system::NullSystem);
        let panel = app.panel_mut().unwrap();
        let (html, css) = panel.original_design();
        let (html, css) = (String::from(html), String::from(css));
        assert!(!panel.has_label("workspace"));
        assert!(!panel.replace_design(&html.replace("<slot id=\"workspace\">", ""), &css));
        assert!(!panel.replace_design(&html, "#workspace { display:none; }"));
        assert!(!panel.replace_design(&html, "button { height: 160px; }"));
        assert!(!panel.replace_design(&html.replace("data-action=\"", "data-action=\"bad."), &css));
        assert!(panel.replace_design(&html, &alloc::format!("{css} button {{ display:none; }}")));
        assert!(panel.replace_design(&html, &css));
        assert!(NativeView::parse(&packet("<slot id=\"workspace\">", "", &[])).is_none());
    }
}

#[test]
fn static_translation_reflows_but_yields_to_live_text() {
    use orbita_abi::appearance::Language;
    let mut view = NativeView::parse(&packet(
        "<p id=\"name\" data-en=\"A longer English label\">Имя</p>", "p { color:var(--ink); }", &[]
    )).unwrap();
    let mut ui = crate::ui::Ui::new();
    let mut measure = |view: &mut NativeView, language| {
        let mut settings = crate::shell::Settings { language, ..Default::default() };
        ui.begin(&crate::FrameInput { width: 360, height: 420, scale: 1., ..Default::default() });
        view.draw(&mut AppCx {
            ui: &mut ui, sys: &mut crate::system::NullSystem, focused: true, wid: 1,
            requests: &mut Vec::new(), settings: &mut settings, stats: &Default::default(),
        }, Rect::new(0., 0., 360., 420.));
        ui.end();
        ui.p.frame().instances.len()
    };
    let ru = measure(&mut view, Language::Russian);
    assert!(measure(&mut view, Language::English) > ru);
    view.text("name", "Имя".into());
    assert_eq!(measure(&mut view, Language::English), ru);
}

#[test]
fn replaced_action_does_not_reuse_a_held_click() {
    let mut view = NativeView::parse(&packet(
        "<button id=\"go\" data-action=\"first\">A</button>", "", &["first", "next"],
    )).unwrap();
    let mut ui = crate::ui::Ui::new();
    let mut input = crate::FrameInput {
        mouse: Some(crate::Vec2::new(40., 38.)),
        buttons: crate::MouseButtons(crate::MouseButtons::LEFT), ..Default::default()
    };
    frame(&mut view, &mut ui, input.clone());
    assert!(view.replace_design("<button id=\"go\" data-action=\"next\">B</button>", ""));
    input.buttons = crate::MouseButtons::default();
    frame(&mut view, &mut ui, input);
    assert_eq!(view.take_action(), None);
}

#[test]
fn terminal_panel_history_search_and_clear_keep_the_draft_and_never_execute_it() {
    use crate::{apps::terminal::TerminalApp, FrameInput, MouseButtons, Vec2};
    let mut term = TerminalApp::hosted(None, &mut crate::system::NullSystem);
    term.run("echo command", &mut crate::system::NullSystem, &mut Default::default(), &mut Vec::new());
    term.input.set("черновик");
    let mut ui = crate::ui::Ui::new();
    ui.look.animations = false;
    let mut click = |term: &mut TerminalApp, x| {
        for buttons in [MouseButtons::LEFT, 0] {
            ui.begin(&FrameInput {
                width: 720, height: 400, scale: 1., mouse: Some(Vec2::new(x, 378.)),
                buttons: MouseButtons(buttons), ..Default::default()
            });
            term.ui(&mut AppCx {
                ui: &mut ui, sys: &mut crate::system::NullSystem, focused: true, wid: 1,
                requests: &mut Vec::new(), settings: &mut Default::default(), stats: &Default::default(),
            }, Rect::new(0., 0., 720., 400.));
            ui.end();
            assert!(!ui.anims.take_active());
        }
    };
    let before = term.lines.len();
    click(&mut term, 38.);
    assert_eq!(term.input.text, "echo command");
    click(&mut term, 99.);
    assert_eq!(term.input.text, "черновик");
    click(&mut term, 187.);
    click(&mut term, 187.);
    click(&mut term, 388.);
    click(&mut term, 388.);
    assert_eq!(term.lines.len(), before);
    click(&mut term, 662.);
    assert!(term.lines.is_empty());
    assert_eq!(term.input.text, "черновик");
}

#[cfg(feature = "system")]
#[test]
fn moved_editor_save_button_writes_current_text_via_registered_action() {
    use crate::{apps::editor::EditorApp, FrameInput, MouseButtons, Vec2};
    let mut sys = crate::system::DemoSystem::boxed();
    let path = "/home/user/panel-test.txt";
    sys.write_file(path, b"").unwrap();
    let mut editor = EditorApp::hosted(Some(path), sys.as_mut());
    let layout = "<row id=\"tools\">\n<button id=\"save\" data-action=\"editor.save\">Save</button>
                  <p id=\"path\"></p>\n</row>\n<slot id=\"workspace\">\n<p id=\"status\"></p>";
    let css = String::from(editor.panel.original_design().1);
    assert!(editor.panel.replace_design(layout, &css));
    let mut ui = crate::ui::Ui::new();
    ui.look.animations = false;
    for buttons in [MouseButtons::LEFT, 0] {
        ui.begin(&FrameInput {
            width: 720, height: 400, scale: 1., mouse: Some(Vec2::new(96., 20.)),
            text: if buttons == 0 { "готово".into() } else { String::new() },
            buttons: MouseButtons(buttons), ..Default::default()
        });
        editor.ui(&mut AppCx {
            ui: &mut ui, sys: sys.as_mut(), focused: true, wid: 1,
            requests: &mut Vec::new(), settings: &mut Default::default(), stats: &Default::default(),
        }, Rect::new(0., 0., 720., 400.));
        ui.end();
        assert!(!ui.anims.take_active());
    }
    assert_eq!(sys.read_file(path).unwrap(), "готово".as_bytes());
}

fn with_photo(layout: &str, css: &str, actions: &[&str]) -> Option<NativeView> {
    let mut p = packet(layout, css, actions);
    put(&mut p, "photo");
    p.extend_from_slice(&(TINY_PNG.len() as u32).to_le_bytes());
    p.extend_from_slice(&TINY_PNG);
    NativeView::parse(&p)
}

#[test]
fn image_handlers_cannot_add_actions_or_execute_expressions() {
    let layout = r#"<img id="pic" src="photo" ondblclick="photo.toggle()">"#;
    assert!(with_photo(layout, "", &[]).is_none());
    assert!(with_photo(layout, "", &["photo.toggle"]).is_some());
    for bad in [
        r#"<img id="pic" src="photo" onclick="photo.toggle()">"#,
        r#"<img id="pic" src="photo" ondblclick="photo.toggle(1)">"#,
        r#"<img id="pic" src="photo" ondblclick="photo.toggle()" onclick="photo.toggle()">"#,
        r#"<img id="pic" src="photo" ondblclick="unregistered()">"#,
    ] {
        assert!(with_photo(bad, "", &["photo.toggle"]).is_none());
    }
    assert!(NativeView::parse(&packet("<p id=\"text\">x</p>", "#text { object-fit: contain; }", &[])).is_none());
    assert!(with_photo(layout, "#pic { object-fit: stretch; }", &["photo.toggle"]).is_none());
}

#[test]
fn double_click_is_scoped_to_the_visible_bitmap_and_the_dpi_limit() {
    use crate::{FrameInput, MouseButtons, shell::{Settings, Stats}, system::NullSystem, ui::Ui};
    let mut ui = Ui::new();
    let mut view = with_photo(
        r#"<img id="pic" src="photo" ondblclick="zoom()">"#,
        "#pic { height: 208px; object-fit: contain; }", &["close", "zoom"],
    ).unwrap();
    let mut click = |x| {
        let mut action = None;
        for pressed in [true, false] {
            ui.begin(&FrameInput {
                width: 1800, height: 900, scale: 2.0, time: ui.now + 0.1,
                mouse: Some(crate::Vec2::new(x, 124.)),
                buttons: MouseButtons(if pressed { MouseButtons::LEFT } else { 0 }),
                ..Default::default()
            });
            view.draw(&mut AppCx {
                ui: &mut ui, sys: &mut NullSystem, settings: &mut Settings::default(),
                stats: &Stats::default(), requests: &mut Vec::new(), focused: true, wid: 7,
            }, Rect::new(0., 0., 800., 380.));
            ui.end();
            let cards = &ui.p.frame().previews;
            assert_eq!(cards.len(), 1);
            assert_eq!(cards[0].card, [681, 129, 238, 238]);
            if let Some(code) = view.take_action() {
                assert!(action.replace(code).is_none());
            }
        }
        action
    };
    assert_eq!(click(100.), None);
    assert_eq!(click(100.), None);
    assert_eq!(click(400.), None);
    assert_eq!(click(401.), Some(2));
    assert_eq!(click(400.), None);
    assert_eq!(click(400.), Some(2));
}

#[test]
fn design_paths_ignore_caption_and_dynamic_values_but_distinguish_layout_and_registry() {
    let html = r#"<p id="status">Ready</p>"#;
    let mut a = NativeView::parse(&packet(html, "", &["one", "two"])).unwrap();
    let paths = a.source_paths();
    a.title = "../../etc/no".into();
    a.text("status", "changed".into());
    assert_eq!(paths, a.source_paths());
    assert!(paths.0.starts_with("/home/user/OrbitaUI/v1-"));
    assert!(paths.0.ends_with(".html") && paths.1.ends_with(".css"));
    for input in [packet(html, "#status { color: #ffffff; }", &["one", "two"]),
        packet(html, "", &["two", "one"]), packet(html, "", &["one"]),
        packet(r#"<p id="status">New layout</p>"#, "", &["one","two"])]
    {
        assert_ne!(paths, NativeView::parse(&input).unwrap().source_paths());
    }
}

#[cfg(feature = "system")]
#[test]
fn export_fills_only_missing_files_and_reload_preserves_live_labels() {
    let mut sys = crate::system::DemoSystem::boxed();
    let layout = "<p id=\"value\">0</p>\n<button id=\"save\">Save</button>";
    let style = "#save { height: 32px; }";
    let mut view = NativeView::parse(&packet(layout, style, &["save"])).unwrap();
    view.text("value", "0".into()); // owner wrote the same bytes as the placeholder
    let (html, css) = view.export(sys.as_mut()).unwrap();
    assert_eq!(sys.read_file(&html).unwrap(), layout.as_bytes());
    assert_eq!(sys.read_file(&css).unwrap(), style.as_bytes());
    let new_html = b"<button id=\"save\">Apply</button>\n<h1 id=\"value\">static</h1>";
    sys.write_file(&html, new_html).unwrap();
    sys.remove(&css).unwrap();
    let paths = view.export(sys.as_mut()).unwrap();
    assert_eq!(paths, view.source_paths());
    assert_eq!(sys.read_file(&html).unwrap(), new_html);
    assert_eq!(sys.read_file(&css).unwrap(), style.as_bytes());
    sys.write_file(&css, b"#save { height: 54px; }").unwrap();
    view.events.push_back(1.into());
    view.reload(sys.as_mut()).unwrap();
    assert_eq!(view.nodes[0].label, "Apply");
    assert_eq!(view.nodes[0].height, 54.);
    assert_eq!(view.nodes[0].action, Some(1));
    assert_eq!(view.nodes[1].label, "0");
    assert_eq!(view.take_action(), None);
    sys.write_file(&html, b"<button id=\"save\">Save</button>").unwrap();
    view.reload(sys.as_mut()).unwrap();
    view.text("value", "42".into());
    sys.write_file(&html, new_html).unwrap();
    view.reload(sys.as_mut()).unwrap();
    assert_eq!(view.nodes[1].label, "42");
    assert_eq!(paths, view.source_paths());
}

#[cfg(feature = "system")]
#[test]
fn invalid_reloads_leave_last_good_design_and_pending_input_untouched() {
    let mut sys = crate::system::DemoSystem::boxed();
    let layout = r#"<button id="ok">OK</button>"#;
    let mut view = NativeView::parse(&packet(layout, "", &["ok"])).unwrap();
    let (html, css) = view.export(sys.as_mut()).unwrap();
    sys.write_file(&css,b"#ok { height: 49px; }").unwrap();
    view.reload(sys.as_mut()).unwrap();
    view.events.push_back(1.into());
    for bad in [
        &b"<button id=\"ok\" onclick=\"other()\">Other</button>"[..],
        b"<script id=\"js\">ok()</script>", b"", &[0xff], &alloc::vec![b' '; custom::SOURCE_LIMIT+1]
    ] {
        sys.write_file(&html,bad).unwrap();
        assert!(view.reload(sys.as_mut()).is_err());
        assert_eq!(view.nodes[0].label,"OK");
        assert_eq!(view.nodes[0].height,49.);
        assert_eq!(view.events.front().map(|e|e.word), Some(1));
    }
    sys.write_file(&html,b"<button id=\"ok\">New</button>").unwrap();
    sys.write_file(&css,b"#ok { height: 900px; }").unwrap();
    assert!(view.reload(sys.as_mut()).is_err());
    assert_eq!(view.nodes[0].label,"OK");
    sys.remove(&css).unwrap();
    assert!(view.reload(sys.as_mut()).is_err());
    assert_eq!(view.take_action(), Some(1));
}

#[cfg(feature = "system")]
#[test]
fn image_reload_uses_only_existing_assets_and_registered_double_clicks() {
    let mut sys = crate::system::DemoSystem::boxed();
    let mut view = with_photo(r#"<img id="pic" src="photo">"#,"",&["zoom"]).unwrap();
    let before = view.nodes[0].image.as_ref().unwrap().1.clone();
    let (html, _) = view.export(sys.as_mut()).unwrap();
    for bad in [
        r#"<img id="pic" src="/home/user/other.png">"#,
        r#"<img id="pic" src="photo" ondblclick="unregistered()">"#,
    ] {
        sys.write_file(&html,bad.as_bytes()).unwrap();
        assert!(view.reload(sys.as_mut()).is_err());
        assert_eq!(view.nodes[0].double_action, None);
    }
    sys.write_file(&html,br#"<img id="pic" src="photo" ondblclick="zoom()">"#).unwrap();
    view.reload(sys.as_mut()).unwrap();
    assert_eq!(view.nodes[0].double_action, Some(1));
    assert!(Arc::ptr_eq(&before,&view.nodes[0].image.as_ref().unwrap().1));
}

#[test]
fn application_start_shows_real_progress_without_frame_or_shell_actions() {
    let title = "App <one>";
    let bytes = include_bytes!("../../../../../assets/icons/tide/ui/browser.png");
    let icon = crate::view_updates::WindowIcon::parse(bytes).unwrap();
    let mut view = NativeView::starting_application(title, &icon).unwrap();
    assert_eq!(view.title, title);
    assert!(!view.interactive_frame() && !view.accepts_frame());
    assert!(view.nodes.iter().all(|n| n.action.is_none() && n.double_action.is_none()));
    for id in ["product", "checked", "percent", "elapsed", "caption"] {
        assert!(view.has_label(id));
    }
    view.text("checked", "540".into());
    view.text("percent", "54%".into());
    view.text("elapsed", "00:23".into());
    let layout = String::from(view.original_design().0);
    assert!(view.replace_design(&layout, "#checked { height: 24px; }"));
    for (id, value) in [("product", title), ("checked", "540"), ("percent", "54%"), ("elapsed", "00:23")] {
        assert_eq!(view.nodes.iter().find(|n| n.id == id).unwrap().label, value);
    }
    assert!(NativeView::starting_application("", &icon).is_none());
    assert!(NativeView::starting_application("Bad\nTitle", &icon).is_none());
    let uploaded = &view.resources.images[0].1.1;
    assert!(Arc::ptr_eq(uploaded, &icon.0.1));
}

#[test]
fn application_reading_uses_system_art_and_never_advertises_verification() {
    let mut view = NativeView::reading_application("A & B").unwrap();
    let tile = crate::apps::icon_pack::package_mark().unwrap();
    let logo = &view.resources.images[0].1;
    assert_eq!(logo.0, tile.0);
    assert!(alloc::sync::Arc::ptr_eq(&logo.1, &tile.1));
    let other = NativeView::reading_application("Other").unwrap();
    assert!(alloc::sync::Arc::ptr_eq(&other.resources.images[0].1.1, &logo.1));
    assert!(!view.interactive_frame() && !view.accepts_frame());
    assert!(!view.has_label("checked") && !view.has_label("verified"));
    assert!(view.nodes.iter().all(|n| n.action.is_none() && n.double_action.is_none()));
    for id in ["loaded", "percent", "elapsed", "caption"] {
        assert!(view.has_label(id));
    }
    for id in ["status", "caption", "duration"] {
        let n = view.nodes.iter().find(|n| n.id == id).unwrap();
        assert!(!n.label.is_empty() && n.english.as_ref().is_some_and(|s| !s.is_empty()));
    }
    view.text("loaded", "450".into());
    assert!(view.nodes.iter().any(|n| n.id == "loaded" && n.label == "450"));
    assert!(NativeView::reading_application("Bad\nTitle").is_none());
}

#[test]
fn verified_application_waits_for_the_client_without_a_percentage() {
    let icon = crate::view_updates::WindowIcon::parse(
        include_bytes!("../../../../../assets/icons/tide/ui/packages.png"),
    ).unwrap();
    let mut view = NativeView::waiting_for_window("Client", &icon).unwrap();
    assert!(view.is_static_wait());
    for name in ["product", "status", "verified", "duration", "elapsed"] {
        assert!(view.has_label(name));
    }
    for name in ["percent", "loaded", "checked"] {
        assert!(!view.has_label(name));
    }
    assert!(view.nodes.iter().all(|n| n.action.is_none() && n.double_action.is_none()));
    assert!(!view.accepts_frame() && !view.interactive_frame());
    view.text("elapsed", "01:47".into());
    assert!(view.nodes.iter().any(|n| n.id == "elapsed" && n.label == "01:47"));
    for id in ["verified", "status", "duration"] {
        let label = view.nodes.iter().find(|n| n.id == id).unwrap();
        assert!(!label.label.is_empty());
        assert!(label.english.as_ref().is_some_and(|s| !s.is_empty()));
    }
    assert!(Arc::ptr_eq(&view.resources.images[0].1.1, &icon.0.1));
    assert!(NativeView::waiting_for_window("Bad\nTitle", &icon).is_none());
}
