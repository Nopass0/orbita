use super::{
    layout::{Page, Shape, Tone},
    *,
};
use crate::{
    apps::{AppKind, Request},
    gfx::text::Fonts,
    input::{FrameInput, KeyEvent, Modifiers, MouseButtons},
    shell::{Settings, Stats},
    system::{DemoSystem, SystemPort},
    ui::Ui,
};
use alloc::vec::Vec;
use orbita_abi::appearance::Language;

const PATH: &str = "/home/user/Рабочий стол/Старт.md";

fn open(source: &str) -> (EditorApp, Box<dyn SystemPort>) {
    let mut sys = DemoSystem::boxed();
    let _ = sys.mkdir("/home/user/Рабочий стол");
    sys.write_file(PATH, source.as_bytes()).unwrap();
    assert_eq!(AppKind::document(PATH), AppKind::Editor);
    (EditorApp::new(Some(PATH), sys.as_mut()), sys)
}

fn draw(
    app: &mut EditorApp,
    sys: &mut dyn SystemPort,
    ui: &mut Ui,
    input: FrameInput,
) -> Vec<Request> {
    let area = Rect::new(0., 0., input.width as f32, input.height as f32);
    let mut requests = Vec::new();
    ui.begin(&input);
    app.ui(
        &mut AppCx {
            ui,
            sys,
            settings: &mut Settings::default(),
            stats: &Stats::default(),
            requests: &mut requests,
            focused: true,
            wid: 1,
        },
        area,
    );
    ui.end();
    ui.p.end_frame();
    requests
}

fn input(time: f64) -> FrameInput {
    FrameInput {
        width: 824,
        height: 564,
        scale: 1.,
        time,
        ..Default::default()
    }
}

#[test]
fn start_document_is_inert_until_edit_and_keeps_tabs_newlines_and_unsaved_changes() {
    let raw = "\u{feff}# Заголовок\r\n\r\n1. **Текст** и `команда`.\r\n";
    let (mut app, mut sys) = open(raw);
    let mut ui = Ui::new();
    let mut event = input(1.);
    event.text = "ignored".into();
    assert!(draw(&mut app, sys.as_mut(), &mut ui, event).is_empty());
    assert!(app.reading() && !app.dirty);
    let cached = app.reader.page.as_deref().unwrap() as *const Page;
    draw(&mut app, sys.as_mut(), &mut ui, input(1.1));
    assert!(core::ptr::eq(cached, app.reader.page.as_deref().unwrap()));
    let shortcut = |time| {
        let mut x = input(time);
        x.keys.push(KeyEvent {
            key: Key::Char('m'),
            down: true,
            mods: Modifiers {
                ctrl: true,
                ..Default::default()
            },
        });
        x
    };
    draw(&mut app, sys.as_mut(), &mut ui, shortcut(1.2));
    assert!(!app.reading());
    let mut change = input(1.3);
    change.text = "!".into();
    draw(&mut app, sys.as_mut(), &mut ui, change);
    assert!(app.dirty);
    draw(&mut app, sys.as_mut(), &mut ui, shortcut(1.4));
    assert!(app.reading() && app.dirty);
    assert!(
        app.reader.page.as_ref().unwrap().runs[0]
            .text
            .starts_with('!')
    );
    assert_eq!(sys.read_file(PATH).unwrap(), raw.as_bytes());
    assert!(app.open_tab(None, sys.as_mut()));
    assert!(!app.reading());
    assert!(app.open_tab(Some(PATH), sys.as_mut()));
    assert!(app.reading() && app.dirty);
    app.save_document(sys.as_mut()).unwrap();
    assert_eq!(
        sys.read_file(PATH).unwrap(),
        raw.replace('#', "!#").as_bytes()
    );
}

#[test]
fn markup_is_data_and_only_canonical_web_links_are_targets() {
    let source = [
        "# Home",
        "- item",
        "1. step",
        "- [x] done",
        "> [!TIP]",
        "> Read this",
        "```rust",
        "[test](https://example.test/code)",
        "```",
        "<script>alert(1)</script><img src='https://example.test/image'>",
        "[bad](javascript:alert(1)) [local](file:///x) [private](https://user@example.test/)",
        "![external](https://example.test/pixel) [docs](https://docs.example.test/a?q=1)",
    ]
    .map(String::from);
    let page = Page::compose(
        &source,
        (320., 16., 0, Language::English),
        &mut Fonts::new(),
    )
    .unwrap();
    assert_eq!(page.links, ["https://docs.example.test/a?q=1"]);
    assert!(page.runs.iter().any(|run| run.text.contains("<script>")));
    assert!(page.runs.iter().any(|run| matches!(run.tone, Tone::Code)));
    assert!(
        page.blocks
            .iter()
            .any(|b| matches!(b.shape, Shape::Check(true)))
    );
    assert!(
        page.blocks
            .iter()
            .any(|b| matches!(b.shape, Shape::Aside { warning: false }))
    );
    assert!(
        page.blocks
            .iter()
            .any(|b| matches!(b.shape, Shape::Code { .. }))
    );
}

#[test]
fn visible_links_need_a_release_and_code_copy_never_launches_a_command() {
    let (mut app, mut sys) = open("[Read](https://example.test/guide)\n```sh\necho привет\n```");
    let mut ui = Ui::new();
    assert!(draw(&mut app, sys.as_mut(), &mut ui, input(0.1)).is_empty());
    let area = app.layout(&ui, Rect::new(0., 0., 824., 564.)).area;
    let page = app.reader.page.as_ref().unwrap();
    let origin = Vec2::new((824. - page.key.0) * 0.5, area.y);
    let link = page.runs[0].bounds.translate(origin).center();
    let code = page.blocks[0].bounds.translate(origin);
    let copy = Vec2::new(code.right() - 20., code.y + 18.);
    let mut click = |p, now| {
        let mut event = input(now);
        event.mouse = Some(p);
        event.buttons = MouseButtons(1);
        assert!(draw(&mut app, sys.as_mut(), &mut ui, event).is_empty());
        let mut event = input(now + 0.05);
        event.mouse = Some(p);
        draw(&mut app, sys.as_mut(), &mut ui, event)
    };
    assert!(
        matches!(&click(link,1.)[..],[Request::Open(AppKind::Browser,Some(url))] if url=="https://example.test/guide")
    );
    assert!(click(copy, 2.).is_empty());
    assert_eq!(ui.clipboard.text(), "echo привет");
    assert!(!app.dirty);
}

#[test]
fn narrow_and_wide_layouts_keep_long_words_and_unicode_inside_the_column() {
    let mut fonts = Fonts::new();
    let source = [
        String::from("## Проверка строк"),
        "ДлинноеСлово".repeat(80),
        String::from("```sh"),
        "cargo ".repeat(50),
        String::from("```"),
        String::from("**Жирный** и `путь`"),
    ];
    for width in [166., 260., 390., 720.] {
        let page = Page::compose(&source, (width, 18., 0, Language::Russian), &mut fonts).unwrap();
        assert!(
            page.runs
                .iter()
                .all(|run| run.bounds.right() <= width + 0.1)
        );
        assert!(page.runs.iter().any(|r| r.tone == Tone::InlineCode));
        assert!(
            page.runs
                .windows(2)
                .all(|pair| pair[0].bounds.y <= pair[1].bounds.y)
        );
    }
    assert!(
        Page::compose(
            &["x".repeat(16_385)],
            (260., 16., 0, Language::English),
            &mut fonts
        )
        .is_none()
    );
}

#[test]
fn phone_controls_and_keyboard_scroll_preserve_the_reading_position() {
    let (mut app, mut sys) = open(&"1. Read this\n".repeat(50));
    let mut ui = Ui::new();
    ui.touch = true;
    ui.look.animations = false;
    let phone = |time| FrameInput {
        width: 390,
        height: 810,
        ..input(time)
    };
    draw(&mut app, sys.as_mut(), &mut ui, phone(0.1));
    let page = app.reader.page.as_ref().unwrap();
    assert!(page.blocks[0].bounds.right() + 8. <= page.runs[0].bounds.x);
    let mut event = phone(0.2);
    event.keys.push(KeyEvent {
        key: Key::Space,
        down: true,
        mods: Modifiers::default(),
    });
    draw(&mut app, sys.as_mut(), &mut ui, event);
    let scroll = app.reader.scroll;
    assert!(scroll > 100.);
    for (x, time, reading) in [(140., 0.5, false), (364., 0.9, true)] {
        for (delta, buttons) in [(0., 1), (0.05, 0)] {
            let mut event = phone(time + delta);
            event.mouse = Some(Vec2::new(x, 783.));
            event.buttons = MouseButtons(buttons);
            draw(&mut app, sys.as_mut(), &mut ui, event);
        }
        assert_eq!(app.reading(), reading);
        assert_eq!(app.reader.scroll, scroll);
    }
}
