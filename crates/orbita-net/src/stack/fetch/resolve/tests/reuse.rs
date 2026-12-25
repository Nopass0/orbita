//! End-to-end cache behavior through the same public ticket APIs used by the browser.
use super::*;
use crate::dns::QTYPE_SOA;
use orbita_web::{BrowserClient, BrowserRequest};

const ICON: &str = "http://start.test:8080/favicon.png";

fn asset(net: &mut NetworkStack) -> u64 {
    net.fetch_asset(URL, URL, DNS, 3).unwrap()
}

fn is_dns(net: &NetworkStack, ticket: u64) -> bool {
    let job = net.fetch.jobs.iter().find(|j| j.ticket == ticket).unwrap();
    matches!(job.endpoint, Endpoint::Dns(_))
}

fn append_ttl(wire: &mut Vec<u8>, owner: &[u8], kind: u16, ttl: u32, body: &[u8]) {
    let start = wire.len() + owner.len() + 4;
    append(wire, owner, kind, body);
    wire[start..start + 4].copy_from_slice(&ttl.to_be_bytes());
}

fn negative(request: &[u8], code: u16, zone: &[u8], ttl: u32, minimum: u32) -> Vec<u8> {
    let mut message = response(request, code, 0);
    message[9] = 1;
    let mut body = Vec::from(&b"\x02ns\xc0\x12\x05admin\xc0\x12"[..]);
    body.extend_from_slice(&[0; 16]);
    body.extend_from_slice(&minimum.to_be_bytes());
    append_ttl(&mut message, zone, QTYPE_SOA, ttl, &body);
    message
}

#[test]
fn positive_reuse_is_per_document_origin_profile_and_only_for_static_assets() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let listener = net.tcp_listen(8080);
    let ticket = asset(&mut net);
    let (request, port) = query(&mut net, dns);
    respond(&mut net, dns, port, &address(&request));
    wait(&mut net, ticket);
    finish(&mut net, ticket, listener);
    net.tcp_tick(59999); // A new TCP connection is needed after five seconds.
    assert!(net.fetch.idle.is_empty());
    let hit = net.fetch_asset(ICON, URL, DNS, 3).unwrap();
    assert!(!is_dns(&net, hit));
    net.tcp_pump();
    assert!(net.udp_recv(dns, &mut [0; 512]).is_none());
    assert!(net.tcp_accept(listener).is_some());
    net.fetch_cancel(hit);
    let other = "http://start.test:8081/data";
    for id in [
        net.fetch_resource(URL, URL, DNS).unwrap(),
        net.fetch_start(URL, DNS).unwrap(),
        net.fetch_asset(URL, URL, DNS, 0).unwrap(),
        net.fetch_asset(other, other, DNS, 3).unwrap(),
    ] {
        assert!(is_dns(&net, id));
        net.fetch_cancel(id);
    }
    let mut client = BrowserClient::default();
    client.document = 3;
    for id in [
        net.fetch_asset(URL, URL, DNS, 4).unwrap(),
        net.fetch_asset(URL, URL, Some((LOOP, 5301)), 3).unwrap(),
        net.fetch_browser(URL, client, BrowserRequest::Asset(URL, 3), DNS)
            .unwrap(),
    ] {
        assert!(is_dns(&net, id));
        net.fetch_cancel(id);
    }
    net.tcp_tick(60000);
    let expired = asset(&mut net);
    assert!(is_dns(&net, expired));
}

#[test]
fn shortest_alias_uses_absolute_expiry_across_packets_and_ignores_unrelated_records() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let ticket = asset(&mut net);
    let (req, port) = query(&mut net, dns);
    let mut alias = response(&req, 0, 1);
    append_ttl(&mut alias, b"\xc0\x0c", 5, 2, b"\x05asset\xc0\x12");
    respond(&mut net, dns, port, &alias);
    wait(&mut net, ticket);
    let (req, port) = query(&mut net, dns);
    net.tcp_tick(900);
    let mut reply = response(&req, 0, 3);
    append_ttl(&mut reply, b"\x05other\xc0\x12", 1, 0, &LOOP.0);
    append_ttl(&mut reply, b"\x05final\xc0\x12", 1, 60, &LOOP.0);
    append_ttl(&mut reply, b"\xc0\x0c", 5, 10, b"\x05final\xc0\x12");
    respond(&mut net, dns, port, &reply);
    wait(&mut net, ticket);
    net.fetch_cancel(ticket);
    net.tcp_tick(1999);
    let hit = asset(&mut net);
    assert!(!is_dns(&net, hit));
    net.fetch_cancel(hit);
    net.tcp_tick(2000);
    let miss = asset(&mut net);
    assert!(is_dns(&net, miss));
}

#[test]
fn zero_and_invalid_ttl_or_revoked_group_never_publish_an_address() {
    for (ttl, close_early) in [(0, false), (u32::MAX, false), (60, true), (60, false)] {
        let mut net = NetworkStack::new();
        let dns = net.udp_bind(LOOP, 5300).unwrap();
        let ticket = asset(&mut net);
        let (request, port) = query(&mut net, dns);
        let mut reply = response(&request, 0, 1);
        append_ttl(&mut reply, b"\xc0\x0c", 1, ttl, &LOOP.0);
        if close_early {
            net.fetch_close_assets(3);
        }
        respond(&mut net, dns, port, &reply);
        wait(&mut net, ticket);
        net.fetch_cancel(ticket);
        if ttl == 60 && !close_early {
            net.fetch_close_assets(3);
        }
        let miss = asset(&mut net);
        assert!(is_dns(&net, miss));
    }
}

#[test]
fn nxdomain_uses_only_covering_soa_and_never_outlives_its_minimum_or_local_cap() {
    for (ttl, minimum, lifetime) in [(2, 8, 2000), (50, 5, 5000), (90, 80, 30000)] {
        let mut net = NetworkStack::new();
        let dns = net.udp_bind(LOOP, 5300).unwrap();
        let ticket = asset(&mut net);
        let (request, port) = query(&mut net, dns);
        respond(
            &mut net,
            dns,
            port,
            &negative(&request, 3, b"\xc0\x12", ttl, minimum),
        );
        assert_eq!(net.fetch_poll(ticket).unwrap_err(), NAME_MISSING);
        net.tcp_tick(lifetime - 1);
        assert_eq!(
            net.fetch_asset(ICON, URL, DNS, 3).unwrap_err(),
            NAME_MISSING
        );
        assert!(net.udp_recv(dns, &mut [0; 512]).is_none());
        assert!(net.fetch.jobs.is_empty());
        net.tcp_tick(lifetime);
        let ticket = asset(&mut net);
        assert!(is_dns(&net, ticket));
    }
}

#[test]
fn nodata_needs_soa_for_both_families_failure_of_one_never_poisons_future_lookups() {
    for cacheable in [false, true] {
        let mut net = NetworkStack::new();
        let dns = net.udp_bind(LOOP, 5300).unwrap();
        let ticket = asset(&mut net);
        let (request, port) = query(&mut net, dns);
        let reply = if cacheable {
            negative(&request, 0, b"\xc0\x12", 1, 50)
        } else {
            response(&request, 0, 0)
        };
        respond(&mut net, dns, port, &reply);
        wait(&mut net, ticket);
        let (request, port) = query(&mut net, dns);
        assert_eq!(request[25], 28);
        respond(
            &mut net,
            dns,
            port,
            &negative(&request, 0, b"\xc0\x12", 10, 40),
        );
        assert_eq!(net.fetch_poll(ticket).unwrap_err(), NO_ADDRESS);
        if cacheable {
            assert_eq!(net.fetch_asset(ICON, URL, DNS, 3).unwrap_err(), NO_ADDRESS);
            net.tcp_tick(1000);
        }
        let miss = asset(&mut net);
        assert!(is_dns(&net, miss));
    }
}

#[test]
fn no_negative_reuse_without_soa_on_the_right_suffix_or_after_timeout() {
    for case in 0..5 {
        let mut net = NetworkStack::new();
        let dns = net.udp_bind(LOOP, 5300).unwrap();
        let ticket = asset(&mut net);
        let (request, port) = query(&mut net, dns);
        if case == 0 {
            net.tcp_tick(2500);
            assert_eq!(net.fetch_poll(ticket).unwrap_err(), NO_REPLY);
        } else {
            let reply = match case {
                1 => response(&request, 3, 0),
                2 => negative(&request, 3, b"\x03est\0", 10, 10),
                3 => negative(&request, 3, b"\xc0\x12", 10, 0),
                _ => {
                    let mut other = negative(&request, 3, b"\xc0\x12", 10, 10);
                    other[9] = 0;
                    other[11] = 1;
                    other
                }
            };
            respond(&mut net, dns, port, &reply);
            assert_eq!(net.fetch_poll(ticket).unwrap_err(), NAME_MISSING);
        }
        let miss = asset(&mut net);
        assert!(is_dns(&net, miss));
    }
}

#[test]
fn automatic_profile_tracks_servers_and_distinguishes_manual_override() {
    let mut net = NetworkStack::new();
    net.interfaces[0].ipv4_dns.push(LOOP);
    let dns = net.udp_bind(LOOP, 53).unwrap();
    let ticket = net.fetch_asset(URL, URL, None, 3).unwrap();
    let (req, port) = query(&mut net, dns);
    respond(&mut net, dns, port, &address(&req));
    wait(&mut net, ticket);
    net.fetch_cancel(ticket);
    let auto = net.fetch_asset(URL, URL, None, 3).unwrap();
    assert!(!is_dns(&net, auto));
    net.fetch_cancel(auto);
    let manual = net.fetch_asset(URL, URL, Some((LOOP, 53)), 3).unwrap();
    assert!(is_dns(&net, manual));
    net.fetch_cancel(manual);
    net.interfaces[0].ipv6_dns.push(Ipv6Addr::LOCALHOST);
    let changed = net.fetch_asset(URL, URL, None, 3).unwrap();
    assert!(is_dns(&net, changed));
}

#[test]
fn carrier_changes_retire_external_dns_and_preserve_private_ipv6_ids_and_local_services() {
    let mut net = stack_with_nic();
    let profile = FetchDns::from_resolv_conf(b"nameserver [::1]:5300");
    let dns = net.udp6_bind(Ipv6Addr::LOCALHOST, 5300).unwrap();
    let local = net.fetch_start(URL, profile).unwrap();
    let (request, port) = query(&mut net, dns);
    let wan = net
        .fetch_start(URL, Some((Ipv4Address([10, 0, 2, 3]), 53)))
        .unwrap();
    assert!(net.http_owns_udp(UDP6 | 1));
    net.ethernet_carrier(false);
    assert_eq!(net.fetch_poll(wan).unwrap_err(), LINK_DOWN);
    assert!(net.udp6_readiness(dns).is_some());
    respond(&mut net, dns, port, &response(&request, 3, 0));
    assert_eq!(net.fetch_poll(local).unwrap_err(), NAME_MISSING);
    let public = net.udp6_bind(Ipv6Addr::LOCALHOST, 5353).unwrap();
    assert!(!net.http_owns_udp(public));
    let second = net.fetch_start(URL, profile).unwrap();
    query(&mut net, dns);
    net.fetch_cancel(second);
    assert!(net.udp6_readiness(public).is_some());
    assert_eq!(net.v6.udp.len(), 3);
}

#[test]
fn final_packet_cannot_bypass_the_cross_packet_alias_limit() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let ticket = asset(&mut net);
    for n in 0..8 {
        let (request, port) = query(&mut net, dns);
        let mut message = response(&request, 0, 1);
        append(
            &mut message,
            b"\xc0\x0c",
            5,
            &[1, b'a' + n, 4, b't', b'e', b's', b't', 0],
        );
        respond(&mut net, dns, port, &message);
        wait(&mut net, ticket);
    }
    let (request, port) = query(&mut net, dns);
    let mut reply = response(&request, 0, 2);
    append(&mut reply, b"\xc0\x0c", 5, b"\x01i\x04test\0");
    append(&mut reply, b"\x01i\x04test\0", 1, &LOOP.0);
    respond(&mut net, dns, port, &reply);
    assert_eq!(net.fetch_poll(ticket).unwrap_err(), ALIAS_LIMIT);
    assert!(net.fetch.tcp.is_empty());
}
