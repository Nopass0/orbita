use super::super::FetchProgress;
use super::*;
use crate::{
    dhcp::{DhcpOp, build_message},
    stack::tests::{nic, stack_with_nic},
    stack::v6::UDP6,
};
use core::net::Ipv6Addr;

const LOOP: Ipv4Address = Ipv4Address::LOCALHOST;
const URL: &str = "http://start.test:8080/data";
const DNS: Option<(Ipv4Address, u16)> = Some((LOOP, 5300));

fn query(net: &mut NetworkStack, server: usize) -> (Vec<u8>, u16) {
    net.tcp_pump();
    let mut data = [0; 512];
    let (size, port) = if server & UDP6 != 0 {
        let (n, addr, port) = net.udp6_recv(server, &mut data).unwrap();
        assert_eq!(addr, Ipv6Addr::LOCALHOST);
        (n, port)
    } else {
        let (n, addr, port) = net.udp_recv(server, &mut data).unwrap();
        assert_eq!(addr, LOOP);
        (n, port)
    };
    (data[..size].to_vec(), port)
}

fn respond(net: &mut NetworkStack, server: usize, port: u16, wire: &[u8]) {
    if server & UDP6 != 0 {
        assert!(net.udp6_send_to(server, Ipv6Addr::LOCALHOST, port, wire));
    } else {
        assert!(net.udp_send_to(server, LOOP, port, wire));
    }
    net.tcp_pump();
}

fn response(request: &[u8], code: u16, count: u16) -> Vec<u8> {
    let end = request[12..].iter().position(|&c| c == 0).unwrap() + 17;
    let mut message = request[..end].to_vec();
    message[2..4].copy_from_slice(&(0x8180 | code).to_be_bytes());
    message[6..8].copy_from_slice(&count.to_be_bytes());
    message[10..12].fill(0);
    message
}

fn append(wire: &mut Vec<u8>, owner: &[u8], kind: u16, body: &[u8]) {
    wire.extend_from_slice(owner);
    wire.extend_from_slice(&kind.to_be_bytes());
    wire.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
    wire.extend_from_slice(&(body.len() as u16).to_be_bytes());
    wire.extend_from_slice(body);
}

fn address(request: &[u8]) -> Vec<u8> {
    let mut data = response(request, 0, 1);
    append(&mut data, &[0xc0, 12], 1, &LOOP.0);
    data
}

fn wait(net: &mut NetworkStack, ticket: u64) {
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving { .. })
    ));
}

fn finish(net: &mut NetworkStack, ticket: u64, listener: usize) {
    net.tcp_pump();
    let stream = net.tcp_accept(listener).expect("connected HTTP endpoint");
    wait(net, ticket);
    net.tcp_pump();
    let request = net.tcp_take_rx(stream);
    assert!(request.starts_with(b"GET /data HTTP/1.1\r\nHost: start.test:8080\r\n"));
    assert!(net.tcp_send(stream, b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\npass"));
    net.tcp_pump();
    let FetchProgress::Complete {
        url, status, body, ..
    } = net.fetch_poll(ticket).unwrap()
    else {
        panic!("incomplete response")
    };
    assert_eq!(status, 200);
    assert_eq!(body, b"pass");
    assert_eq!(url, URL);
}

#[test]
fn cold_navigation_yields_until_dhcp_ack_and_uses_option_six_instead_of_gateway() {
    let mut net = stack_with_nic();
    assert!(net.begin_boot_dhcp());
    let ticket = net.fetch_start(URL, None).unwrap();
    let xid = net.dhcp.as_ref().unwrap().transaction_id();
    for op in [DhcpOp::Offer, DhcpOp::Ack] {
        assert!(net.fetch.udp.is_empty());
        let mut packet = [0u8; 320];
        let gateway = Ipv4Address([10, 71, 0, 2]);
        let len = build_message(op, xid, nic().mac.0, None, Some(gateway), &mut packet).unwrap();
        packet[0] = 2;
        packet[16..20].copy_from_slice(&[10, 71, 0, 15]);
        let mut data = packet[..len - 1].to_vec();
        data.extend_from_slice(&[
            1, 4, 255, 255, 255, 0, 3, 4, 10, 71, 0, 2, 6, 4, 10, 71, 0, 3, 255,
        ]);
        net.dhcp_input(&data);
        wait(&mut net, ticket);
    }
    let id = net.fetch.udp[0];
    assert_eq!(net.udp_peer(id), Some((Ipv4Address([10, 71, 0, 3]), 53)));
    assert_eq!(net.udp[id].local_ip, Ipv4Address([10, 71, 0, 15]));
    net.fetch_cancel(ticket);
    assert!(!net.udp[id].open);
    // A manual resolver never has to wait for DHCP or use its DNS.
    assert!(net.dhcp_start());
    let ticket = net.fetch_start(URL, DNS).unwrap();
    assert_eq!(net.udp_peer(id), DNS);
    net.fetch_cancel(ticket);
}

#[test]
fn dropped_first_datagram_and_edns_refusal_retry_once_on_the_same_socket() {
    for refusal in [None, Some(1), Some(4), Some(2)] {
        let mut net = NetworkStack::new();
        let dns = net.udp_bind(LOOP, 5300).unwrap();
        let listener = net.tcp_listen(8080);
        let ticket = net.fetch_start(URL, DNS).unwrap();
        let (first, port) = query(&mut net, dns);
        assert_eq!(first[11], 1);
        if let Some(code) = refusal {
            respond(&mut net, dns, port, &response(&first, code, 0));
        } else {
            net.tcp_tick(999);
            wait(&mut net, ticket);
            net.tcp_pump();
            assert!(net.udp_recv(dns, &mut [0; 512]).is_none());
            net.tcp_tick(1000);
        }
        wait(&mut net, ticket);
        let (plain, same) = query(&mut net, dns);
        assert_eq!(same, port);
        assert_eq!(&plain[..10], &first[..10]);
        assert_eq!(plain.len() + 11, first.len());
        assert_eq!(&plain[10..12], &[0, 0]);
        let mut mixed = address(&plain);
        mixed[13..18].make_ascii_uppercase();
        respond(&mut net, dns, port, &mixed);
        wait(&mut net, ticket);
        finish(&mut net, ticket, listener);
        assert_eq!(net.udp.len(), 2);
    }
}

#[test]
fn only_matching_owners_and_complete_alias_chains_can_resolve_the_site() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let listener = net.tcp_listen(8080);
    let ticket = net.fetch_start(URL, DNS).unwrap();
    let (first, port) = query(&mut net, dns);
    // An unrelated address cannot complete a chain, even if it comes first.
    let mut alias = response(&first, 0, 2);
    append(&mut alias, b"\x05other\xc0\x12", 1, &[192, 0, 2, 11]);
    append(&mut alias, b"\xc0\x0c", 5, b"\x05asset\xc0\x12");
    respond(&mut net, dns, port, &alias);
    wait(&mut net, ticket);
    assert!(net.fetch.tcp.is_empty());
    let (second, port) = query(&mut net, dns);
    assert!(second[12..].starts_with(b"\x05asset\x04test\0"));
    let mut resolved = response(&second, 0, 2);
    append(&mut resolved, b"\x05final\xc0\x12", 1, &LOOP.0);
    append(&mut resolved, b"\xc0\x0c", 5, b"\x05FiNAL\xc0\x12");
    respond(&mut net, dns, port, &resolved);
    wait(&mut net, ticket);
    finish(&mut net, ticket, listener);
}

#[test]
fn question_mismatch_and_malformed_alias_are_ignored_until_valid_answer() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let ticket = net.fetch_start(URL, DNS).unwrap();
    let (first, port) = query(&mut net, dns);
    for i in [0, 4, 13, 25, 27] {
        let mut wrong = address(&first);
        wrong[i] ^= 1;
        respond(&mut net, dns, port, &wrong);
        wait(&mut net, ticket);
        assert!(net.fetch.tcp.is_empty());
    }
    let mut bad = response(&first, 0, 1);
    append(&mut bad, b"\xc0\x0c", 5, b"\xc0");
    respond(&mut net, dns, port, &bad);
    wait(&mut net, ticket);
    assert!(net.fetch.tcp.is_empty());
    respond(&mut net, dns, port, &response(&first, 3, 0));
    assert!(net.fetch_poll(ticket).unwrap_err().contains("NXDOMAIN"));
    assert!(net.fetch.tcp.is_empty());
    assert!(net.udp_recv(dns, &mut [0; 512]).is_none());
}

#[test]
fn ipv6_dns_and_aaaa_only_origin_work_without_ipv4_and_keep_the_real_host() {
    let mut net = NetworkStack::new();
    net.interfaces[0].ipv6_dns.push(Ipv6Addr::LOCALHOST);
    let dns = net.udp6_bind(Ipv6Addr::LOCALHOST, 53).unwrap();
    let listener = net.tcp6_listen_at(Ipv6Addr::LOCALHOST, 8080).unwrap();
    let ticket = net.fetch_start(URL, None).unwrap();
    let (first, port) = query(&mut net, dns);
    assert_eq!(first[25], 1);
    respond(&mut net, dns, port, &response(&first, 0, 0));
    wait(&mut net, ticket);
    let (second, port) = query(&mut net, dns);
    assert_eq!(second[25], 28);
    let mut answer = response(&second, 0, 1);
    append(&mut answer, b"\xc0\x0c", 28, &Ipv6Addr::LOCALHOST.octets());
    respond(&mut net, dns, port, &answer);
    wait(&mut net, ticket);
    finish(&mut net, ticket, listener);
    assert_eq!(net.v6.udp.len(), 2);
    assert!(net.http_owns_udp(UDP6 | 1));
    assert!(!net.v6.udp[1].open);
}

#[test]
fn udp_truncation_switches_to_length_prefixed_tcp_with_partial_reads() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let stream = net.tcp_listen(5300);
    let listener = net.tcp_listen(8080);
    let ticket = net.fetch_start(URL, DNS).unwrap();
    let (request, port) = query(&mut net, dns);
    respond(&mut net, dns, port, &response(&request, 0x200, 0));
    wait(&mut net, ticket);
    assert!(!net.udp[1].open);
    net.tcp_pump();
    let peer = net.tcp_accept(stream).unwrap();
    net.tcp_nodelay(peer, true);
    wait(&mut net, ticket);
    net.tcp_pump();
    let written = net.tcp_take_rx(peer);
    assert_eq!(&written[2..], &request);
    assert_eq!(&written[..2], &(request.len() as u16).to_be_bytes());
    let wire = address(&request);
    let header = (wire.len() as u16).to_be_bytes();
    for block in [&header[..1], &header[1..], &wire[..7], &wire[7..]] {
        assert!(net.tcp_send(peer, block));
        net.tcp_pump();
        wait(&mut net, ticket);
        net.tcp_pump();
    }
    finish(&mut net, ticket, listener);
}

#[test]
fn cancelled_and_oversized_tcp_responses_retire_only_the_dns_stream() {
    for cancel in [true, false] {
        let mut net = NetworkStack::new();
        let dns = net.udp_bind(LOOP, 5300).unwrap();
        let stream = net.tcp_listen(5300);
        let ticket = net.fetch_start(URL, DNS).unwrap();
        let (request, port) = query(&mut net, dns);
        respond(&mut net, dns, port, &response(&request, 0x200, 0));
        wait(&mut net, ticket);
        net.tcp_pump();
        let peer = net.tcp_accept(stream).unwrap();
        wait(&mut net, ticket);
        net.tcp_pump();
        if cancel {
            net.fetch_cancel(ticket);
            assert!(net.fetch_poll(ticket).is_err());
        } else {
            assert!(net.tcp_send(peer, &[0xff, 0xff]));
            net.tcp_pump();
            assert!(net.fetch_poll(ticket).unwrap_err().contains("DNS"));
        }
        assert!(net.fetch.jobs.is_empty());
        assert_eq!(net.fetch.tcp.len(), 1);
        assert_eq!(
            net.tcp_state(net.fetch.tcp[0]),
            super::super::TcpState::Closed
        );
        assert_eq!(net.tcp_state(stream), super::super::TcpState::Listen);
        assert!(!net.udp[1].open);
    }
}

#[test]
fn manual_profile_deduplicates_limits_and_keeps_ports_without_allowing_search_suffixes() {
    let profile = FetchDns::from_resolv_conf(
        b"nameserver [::1]:5300 # skip comment\nnameserver [::1]:5300\n\
          options ndots:4\nsearch corp.invalid\nnameserver ::1\n\
          nameserver 127.0.0.1:0\nnameserver 127.0.0.1:5354\nnameserver 192.0.2.1\n",
    );
    assert_eq!(
        profile.servers().collect::<Vec<_>>(),
        [
            NameServer::V6(Ipv6Addr::LOCALHOST, 5300),
            NameServer::V6(Ipv6Addr::LOCALHOST, 53),
            NameServer::V4(LOOP, 5354),
        ]
    );
    assert_eq!(
        FetchDns::from_resolv_conf(b"nameserver 127.0.0.1:5300"),
        FetchDns::from(DNS)
    );
    assert_eq!(
        FetchDns::from_resolv_conf(b"nameserver 127.0.0.1\n\xfe"),
        FetchDns::default()
    );
    let mut large = Vec::from(&b"nameserver 127.0.0.1\n"[..]);
    large.resize(FetchDns::MAX_FILE_BYTES + 1, b' ');
    assert_eq!(FetchDns::from_resolv_conf(&large), FetchDns::default());
}

#[test]
fn ordered_manual_failover_never_leaks_the_query_to_dhcp() {
    let mut net = NetworkStack::new();
    net.interfaces[0].ipv4_dns.push(LOOP);
    let dhcp = net.udp_bind(LOOP, 53).unwrap();
    let primary = net.udp6_bind(Ipv6Addr::LOCALHOST, 5301).unwrap();
    let backup = net.udp_bind(LOOP, 5302).unwrap();
    let listener = net.tcp_listen(8080);
    let profile = FetchDns::from_resolv_conf(b"nameserver [::1]:5301\nnameserver 127.0.0.1:5302");
    let ticket = net.fetch_start(URL, profile).unwrap();
    let (original, old_port) = query(&mut net, primary);
    net.tcp_tick(1000);
    wait(&mut net, ticket);
    let (retry, retry_port) = query(&mut net, primary);
    assert_eq!(old_port, retry_port);
    assert_eq!(&original[..2], &retry[..2]);
    assert_eq!(retry[11], 0);
    net.tcp_tick(2500);
    wait(&mut net, ticket);
    let (second, port) = query(&mut net, backup);
    assert_eq!(second[11], 1);
    assert_eq!(&second[12..24], b"\x05start\x04test\x00");
    assert!(!net.v6.udp[1].open);
    respond(&mut net, backup, port, &address(&second));
    wait(&mut net, ticket);
    finish(&mut net, ticket, listener);
    assert!(net.udp_recv(dhcp, &mut [0; 512]).is_none());

    let only_v6 = FetchDns::from_resolv_conf(b"nameserver [::1]:5301");
    let ticket = net.fetch_start(URL, only_v6).unwrap();
    let (single, port) = query(&mut net, primary);
    respond(&mut net, primary, port, &response(&single, 3, 0));
    assert!(net.fetch_poll(ticket).unwrap_err().contains("NXDOMAIN"));
    assert!(net.udp_recv(dhcp, &mut [0; 512]).is_none());
    assert!(net.udp_recv(backup, &mut [0; 512]).is_none());
}

#[test]
fn distinguish_missing_link_from_missing_nameserver_and_unresponsive_peer() {
    let mut net = NetworkStack::new();
    assert_eq!(net.fetch_start(URL, None).unwrap_err(), NO_ADAPTER);
    assert_eq!(
        net.fetch_start(URL, Some((Ipv4Address([10, 0, 2, 2]), 53)))
            .unwrap_err(),
        NO_ADAPTER
    );
    let mut net = stack_with_nic();
    let adapter = net
        .interfaces
        .iter_mut()
        .find(|nic| nic.kind == InterfaceKind::Ethernet)
        .unwrap();
    adapter.up = false;
    assert_eq!(net.fetch_start(URL, None).unwrap_err(), LINK_DOWN);
    let adapter = net
        .interfaces
        .iter_mut()
        .find(|nic| nic.kind == InterfaceKind::Ethernet)
        .unwrap();
    adapter.up = true;
    adapter.gateway = None;
    assert_eq!(net.fetch_start(URL, None).unwrap_err(), NO_DNS);
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let ticket = net.fetch_start(URL, DNS).unwrap();
    query(&mut net, dns);
    net.tcp_tick(2500);
    assert_eq!(net.fetch_poll(ticket).unwrap_err(), NO_REPLY);
    assert!(!net.udp[1].open);
}

#[test]
fn cancelled_links_release_both_udp_pools_and_delay_no_other_ticket() {
    let mut net = NetworkStack::new();
    let _v4 = net.udp_bind(LOOP, 5300).unwrap();
    let _v6 = net.udp6_bind(Ipv6Addr::LOCALHOST, 5301).unwrap();
    let profile = FetchDns::from_resolv_conf(b"nameserver [::1]:5301");
    for _ in 0..25 {
        let tickets: [u64; orbita_web::HTTP_SLOTS] = core::array::from_fn(|i| {
            if i % 2 == 0 {
                net.fetch_start(URL, DNS).unwrap()
            } else {
                net.fetch_start(URL, profile).unwrap()
            }
        });
        assert!(net.fetch_start(URL, DNS).is_err());
        net.tcp_pump();
        for id in tickets {
            wait(&mut net, id);
            net.fetch_cancel(id);
            net.fetch_cancel(id);
            assert!(net.fetch_poll(id).is_err());
        }
        assert!(net.fetch.jobs.is_empty());
        let per_family = 1 + orbita_web::HTTP_SLOTS / 2;
        assert_eq!((net.udp.len(), net.v6.udp.len()), (per_family, per_family));
        assert!(net.udp[1..].iter().all(|u| !u.open));
        assert!(net.v6.udp[1..].iter().all(|u| !u.open));
    }
}

#[test]
fn cname_cycles_across_packets_stop_without_following_external_glue() {
    let mut net = NetworkStack::new();
    let dns = net.udp_bind(LOOP, 5300).unwrap();
    let ticket = net.fetch_start(URL, DNS).unwrap();
    for step in 0..=answer::MAX_ALIASES {
        let (request, port) = query(&mut net, dns);
        let mut answer = response(&request, 0, 1);
        let next = if step % 2 == 0 {
            b"\x05alias\x04test\0"
        } else {
            b"\x05start\x04test\0"
        };
        append(&mut answer, b"\xc0\x0c", 5, next);
        answer[11] = 1;
        append(&mut answer, next, 1, &LOOP.0);
        respond(&mut net, dns, port, &answer);
        if step == answer::MAX_ALIASES {
            assert!(net.fetch_poll(ticket).unwrap_err().contains("CNAME"));
        } else {
            wait(&mut net, ticket);
        }
    }
    assert!(net.fetch.tcp.is_empty());
    assert_eq!(net.udp.len(), 2);
    assert!(!net.udp[1].open);
}

mod reuse;

mod parallel;
