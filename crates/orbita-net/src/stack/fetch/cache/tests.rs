use super::super::{Decoder, Endpoint, Post, Scope, Wire};
use super::*;
use crate::Ipv4Address;
use alloc::{format, vec};
use orbita_web::ByteRange;

const PAGE: &str = "http://localhost:8080/page";
const CSS: &str = "http://localhost:8080/style.css?rev=1";
const DATE: &str = "Sun, 06 Nov 1994 08:49:37 GMT";
const NOW: u64 = 784111777;

fn net() -> (NetworkStack, usize) {
    let mut net = NetworkStack::new();
    net.set_fetch_clock(|| Some(NOW));
    let listener = net.tcp_listen(8080);
    (net, listener)
}

fn accept(net: &mut NetworkStack, listener: usize, ticket: u64) -> usize {
    net.tcp_pump();
    let peer = net.tcp_accept(listener).expect("fresh socket");
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving { .. })
    ));
    net.tcp_pump();
    assert!(!net.tcp_take_rx(peer).is_empty());
    peer
}

fn collect(net: &mut NetworkStack, ticket: u64) -> Vec<u8> {
    let FetchProgress::Complete {
        status,
        body,
        wire_length,
        content_type,
        content_range,
        ..
    } = net.fetch_poll(ticket).unwrap()
    else {
        panic!("not complete")
    };
    assert_eq!(status, 200);
    assert_eq!(body.len(), wire_length.unwrap());
    assert!(content_range.is_none());
    assert_eq!(content_type, "text/css; charset=utf-8");
    assert!(net.fetch_poll(ticket).is_err());
    net.tcp_pump();
    body
}

fn send(net: &mut NetworkStack, peer: usize, ticket: u64, extra: &str, value: &str) -> Vec<u8> {
    let len = value.len();
    let raw = format!(
        "HTTP/1.1 200 OK\r\nDate: {DATE}\r\nCache-Control: public, max-age=90\r\nAge: 5\r\nVary: Accept-Encoding\r\nContent-Type: text/css; charset=utf-8\r\nContent-Length: {len}\r\nConnection: close\r\n{extra}\r\n{value}"
    );
    assert!(net.tcp_send(peer, raw.as_bytes()));
    net.tcp_pump();
    collect(net, ticket)
}

fn fill(net: &mut NetworkStack, listener: usize, group: u64, body: &str) {
    let ticket = net.fetch_asset(CSS, PAGE, None, group).unwrap();
    let peer = accept(net, listener, ticket);
    assert_eq!(send(net, peer, ticket, "", body), body.as_bytes());
}

#[test]
fn fresh_get_uses_one_private_copy_released_across_a_profile_switch() {
    let (mut net, listener) = net();
    fill(&mut net, listener, 1, "private-page-a");
    assert_eq!(net.fetch.cache.entries.len(), 1);
    let hit = net.fetch_asset(CSS, PAGE, None, 1).unwrap();
    assert!(net.fetch.jobs.is_empty());
    let mut clone = collect(&mut net, hit);
    clone.fill(0);
    let second = net.fetch_asset(CSS, PAGE, None, 1).unwrap();
    assert_eq!(collect(&mut net, second), b"private-page-a");
    assert!(net.tcp_accept(listener).is_none());
    // Tab B uses a different opaque ID even on the same page.
    fill(&mut net, listener, 2, "private-page-b");
    assert_eq!(net.fetch.cache.entries.len(), 2);
    let pending = net.fetch_asset(CSS, PAGE, None, 1).unwrap();
    let other = net.fetch_asset(CSS, PAGE, None, 2).unwrap();
    net.fetch_close_assets(1);
    assert!(net.fetch_poll(pending).is_err());
    assert_eq!(collect(&mut net, other), b"private-page-b");
    net.fetch_close_assets(2);
    assert!(net.fetch.cache.entries.is_empty());
    // A new profile with the same homepage always contacts the origin.
    fill(&mut net, listener, 3, "new-profile");
    let fresh = net.fetch_asset(CSS, PAGE, None, 3).unwrap();
    net.fetch_cancel(fresh);
    assert!(net.fetch_poll(fresh).is_err());
    assert!(net.fetch.ready.is_empty());
}

#[test]
fn neither_direct_fetch_nor_a_different_owner_or_interval_reuses_an_asset() {
    let (mut net, listener) = net();
    fill(&mut net, listener, 7, "a");
    assert!(
        net.fetch_asset(CSS, "http://localhost:8081/", None, 7)
            .is_err()
    );
    assert!(net.fetch_anonymous(CSS, PAGE, None).is_err());
    for ticket in [
        net.fetch_start(CSS, None).unwrap(),
        net.fetch_resource(CSS, PAGE, None).unwrap(),
        net.fetch_asset(CSS, PAGE, None, 0).unwrap(),
        net.fetch_range(
            CSS,
            PAGE,
            None,
            ByteRange::parse("bytes=0-3").unwrap(),
            false,
        )
        .unwrap(),
    ] {
        let peer = accept(&mut net, listener, ticket);
        assert_eq!(send(&mut net, peer, ticket, "", "b"), b"b");
    }
    for ticket in [
        net.fetch_asset("http://localhost:8080/style.css?rev=2", PAGE, None, 7)
            .unwrap(),
        net.fetch_asset(CSS, PAGE, Some((Ipv4Address::LOCALHOST, 53)), 7)
            .unwrap(),
    ] {
        let peer = accept(&mut net, listener, ticket);
        assert_eq!(
            send(&mut net, peer, ticket, "Cache-Control: no-store\r\n", "b"),
            b"b"
        );
    }
    let id = net.fetch_asset(CSS, PAGE, None, 7).unwrap();
    assert_eq!(collect(&mut net, id), b"a");
}

#[test]
fn post_revokes_old_and_in_flight_assets_before_a_redirect_or_cancellation() {
    let (mut net, listener) = net();
    fill(&mut net, listener, 5, "before");
    let earlier = net.fetch_asset(CSS, PAGE, None, 6).unwrap();
    let peer = accept(&mut net, listener, earlier);
    let post = net
        .fetch_post(
            PAGE,
            PAGE,
            None,
            Post::new("text/plain", "abc".into()).unwrap(),
        )
        .unwrap();
    assert!(net.fetch.cache.entries.is_empty());
    let _sink = accept(&mut net, listener, post);
    let during = net.fetch_asset(CSS, PAGE, None, 5).unwrap();
    let middle = accept(&mut net, listener, during);
    net.fetch_cancel(post);
    assert_eq!(
        send(&mut net, peer, earlier, "", "stale-before"),
        b"stale-before"
    );
    assert_eq!(
        send(&mut net, middle, during, "", "stale-during"),
        b"stale-during"
    );
    assert!(net.fetch.cache.entries.is_empty());
    fill(&mut net, listener, 5, "after");
}

#[test]
fn only_fresh_clocked_responses_can_be_reused() {
    let (mut net, listener) = net();
    fill(&mut net, listener, 1, "blue");
    net.tcp_tick(83_999);
    let id = net.fetch_asset(CSS, PAGE, None, 1).unwrap();
    assert_eq!(collect(&mut net, id), b"blue");
    net.tcp_tick(84_000);
    fill(&mut net, listener, 1, "green");
    net.set_fetch_clock(|| Some(NOW + 100));
    fill(&mut net, listener, 1, "expired");
    assert!(net.fetch.cache.entries.is_empty());
    net.set_fetch_clock(|| None);
    fill(&mut net, listener, 1, "timeless");
    assert!(net.fetch.cache.entries.is_empty());
    net.set_fetch_clock(|| Some(NOW));
    fill(&mut net, listener, 1, "current");
    // Moving backwards must discard the older entry. A new response
    // may have a Date one second ahead of the coarsely rounded RTC.
    net.set_fetch_clock(|| Some(NOW - 1));
    fill(&mut net, listener, 1, "backwards");
    let id = net.fetch_asset(CSS, PAGE, None, 1).unwrap();
    assert_eq!(collect(&mut net, id), b"backwards");
    net.set_fetch_clock(|| Some(NOW - 3));
    fill(&mut net, listener, 1, "untrusted");
    assert!(net.fetch.cache.entries.is_empty());
}

#[test]
fn ambiguous_lengths_redirects_and_sensitive_responses_never_persist() {
    for extra in [
        "Vary: *\r\n",
        "Vary: Cookie\r\n",
        "Cache-Control: private\r\n",
        "Cache-Control: no-cache\r\n",
        "Cache-Control: no-store\r\n",
        "Set-Cookie: active=1\r\n",
        "Age: 7\r\n",
        "Date: now\r\n",
        "Content-Type: text/css; charset=utf-8\r\n",
    ] {
        let (mut net, listener) = net();
        let id = net.fetch_asset(CSS, PAGE, None, 1).unwrap();
        let peer = accept(&mut net, listener, id);
        assert_eq!(send(&mut net, peer, id, extra, "ok"), b"ok");
        assert!(net.fetch.cache.entries.is_empty(), "{extra:?}");
    }
    for response in [
        "Content-Type: image/png\r\n\r\nend",
        "Content-Type: image/png\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n0\r\nTag: tail\r\n\r\n",
        "Content-Type: image/png\r\nContent-Length: 3\r\nTrailer: Tag\r\n\r\nabc",
    ] {
        let raw =
            format!("HTTP/1.1 200 OK\r\nDate: {DATE}\r\nCache-Control: max-age=60\r\n{response}");
        let mut d = Decoder::default();
        assert!(d.feed(raw.as_bytes(), true).unwrap());
        assert!(!d.policy.candidate());
    }
    let (mut net, listener) = net();
    let id = net.fetch_asset(CSS, PAGE, None, 1).unwrap();
    let peer = accept(&mut net, listener, id);
    assert!(net.tcp_send(peer,b"HTTP/1.1 302 Found\r\nLocation: /other.css\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
    net.tcp_pump();
    assert!(matches!(
        net.fetch_poll(id),
        Ok(FetchProgress::Receiving { .. })
    ));
    let other = accept(&mut net, listener, id);
    assert_eq!(send(&mut net, other, id, "", "redirected"), b"redirected");
    assert!(net.fetch.cache.entries.is_empty());
}

#[test]
fn memory_caps_evict_least_recently_used_and_skip_dynamic_or_oversized_payloads() {
    let mut cache = Cache::default();
    let url = Address::parse(CSS).unwrap();
    let mut d = Decoder::default();
    let raw = format!(
        "HTTP/1.1 200 OK\r\nDate: {DATE}\r\nCache-Control: max-age=60\r\nContent-Type: text/css\r\nContent-Length: 1\r\n\r\nx"
    );
    d.feed(raw.as_bytes(), true).unwrap();
    let mut job = Job {
        ticket: 1,
        permit: Some(Permit { epoch: 0, start: 0 }),
        url: url.clone(),
        scope: Scope::Asset(1),
        dns: Dns::default(),
        hops: 0,
        expires: 0,
        endpoint: Endpoint::Tcp(0),
        port: 8080,
        request: Wire::asset(&url),
        reused: 0,
        sent: 0,
        decoder: d,
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        tls: None,
    };
    for i in 0..=ENTRIES {
        cache.insert((i + 1) as u64, &job, 0, Some(|| Some(NOW)));
    }
    assert_eq!(cache.entries.len(), ENTRIES);
    assert!(
        cache
            .lookup(1, Dns::default(), &url, 0, Some(|| Some(NOW)), None)
            .is_none()
    );
    assert!(
        cache
            .lookup(2, Dns::default(), &url, 0, Some(|| Some(NOW)), None)
            .is_some()
    );
    cache.insert(150, &job, 0, Some(|| Some(NOW)));
    assert!(
        cache
            .lookup(3, Dns::default(), &url, 0, Some(|| Some(NOW)), None)
            .is_none()
    );
    assert!(
        cache
            .lookup(2, Dns::default(), &url, 0, Some(|| Some(NOW)), None)
            .is_some()
    );
    job.decoder.body = vec![0x31; ENTRY];
    for i in 200..216 {
        cache.insert(i, &job, 0, Some(|| Some(NOW)));
    }
    assert_eq!(cache.entries.len(), BYTES / ENTRY);
    job.decoder.body.push(0);
    cache.insert(220, &job, 0, Some(|| Some(NOW)));
    assert!(
        cache
            .lookup(220, Dns::default(), &url, 0, Some(|| Some(NOW)), None)
            .is_none()
    );
    for ty in [
        "application/json",
        "text/html",
        "application/dash+xml",
        "video/mp4",
        "text/vtt",
        "audio/webm",
    ] {
        assert!(!static_type(ty));
    }
}

#[test]
fn a_browser_asset_checks_the_exact_profile_in_addition_to_origin_and_group() {
    use orbita_web::{BrowserClient, BrowserRequest};
    let (mut net, listener) = net();
    let mut c = BrowserClient::default().with_region("RU");
    c.document = 19;
    let asset = |net: &mut NetworkStack, c: BrowserClient| {
        net.fetch_browser(CSS, c, BrowserRequest::Asset(PAGE, 19), None)
            .unwrap()
    };
    let first = asset(&mut net, c);
    let peer = accept(&mut net, listener, first);
    assert_eq!(
        send(&mut net, peer, first, "Vary: User-Agent\r\n", "desktop"),
        b"desktop"
    );
    let hit = asset(&mut net, c);
    assert!(net.fetch.jobs.is_empty());
    assert_eq!(collect(&mut net, hit), b"desktop");
    let mut phone = c;
    phone.mobile = true;
    let request = asset(&mut net, phone);
    let peer = accept(&mut net, listener, request);
    assert_eq!(
        send(&mut net, peer, request, "Vary: User-Agent\r\n", "mobile"),
        b"mobile"
    );
    let private = asset(&mut net, phone.with_region(""));
    let peer = accept(&mut net, listener, private);
    assert_eq!(
        send(&mut net, peer, private, "", "region-off"),
        b"region-off"
    );
}

#[test]
fn an_automatic_dns_change_requires_a_fresh_body_for_the_same_url() {
    let (mut net, listener) = net();
    net.interfaces[0].ipv4_dns.push(Ipv4Address::LOCALHOST);
    fill(&mut net, listener, 11, "first");
    let hit = net.fetch_asset(CSS, PAGE, None, 11).unwrap();
    assert_eq!(collect(&mut net, hit), b"first");
    net.interfaces[0].ipv6_dns.push(core::net::Ipv6Addr::LOCALHOST);
    fill(&mut net, listener, 11, "next");
    let hit = net.fetch_asset(CSS, PAGE, None, 11).unwrap();
    assert_eq!(collect(&mut net, hit), b"next");
}
