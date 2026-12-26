use super::*;
use crate::{Browser, HOME, html::render};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};
use url::Url;

fn page(browser: &mut Browser, event: &str, value: &str) -> Page {
    Page::decode(&browser.handle(event, value)).unwrap()
}

fn text(page: &Page) -> String {
    page.runs
        .iter()
        .map(|run| run.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn live_dom_is_captured_once_and_element_scanning_is_inert() {
    let mut snapshot = Snapshot::default();
    snapshot.capture_dom(||Ok(r#"<main id="stage"><img src="https://example.org/a.png"><script>throw 1;</script></main>"#.into()));
    snapshot.capture_dom(|| unreachable!());
    let net = Network::default();
    let elements = net
        .inspect(&snapshot, "elements\n0\n", Language::English)
        .unwrap();
    let source = net
        .inspect(&snapshot, "source\n0\n", Language::English)
        .unwrap();
    assert!(text(&elements).contains(r#"<main id="stage">"#));
    assert!(!text(&elements).contains("throw 1"));
    assert!(text(&source).contains("throw 1"));
    assert!(
        elements
            .runs
            .iter()
            .chain(&source.runs)
            .all(|run| run.target.is_empty())
    );
    assert!(net.entries.is_empty());
    snapshot.invalidate_dom();
    snapshot.capture_dom(|| Ok("<button id=renamed>Updated</button>".into()));
    assert!(snapshot.source.contains("renamed"));
    assert!(!snapshot.source.contains("stage"));

    let mut failed = Snapshot::default();
    failed.capture_dom(|| Err("document changed".into()));
    failed.capture_dom(|| unreachable!());
    assert!(failed.partial_source && failed.partial_tree);
    assert!(failed.console.contains("document changed"));
}

fn doc(input: &str, ttl: u32) -> crate::html::Document {
    render(
        net::Response {
            url: Url::parse("https://example.org/page").unwrap(),
            status: 200,
            content_type: "text/html".into(),
            body: input.as_bytes().to_vec(),
            meta: net::Meta {
                cache_seconds: ttl,
                ..Default::default()
            },
        },
        Language::English,
    )
}

#[test]
fn inspector_reads_actual_tokens_and_numbered_source_without_changing_navigation() {
    let mut browser = Browser::new(None, Language::Russian);
    let source = "<main id='статья'>\r\n<p hidden>Секрет</p>\n<script>let n=1</script>\n<img alt='Фото'>\n<b>Привет!</b></main>";
    browser.document = doc(source, 0);
    let original = browser.document.page.encode().unwrap();
    let tree = page(&mut browser, "devtools", "elements\n0\n");
    assert_eq!(tree.title, "Элементы");
    assert_eq!(tree.url, "orbita:devtools/elements");
    assert!(text(&tree).contains("1  <main id=\"статья\">"));
    assert!(text(&tree).contains("3    <script>"));
    assert!(text(&tree).contains("5    <b>"));
    let filtered = page(&mut browser, "devtools", "source\n0\nсекрЕТ");
    assert!(text(&filtered).contains("2  <p hidden>Секрет</p>"));
    assert!(!text(&filtered).contains("Привет!"));
    assert_eq!(browser.document.page.encode().unwrap(), original);
    assert!(browser.past.is_empty() && browser.future.is_empty());
    for invalid in [
        "source\n-1\n",
        "network\n0\nbad\nquery",
        "open\n0\n",
        "elements",
    ] {
        assert!(browser.handle("devtools", invalid).starts_with("error\n"));
    }
}

#[test]
fn summary_pairs_transfers_and_console_without_headers_or_redirect_urls() {
    let mut network = Network::default();
    network.add("GET 302 → http://example.org/?redirect\nGET 200  28 ms  999 B  document  HTTP/1.1  text/html\n  https://example.org/?private\n  age: 15".into());
    network.hit("style", "https://example.org/?cache-key");
    let mut snapshot = Snapshot::default();
    snapshot.log("error  missing module");
    let page = network
        .inspect(&snapshot, "summary\n0\n", Language::English)
        .unwrap();
    let report = text(&page);
    assert!(report.contains("GET 200  28 ms  999 B  document"));
    assert!(report.contains("CACHE  style"));
    assert!(report.contains("missing module"));
    for s in ["?redirect", "?private", "?cache-key", "age:"] {
        assert!(!report.contains(s));
    }
}

#[test]
fn pages_keep_source_line_numbers_and_split_long_utf8_without_losing_content() {
    let mut snapshot = Snapshot::default();
    let data = (1..=85)
        .map(|n| format!("строка {n}\n"))
        .collect::<String>();
    snapshot.source(&(data + &"я".repeat(900) + "финиш"));
    let log = Network::default();
    let render = |n| {
        log.inspect(&snapshot, &format!("source\n{n}\n"), Language::English)
            .unwrap()
    };
    let first = render(0);
    assert!(!first.back && first.forward);
    assert_eq!(first.runs.len(), 2 * ROWS);
    let middle = render(1);
    assert!(middle.back && middle.forward);
    assert!(text(&middle).contains("41  строка 41"));
    let last = render(2);
    assert!(last.back && !last.forward);
    assert!(text(&last).contains("финиш"));
    assert_eq!(text(&last).matches('я').count(), 900);
    assert_eq!(last, render(usize::MAX));
    assert_eq!(Page::decode(&last.encode().unwrap()).unwrap(), last);
}

#[test]
fn network_and_snapshot_budgets_hold_and_private_headers_are_never_returned() {
    let mut network = Network::default();
    for i in 0..128 {
        network.add(format!("GET {i} [{}]", "x".repeat(2000)));
    }
    assert!(network.entries.len() < 64 && network.bytes <= HISTORY_LIMIT);
    assert!(network.entries.back().unwrap().starts_with("GET 127"));
    network.response(
        &net::Response {
            url: Url::parse("https://example.org/test").unwrap(),
            content_type: "text/html".into(),
            status: 200,
            body: vec![1; 500],
            meta: net::Meta {
                elapsed_ms: 13,
                protocol: "HTTP/1.1".into(),
                headers: vec![("Set-Cookie".into(), "private-header".into())],
                ..Default::default()
            },
        },
        "document",
    );
    let page = network
        .inspect(&Snapshot::default(), "network\n0\n", Language::English)
        .unwrap();
    assert!(text(&page).contains("GET 200  13 ms  500 B"));
    assert!(!text(&page).contains("private-header"));
    let clipped = doc(&"З".repeat(400000), 0);
    assert!(clipped.inspector.partial_source);
    assert!(clipped.inspector.source.len() <= SOURCE_LIMIT);
    let tags = doc(&"<div id='x'></div>".repeat(10000), 0);
    assert!(tags.inspector.partial_tree && tags.inspector.elements.len() < TREE_LIMIT + ROW_BYTES);
}

#[test]
fn only_fresh_bounded_responses_survive_in_a_window_cache() {
    let mut cache = Cache::default();
    let url = "https://example.org/page";
    cache.save(doc("private", 0));
    assert!(cache.restore(url).is_none());
    let mut stale = doc("expired", 20);
    stale.expires = Some(Instant::now());
    cache.save(stale);
    assert!(cache.restore(url).is_none());
    cache.save(doc("hello", 60));
    assert_eq!(
        cache.restore(&format!("{url}#there")).unwrap().page.url,
        format!("{url}#there")
    );
    assert!(cache.restore(url).is_none());
    for i in 0..10 {
        let mut entry = doc(&"a".repeat(192 * 1024), 60);
        entry.page.url = format!("{url}{i}");
        cache.save(entry);
    }
    assert!(cache.restore(&format!("{url}8")).is_some());
    assert!(cache.restore(&format!("{url}5")).is_none());
    let image = |encoded: String| crate::Raster {
        encoded,
        width: 8,
        height: 8,
    };
    cache.remember_image(url, 0, &image("private".into()));
    assert!(cache.preview(url).is_none());
    cache.remember_image(url, 60, &image("x".repeat(700 * 1024)));
    assert!(cache.preview(url).is_none());
}

#[test]
fn real_redirect_image_restore_and_explicit_reload_use_the_right_transport() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let start = format!("http://{}", socket.local_addr().unwrap());
    let worker = thread::spawn(move || {
        for (i, path) in ["/", "/article", "/p.png", "/article", "/p.png"]
            .iter()
            .enumerate()
        {
            let (mut stream, _) = socket.accept().unwrap();
            let mut lines = BufReader::new(&stream).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET {path} HTTP/1.1")
            );
            while !lines.next().unwrap().unwrap().is_empty() {}
            if i == 0 {
                stream.write_all(b"HTTP/1.1 302 Found\r\nCache-Control: public, max-age=60\r\nLocation: /article\r\n\r\n").unwrap();
                continue;
            }
            let (mime, body) = if *path == "/p.png" {
                let mut out = std::io::Cursor::new(Vec::new());
                image::RgbImage::from_pixel(2, 2, image::Rgb([i as u8, 0, 0]))
                    .write_to(&mut out, image::ImageFormat::Png)
                    .unwrap();
                ("image/png", out.into_inner())
            } else {
                (
                    "text/html",
                    format!("<title>Article {i}</title><img src='/p.png'>").into_bytes(),
                )
            };
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nCache-Control: public,max-age=60\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    let mut browser = Browser::new(None, Language::English);
    let article = page(&mut browser, "open", &start);
    assert_eq!(article.title, "Article 1");
    let pixels = browser.handle("image", "0");
    assert!(pixels.starts_with("OP1 "));
    page(&mut browser, "open", HOME);
    assert_eq!(page(&mut browser, "back", "").title, article.title);
    assert_eq!(browser.handle("image", "0"), pixels);
    page(&mut browser, "forward", "");
    assert_eq!(page(&mut browser, "back", "").title, article.title);
    let log = text(&page(&mut browser, "devtools", "network\n0\n"));
    for part in [
        "GET 302 →",
        "GET 200",
        "HTTP/1.1",
        "image/png",
        "text/html",
        "cache-control",
        "CACHE  document",
        "CACHE  image",
        "/article",
        "/p.png",
    ] {
        assert!(log.contains(part), "{part}: {log}");
    }
    assert_eq!(page(&mut browser, "reload", "").title, "Article 3");
    assert_ne!(browser.handle("image", "0"), pixels);
    worker.join().unwrap();
}

#[test]
fn network_timing_uses_navigation_start_and_rejects_invalid_timestamps() {
    let mut network = Network::default();
    let mut response = net::Response {
        meta: net::Meta {
            request_ms: 43,
            response_ms: 91,
            elapsed_ms: 130,
            ..Default::default()
        },
        url: Url::parse("https://example.org/?private").unwrap(),
        status: 200,
        content_type: "text/html".into(),
        body: Vec::new(),
    };
    network.response(&response, "document");
    response.meta.response_ms = 150;
    network.response(&response, "document");
    response.meta.response_ms = 9;
    network.response(&response, "document");
    let log = network
        .inspect(&Snapshot::default(), "network\n0\nTTFB", Language::English)
        .unwrap();
    let report = text(&log);
    assert_eq!(report.matches("TTFB").count(), 1);
    assert!(report.contains("request +43 ms   TTFB 91 ms   body 39 ms"));
    assert!(!report.contains("private"));
}

#[test]
fn network_inspector_reports_first_html_pass_in_the_requested_language() {
    let response = net::Response {
        meta: Default::default(),
        url: Url::parse("https://example.org/?private").unwrap(),
        status: 200,
        content_type: "text/html".into(),
        body: b"<style>p { color:green }</style><p>private body</p>".to_vec(),
    };
    let mut doc = render(response, Language::English);
    let network = Network::default();
    let report =
        |snapshot: &Snapshot, lang| text(&network.inspect(snapshot, "network\n0\n", lang).unwrap());
    let english = report(&doc.inspector, Language::English);
    for token in [
        "Initial load",
        "Decode",
        "CSP",
        "JS",
        "Tags",
        "DOM",
        "CSS",
        "Layout",
    ] {
        assert!(english.contains(token), "missing {token} in {english}");
    }
    assert!(!english.contains("private"));
    let russian = report(&doc.inspector, Language::Russian);
    assert!(russian.contains("Первая загрузка"));
    assert!(russian.contains("Вёрстка"));
    doc.inspector.reset_elements();
    assert_eq!(report(&doc.inspector, Language::English), english);
    doc.inspector.invalidate_dom();
    assert!(!report(&doc.inspector, Language::English).contains("Initial load"));
}
