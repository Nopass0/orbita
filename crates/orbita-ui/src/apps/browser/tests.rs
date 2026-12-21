use super::*;
use crate::{
    input::{FrameInput, KeyEvent, Modifiers},
    shell::{Settings, Stats},
    system::NullSystem,
    ui::Ui,
};
use document::Run;

fn frame(app: &mut BrowserApp, ui: &mut Ui, input: FrameInput) {
    sized(app, ui, input, 980., 640., 560.);
}

fn sized(app: &mut BrowserApp, ui: &mut Ui, input: FrameInput, w: f32, h: f32, bar: f32) {
    ui.begin(&FrameInput {
        time: ui.now + 0.23,
        width: 1024,
        height: 768,
        scale: 1.,
        ..input
    });
    let mut cx = AppCx {
        ui,
        focused: true,
        wid: 1,
        sys: &mut NullSystem,
        settings: &mut Settings::default(),
        stats: &Stats::default(),
        requests: &mut Vec::new(),
    };
    app.title_bar(&mut cx, Rect::new(130., 4., bar, 32.));
    app.ui(&mut cx, Rect::new(0., 40., w, h));
    ui.end();
}

fn click(app: &mut BrowserApp, ui: &mut Ui, x: f32, y: f32) {
    use crate::input::MouseButtons;
    for buttons in [MouseButtons::LEFT, 0] {
        frame(
            app,
            ui,
            FrameInput {
                mouse: Some(Vec2::new(x, y)),
                buttons: MouseButtons(buttons),
                ..Default::default()
            },
        );
    }
}

fn inspection(tab: &str, text: &str, forward: bool) -> Vec<u8> {
    Page {
        url: format!("orbita:devtools/{tab}"),
        status: "1 / 2".into(),
        forward,
        runs: alloc::vec![Run {
            role: Role::Code,
            text: text.into(),
            target: String::new()
        }],
        ..Page::default()
    }
    .encode()
    .unwrap()
    .into_bytes()
}

#[test]
fn inspector_mouse_tabs_copy_filter_pagination_and_close_preserve_document() {
    let (mut app, mut ui) = with_page(alloc::vec![
        Run {
            role: Role::Field,
            text: "Query".into(),
            target: "0:0".into()
        },
        Run {
            role: Role::Paragraph,
            text: "A long page ".repeat(4000),
            target: String::new()
        },
    ]);
    frame(&mut app, &mut ui, key(Key::Tab, false));
    frame(
        &mut app,
        &mut ui,
        FrameInput {
            text: "draft".into(),
            ..Default::default()
        },
    );
    frame(&mut app, &mut ui, key(Key::F(12), false));
    assert!(app.inspector.open);
    let q = app.remote.as_mut().unwrap();
    assert_eq!(q.take().unwrap(), b"devtools\nelements\n0\n");
    q.reply(inspection("elements", "    9  <main>", true));
    frame(&mut app, &mut ui, FrameInput::default());
    click(&mut app, &mut ui, 928., 438.);
    assert_eq!(ui.clipboard.text(), "<main>");
    click(&mut app, &mut ui, 890., 438.);
    let q = app.remote.as_mut().unwrap();
    assert_eq!(q.take().unwrap(), b"devtools\nelements\n1\n");
    q.reply(inspection("elements", "   42  <div>", false));
    frame(&mut app, &mut ui, FrameInput::default());
    click(&mut app, &mut ui, 175., 438.);
    let q = app.remote.as_mut().unwrap();
    assert_eq!(q.take().unwrap(), b"devtools\nnetwork\n0\n");
    q.reply(inspection("network", "GET localhost   200", false));
    frame(&mut app, &mut ui, FrameInput::default());
    click(&mut app, &mut ui, 282., 438.);
    let q = app.remote.as_mut().unwrap();
    assert_eq!(q.take().unwrap(), b"devtools\nsource\n0\n");
    q.reply(inspection("source", "   17  <p>Текст</p>", false));
    frame(&mut app, &mut ui, FrameInput::default());
    click(&mut app, &mut ui, 412., 438.);
    frame(
        &mut app,
        &mut ui,
        FrameInput {
            text: "Текст".into(),
            ..Default::default()
        },
    );
    assert_eq!(
        app.remote.as_mut().unwrap().take().unwrap(),
        "devtools\nsource\n0\nТекст".as_bytes()
    );
    frame(&mut app, &mut ui, key(Key::F(12), false));
    assert!(!app.inspector.open);
    app.remote
        .as_mut()
        .unwrap()
        .reply(inspection("source", "    1  stale", false));
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.forms[&0].edit.text, "draft");
    assert_eq!(app.page.url, "http://localhost/");
    assert_eq!(app.scroll, 0.);
    assert!(app.remote.as_mut().unwrap().idle());
}

#[test]
fn narrow_chrome_retains_the_address_start_form_and_devtools() {
    let mut app = BrowserApp::connect(None);
    let mut ui = Ui::new();
    let view = Page {
        url: "orbita:home".into(),
        title: "Домой".into(),
        runs: alloc::vec![
            Run {
                role: Role::Field,
                text: "Искать".into(),
                target: "0:0".into()
            },
            Run {
                role: Role::Submit,
                text: "Поиск".into(),
                target: "0".into()
            },
            Run {
                role: Role::Section,
                text: "Полезные ссылки".into(),
                target: String::new()
            },
            Run {
                role: Role::Link,
                text: "Страница".into(),
                target: "http://localhost/".into()
            },
        ],
        ..Page::default()
    };
    let q = app.remote.as_mut().unwrap();
    assert_eq!(q.take().unwrap(), b"open\norbita:home");
    q.reply(view.encode().unwrap().into_bytes());
    for input in [
        FrameInput::default(),
        key(Key::Tab, false),
        FrameInput {
            text: "abc".into(),
            ..Default::default()
        },
        key(Key::F(12), false),
        FrameInput::default(),
        key(Key::Char('l'), true),
        FrameInput {
            text: "example.org".into(),
            ..Default::default()
        },
    ] {
        sized(&mut app, &mut ui, input, 360., 196., 92.);
    }
    assert!(app.inspector.open);
    assert_eq!(app.forms[&0].edit.text, "abc");
    assert_eq!(app.address.edit.text, "example.org");
    assert!(app.address.offset > 0.);
}

fn key(key: Key, ctrl: bool) -> FrameInput {
    let mods = Modifiers {
        ctrl,
        ..Modifiers::default()
    };
    FrameInput {
        keys: alloc::vec![KeyEvent {
            key,
            mods,
            down: true
        }],
        mods,
        ..FrameInput::default()
    }
}

#[test]
fn address_and_link_dispatch_use_the_owning_mailbox() {
    let mut app = BrowserApp::connect(None);
    let mut ui = Ui::new();
    let page = Page {
        title: "Главная".into(),
        url: "orbita:home".into(),
        runs: alloc::vec![Run {
            role: Role::Link,
            text: "Открыть".into(),
            target: "http://localhost/".into()
        }],
        ..Page::default()
    };
    let q = app.remote.as_mut().unwrap();
    assert_eq!(q.take().unwrap(), b"open\norbita:home");
    q.reply(page.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    frame(&mut app, &mut ui, key(Key::Tab, false));
    frame(&mut app, &mut ui, key(Key::Enter, false));
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"link\n0");
    frame(&mut app, &mut ui, key(Key::Char('l'), true));
    let long = format!("https://example.org/{}", "ссылка".repeat(20));
    frame(
        &mut app,
        &mut ui,
        FrameInput {
            text: long.clone(),
            ..Default::default()
        },
    );
    assert_eq!(app.address.edit.text, long);
    assert!(app.address.offset > 10.);
    app.remote
        .as_mut()
        .unwrap()
        .reply(page.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.address.edit.text, long);
    frame(&mut app, &mut ui, key(Key::Enter, false));
    assert_eq!(
        app.remote.as_mut().unwrap().take().unwrap(),
        format!("open\n{long}").as_bytes()
    );
}

fn with_page(runs: Vec<Run>) -> (BrowserApp, Ui) {
    let page = Page {
        url: "http://localhost/".into(),
        title: "Тест".into(),
        runs,
        ..Page::default()
    };
    let mut app = BrowserApp::connect(Some(&page.url));
    let queue = app.remote.as_mut().unwrap();
    assert_eq!(queue.take().unwrap(), b"open\nhttp://localhost/");
    queue.reply(page.encode().unwrap().into_bytes());
    let mut ui = Ui::new();
    frame(&mut app, &mut ui, FrameInput::default());
    (app, ui)
}

#[test]
fn bounded_width_and_find_work_inside_long_unicode_runs() {
    let long = format!(
        "{}\nМаяк\n{}\nМаяк",
        "строка\n".repeat(80),
        "текст\n".repeat(60)
    );
    let (mut app, mut ui) = with_page(alloc::vec![Run {
        role: Role::Code,
        text: long.clone(),
        target: String::new()
    }]);
    assert!(app.flow.height > 2000.);
    frame(&mut app, &mut ui, key(Key::Char('f'), true));
    frame(
        &mut app,
        &mut ui,
        FrameInput {
            text: "маяк".into(),
            ..Default::default()
        },
    );
    let first = app.scroll;
    assert!(first > 800.);
    let hits = &app.search.as_ref().unwrap().hits;
    assert_eq!(hits.len(), 2);
    assert_eq!(&long[hits[0].1..hits[0].2], "Маяк");
    frame(&mut app, &mut ui, key(Key::Enter, false));
    assert!(app.scroll > first + 400.);
    frame(&mut app, &mut ui, key(Key::Escape, false));
    assert!(app.search.is_none());
    frame(&mut app, &mut ui, key(Key::Home, false));
    assert_eq!(app.scroll, 0.);
    frame(&mut app, &mut ui, key(Key::PageDown, false));
    assert!(app.scroll > 100.);
    let styles = Styles::new(&app.panel, &ui, 200);
    app.page.runs[0].text = "鏡🌈Я".repeat(40);
    app.flow.measure(&app.page, &styles, &mut ui, 12.);
    assert_eq!(app.flow.pieces.len(), 120);
    assert!(
        app.flow
            .pieces
            .iter()
            .all(|p| app.page.runs[0].text.get(p.bytes.clone()).is_some())
    );
}

#[test]
fn form_fields_are_independent_and_enter_submits_once() {
    let (mut app, mut ui) = with_page(alloc::vec![
        Run {
            role: Role::Field,
            text: "Query".into(),
            target: "0:0".into()
        },
        Run {
            role: Role::Field,
            text: "Page".into(),
            target: "0:1".into()
        },
        Run {
            role: Role::Submit,
            text: "Go".into(),
            target: "0".into()
        }
    ]);
    for input in ["дом", "2"] {
        frame(&mut app, &mut ui, key(Key::Tab, false));
        frame(
            &mut app,
            &mut ui,
            FrameInput {
                text: input.into(),
                ..Default::default()
            },
        );
    }
    frame(&mut app, &mut ui, key(Key::Enter, false));
    let channel = app.remote.as_mut().unwrap();
    assert_eq!(
        channel.take().unwrap(),
        "submit\n0\n0\tдом\n1\t2".as_bytes()
    );
    assert_eq!(channel.take(), None);
}

#[test]
fn wide_articles_center_lines_and_measure_independent_buttons() {
    let (mut app, mut ui) = with_page(alloc::vec![
        Run {
            role: Role::Heading,
            text: "Heading".into(),
            target: String::new()
        },
        Run {
            role: Role::Submit,
            text: "Send".into(),
            target: "dom:1".into()
        }
    ]);
    let styles = Styles::new(&app.panel, &ui, 100);
    app.flow.measure(&app.page, &styles, &mut ui, 1740.);
    let x = app.flow.pieces[0].rect.x;
    let button = app.flow.pieces[1].rect;
    assert!(x > 300. && button.x == x && button.w < 200.);
    app.flow.measure(&app.page, &styles, &mut ui, 246.);
    assert!(app.flow.pieces.iter().all(|p| p.rect.right() <= 246.));
}

#[test]
fn live_field_roundtrip_updates_text_without_restarting_scroll() {
    let mut runs = alloc::vec![
        Run {
            role: Role::Field,
            text: "Query".into(),
            target: "dom:11\tstart".into()
        },
        Run {
            role: Role::Submit,
            text: "Update".into(),
            target: "dom:12\t".into()
        },
        Run {
            role: Role::Code,
            text: "line\n".repeat(100),
            target: String::new()
        },
    ];
    let (mut app, mut ui) = with_page(runs.clone());
    assert_eq!(app.forms[&0].edit.text, "start");
    app.forms.get_mut(&0).unwrap().edit.set("Мир");
    app.follow(1);
    let q = app.remote.as_mut().unwrap();
    assert_eq!(q.take().unwrap(), "event\n1\n0\tМир".as_bytes());
    runs[0].target = "dom:11\tМИР".into();
    q.reply(
        Page {
            url: "http://localhost/".into(),
            runs,
            ..Default::default()
        }
        .encode()
        .unwrap()
        .into_bytes(),
    );
    let generation = app.generation;
    app.scroll = 20.;
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.forms[&0].edit.text, "МИР");
    assert_eq!(app.generation, generation);
    assert!(app.scroll > 0.);
}

#[test]
fn a_lazy_preview_cannot_swap_the_page_or_delay_queueing_a_click() {
    let (mut app, mut ui) = with_page(alloc::vec![
        Run {
            role: Role::Image,
            text: "Photo".into(),
            target: "http://localhost/image".into()
        },
        Run {
            role: Role::Link,
            text: "Read".into(),
            target: "http://localhost/next".into()
        }
    ]);
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"image\n0");
    frame(&mut app, &mut ui, key(Key::Tab, false));
    frame(&mut app, &mut ui, key(Key::Enter, false));
    app.remote.as_mut().unwrap().reply(
        document::picture(1, 1, &[10, 200, 255])
            .unwrap()
            .into_bytes(),
    );
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.page.title, "Тест");
    assert!(app.pictures.get(&0).unwrap().is_some());
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"link\n1");
}
