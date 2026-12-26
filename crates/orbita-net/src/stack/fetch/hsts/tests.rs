use super::*;
use crate::stack::fetch::{Endpoint, decode::Decoder};
use orbita_web::BrowserRequest;

fn client(partition: u64) -> BrowserClient {
    let mut c = BrowserClient::default();
    c.document = 1;
    c.transport_partition = partition;
    c
}
fn addr(raw: &str) -> Address {
    Address::parse(raw).unwrap()
}
fn apply(store: &Store, raw: &str, now: u64, partition: u64) -> Address {
    store
        .enforce(addr(raw), now, Some(client(partition)))
        .unwrap()
}
fn policy(seconds: u64, subdomains: bool) -> Policy {
    Policy {
        seconds,
        subdomains,
    }
}

#[test]
fn header_accepts_case_whitespace_quoted_age_and_well_formed_extensions() {
    for value in [
        "max-age=120; includeSubDomains",
        "INCLUDESUBDOMAINS; max-age = \"120\"; preload",
        "\tMax-Age=00120;; ; other=\"a;\\\"b\";includeSubDomains;",
        "; includeSubDomains ;data=abc-12;max-age=120",
    ] {
        assert_eq!(Policy::parse(value), Some(policy(120, true)), "{value}");
    }
    assert_eq!(Policy::parse("max-age=0; preload"), Some(policy(0, false)));
    assert_eq!(
        Policy::parse("max-age=18446744073709551616"),
        Some(policy(u64::MAX, false))
    );
    for bad in [
        "max-age",
        "includeSubDomains",
        "",
        "max-age=1.5",
        "max-age=-1",
        "max-age=+1",
        "max-age=-0",
        "max-age=abc",
        "max-age=\"\"",
        "max-age=\"1 2\"",
        "max-age=0; max-age=1",
        "max-age=0;other;Other",
        "max-age=1; includeSubDomains=1",
        "max-age=1;includeSubDomains;INCLUDESUBDOMAINS",
        "max-age=1;=foo",
        "max-age=2, includeSubDomains",
        "max-age=0 ; other=two words",
        "max-age=10;x=\"broken",
        "max-age=10;x=\"bad\"value",
        "max-age=10;x=#=x",
        "max-age=10; 🧩",
        "max-age=10 ; foo=🧩",
    ] {
        assert_eq!(Policy::parse(bad), None, "{bad}");
    }
}

#[test]
fn first_field_of_the_final_response_wins_but_hints_and_trailers_do_not() {
    let read = |raw: &[u8]| {
        let mut decoder = Decoder::default();
        for b in raw {
            decoder.feed(&[*b], false).unwrap();
        }
        decoder.hsts
    };
    assert_eq!(
        read(b"HTTP/1.1 103 Early Hints\r\nStrict-Transport-Security: max-age=120\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"),
        None
    );
    assert_eq!(
        read(b"HTTP/1.1 301 Moved\r\nsTrIcT-tranSport-secUrity: max-age=10\r\nStrict-Transport-Security: max-age=0\r\nContent-Length: 0\r\n\r\n"),
        Some(policy(10, false))
    );
    assert_eq!(
        read(b"HTTP/1.1 200 OK\r\nStrict-Transport-Security: bad\r\nStrict-Transport-Security: max-age=10\r\nContent-Length: 0\r\n\r\n"),
        None
    );
    assert_eq!(
        read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nStrict-Transport-Security: max-age=10\r\n\r\n"),
        None
    );
}

#[test]
fn upgrade_preserves_port_and_escaped_request_target_and_matches_only_dns_labels() {
    let mut store = Store::default();
    store.set(
        &addr("https://ExAMpLe.test:8443/private?q=secret"),
        policy(60, true),
        7,
        0,
    );
    assert_eq!(store.0[0].host, "example.test");
    assert!(!alloc::format!("{store:?}").contains("example.test"));
    for (request, expected) in [
        ("http://example.test/", "https://example.test/"),
        ("http://example.test:80/", "https://example.test/"),
        ("http://example.test:443/", "https://example.test/"),
        (
            "http://CHILD.example.test:8085/p%2Fq?x=2%20w",
            "https://child.example.test:8085/p%2Fq?x=2%20w",
        ),
        (
            "http://one.two.example.test/",
            "https://one.two.example.test/",
        ),
        ("http://badexample.test/", "http://badexample.test/"),
        (
            "http://example.test.attacker.invalid/",
            "http://example.test.attacker.invalid/",
        ),
        ("https://example.test:80/", "https://example.test:80/"),
    ] {
        assert_eq!(apply(&store, request, 8, 0).as_str(), expected);
    }
    let raw = "http://example.test/";
    let too_long = alloc::format!("{}{}", raw, "x".repeat(orbita_web::URL_LIMIT - raw.len()));
    assert!(Address::parse(&too_long).is_some());
    assert!(store.initial(&too_long, 8, Some(client(0))).is_err());
    assert!(store.initial(raw, 8, None).unwrap().is_none());
}

#[test]
fn zero_age_and_expiration_respect_exact_names_and_private_partitions() {
    let mut store = Store::default();
    let root = addr("https://root.test/path");
    let child = addr("https://x.root.test/");
    let target = "http://x.root.test/";
    store.set(&root, policy(3, true), 7000, 70);
    store.set(&child, policy(2, true), 7000, 70);
    store.set(&child, policy(0, false), 7001, 70);
    assert!(apply(&store, target, 9999, 70).secure());
    assert!(!apply(&store, target, 10000, 70).secure());
    assert!(!apply(&store, target, 8000, 0).secure());
    assert!(!apply(&store, target, 8000, 71).secure());
    store.set(&root, policy(3, false), 8000, 70);
    assert!(!apply(&store, target, 8001, 70).secure());
    store.set(&root, policy(3, true), 8000, 0);
    store.close(70);
    assert!(apply(&store, target, 8001, 0).secure());
    assert!(!apply(&store, "http://root.test/", 8001, 70).secure());
    store.set(&root, policy(0, true), 8001, 0);
    assert!(!apply(&store, target, 8002, 0).secure());
    assert!(store.0.is_empty());
}

#[test]
fn plaintext_ip_literals_and_full_private_tables_do_not_override_normal_policy() {
    let mut store = Store::default();
    for url in [
        "http://root.test/",
        "https://127.0.0.1/",
        "https://0x7f000001/",
    ] {
        store.set(&addr(url), policy(24, true), 0, 0);
    }
    assert!(store.0.is_empty());
    store.set(&addr("https://site.test/"), policy(10, true), 0, 0);
    store.set(&addr("http://site.test/"), policy(0, false), 1, 0);
    for n in 0..ISOLATED + 6 {
        store.set(
            &addr(&alloc::format!("https://a{n}.site.test/")),
            policy(1, false),
            0,
            44,
        );
    }
    assert_eq!(store.0.len(), 1 + ISOLATED);
    assert!(apply(&store, "http://site.test/", 2, 0).secure());
    store.set(&addr("https://new.test/"), policy(2, false), 1001, 44);
    assert_eq!(store.0.len(), 2);
}

#[test]
fn redirects_and_scope_checks_use_the_upgraded_origin_before_dns() {
    let mut net = NetworkStack::new();
    let c = client(3);
    net.fetch
        .hsts
        .set(&addr("https://site.test/"), policy(1000, true), 0, 3);
    let secure = addr("https://site.test/source");
    assert!(
        net.redirect(&secure, "http://site.test/source", 0, false, Some(c))
            .is_err()
    );
    assert!(
        net.redirect(&secure, "http://elsewhere.test/", 0, false, Some(c))
            .is_err()
    );
    assert_eq!(
        net.redirect(&secure, "http://site.test/new", 0, false, Some(c))
            .unwrap()
            .as_str(),
        "https://site.test/new"
    );
    assert!(
        net.fetch_browser(
            "http://site.test/post",
            c,
            BrowserRequest::Resource("http://site.test/"),
            None
        )
        .is_err()
    );
    assert!(net.fetch.jobs.is_empty());
    net.fetch_close_assets(3);
    assert!(net.fetch.hsts.0.is_empty());
}

#[test]
fn a_header_on_a_plain_http_wire_never_changes_the_next_connection() {
    let mut net = NetworkStack::new();
    let c = client(0);
    let listener = net.tcp_listen(8080);
    let url = "http://localhost:8080/test";
    let ticket = net
        .fetch_browser(url, c, BrowserRequest::Navigate, None)
        .unwrap();
    let Endpoint::Tcp(_) = net.fetch.jobs[0].endpoint else {
        panic!("expected a local TCP endpoint")
    };
    for _ in 0..6 {
        net.tcp_pump();
        let _ = net.fetch_poll(ticket).unwrap();
    }
    net.tcp_pump();
    let peer = net.tcp_accept(listener).unwrap();
    assert!(!net.tcp_take_rx(peer).is_empty());
    assert!(net.tcp_send(
        peer,
        b"HTTP/1.1 200 OK\r\nStrict-Transport-Security: max-age=60\r\nContent-Length: 2\r\n\r\nok"
    ));
    net.tcp_pump();
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(crate::stack::fetch::FetchProgress::Complete { .. })
    ));
    assert!(net.fetch.hsts.0.is_empty());
}
