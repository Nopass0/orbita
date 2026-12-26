//! A batch of independent asset tickets sent before the first DNS answer.
use super::*;

const ASSETS: [&str; 8] = [
    "http://start.test:8080/1.css",
    "http://start.test:8080/2.css",
    "http://start.test:8080/3.svg",
    "http://start.test:8080/4.svg",
    "http://start.test:8080/5.png",
    "http://start.test:8080/6.png",
    "http://start.test:8080/7.png",
    "http://start.test:8080/8.png",
];

fn batch(net: &mut NetworkStack) -> [u64; 8] {
    ASSETS.map(|url| net.fetch_asset(url, URL, DNS, 3).unwrap())
}

fn datagrams(net: &mut NetworkStack, server: usize) -> usize {
    net.tcp_pump();
    let mut count = 0;
    while let Some((n, ip, _)) = net.udp_recv(server, &mut [0; 512]) {
        assert_eq!(ip, LOOP);
        assert!(n >= 12);
        count += 1;
    }
    count
}

#[test]
fn measure_dns_submission() {
    extern crate std;
    use std::time::Instant;

    // Count actual DNS datagrams on the loopback peer. Leave timing as
    // optional telemetry, never a threshold for pass/fail.
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let mut total = 0;
    let mut times = Vec::new();
    let measure = std::env::var_os("ORBITA_DNS_BENCH").is_some();
    let rounds = if measure { 8_000 } else { 2 };
    for _ in 0..rounds {
        let started = Instant::now();
        let tickets = batch(&mut net);
        total += datagrams(&mut net, dns);
        times.push(started.elapsed().as_nanos());
        for ticket in tickets {
            net.fetch_cancel(ticket);
        }
        assert!(net.fetch.jobs.is_empty());
        assert!(net.udp.iter().skip(1).all(|slot| !slot.open));
    }
    times.sort_unstable();
    std::println!(
        "batches={} datagrams={} slots={} median_ns={} p95_ns={}",
        rounds,
        total,
        net.fetch.udp.len(),
        times[rounds / 2],
        times[rounds * 95 / 100],
    );
    assert_eq!(total, rounds);
    assert_eq!(net.fetch.udp.len(), 1);
}

fn request(net: &mut NetworkStack) -> u64 {
    net.fetch_asset(URL, URL, DNS, 3).unwrap()
}

#[test]
fn any_peer_can_advance_the_lookup_then_open_its_own_connection() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let listener = net.tcp_listen(8080);
    let first = request(&mut net);
    let second = request(&mut net);
    let (wire, port) = query(&mut net, dns);
    wait(&mut net, second);
    wait(&mut net, first);
    assert_eq!(datagrams(&mut net, dns), 0);
    respond(&mut net, dns, port, &address(&wire));
    wait(&mut net, second);
    finish(&mut net, second, listener);
    wait(&mut net, first);
    finish(&mut net, first, listener);
    assert_eq!(datagrams(&mut net, dns), 0);
    assert_eq!(net.udp.len(), 2);
    assert!(!net.udp[1].open);
}

#[test]
fn cancellation_hands_off_an_existing_udp_query_and_closes_the_last_one() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let listener = net.tcp_listen(8080);
    let tickets: [u64; 8] = core::array::from_fn(|_| request(&mut net));
    let (wire, port) = query(&mut net, dns);
    for ticket in &tickets[..7] {
        wait(&mut net, *ticket);
        net.fetch_cancel(*ticket);
        net.fetch_cancel(*ticket);
        assert!(net.udp[1].open);
        assert_eq!(datagrams(&mut net, dns), 0);
    }
    respond(&mut net, dns, port, &address(&wire));
    wait(&mut net, tickets[7]);
    finish(&mut net, tickets[7], listener);
    assert!(!net.udp[1].open);
    net.fetch_close_assets(3);
    let tickets = batch(&mut net);
    for id in tickets {
        net.fetch_cancel(id);
    }
    assert!(!net.udp[1].open);
    assert!(net.fetch.jobs.is_empty());
}

#[test]
fn tcp_fallback_keeps_its_stream_when_the_udp_owner_is_cancelled() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let stream = net.tcp_listen(5300);
    let listener = net.tcp_listen(8080);
    let a = request(&mut net);
    let b = request(&mut net);
    let (wire, port) = query(&mut net, dns);
    respond(&mut net, dns, port, &response(&wire, 0x200, 0));
    wait(&mut net, a);
    net.tcp_pump();
    let remote = net.tcp_accept(stream).unwrap();
    net.tcp_nodelay(remote, true);
    net.fetch_cancel(a);
    wait(&mut net, b);
    net.tcp_pump();
    let written = net.tcp_take_rx(remote);
    assert_eq!(&written[2..], &wire);
    let answer = address(&wire);
    assert!(net.tcp_send(remote, &(answer.len() as u16).to_be_bytes()));
    net.tcp_pump();
    wait(&mut net, b);
    assert!(net.tcp_send(remote, &answer));
    net.tcp_pump();
    wait(&mut net, b);
    finish(&mut net, b, listener);
    assert_eq!(datagrams(&mut net, dns), 0);
}

#[test]
fn uncacheable_and_revoked_lookups_are_never_replayed_to_peers() {
    for revoke in [false, true] {
        let mut net = NetworkStack::new();
        let dns = net.udp_bind(LOOP, 5300).unwrap();
        let a = request(&mut net);
        let b = request(&mut net);
        let (wire, port) = query(&mut net, dns);
        let mut reply = address(&wire);
        if revoke {
            net.fetch_close_assets(3);
        } else {
            let ttl = reply.len() - 10;
            reply[ttl..ttl + 4].fill(0);
        }
        respond(&mut net, dns, port, &reply);
        wait(&mut net, a);
        wait(&mut net, b);
        assert_eq!(datagrams(&mut net, dns), 1);
        net.fetch_cancel(a);
        net.fetch_cancel(b);
    }
}

#[test]
fn unrelated_profiles_and_non_asset_tickets_remain_independent() {
    use orbita_web::{BrowserClient, BrowserRequest};
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let secondary = net.udp_bind(LOOP, 5301).unwrap();
    let other = "http://start.test:8081/asset";
    let mut client = BrowserClient::default();
    client.document = 3;
    let ids = [
        request(&mut net),
        net.fetch_asset(URL, URL, DNS, 4).unwrap(),
        net.fetch_asset(URL, URL, DNS, 0).unwrap(),
        net.fetch_asset(other, other, DNS, 3).unwrap(),
        net.fetch_browser(URL, client, BrowserRequest::Asset(URL, 3), DNS)
            .unwrap(),
        net.fetch_asset(URL, URL, Some((LOOP, 5301)), 3).unwrap(),
        net.fetch_start(URL, DNS).unwrap(),
        net.fetch_resource(URL, URL, DNS).unwrap(),
    ];
    assert_eq!(datagrams(&mut net, dns), 7);
    assert_eq!(datagrams(&mut net, secondary), 1);
    for id in ids {
        net.fetch_cancel(id);
    }
}

#[test]
fn carrier_loss_terminates_remote_owner_and_peers_only() {
    let mut net = stack_with_nic();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let local = [request(&mut net), request(&mut net)];
    let server = Some((Ipv4Address([10, 0, 2, 3]), 53));
    let remote = [
        net.fetch_asset(URL, URL, server, 3).unwrap(),
        net.fetch_asset(URL, URL, server, 3).unwrap(),
    ];
    let (wire, port) = query(&mut net, dns);
    net.ethernet_carrier(false);
    for id in remote {
        assert_eq!(net.fetch_poll(id).unwrap_err(), LINK_DOWN);
    }
    net.fetch_cancel(local[0]);
    respond(&mut net, dns, port, &response(&wire, 3, 0));
    assert_eq!(net.fetch_poll(local[1]).unwrap_err(), NAME_MISSING);
    assert!(net.fetch.jobs.is_empty());
}

#[test]
fn joining_does_not_extend_the_ticket_deadline() {
    use orbita_web::network::DNS_TIMEOUT;
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let a = request(&mut net);
    let b = request(&mut net);
    let _ = query(&mut net, dns);
    wait(&mut net, b);
    net.tcp_tick(6001);
    assert_eq!(net.fetch_poll(a).unwrap_err(), DNS_TIMEOUT);
    assert_eq!(net.fetch_poll(b).unwrap_err(), DNS_TIMEOUT);
    assert_eq!(datagrams(&mut net, dns), 0);
    assert!(!net.udp[1].open);
}

#[test]
fn a_scheme_change_never_shares_the_same_host_and_port() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    net.set_fetch_clock(|| Some(1_800_000_000));
    let https = "https://start.test:8080/secure";
    let http = request(&mut net);
    let secure = net.fetch_asset(https, https, DNS, 3).unwrap();
    assert_eq!(datagrams(&mut net, dns), 2);
    net.fetch_cancel(secure);
    net.fetch_cancel(http);
}
