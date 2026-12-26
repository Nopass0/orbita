use super::*;
use crate::{
    input::{FrameInput, KeyEvent, Modifiers, MouseButtons},
    shell::{Settings, Stats},
    system::NullSystem,
};
use alloc::vec;

const PAGE: &str = r#"<style>body{margin:0}
    main{display:grid;grid-template-columns:1fr 1fr;gap:16px;padding:16px;}
    section{height:80px} aside{position:absolute;width:500px}
    @media(max-width:600px){main{grid-template-columns:1fr}}
    </style><main><section>One</section><section>Two</section><section>Three</section>
    <aside>Outside normal flow</aside></main>"#;

fn page(html: &str) -> Tab {
    let mut tab = Tab::blank(1);
    tab.history[0] = "https://grid.example/".into();
    tab.address = TextEdit::new(tab.url());
    tab.prefs.record = false;
    tab.prefs.images = false;
    tab.prefs.scripts = false;
    tab.document = Document::html(html, true).unwrap();
    let picked = tab
        .document
        .tree
        .nodes
        .iter()
        .find(|n| n.tag == "main")
        .unwrap()
        .key;
    tab.inspector = Some(Box::new(Inspector {
        panel: STYLES,
        picked: Some(picked),
        ..Default::default()
    }));
    tab
}

fn frame(ui: &mut Ui, tab: &mut Tab, width: u32, shortcut: bool) {
    let mut input = FrameInput {
        width,
        height: 840,
        time: ui.now + 0.1,
        scale: 1.,
        ..Default::default()
    };
    if shortcut {
        input.mods = Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        input.keys = vec![KeyEvent {
            key: Key::Char('g'),
            down: true,
            mods: input.mods,
        }];
    }
    ui.begin(&input);
    tab.ui(
        &mut AppCx {
            ui,
            sys: &mut NullSystem,
            settings: &mut Settings::default(),
            stats: &Stats::default(),
            requests: &mut Vec::new(),
            focused: true,
            wid: 12,
        },
        Rect::new(0., 0., width as f32, 840.),
    );
    ui.end();
}

#[test]
fn grid_keyboard_switch_follows_current_view_and_navigation() {
    let mut tab = page(PAGE);
    let mut ui = Ui::new();
    ui.look.animations = false;
    frame(&mut ui, &mut tab, 1280, false);
    let grid = &tab.inspector.as_ref().unwrap().grid;
    assert!(grid.root.is_some() && grid.cached.is_none());
    frame(&mut ui, &mut tab, 1280, true);
    let grid = &tab.inspector.as_ref().unwrap().grid;
    assert!(grid.enabled);
    assert_eq!(
        grid.cached.unwrap().2,
        Summary {
            items: 3,
            columns: 2,
            rows: 2,
            overflow: 0
        }
    );
    ui.touch = true;
    frame(&mut ui, &mut tab, 390, false);
    let grid = &tab.inspector.as_ref().unwrap().grid;
    assert_eq!(
        grid.cached.unwrap().2,
        Summary {
            items: 3,
            columns: 1,
            rows: 3,
            overflow: 0
        }
    );
    frame(&mut ui, &mut tab, 390, true);
    assert!(!tab.inspector.as_ref().unwrap().grid.enabled);
    tab.inspector.as_mut().unwrap().navigation();
    let grid = &tab.inspector.as_ref().unwrap().grid;
    assert!(grid.root.is_none() && grid.cached.is_none() && !grid.enabled);
}

#[test]
fn both_touch_and_mouse_toggle_the_nearest_container_and_report_overflow() {
    let mut tab = page(
        r#"<style>
        main,section{display:grid}section{width:120px;grid-template-columns:1fr 1fr}
        p{width:100px;height:20px;margin:0}
    </style><main><section><p>Alpha</p><p>Beta</p></section></main>"#,
    );
    let mut ui = Ui::new();
    ui.look.animations = false;
    frame(&mut ui, &mut tab, 1280, false);
    let paragraph = tab
        .document
        .boxes
        .iter()
        .position(|b| tab.document.tree.nodes[b.node].tag == "p")
        .unwrap();
    for touch in [true, false] {
        ui.touch = touch;
        let mut overlay = Overlay::default();
        overlay.bind(&tab.document, Some(paragraph));
        let root = overlay.root.unwrap();
        assert_eq!(
            tab.document.tree.nodes[tab.document.boxes[root].node].tag,
            "section"
        );
        let area = Rect::new(10., 10., 290., 120.);
        for (x, expected) in [(area.right() - 44., true), (area.x + 52., false)] {
            for down in [true, false] {
                ui.begin(&FrameInput {
                    width: 390,
                    height: 840,
                    scale: 1.,
                    time: ui.now + 0.1,
                    mouse: Some(Vec2::new(x, area.y + 22.)),
                    buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
                    ..Default::default()
                });
                let rest = overlay.control(&mut ui, 771, &tab, area);
                assert!(rest.h < area.h && rest.bottom() == area.bottom());
                ui.end();
            }
            assert_eq!(overlay.enabled, expected);
        }
        assert_eq!(
            overlay.cached.unwrap().2,
            Summary {
                items: 2,
                columns: 2,
                rows: 1,
                overflow: 1
            }
        );
    }
}
