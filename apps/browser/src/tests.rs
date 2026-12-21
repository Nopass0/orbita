use super::*;
use flate2::{Compression, write::GzEncoder};
use orbita_sdk::view::workspace::document::Page;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};

fn document(html: &str) -> Document {
    html::render(
        net::Response {
            meta: Default::default(),
            url: Url::parse("https://example.org/news/index.html").unwrap(),
            status: 200,
            content_type: "text/html; charset=utf-8".into(),
            body: html.as_bytes().to_vec(),
        },
        Language::Russian,
    )
}

#[test]
fn image_preview_filters_stripes_with_transparency() {
    let stripes = image::RgbaImage::from_fn(768, 2, |x, _| {
        if x % 2 == 0 {
            image::Rgba([0, 0, 0, 255])
        } else {
            image::Rgba([255, 0, 0, 0])
        }
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    stripes
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let encoded = picture(bytes.get_ref()).unwrap();
    let (w, h, rgb) = workspace::document::read_picture(&encoded).unwrap();
    assert_eq!((w, h), (384, 1));
    assert!(rgb.iter().all(|&c| c == 128));
}

#[test]
fn pictures_are_resolved_by_the_document_and_decoded_in_the_process() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", socket.local_addr().unwrap());
    let worker = thread::spawn(move || {
        for path in ["/page", "/image.png"] {
            let (mut stream, _) = socket.accept().unwrap();
            let mut lines = BufReader::new(&stream).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET {path} HTTP/1.1")
            );
            while !lines.next().unwrap().unwrap().is_empty() {}
            let (mime, body) = if path == "/page" {
                ("text/html", b"<img src='/image.png' alt='local'><img src='https://example.org/x' alt='external'>".to_vec())
            } else {
                let image = image::RgbImage::from_pixel(480, 320, image::Rgb([13u8, 255, 0]));
                let mut bytes = std::io::Cursor::new(Vec::new());
                image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
                ("image/png", bytes.into_inner())
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    let mut browser = Browser::new(None, Language::English);
    let p = request(&mut browser, "open", &format!("{origin}/page"));
    assert_eq!(p.runs.iter().filter(|r| r.role == Role::Image).count(), 1);
    assert_eq!(p.runs[0].target, format!("{origin}/image.png"));
    assert_eq!(browser.handle("image", "1"), "unavailable");
    let reply = browser.handle("image", "0");
    let (w, h, data) = workspace::document::read_picture(&reply).unwrap();
    assert!(w > h && w * h <= workspace::document::MAX_IMAGE_PIXELS);
    assert!(data.chunks_exact(3).all(|c| c == [13, 255, 0]));
    worker.join().unwrap();
}

#[test]
fn html_entities_nested_links_hidden_content_and_only_supported_forms() {
    let d = document(
        r#"<title> Новости &amp; Мир </title>
        <base href="/root/"><STYLE>bad style</STYLE><script>var x = '<a href="bad">bad script</a>';</script>
        <h1>Обзор</h1><span hidden><span>bad text</span></span>
        <a href="post?a=x&amp;q=2"><strong>Далее</strong></a>
        <a href="orbita:clear">not a link</a><a href="file:///tmp">file</a>
        <p><code>x &lt; 5</code></p><pre>  indent
line 2</pre><img alt="Фото">
        <form action="/q"><input type="hidden" name="lang" value="ru">
        <input type="search" name="query"><input type="text" name="page"><button>Go</button></form>
        <form method="post"><input type="password" name="pwd"></form>
        <form action="http://example.org"><input name="blocked"></form>"#,
    );
    assert_eq!(d.page.title, "Новости & Мир");
    let links: Vec<_> = d
        .page
        .runs
        .iter()
        .filter(|r| r.role == Role::Link)
        .collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target, "https://example.org/root/post?a=x&q=2");
    assert_eq!(links[0].text, "Далее");
    assert!(!d.page.runs.iter().any(|r| r.text.contains("bad")));
    assert!(
        d.page
            .runs
            .iter()
            .any(|r| r.role == Role::Code && r.text == "  indent\nline 2")
    );
    assert!(d.page.runs.iter().any(|r| r.text == "Фото"));
    assert_eq!(d.forms.len(), 1);
    assert_eq!(
        d.forms[0].submit("0\ta & b\n1\t2").unwrap().as_str(),
        "https://example.org/q?lang=ru&query=a+%26+b&page=2"
    );
    assert!(d.forms[0].submit("3\tbad").is_none());
    assert!(d.page.encode().is_some());
}

#[test]
fn large_document_and_legacy_cyrillic_remain_bounded() {
    let d = document(&"<p>Здравствуйте, читатель.</p>".repeat(9000));
    assert!(d.page.runs.last().unwrap().text.contains("часть"));
    let encoded = d.page.encode().unwrap();
    assert_eq!(Page::decode(&encoded).unwrap(), d.page);
    let d = html::render(
        net::Response {
            meta: Default::default(),
            url: Url::parse("https://example.org/file").unwrap(),
            status: 200,
            content_type: "text/plain; charset=windows-1251".into(),
            body: vec![0xcf, 0xf0, 0xe8, 0xe2, 0xe5, 0xf2],
        },
        Language::English,
    );
    assert_eq!(d.page.runs[0].text, "Привет");
}

fn request(browser: &mut Browser, command: &str, value: &str) -> Page {
    Page::decode(&browser.handle(command, value)).unwrap()
}

#[test]
fn real_http_redirect_gzip_chunked_fragment_link_get_back_reload_and_persistence() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", socket.local_addr().unwrap());
    let worker = thread::spawn(move || {
        for path in [
            "/",
            "/article",
            "/next",
            "/search?q=hello+%26+world",
            "/next",
            "/search?q=hello+%26+world",
            "/search?q=hello+%26+world",
        ] {
            let (mut stream, _) = socket.accept().unwrap();
            let mut lines = BufReader::new(&stream).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET {path} HTTP/1.1")
            );
            while !lines.next().unwrap().unwrap().is_empty() {}
            match path {
                "/" => stream
                    .write_all(b"HTTP/1.1 302 Found\r\nLocation: article\r\n\r\n")
                    .unwrap(),
                "/article" => {
                    let html = "<title>Orbita</title><h1 id='читатель'>Текст</h1><a href='#читатель'>Top</a><a href='/next'>Next</a>";
                    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
                    gz.write_all(html.as_bytes()).unwrap();
                    let payload = gz.finish().unwrap();
                    write!(stream, "HTTP/1.1 103 Early Hints\r\n\r\nHTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Encoding: gzip\r\nTransfer-Encoding: chunked\r\n\r\n{:x};ext=1\r\n",payload.len()).unwrap();
                    stream.write_all(&payload).unwrap();
                    stream.write_all(b"\r\n0\r\nX-Finish: ok\r\n\r\n").unwrap();
                }
                _ => {
                    let text = if path == "/next" {
                        "<form action='/search'><input name='q'><button>Find</button></form>"
                    } else {
                        "<h1>Result</h1>"
                    };
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{text}",
                        text.len()
                    )
                    .unwrap();
                }
            }
        }
    });
    let temp = std::env::temp_dir().join(format!("orbita-browser-{}", std::process::id()));
    fs::create_dir_all(&temp).unwrap();
    let mut browser = Browser::new(Some(temp.clone()), Language::English);
    assert_eq!(request(&mut browser, "open", HOME).title, "Start page");
    let page = request(&mut browser, "open", &origin);
    assert_eq!(page.url, format!("{origin}/article"));
    assert_eq!(page.title, "Orbita");
    assert!(page.back && !page.forward);
    assert!(request(&mut browser, "bookmark", "").saved);
    let index = |text| {
        page.runs
            .iter()
            .position(|r| r.text == text)
            .unwrap()
            .to_string()
    };
    let jump = request(&mut browser, "link", &index("Top"));
    assert!(jump.scroll_to.is_some());
    let form = request(&mut browser, "link", &index("Next"));
    assert_eq!(form.url, format!("{origin}/next"));
    assert!(form.runs.iter().any(|r| r.role == Role::Field));
    let result = request(&mut browser, "submit", "0\n0\thello & world");
    assert_eq!(result.title, "Result");
    assert_eq!(request(&mut browser, "back", "").url, form.url);
    assert_eq!(request(&mut browser, "forward", "").url, result.url);
    assert_eq!(request(&mut browser, "reload", "").url, result.url);
    worker.join().unwrap();
    let mut reopened = Browser::new(Some(temp.clone()), Language::Russian);
    assert_eq!(request(&mut reopened, "open", SAVED).title, "Закладки");
    assert_eq!(reopened.bookmarks[0].0, page.url);
    assert_eq!(reopened.history.len(), 3);
    let history = request(&mut reopened, "open", HISTORY);
    let clear = history
        .runs
        .iter()
        .position(|r| r.target == "orbita:confirm-clear")
        .unwrap();
    let confirm = request(&mut reopened, "link", &clear.to_string());
    let accept = confirm
        .runs
        .iter()
        .position(|r| r.target == "orbita:clear")
        .unwrap();
    request(&mut reopened, "link", &accept.to_string());
    assert!(read_list(Some(&temp), HIST_FILE).is_empty());
    fs::remove_file(temp.join(HIST_FILE)).unwrap();
    fs::remove_file(temp.join(BOOK_FILE)).unwrap();
    fs::remove_dir(temp).unwrap();
}

#[test]
fn js_cli_evaluates_expressions_and_rejects_invalid_invocations() {
    assert_eq!(script(&["-e".into(), "6*7".into()]).as_deref(), Some("42"));
    assert!(script(&["-e".into(), "invalid(".into()]).is_none());
    assert!(script(&[]).is_none());
}

#[test]
fn video_needs_an_explicit_click_and_an_mp4_signature() {
    let url = Url::parse("https://example.org/video.mp4").unwrap();
    let response = |body: &[u8]| net::Response {
        url: url.clone(),
        status: 200,
        meta: Default::default(),
        body: body.to_vec(),
        content_type: "video/mp4".into(),
    };
    let bad = html::render(response(b"bogus"), Language::English);
    assert!(bad.video.is_none());
    let file = b"\x00\x00\x00\x10ftypmp42";
    let good = html::render(response(file), Language::English);
    assert_eq!(good.video.as_deref(), Some(&file[..]));
    assert!(
        good.page
            .runs
            .iter()
            .any(|r| r.role == Role::Link && r.target == "orbita:play")
    );
}
