use super::*;
#[cfg(feature = "system")]
use crate::{
    apps::{AppCx, Request},
    geom::Rect,
    input::{FrameInput, Key, KeyEvent, Modifiers},
    shell::{Settings, Stats},
    ui::Ui,
};
use crate::{
    gfx::text::Fonts,
    system::{DemoSystem, DirEntry, ExecOutput, SysInfo, WallClock},
};
use alloc::{boxed::Box, vec};

#[test]
fn relative_references_are_bound_to_the_source_origin() {
    let base = "http://10.0.2.2:8000/a/b.html?x=1";
    for (input, expected) in [
        ("../c.html", "http://10.0.2.2:8000/c.html"),
        (
            "/home/user/readme.md",
            "http://10.0.2.2:8000/home/user/readme.md",
        ),
        ("?new=1", "http://10.0.2.2:8000/a/b.html?new=1"),
        ("//127.0.0.1:99", "http://127.0.0.1:99/"),
        ("./x#title", "http://10.0.2.2:8000/a/x"),
    ] {
        assert_eq!(location::follow(base, input).unwrap(), expected);
    }
    for input in [
        "file:///home/user/readme.md",
        "javascript:alert()",
        "a\r\nHost: host",
        "http://u:p@1.2.3.4/",
        "orbita:home",
        "data:text/plain,hello",
    ] {
        assert!(location::follow(base, input).is_err(), "{input}");
    }
    assert_eq!(
        location::typed("https://10.0.2.2").unwrap(),
        "https://10.0.2.2/"
    );
    assert_eq!(
        location::typed("Example.Org/Я x").unwrap(),
        "https://example.org/%D0%AF%20x"
    );
    let secure = "https://example.org:8443/docs/guide";
    assert_eq!(
        location::follow(secure, "../x").unwrap(),
        "https://example.org:8443/x"
    );
    assert_eq!(
        location::follow(secure, "//other.org/").unwrap(),
        "https://other.org/"
    );
    assert_eq!(
        location::follow(secure, "/home/user/x").unwrap(),
        "https://example.org:8443/home/user/x"
    );
    assert!(location::follow(secure, "file:///etc/secret").is_err());
    assert_eq!(
        location::typed("file:///home/user/план.txt").unwrap(),
        "/home/user/план.txt"
    );
    assert_eq!(
        location::follow("/home/user/a.html", "Документы/план.txt").unwrap(),
        "/home/user/Документы/план.txt"
    );
}

#[test]
fn static_markup_and_styles_are_decoded_without_active_content() {
    let input = r#"<html><head><title>News &amp; links</title><style>
        .lead {color: #123;} #hidden {display:none;} h1 {font-size: 38px;}
        </style></head><body><h1 class="lead">Привет &#33;</h1>
        <p id=hidden>Hide me</p><script><a href="/wrong">alert(1)</a></script>
        <a href='p?q=a&amp;v=b' title="a>b"><b>Read</b> more</a>
        <p style="font-size:28px; color:#336699">Hello</p>
        <!-- hidden --><img alt='Image'></body></html>"#;
    let doc = Document::html(input, true).unwrap();
    assert_eq!(doc.title, "News & links");
    assert_eq!(doc.links, ["p?q=a&v=b"]);
    let texts = doc
        .spans
        .iter()
        .map(|s| s.content.as_str())
        .collect::<Vec<_>>();
    assert_eq!(texts, ["Привет !", "Read", " more", "Hello", "Image"]);
    assert_eq!(
        doc.spans[0].style.color,
        Some(crate::Color::rgb_hex(0x112233))
    );
    assert_eq!(doc.spans[0].style.text.size, 38.);
    assert_eq!(doc.spans[1].style.link, Some(0));
    assert_eq!(doc.spans[2].style.link, Some(0));
    assert_eq!(doc.spans[3].style.link, None);
    assert_eq!(doc.spans[3].style.text.size, 28.);
    let reader = Document::html(input, false).unwrap();
    assert!(reader.spans.iter().any(|s| s.content == "Hide me"));
    assert!(reader.spans.iter().all(|s| s.style.color.is_none()));
}

#[test]
fn dense_inline_documents_preserve_links_and_keep_separate_paragraph_and_box_bounds() {
    let content = "<p>See <a href='/guide'>details</a></p>".repeat(1150);
    let doc = Document::html(&content, true).unwrap();
    assert_eq!(doc.spans.len(), 2300);
    assert_eq!(doc.links.len(), 1150);
    assert!(matches!(
        Document::html(&"<div></div>".repeat(6200), true),
        Err(Problem::Limit)
    ));
}

#[test]
fn malformed_and_excessive_documents_are_bounded() {
    assert!(matches!(
        Document::html(&"<div>".repeat(49), true),
        Err(Problem::Limit)
    ));
    assert!(matches!(
        Document::html(&"<p>x</p>".repeat(2049), true),
        Err(Problem::Limit)
    ));
    for input in [
        "<script>secret",
        "<style>secret",
        "<!--secret",
        "<a href='secret",
    ] {
        let doc = Document::html(input, true).unwrap();
        assert!(doc.spans.is_empty(), "{input}");
    }
}

#[test]
fn reflow_handles_multibyte_characters_and_very_narrow_windows() {
    let mut fonts = Fonts::new();
    let doc = Document::plain("ёжик\n雪");
    let mut layout = Layout::default();
    layout.reflow(&doc, &mut fonts, 1., 100).unwrap();
    assert_eq!(layout.fragments.len(), 5);
    let old = layout.height;
    let joined = layout
        .fragments
        .iter()
        .map(|f| &doc.spans[f.span].content[f.range.clone()])
        .collect::<String>();
    assert_eq!(joined, "ёжик雪");
    layout.reflow(&doc, &mut fonts, 640., 100).unwrap();
    assert!(layout.height < old);
    assert!(!layout.changed(640., 100));
    assert!(layout.changed(640., 125));
}

pub(super) struct Transport {
    pub(super) inner: Box<dyn SystemPort>,
    pub(super) ticket: u64,
    pub(super) polls: u8,
    pub(super) cancelled: Vec<u64>,
}

impl SystemPort for Transport {
    fn http_start(&mut self, url: &str) -> Result<u64, String> {
        assert!(url.starts_with("http://") || url.starts_with("https://"));
        self.ticket += 1;
        self.polls = 0;
        Ok(self.ticket)
    }
    fn http_poll(&mut self, ticket: u64) -> Result<HttpProgress, String> {
        assert!((1..=self.ticket).contains(&ticket) && !self.cancelled.contains(&ticket));
        self.polls += 1;
        match self.polls {
            1 => Ok(HttpProgress::Receiving {
                received: 5,
                total: None,
            }),
            2 => Ok(HttpProgress::Complete {
                wire_length: None,
                content_range: None,
                url: "https://docs.example/guide/index.html".into(),
                status: 200,
                content_type: "TEXT/HTML; charset=utf-8".into(),
                body: b"<title>T</title><p>Hello</p>".to_vec(),
            }),
            _ => panic!("terminal event polled twice"),
        }
    }
    fn http_cancel(&mut self, ticket: u64) {
        self.cancelled.push(ticket);
    }
    fn info(&self) -> SysInfo {
        self.inner.info()
    }
    fn exec(&mut self, _line: &str) -> ExecOutput {
        panic!("document attempted shell access")
    }
    fn exec_at(&mut self, _cwd: &mut String, _line: &str) -> ExecOutput {
        panic!("document attempted shell access")
    }
    fn cwd(&self) -> String {
        self.inner.cwd()
    }
    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String> {
        self.inner.list_dir(path)
    }
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
        self.inner.read_file(path)
    }
    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        self.inner.write_file(path, data)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.inner.remove(path)
    }
    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        self.inner.mkdir(path)
    }
    fn disk_usage(&mut self) -> (u64, u64) {
        self.inner.disk_usage()
    }
    fn clock(&self) -> Option<WallClock> {
        self.inner.clock()
    }
    fn network(&self) -> String {
        self.inner.network()
    }
}

#[test]
fn a_request_is_consumed_once_and_never_exposes_partial_data() {
    let mut sys = Transport {
        inner: DemoSystem::boxed(),
        ticket: 0,
        polls: 0,
        cancelled: vec![],
    };
    let mut app = Tab::new(Some("http://10.0.2.2/"), &mut sys);
    assert!(app.poll(&mut sys));
    assert_eq!(app.transfer(), Some((1, 5, None)));
    assert!(app.source.is_none());
    app.navigate("http://10.0.2.2/news", &mut sys);
    assert_eq!(sys.cancelled, [1]);
    assert!(app.poll(&mut sys));
    assert!(app.poll(&mut sys));
    assert!(!app.poll(&mut sys));
    assert_eq!(app.document.title, "T");
    assert_eq!(app.url(), "https://docs.example/guide/index.html");
    assert_eq!(app.address.text, app.url());
    assert_eq!(
        location::follow(app.url(), "part2").unwrap(),
        "https://docs.example/guide/part2"
    );
    assert_eq!(app.source.as_ref().unwrap().kind, Media::Html);
    app.navigate("https://10.0.2.2/", &mut sys);
    assert_eq!(app.problem, None);
    assert_eq!(sys.ticket, 3);
    assert!(app.source.is_none());
    app.navigate("http://10.0.2.2/", &mut sys);
    app.cancel(&mut sys);
    app.cancel(&mut sys);
    assert_eq!(sys.cancelled, [1, 3, 4]);
    assert!(!app.poll(&mut sys));
    assert_eq!(app.problem, Some(Problem::Cancelled));
}

#[cfg(feature = "system")]
#[test]
fn bookmarks_survive_new_windows_and_saving_preserves_previous_files() {
    let mut sys = DemoSystem::boxed();
    let url = "/home/user/my file.html";
    let data = b"<h1>A &amp; B</h1>";
    sys.write_file(url, data).unwrap();
    let mut app = Tab::new(Some(url), sys.as_mut());
    assert_eq!(app.document.spans[0].content, "A & B");
    app.toggle_bookmark(sys.as_mut()).unwrap();
    let mut second = Tab::new(None, sys.as_mut());
    assert_eq!(second.bookmarks, [url]);
    second.navigate(url, sys.as_mut());
    second.toggle_bookmark(sys.as_mut()).unwrap();
    assert!(bookmarks(sys.as_mut()).is_empty());
    let first = app.save(sys.as_mut()).unwrap();
    sys.write_file(&first, b"owned").unwrap();
    let next = app.save(sys.as_mut()).unwrap();
    assert_ne!(next, first);
    assert_eq!(sys.read_file(&first).unwrap(), b"owned");
    assert_eq!(sys.read_file(&next).unwrap(), data);
    assert_eq!(
        app.accept(vec![0, 255, 1], "application/octet-stream"),
        Err(Problem::Binary)
    );
    let binary = app.save(sys.as_mut()).unwrap();
    assert!(binary.ends_with(".bin"));
    assert_eq!(sys.read_file(&binary).unwrap(), [0, 255, 1]);
}

#[cfg(feature = "system")]
#[test]
fn focused_address_search_download_and_history_through_real_frames() {
    let mut sys = DemoSystem::boxed();
    let mut app = Tab::new(None, sys.as_mut());
    let mut ui = Ui::new();
    let mut settings = Settings::default();
    let mut frame = |app: &mut Tab, key: Key, ctrl: bool, typed: &str, width: f32| {
        let mods = Modifiers {
            ctrl,
            ..Default::default()
        };
        let input = FrameInput {
            width: 960,
            height: 620,
            scale: 1.,
            time: ui.now + 0.1,
            keys: vec![KeyEvent {
                key,
                down: true,
                mods,
            }],
            mods,
            text: typed.into(),
            ..Default::default()
        };
        ui.begin(&input);
        let mut requests = Vec::new();
        app.ui(
            &mut AppCx {
                ui: &mut ui,
                sys: sys.as_mut(),
                settings: &mut settings,
                stats: &Stats::default(),
                requests: &mut requests,
                focused: true,
                wid: 5,
            },
            Rect::new(0., 0., width, 550.),
        );
        ui.end();
        requests
    };
    frame(&mut app, Key::Char('l'), true, "", 900.);
    frame(&mut app, Key::Enter, false, "/home/user/readme.md", 900.);
    assert_eq!(app.url(), "/home/user/readme.md");
    frame(&mut app, Key::Char('f'), true, "", 900.);
    frame(&mut app, Key::Enter, false, "orbita", 900.);
    assert!(!app.find.as_ref().unwrap().matches.is_empty());
    frame(&mut app, Key::Escape, false, "", 900.);
    frame(&mut app, Key::Char('d'), true, "", 360.);
    assert_eq!(app.bookmarks, [app.url()]);
    let requests = frame(&mut app, Key::Char('s'), true, "", 360.);
    assert!(
        matches!(&requests[..],[Request::Notify(n)] if n.status==crate::shell::Status::Success)
    );
    assert_eq!(app.downloads.len(), 1);
    for key in ['=', '=', '=', '='] {
        frame(&mut app, Key::Char(key), true, "", 360.);
    }
    assert_eq!(app.prefs.zoom, 200);
    frame(&mut app, Key::Char('-'), true, "", 360.);
    assert_eq!(app.prefs.zoom, 150);
    frame(&mut app, Key::Char('0'), true, "", 360.);
    assert_eq!(app.prefs.zoom, 100);
    frame(&mut app, Key::Char(','), true, "", 360.);
    assert!(app.panel == Panel::Settings);
    frame(&mut app, Key::Char('h'), true, "", 360.);
    assert!(app.panel == Panel::History);
}
