use super::*;

const PAGE: &str = "http://localhost:8080/check";
const TEXT: &str = "выбор=7\r\nIgnored: part of the body";

fn read(net: &mut NetworkStack, listener: usize, ticket: u64) -> (usize, String) {
    let (server, data) = read_bytes(net, listener, ticket);
    (server, String::from_utf8(data).unwrap())
}

fn read_bytes(net: &mut NetworkStack, listener: usize, ticket: u64) -> (usize, Vec<u8>) {
    net.tcp_pump();
    let server = net.tcp_accept(listener).unwrap();
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving { .. })
    ));
    net.tcp_pump();
    (server, net.tcp_take_rx(server))
}

#[test]
fn post_binary_wire_preserves_bytes_and_absent_content_type_on_same_origin_retry() {
    const RAW: &[u8] = b"\0\xff\x80\r\n\r\nX-Field: only-body";
    for kind in [None, Some("application/x-protobuf"), Some("application/octet-stream")] {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let body = Post::from_bytes(kind, RAW.to_vec()).unwrap();
        let ticket = net.fetch_post(PAGE, PAGE, None, body).unwrap();
        let check = |raw: &[u8]| {
            let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let headers = core::str::from_utf8(&raw[..end]).unwrap();
            assert_eq!(&raw[end + 4..], RAW);
            assert!(headers.ends_with(&format!("Content-Length: {}", RAW.len())));
            assert_eq!(headers.matches("Content-Type:").count(), usize::from(kind.is_some()));
            if let Some(kind) = kind {
                assert!(headers.contains(&format!("Content-Type: {kind}\r\n")));
            }
            assert!(!headers.contains("X-Field"));
        };
        let (server, initial) = read_bytes(&mut net, listener, ticket);
        check(&initial);
        reroute(&mut net, server, 307, "/final");
        assert!(matches!(net.fetch_poll(ticket), Ok(FetchProgress::Receiving { .. })));
        let (_, second) = read_bytes(&mut net, listener, ticket);
        check(&second);
        net.fetch_cancel(ticket);
    }
}

fn start(net: &mut NetworkStack, listener: usize) -> (u64, usize) {
    let body = Post::new("text/plain", TEXT.into()).unwrap();
    let ticket = net.fetch_post(PAGE, PAGE, None, body).unwrap();
    assert!(!format!("{:?}", net.fetch.jobs).contains("выбор"));
    let (server, data) = read(net, listener, ticket);
    let (headers, body) = data.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("POST /check HTTP/1.1\r\nHost: localhost:8080\r\n"));
    assert!(headers.contains("\r\nOrigin: http://localhost:8080\r\n"));
    assert!(headers.contains("\r\nContent-Type: text/plain;charset=UTF-8\r\n"));
    assert!(headers.ends_with(&format!("Content-Length: {}", TEXT.len())));
    assert_eq!(body, TEXT);
    (ticket, server)
}

fn reroute(net: &mut NetworkStack, server: usize, code: usize, target: &str) {
    let response =
        format!("HTTP/1.1 {code} Redirect\r\nLocation: {target}\r\nContent-Length: 0\r\n\r\n");
    assert!(net.tcp_send(server, response.as_bytes()));
    net.tcp_pump();
}

#[test]
fn post_redirect_switches_to_get_and_drops_body_even_on_same_path() {
    for code in [301, 302, 303] {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let (ticket, server) = start(&mut net, listener);
        reroute(&mut net, server, code, "/check");
        assert!(matches!(
            net.fetch_poll(ticket),
            Ok(FetchProgress::Receiving { .. })
        ));
        let (_, data) = read(&mut net, listener, ticket);
        assert!(data.starts_with("GET /check HTTP/1.1\r\n"));
        assert!(data.ends_with("\r\n\r\n"));
        assert!(
            !data.contains("Content-Type")
                && !data.contains("Content-Length")
                && !data.contains(TEXT)
        );
        net.fetch_cancel(ticket);
    }
}

#[test]
fn post_redirect_keeps_body_only_within_the_same_origin() {
    for code in [307, 308] {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let other = net.tcp_listen(9090);
        let url = "http://localhost:9090/other";
        let blocked = Post::new("text/plain", TEXT.into()).unwrap();
        assert!(net.fetch_post(url, PAGE, None, blocked).is_err());
        assert!(net.fetch.jobs.is_empty());
        let (ticket, server) = start(&mut net, listener);
        reroute(&mut net, server, code, "/final");
        assert!(matches!(
            net.fetch_poll(ticket),
            Ok(FetchProgress::Receiving { .. })
        ));
        let (second, data) = read(&mut net, listener, ticket);
        assert!(data.starts_with("POST /final HTTP/1.1\r\n"));
        assert_eq!(data.split_once("\r\n\r\n").unwrap().1, TEXT);
        reroute(&mut net, second, code, url);
        assert!(
            net.fetch_poll(ticket)
                .unwrap_err()
                .contains("другой источник")
        );
        net.tcp_pump();
        assert!(net.tcp_accept(other).is_none());
        assert!(net.fetch.jobs.is_empty());
    }
}

#[test]
fn one_interval_survives_a_confined_redirect_and_never_pools_or_sends_credentials() {
    use orbita_web::ByteRange;
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    let range = ByteRange::parse("bytes=0004-006").unwrap();
    let ticket = net.fetch_range(PAGE, PAGE, None, range, false).unwrap();
    let check = |text: &str| {
        assert!(text.contains("\r\nAccept-Encoding: identity\r\n"));
        assert!(text.contains("\r\nConnection: close\r\n"));
        assert!(text.contains("\r\nRange: bytes=4-6\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
        assert!(
            !text.contains("Cookie")
                && !text.contains("Authorization")
                && !text.contains("Origin:")
        );
    };
    let (server, text) = read(&mut net, listener, ticket);
    check(&text);
    reroute(&mut net, server, 307, "/film");
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving { .. })
    ));
    let (server, text) = read(&mut net, listener, ticket);
    assert!(text.starts_with("GET /film HTTP/1.1\r\n"));
    check(&text);
    let data=b"HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Length: 3\r\nContent-Range: bytes 4-6/20\r\n\r\nx\0z";
    assert!(net.tcp_send(server, data));
    net.tcp_pump();
    let FetchProgress::Complete {
        url,
        status,
        content_range,
        body,
        ..
    } = net.fetch_poll(ticket).unwrap()
    else {
        panic!()
    };
    assert_eq!(status, 206);
    assert_eq!(url, "http://localhost:8080/film");
    assert_eq!(body, b"x\0z");
    assert_eq!(content_range, range.response(206, "bytes 4-6/20"));
    assert!(net.fetch_poll(ticket).is_err());
    assert!(net.fetch.jobs.is_empty());
}

#[test]
fn user_navigation_and_request_privileges_cannot_be_combined_for_range() {
    use orbita_web::ByteRange;
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    let second = net.tcp_listen(8081);
    let range = ByteRange::parse("bytes=4-").unwrap();
    let other = "http://localhost:8081/file";
    assert!(net.fetch_range(other, PAGE, None, range, false).is_err());
    assert!(net.fetch_range(other, PAGE, None, range, true).is_err());
    assert!(net.fetch_range(PAGE, PAGE, None, range, true).is_err());
    assert!(
        net.fetch_range(PAGE, "file:///private", None, range, false)
            .is_err()
    );
    assert!(
        net.fetch_range("data:text/plain,ok", PAGE, None, range, false)
            .is_err()
    );
    let ticket = net.fetch_range(PAGE, PAGE, None, range, false).unwrap();
    let (server, _) = read(&mut net, listener, ticket);
    reroute(&mut net, server, 302, other);
    assert!(net.fetch_poll(ticket).is_err());
    net.tcp_pump();
    assert!(net.tcp_accept(second).is_none());
    let ticket = net.fetch_range(PAGE, PAGE, None, range, false).unwrap();
    let (server, _) = read(&mut net, listener, ticket);
    assert!(net.tcp_send(
        server,
        b"HTTP/1.1 206 OK\r\nContent-Range: bytes 4-9/10\r\nContent-Length: 6\r\n\r\nab"
    ));
    net.tcp_pump();
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving { received: 2, .. })
    ));
    net.fetch_cancel(ticket);
    assert!(net.fetch_poll(ticket).is_err());
    assert!(net.fetch.jobs.is_empty());
}

#[test]
fn browser_device_and_locale_stay_per_request_across_redirects_and_generic_clients() {
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    let mut client = BrowserClient::default().with_region("NZ");
    client.document = 11;
    client.english = true;
    client.mobile = true;
    client.allow_hints = true;
    let phone = net
        .fetch_browser(PAGE, client, BrowserRequest::Navigate, None)
        .unwrap();
    let check = |text: &str| {
        assert!(text.contains("\r\nUser-Agent: Mozilla/5.0 (Orbita OS; Mobile) OrbitaWeb/1.0 Orbita/1.0\r\n"));
        assert_eq!(text.matches("\r\nUser-Agent: ").count(), 1);
        assert_eq!(text.matches("\r\nAccept: ").count(), 1);
        assert!(text.contains("\r\nAccept: text/html,application/xhtml+xml;"));
        assert!(!text.contains("Sec-Fetch-"));
        assert!(text.contains("\r\nAccept-Language: en-NZ,en;q=0.9\r\n"));
        assert!(
            !text.contains("Sec-CH-")
                && !text.contains("Cookie")
                && !text.contains("Authorization")
        );
    };
    let (server, data) = read(&mut net, listener, phone);
    check(&data);
    let desktop = net
        .fetch_browser(
            PAGE,
            BrowserClient::default(),
            BrowserRequest::Navigate,
            None,
        )
        .unwrap();
    let (_, data) = read(&mut net, listener, desktop);
    assert!(data.contains("\r\nUser-Agent: Mozilla/5.0 (Orbita OS; Desktop) OrbitaWeb/1.0 Orbita/1.0\r\n"));
    assert!(data.contains("\r\nAccept-Language: ru\r\n"));
    assert!(!data.contains("NZ"));
    net.fetch_cancel(desktop);
    let generic = net.fetch_start(PAGE, None).unwrap();
    let (_, data) = read(&mut net, listener, generic);
    assert!(data.contains("\r\nUser-Agent: Orbita/0.1\r\n"));
    assert!(data.contains("\r\nAccept: */*\r\n"));
    assert!(!data.contains("Accept-Language"));
    net.fetch_cancel(generic);
    reroute(&mut net, server, 302, "/more");
    assert!(matches!(
        net.fetch_poll(phone),
        Ok(FetchProgress::Receiving { .. })
    ));
    let (_, data) = read(&mut net, listener, phone);
    check(&data);
    net.fetch_cancel(phone);
    assert!(
        net.fetch_browser(PAGE, client, BrowserRequest::Asset(PAGE, 12), None)
            .is_err()
    );
    assert!(
        net.fetch_browser(
            PAGE,
            client,
            BrowserRequest::Resource("https://elsewhere.example/"),
            None
        )
        .is_err()
    );
    assert!(net.fetch.jobs.is_empty());
}
