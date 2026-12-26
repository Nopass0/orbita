use super::*;
use orbita_sdk::view::workspace::document::Page;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

#[test]
fn language_change_evicts_variants_without_navigating_or_losing_history() {
    let mut browser = Browser::new(None, Language::English);
    let url = "https://example.org/";
    browser.document.page.url = url.into();
    browser.document.expires = devtools::Cache::expiry(200, 60);
    browser.past.push(url.into());
    let mut stored = Document::default();
    stored.page.url = format!("{url}old");
    stored.expires = browser.document.expires;
    browser.cache.save(stored);
    browser.set_language(Language::English);
    assert!(browser.document.expires.is_some());
    browser.set_language(Language::Russian);
    assert_eq!(browser.document.page.url, url);
    assert_eq!(browser.past, [url]);
    assert!(browser.document.expires.is_none());
    assert!(browser.cache.restore(&format!("{url}old")).is_none());
    assert_eq!(browser.network.client.languages(), ["ru", "en"]);
}

#[test]
fn both_http_clients_and_javascript_follow_the_system_language() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let origin = format!("http://{}/", server.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let html = r#"<link rel="stylesheet" href="/one.css"><link rel="stylesheet" href="/two.css">
            <p id="profile"></p><button>Test</button><p id="reply"></p><script>
            document.querySelector('#profile').textContent = [
                navigator.userAgent, navigator.language, navigator.languages.join(','),
                Object.isFrozen(navigator.languages), typeof globalThis.__client
            ].join('|');
            document.querySelector('button').onclick = async () => {
                const r = await fetch('/data');
                document.querySelector('#reply').textContent = await r.text();
            };
            </script>"#;
        for language in ["en,ru;q=0.8", "ru,en;q=0.8"] {
            let mut paths = Vec::new();
            for _ in 0..5 {
                let start = Instant::now();
                let mut stream = loop {
                    match server.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(start.elapsed() < Duration::from_secs(10), "seen {paths:?}");
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => panic!("{e}"),
                    }
                };
                stream
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                let mut lines = BufReader::new(&stream).lines().map(Result::unwrap);
                let request = lines.next().unwrap();
                let path = request
                    .strip_prefix("GET ")
                    .unwrap()
                    .strip_suffix(" HTTP/1.1")
                    .unwrap();
                let headers: Vec<_> = lines.take_while(|line| !line.is_empty()).collect();
                assert!(
                    headers.contains(&format!("Accept-Language: {language}")),
                    "{headers:?}"
                );
                assert!(headers.contains(&"User-Agent: OrbitaBrowser/1.0".to_owned()));
                paths.push(path.to_owned());
                let (mime, body) = match path {
                    "/" => {
                        write!(stream,"HTTP/1.1 302 Found\r\nLocation: /article\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                        continue;
                    }
                    "/article" => ("text/html", html),
                    "/one.css" | "/two.css" => ("text/css", "p{color:#154875}"),
                    "/data" => ("text/plain", "received"),
                    _ => panic!("unexpected request {path}"),
                };
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: public,max-age=55\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
            paths.sort();
            assert_eq!(paths, ["/", "/article", "/data", "/one.css", "/two.css"]);
        }
    });
    let mut browser = Browser::new(None, Language::English);
    for (lang, languages) in [
        (Language::English, "en|en,ru"),
        (Language::Russian, "ru|ru,en"),
    ] {
        browser.set_language(lang);
        let page = Page::decode(&browser.handle("open", &origin)).unwrap();
        let profile = format!("OrbitaBrowser/1.0|{languages}|true|undefined");
        assert!(
            page.runs.iter().any(|r| r.text.contains(&profile)),
            "{page:?}"
        );
        let i = page
            .runs
            .iter()
            .position(|r| r.role == Role::Submit)
            .unwrap();
        let reply = Page::decode(&browser.handle("event", &i.to_string())).unwrap();
        assert!(
            reply.runs.iter().any(|r| r.text.contains("received")),
            "{reply:?}"
        );
    }
    worker.join().unwrap();
}
