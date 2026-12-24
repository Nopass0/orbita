use super::*;

const PAGE: &str = "http://localhost:8080/check";
const TEXT: &str = "выбор=7\r\nIgnored: part of the body";

fn read(net: &mut NetworkStack, listener: usize, ticket: u64) -> (usize, String) {
    net.tcp_pump();
    let server = net.tcp_accept(listener).unwrap();
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving { .. })
    ));
    net.tcp_pump();
    (server, String::from_utf8(net.tcp_take_rx(server)).unwrap())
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
