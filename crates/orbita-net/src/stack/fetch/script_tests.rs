//! Loopback only. No page source, account or external transport is involved.
use super::*;
use orbita_web::{CLASSIC_SCRIPT_BYTES, HTTP_BODY_BYTES};

const PAGE: &str = "http://localhost:8080/index.html";
const URL: &str = "http://localhost:8080/app.js";
const SIZE: usize = 3_465_823;

fn client() -> BrowserClient {
    let mut client = BrowserClient::default();
    client.document = 9;
    client
}

fn script(max_bytes: usize) -> BrowserRequest<'static> {
    BrowserRequest::ClassicScript {
        document: PAGE,
        anonymous: false,
        max_bytes,
    }
}

fn send(net: &mut NetworkStack, peer: usize, bytes: &[u8]) {
    for packet in bytes.chunks(512) {
        assert!(net.tcp_send(peer, packet));
        net.tcp_pump();
    }
}

fn reused(net: &mut NetworkStack, ticket: u64, peer: usize) {
    assert!(net.fetch.idle.is_empty());
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving { .. })
    ));
    net.tcp_pump();
    let bytes = net.tcp_take_rx(peer);
    assert!(bytes.starts_with(b"GET /app.js HTTP/1.1\r\n"));
}

#[cfg(feature = "web-timing")]
#[test]
fn script_overflow_observer_distinguishes_declarations_from_output() {
    use core::sync::atomic::{AtomicUsize, Ordering};
    static SEEN: AtomicUsize = AtomicUsize::new(0);
    let mut net = NetworkStack::new();
    net.set_download_observer(|_, stage, value| {
        let bit = match stage {
            "script_wire" if value == CLASSIC_SCRIPT_BYTES => 1,
            "script_gzip" if value == CLASSIC_SCRIPT_BYTES => 2,
            "script_inflate" if value == CLASSIC_SCRIPT_BYTES => 4,
            "script_declared_mib" if value == 5 => 8,
            "script_declared_mib" if value == 17 => 16,
            _ if !stage.starts_with("script_") => return,
            _ => panic!("unexpected script size observation"),
        };
        assert_eq!(SEEN.fetch_or(bit, Ordering::Relaxed) & bit, 0);
    });
    let listener = net.tcp_listen(8080);
    let ticket = net.fetch_browser(URL, client(), script(CLASSIC_SCRIPT_BYTES), None).unwrap();
    let peer = tests::request(&mut net, listener, ticket, "/app.js");
    send(&mut net, peer,
        b"HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: 4194305\r\n\r\n");
    assert!(matches!(net.fetch_poll(ticket), Err(decode::SCRIPT_LARGE)));
    assert_eq!(SEEN.load(Ordering::Relaxed), 1 | 8);
    net.script_overflow(ticket, "script_gzip", CLASSIC_SCRIPT_BYTES, Some(usize::MAX));
    net.script_overflow(ticket, "script_inflate", CLASSIC_SCRIPT_BYTES, None);
    assert_eq!(SEEN.load(Ordering::Relaxed), 1 | 2 | 4 | 8 | 16);
}

#[test]
fn classic_script_uncompressed_size_seen_on_watch_page() {
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    let ticket = net
        .fetch_browser(URL, client(), script(CLASSIC_SCRIPT_BYTES), None)
        .unwrap();
    let peer = tests::request(&mut net, listener, ticket, "/app.js");
    let headers = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {SIZE}\r\nContent-Type: application/javascript\r\n\r\n"
    );
    send(&mut net, peer, headers.as_bytes());
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving {
            total: Some(SIZE),
            ..
        })
    ));
    let block = [b' '; 8192];
    for written in (0..SIZE).step_by(block.len()) {
        let end = (written + block.len()).min(SIZE);
        send(&mut net, peer, &block[..end - written]);
        let progress = net.fetch_poll(ticket).unwrap();
        net.tcp_pump();
        if end < SIZE {
            assert!(
                matches!(progress, FetchProgress::Receiving { received, .. } if received == end)
            );
        } else {
            let FetchProgress::Complete {
                status: 200,
                wire_length: Some(SIZE),
                body,
                ..
            } = progress
            else {
                panic!("incomplete response")
            };
            assert_eq!((body.len(), body.capacity()), (SIZE, SIZE));
            assert!(body.iter().all(|&b| b == b' '));
        }
    }
    // The next same-origin request can reuse the connection but not the grant.
    assert_eq!(net.fetch.idle.len(), 1);
    let ordinary = net
        .fetch_browser(URL, client(), BrowserRequest::Asset(PAGE, 9), None)
        .unwrap();
    reused(&mut net, ordinary, peer);
    send(&mut net, peer, headers.as_bytes());
    assert!(matches!(
        net.fetch_poll(ordinary),
        Err("Размер ответа превышает 2 МиБ")
    ));
}

#[test]
fn idle_reuse_preserves_the_new_script_budget_through_brotli() {
    let _budget = encoding::tests::large_brotli_case();
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    let first = net
        .fetch_browser(URL, client(), BrowserRequest::Asset(PAGE, 9), None)
        .unwrap();
    let peer = tests::request(&mut net, listener, first, "/app.js");
    send(
        &mut net,
        peer,
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nx=1",
    );
    assert!(matches!(
        net.fetch_poll(first),
        Ok(FetchProgress::Complete { .. })
    ));
    net.tcp_pump();
    assert_eq!(net.fetch.idle.len(), 1);
    let ticket = net
        .fetch_browser(URL, client(), script(HTTP_BODY_BYTES + 1), None)
        .unwrap();
    reused(&mut net, ticket, peer);
    // Same 4 MiB repeating-letter fixture as the ordinary Brotli limit test.
    send(&mut net, peer, b"HTTP/1.1 200 OK\r\nContent-Encoding: br\r\nContent-Type: text/javascript\r\nContent-Length: 14\r\n\r\n");
    send(
        &mut net,
        peer,
        &[
            155, 255, 255, 63, 0, 36, 194, 226, 177, 64, 114, 239, 127, 0,
        ],
    );
    for _ in 0..300 {
        match net.fetch_poll(ticket) {
            Ok(FetchProgress::Receiving { .. }) => {}
            Err(decode::SCRIPT_LARGE) => return,
            _ => panic!("script exceeded its decoded budget"),
        }
    }
    panic!("decoder did not terminate");
}

#[test]
fn larger_classic_requires_a_distinct_browser_request_and_the_same_authority() {
    for (large, cap) in [
        (false, orbita_web::WIDE_CLASSIC_SCRIPT_BYTES),
        (true, orbita_web::LARGE_CLASSIC_SCRIPT_BYTES),
    ] {
        let request = || if large {
            BrowserRequest::LargeClassicScript {
                document: PAGE,
                anonymous: false,
                max_bytes: usize::MAX,
            }
        } else {
            script(usize::MAX)
        };
        let mut net = NetworkStack::new();
        let _ = net.tcp_listen(8080);
        assert_eq!(net.fetch_typed(URL, None, request(), None), Err(scope::DENIED));
        assert_eq!(
            net.fetch_browser(URL, BrowserClient::default(), request(), None),
            Err(scope::DENIED)
        );
        assert_eq!(
            net.fetch_browser("http://localhost:8090/app.js", client(), request(), None),
            Err(scope::DENIED)
        );
        let ticket = net.fetch_browser(URL, client(), request(), None).unwrap();
        assert_eq!(net.fetch.jobs[0].decoder.script_limit(), Some(cap));
        net.fetch_cancel(ticket);
        assert!(net.fetch.jobs.is_empty());
    }
}

#[test]
fn native_owner_origin_and_redirect_checks_precede_script_body() {
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    assert_eq!(
        net.fetch_typed(URL, None, script(SIZE), None),
        Err(scope::DENIED)
    );
    assert_eq!(
        net.fetch_browser(URL, BrowserClient::default(), script(SIZE), None),
        Err(scope::DENIED)
    );
    assert_eq!(
        net.fetch_browser("http://localhost:8090/app.js", client(), script(SIZE), None),
        Err(scope::DENIED)
    );
    let anonymous = BrowserRequest::ClassicScript {
        document: PAGE,
        anonymous: true,
        max_bytes: SIZE,
    };
    assert_eq!(
        net.fetch_browser(URL, client(), anonymous, None),
        Err(scope::DENIED)
    );
    assert!(net.fetch.jobs.is_empty());
    let ticket = net
        .fetch_browser(URL, client(), script(SIZE), None)
        .unwrap();
    let peer = tests::request(&mut net, listener, ticket, "/app.js");
    send(
        &mut net,
        peer,
        b"HTTP/1.1 302 Found\r\nLocation: /next.js\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving { .. })
    ));
    let other = tests::request(&mut net, listener, ticket, "/next.js");
    assert_eq!(net.fetch.jobs[0].decoder.script_limit(), Some(SIZE));
    send(&mut net, other, b"HTTP/1.1 302 Found\r\nLocation: http://localhost:8090/app.js\r\nContent-Length: 0\r\n\r\n");
    assert!(net.fetch_poll(ticket).is_err());
    assert!(net.fetch.jobs.is_empty());
}

#[test]
fn cross_origin_script_never_uses_document_pool_or_forwards_private_url() {
    let mut net = NetworkStack::new();
    net.set_fetch_clock(|| Some(1_800_000_000));
    net.udp_bind(Ipv4Address::LOCALHOST, 5300).unwrap();
    let script = BrowserRequest::ClassicScript {
        document: "https://read.example.org/private?token=page",
        anonymous: true,
        max_bytes: SIZE,
    };
    let ticket = net
        .fetch_browser(
            "https://static.example.net/site.js",
            client(),
            script,
            Some((Ipv4Address::LOCALHOST, 5300)),
        )
        .unwrap();
    let job = &net.fetch.jobs[0];
    assert!(job.scope.group().is_none());
    assert_eq!(job.scope.destination(&net, Ipv4Address::LOCALHOST), Err(scope::DENIED));
    let wire = core::str::from_utf8(&job.request).unwrap();
    assert!(wire.contains("\r\nOrigin: https://read.example.org\r\n"));
    for excluded in ["private", "token", "Cookie", "Referer", "Authorization", "keep-alive"] {
        assert!(!wire.contains(excluded));
    }
    let reply = b"HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: 1\r\n\r\nx";
    assert_eq!(
        net.fetch.jobs[0].decoder.feed(reply, true),
        Err(orbita_web::network::CORS_MISSING)
    );
    net.fetch_cancel(ticket);
    assert!(net.fetch.jobs.is_empty());
}

#[test]
fn a_wide_script_and_a_regular_asset_can_decode_while_sharing_one_connection() {
    let _budget = encoding::tests::large_brotli_case();
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    let wide = net
        .fetch_browser(URL, client(), script(orbita_web::WIDE_CLASSIC_SCRIPT_BYTES), None)
        .unwrap();
    let peer = tests::request(&mut net, listener, wide, "/app.js");
    // WBITS 24, 8 MiB of 'a'. Park the socket, but keep its first HTTP
    // response live with an 8 MiB ring before receiving an ordinary body.
    let response = b"HTTP/1.1 200 OK\r\nContent-Encoding: br\r\nContent-Type: text/javascript\r\nContent-Length: 14\r\n\r\n";
    send(&mut net, peer, response);
    send(
        &mut net,
        peer,
        &[159, 255, 255, 127, 0, 36, 194, 226, 177, 64, 114, 239, 255, 0],
    );
    for _ in 0..2 {
        assert!(matches!(
            net.fetch_poll(wide),
            Ok(FetchProgress::Receiving { received: 14, total: Some(14) })
        ));
    }
    net.tcp_pump();
    assert_eq!(net.fetch.idle.len(), 1);
    let asset = net
        .fetch_browser(URL, client(), BrowserRequest::Asset(PAGE, 9), None)
        .unwrap();
    reused(&mut net, asset, peer);
    send(&mut net, peer, response);
    send(
        &mut net,
        peer,
        &[155, 255, 255, 63, 0, 36, 194, 226, 177, 64, 114, 239, 127, 0],
    );

    let mut done = [false; 2];
    for _ in 0..520 {
        for (i, (ticket, len)) in [
            (wide, orbita_web::WIDE_CLASSIC_SCRIPT_BYTES),
            (asset, CLASSIC_SCRIPT_BYTES),
        ]
        .into_iter()
        .enumerate()
        {
            if done[i] {
                continue;
            }
            match net.fetch_poll(ticket).unwrap() {
                FetchProgress::Receiving { received: 14, total: Some(14) } => {}
                FetchProgress::Complete { status: 200, wire_length: Some(14), body, .. } => {
                    assert_eq!(body.len(), len);
                    assert!(body.iter().all(|&b| b == b'a'));
                    if i == 1 {
                        assert!(!done[0]);
                    }
                    done[i] = true;
                }
                _ => panic!("unexpected transfer state"),
            }
        }
        if done == [true; 2] {
            assert!(net.fetch.jobs.is_empty());
            return;
        }
    }
    panic!("decoder did not terminate");
}
