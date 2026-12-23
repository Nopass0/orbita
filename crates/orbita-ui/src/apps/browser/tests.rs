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
fn localized_engine_actions_remain_window_owned_and_wait_for_a_checked_page() {
    let (mut app, mut ui) = with_page(alloc::vec![Run {
        role: Role::Paragraph,
        text: "engine:servo-media\nhttps://example.org/".into(),
        target: String::new(),
    }]);
    assert_eq!(app.engine, "native");
    for mode in ["native", "servo", "servo-media"] {
        let ru = app.panel.control_label(mode, Language::Russian).unwrap();
        let en = app.panel.control_label(mode, Language::English).unwrap();
        assert_ne!(ru.0, en.0);
        assert!(ru.1.is_some() && en.1.is_some());
        assert!(CONTROLS.iter().any(|(name, action)|
            *name == format!("browser.{mode}") && matches!(action, Action::Engine(token) if token == &mode)));
    }

    app.activate(&mut AppCx {
        ui: &mut ui,
        focused: true,
        wid: 1,
        sys: &mut NullSystem,
        settings: &mut Settings::default(),
        stats: &Stats::default(),
        requests: &mut Vec::new(),
    }, Action::Engine("servo-media"));
    let endpoint = app.remote.as_mut().unwrap();
    assert_eq!(endpoint.take().unwrap(), b"engine\nservo-media");
    endpoint.reply(b"servo-measure".to_vec());
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.engine, "native");
    let endpoint = app.remote.as_mut().unwrap();
    assert_eq!(endpoint.take().unwrap(), b"servo-view\n980,640,0,0");
    let page = Page {
        url: "servo:https://example.org/".into(),
        next_tick: Some(32),
        ..Page::default()
    };
    endpoint.reply(format!("engine:servo-media\n{}", page.encode().unwrap()).into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.engine, "servo-media");
    assert_eq!(app.address.edit.text, "https://example.org/");
    assert_eq!(app.session_arg().as_deref(), Some("servo:https://example.org/"));
    frame(&mut app, &mut ui, FrameInput::default());
    let endpoint = app.remote.as_mut().unwrap();
    assert_eq!(endpoint.take().unwrap(), b"tick");
    endpoint.reply(b"engine:servo\nnot a document".to_vec());
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.engine, "servo-media");
}

#[test]
fn servo_initial_measurement_and_settled_resize_use_the_visible_document() {
    let address = "servo:https://example.org/";
    let mut app = BrowserApp::connect(Some(address));
    let mut ui = Ui::new();
    let endpoint = app.remote.as_mut().unwrap();
    assert_eq!(endpoint.take().unwrap(), b"open\nservo:https://example.org/");
    endpoint.reply(b"servo-measure".to_vec());
    frame(&mut app, &mut ui, FrameInput::default());
    let endpoint = app.remote.as_mut().unwrap();
    assert_eq!(endpoint.take().unwrap(), b"servo-view\n980,640,0,0");
    let mut page = Page {
        url: address.into(),
        runs: alloc::vec![Run {
            role: Role::Image,
            target: "servo:live".into(),
            text: "Servo".into(),
        }],
        ..Page::default()
    };
    page.appearance.viewport = document::Viewport::decode("980,640,0,0");
    endpoint.reply(page.encode().unwrap().into_bytes());
    let frame = Arc::new(BitmapWallpaper::from_browser_rgb24(
        980, 640, &alloc::vec![0x73; 980 * 640 * 3],
    ).unwrap());
    assert!(app.present_frame(frame.clone()));
    for w in [980., 1370., 1490., 1920.] {
        sized(&mut app, &mut ui, FrameInput::default(), w, 640., 560.);
        assert!(app.remote.as_mut().unwrap().idle());
    }
    sized(&mut app, &mut ui, FrameInput::default(), 1920., 640., 560.);
    let endpoint = app.remote.as_mut().unwrap();
    assert_eq!(endpoint.take().unwrap(), b"viewport\n1920,640,0,0");
    endpoint.reply(b"idle\n0".to_vec());
    for _ in 0..3 {
        sized(&mut app, &mut ui, FrameInput::default(), 1920., 640., 560.);
        assert!(app.remote.as_mut().unwrap().idle());
    }
    assert!(Arc::ptr_eq(app.frame.as_ref().unwrap(), &frame));
}

#[test]
fn servo_workspace_accepts_full_hd_without_copying_or_replacing_pending_pixels() {
    let mut app = BrowserApp::connect(Some("servo:https://example.org/"));
    let image = Arc::new(BitmapWallpaper::from_browser_rgb24(
        1920, 1080, &alloc::vec![0x73; 1920 * 1080 * 3],
    ).unwrap());
    assert!(app.present_frame(image.clone()));
    assert!(Arc::ptr_eq(app.pending_frame.as_ref().unwrap(), &image));
    assert!(!app.present_frame(image.clone()));
    assert!(!BrowserApp::new(None).present_frame(image));
}

#[test]
fn servo_frame_is_paired_with_its_reply_and_never_painted_for_another_document() {
    let mut page = Page {
        url: "servo:https://example.org/".into(),
        runs: alloc::vec![Run {
            role: Role::Image,
            target: "servo:surface".into(),
            text: "Servo".into(),
        }],
        ..Page::default()
    };
    let mut app = BrowserApp::connect(Some(&page.url));
    let mut ui = Ui::new();
    let image = Arc::new(BitmapWallpaper::from_rgb24(640, 360, &alloc::vec![83; 640*360*3]).unwrap());
    assert!(app.remote.as_mut().unwrap().take().is_some());
    assert!(app.present_frame(image.clone()));
    assert!(!app.present_frame(image.clone()));
    assert!(app.frame.is_none());
    app.remote.as_mut().unwrap().reply(page.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert!(Arc::ptr_eq(app.frame.as_ref().unwrap(), &image));
    assert!(app.pending_frame.is_none());
    assert!(app.remote.as_mut().unwrap().idle(), "must not fetch an image preview");
    assert!(!app.page.secure);

    app.command("bookmark".into());
    assert!(app.remote.as_mut().unwrap().take().is_some());
    app.remote.as_mut().unwrap().reply(page.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert!(app.frame.is_some());
    app.command("open\nhttps://example.org/".into());
    assert!(app.remote.as_mut().unwrap().take().is_some());
    page.url = "https://example.org/".into();
    assert!(app.present_frame(image));
    app.remote.as_mut().unwrap().reply(page.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert!(app.frame.is_none());
    assert!(app.pending_frame.is_none());
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"image\n0");
}

#[test]
fn servo_surface_routes_input_and_drops_pending_text_on_navigation() {
    let mut page = Page {
        url: "servo:https://example.org/".into(),
        runs: alloc::vec![Run {
            role: Role::Image,
            target: "servo:live".into(),
            text: "Servo".into(),
        }],
        ..Page::default()
    };
    let mut app = BrowserApp::connect(Some(&page.url));
    let mut ui = Ui::new();
    let image = Arc::new(BitmapWallpaper::from_rgb24(640, 360, &alloc::vec![83; 640*360*3]).unwrap());
    assert!(app.remote.as_mut().unwrap().take().is_some());
    assert!(app.present_frame(image.clone()));
    app.remote.as_mut().unwrap().reply(page.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    click(&mut app, &mut ui, 490., 55.);
    assert!(app.remote.as_mut().unwrap().idle(), "letterbox is not clickable");
    click(&mut app, &mut ui, 490., 360.);
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"servo\nclick\n320 180");
    for text in ["Пр", "ивет"] {
        frame(&mut app, &mut ui, FrameInput { text: text.into(), ..FrameInput::default() });
    }
    assert!(app.present_frame(image.clone()));
    app.remote.as_mut().unwrap().reply(page.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), "servo\ntext\nПривет".as_bytes());
    frame(&mut app, &mut ui, FrameInput { text: "old".into(), ..FrameInput::default() });
    page.url.push_str("next");
    assert!(app.present_frame(image));
    app.remote.as_mut().unwrap().reply(page.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert!(app.remote.as_mut().unwrap().idle(), "input never crosses navigation");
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
    app.flow.measure(&app.page, &styles, &mut ui, 12., None);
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
    app.flow.measure(&app.page, &styles, &mut ui, 1740., None);
    let x = app.flow.pieces[0].rect.x;
    let button = app.flow.pieces[1].rect;
    assert!(x > 300. && button.x == x && button.w < 200.);
    app.flow.measure(&app.page, &styles, &mut ui, 246., None);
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

#[test]
fn author_images_keep_intrinsic_size_and_restore_the_desktop_theme() {
    let (mut app, mut ui) = with_page(alloc::vec![
        Run {
            role: Role::Image,
            text: "logo".into(),
            target: "http://localhost/logo".into(),
        },
        Run {
            role: Role::Field,
            text: "Search".into(),
            target: "0:0".into(),
        },
    ]);
    app.page.appearance.canvas = 0xffffffff;
    app.page.appearance.spans.push(document::Span {
        start: 0,
        end: 1,
        text: document::TextAppearance {
            align: 2,
            ..Default::default()
        },
    });
    let shell = ui.theme;
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"image\n0");
    frame(&mut app, &mut ui, FrameInput::default());
    let pending = app.flow.pieces[0].rect;
    assert!(pending.h < 100.);
    app.remote.as_mut().unwrap().reply(
        document::picture(272, 92, &alloc::vec![100; 272 * 92 * 3])
            .unwrap()
            .into_bytes(),
    );
    frame(&mut app, &mut ui, FrameInput::default());
    let image = app.flow.pieces[0].rect;
    assert_eq!((image.w, image.h), (272., 92.));
    assert!((image.x * 2. + image.w - 972.).abs() < 1.);
    assert!(app.flow.pieces[1].rect.y >= image.bottom());
    assert_eq!(ui.theme, shell);
    sized(&mut app, &mut ui, FrameInput::default(), 175., 300., 145.);
    let narrow = app.flow.pieces[0].rect;
    assert!(narrow.right() < 175.);
    assert!((narrow.w / narrow.h - 272. / 92.).abs() < 0.001);
    frame(&mut app, &mut ui, key(Key::F(9), false));
    assert!(app.flow.pieces[0].rect.w > 272.);
    assert_eq!(ui.theme, shell);
}

#[test]
fn icon_in_a_text_run_uses_native_pixels_and_zoom_without_a_card() {
    let (mut app, mut ui) = with_page(alloc::vec![
        Run {
            role: Role::Paragraph,
            text: "Input".into(),
            target: String::new(),
        },
        Run {
            role: Role::Image,
            text: "".into(),
            target: "http://localhost/keyboard".into(),
        },
    ]);
    app.page.appearance.canvas = 0xffffffff;
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"image\n1");
    app.remote.as_mut().unwrap().reply(
        document::picture(27, 23, &[100; 27 * 23 * 3])
            .unwrap()
            .into_bytes(),
    );
    frame(&mut app, &mut ui, FrameInput::default());
    let text = app.flow.pieces[0].rect;
    let icon = app.flow.pieces[1].rect;
    assert_eq!((icon.w, icon.h), (27., 23.));
    assert_eq!(text.y, icon.y);
    assert!(icon.x >= text.right());
    app.zoom = 200;
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.flow.pieces[1].rect.w, 54.);
}

#[test]
fn author_grid_aligns_columns_clips_long_text_and_reader_mode_is_reversible() {
    use document::{Block, Span, TextAppearance};
    let runs = ["left", "right", "third", "tail"]
        .into_iter()
        .map(|s| Run {
            role: Role::Paragraph,
            text: s.into(),
            target: String::new(),
        })
        .collect();
    let (mut app, mut ui) = with_page(runs);
    let a = &mut app.page.appearance;
    a.canvas = 0x18385bff;
    a.spans.push(Span {
        start: 0,
        end: 3,
        text: TextAppearance {
            size: 28,
            line: 36,
            weight: 2,
            align: 2,
            ink: 0xffffffff,
            ..Default::default()
        },
    });
    a.blocks.push(Block {
        start: 0,
        end: 3,
        max_width: 720,
        center: true,
        padding: [16; 4],
        gap: 12,
        columns: 2,
        ..Default::default()
    });
    for i in 0..3 {
        a.blocks.push(Block {
            start: i,
            end: i + 1,
            background: 0x234456ff,
            height: 80,
            padding: [10; 4],
            radius: 12,
            ..Default::default()
        });
    }
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.flow.decorations.len(), 4);
    let left = app.flow.decorations[1].rect;
    let right = app.flow.decorations[2].rect;
    let third = app.flow.decorations[3].rect;
    assert!(left.right() + 11.99 <= right.x && right.x + right.w <= 980.);
    assert_eq!(left.y, right.y);
    assert!(third.y >= left.bottom() + 11.99);
    let p = app.flow.pieces[0].rect;
    assert_eq!(p.h, 36.);
    assert!((p.x + p.w * 0.5 - left.x - left.w * 0.5).abs() < 0.1);
    assert!(app.flow.y[3] >= third.bottom());
    let old = app.flow.height;
    frame(&mut app, &mut ui, key(Key::F(9), false));
    assert!(app.reader && app.flow.decorations.is_empty());
    assert!(app.flow.height < old);
    frame(&mut app, &mut ui, key(Key::F(9), false));
    assert!(!app.reader);
    assert_eq!(app.flow.height, old);
    app.page.runs[0].text = "A long wrapping column ".repeat(100);
    app.flow = Flow::default();
    sized(&mut app, &mut ui, FrameInput::default(), 360., 460., 200.);
    assert!(
        app.flow
            .pieces
            .windows(2)
            .all(|p| p[0].rect.y <= p[1].rect.y)
    );
    assert!(app.flow.pieces.iter().all(|p| p.rect.right() <= 360.));
    assert!(app.flow.height > old);
}

#[test]
fn only_style_changes_remeasure_live_documents_and_retain_scroll() {
    use document::{Span, TextAppearance};
    let (mut app, mut ui) = with_page(alloc::vec![Run {
        role: Role::Paragraph,
        text: "Word ".repeat(1000),
        target: String::new()
    }]);
    let old = app.flow.height;
    app.scroll = 80.;
    let mut page = Page::decode(&app.page.encode().unwrap()).unwrap();
    page.appearance.spans.push(Span {
        start: 0,
        end: 1,
        text: TextAppearance {
            size: 38,
            face: 2,
            ..Default::default()
        },
    });
    app.command("event\n0".into());
    let channel = app.remote.as_mut().unwrap();
    assert_eq!(channel.take().unwrap(), b"event\n0");
    channel.reply(page.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert!(app.flow.height > old);
    assert_eq!(app.scroll, 80.);
}

#[test]
fn timed_turns_wait_for_idle_and_never_apply_a_click_to_a_replaced_link() {
    let (mut app, mut ui) = with_page(alloc::vec![Run {
        role: Role::Link,
        text: "Before".into(),
        target: "http://localhost/old".into()
    }]);
    app.tick_at = Some(ui.now);
    frame(&mut app, &mut ui, FrameInput::default());
    assert!(app.automatic && !app.busy);
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"tick");
    app.follow(0);
    let mut updated = Page::decode(&app.page.encode().unwrap()).unwrap();
    updated.runs[0].target = "http://localhost/new".into();
    updated.next_tick = Some(500);
    app.remote
        .as_mut()
        .unwrap()
        .reply(updated.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert!(app.remote.as_mut().unwrap().idle());
    assert!(app.deferred.is_none() && app.tick_at.is_some());
    for _ in 0..3 {
        frame(&mut app, &mut ui, FrameInput::default());
    }
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"tick");
    app.follow(0);
    app.remote.as_mut().unwrap().reply(b"idle\n0".to_vec());
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.remote.as_mut().unwrap().take().unwrap(), b"link\n0");
    assert!(app.tick_at.is_none());
}

#[test]
fn console_shortcut_opens_the_same_detached_inspector_without_navigation() {
    let (mut app, mut ui) = with_page(alloc::vec![Run {
        role: Role::Paragraph,
        text: "Visible".into(),
        target: String::new()
    }]);
    let mut input = key(Key::Char('j'), true);
    input.mods.shift = true;
    input.keys[0].mods.shift = true;
    frame(&mut app, &mut ui, input);
    assert!(app.inspector.open);
    let q = app.remote.as_mut().unwrap();
    assert_eq!(q.take().unwrap(), b"devtools\nconsole\n0\n");
    q.reply(inspection(
        "console",
        "    1  error  Invalid response",
        false,
    ));
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.page.runs[0].text, "Visible");
    frame(&mut app, &mut ui, key(Key::F(12), false));
    assert!(!app.inspector.open);
}

#[test]
fn live_text_edits_coalesce_and_a_late_reply_does_not_replace_newer_text() {
    let (mut app, mut ui) = with_page(alloc::vec![Run {
        role: Role::Field,
        text: "Query".into(),
        target: "dom:91\t".into()
    }]);
    app.page.appearance.viewport = Some(document::Viewport::default());
    frame(&mut app, &mut ui, key(Key::Tab, false));
    if let Some((actual, _)) = app.pending_view {
        app.page.appearance.viewport = Some(actual);
    }
    for typed in ["A", "B"] {
        frame(
            &mut app,
            &mut ui,
            FrameInput {
                text: typed.into(),
                ..Default::default()
            },
        );
        assert!(app.remote.as_mut().unwrap().idle());
    }
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(
        app.remote.as_mut().unwrap().take().unwrap(),
        b"input\n0\nAB"
    );
    frame(
        &mut app,
        &mut ui,
        FrameInput {
            text: "C".into(),
            ..Default::default()
        },
    );
    let mut reply = Page::decode(&app.page.encode().unwrap()).unwrap();
    reply.runs[0].target = "dom:91\tab".into();
    app.remote
        .as_mut()
        .unwrap()
        .reply(reply.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.forms[&0].edit.text, "ABC");
    assert_eq!(
        app.remote.as_mut().unwrap().take().unwrap(),
        b"input\n0\nABC"
    );
    reply.runs[0].target = "dom:91\tabc".into();
    app.remote
        .as_mut()
        .unwrap()
        .reply(reply.encode().unwrap().into_bytes());
    frame(&mut app, &mut ui, FrameInput::default());
    assert_eq!(app.forms[&0].edit.text, "abc");
}

#[test]
fn physical_zoom_shortcuts_reach_the_document_and_ctrl_zero_resets() {
    let (mut app, mut ui) = with_page(alloc::vec![Run {
        role: Role::Paragraph,
        text: "Zoom this text".into(),
        target: String::new()
    }]);
    for (symbol, percent) in [('=', 110), ('+', 120), ('-', 110), ('0', 100)] {
        frame(&mut app, &mut ui, key(Key::Char(symbol), true));
        assert_eq!(app.zoom, percent);
        assert!(app.remote.as_mut().unwrap().idle());
    }
}

#[test]
fn viewport_coalesces_drag_updates_and_accounts_for_zoom_without_navigation() {
    let (mut app, mut ui) = with_page(alloc::vec![Run {
        role: Role::Paragraph,
        text: "Adaptive".into(),
        target: String::new()
    }]);
    app.page.appearance.viewport = Some(document::Viewport::default());
    app.zoom = 125;
    for w in [860., 790., 760., 740.] {
        sized(&mut app, &mut ui, FrameInput::default(), w, 500., 560.);
        assert!(app.remote.as_mut().unwrap().idle());
    }
    sized(&mut app, &mut ui, FrameInput::default(), 740., 500., 560.);
    let command = app.remote.as_mut().unwrap().take().unwrap();
    let value = core::str::from_utf8(&command)
        .unwrap()
        .strip_prefix("viewport\n")
        .unwrap();
    let size = document::Viewport::decode(value).unwrap();
    assert_eq!((size.width, size.height), (592, 400));
    app.remote.as_mut().unwrap().reply(b"idle\n0".to_vec());
    for _ in 0..3 {
        sized(&mut app, &mut ui, FrameInput::default(), 740., 500., 560.);
        assert!(app.remote.as_mut().unwrap().idle());
    }
    assert_eq!(app.page.appearance.viewport, Some(size));
    assert_eq!(app.page.runs[0].text, "Adaptive");
}
