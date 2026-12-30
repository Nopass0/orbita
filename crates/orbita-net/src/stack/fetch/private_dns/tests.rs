use crate::{
    Ipv4Address, NetworkStack,
    resolver::FetchDns,
    stack::{DnsAnswer, DnsFamily},
};
use alloc::vec::Vec;
use core::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const LOOP: Ipv4Address = Ipv4Address::LOCALHOST;
const NAME: &str = "address.example.test";

fn profile() -> FetchDns {
    Some((LOOP, 5300)).into()
}

fn receive(net: &mut NetworkStack, server: usize) -> (Vec<u8>, u16) {
    net.tcp_pump();
    let mut packet = [0u8; 512];
    let (size, peer, port) = net.udp_recv(server, &mut packet).unwrap();
    assert_eq!(peer, LOOP);
    (packet[..size].to_vec(), port)
}

fn answer(
    net: &mut NetworkStack,
    server: usize,
    request: &[u8],
    port: u16,
    code: u16,
    data: &[u8],
) {
    let end = request[12..].iter().position(|&c| c == 0).unwrap() + 17;
    let mut response = request[..end].to_vec();
    response[2..4].copy_from_slice(&(0x8180 | code).to_be_bytes());
    response[10..12].fill(0);
    if !data.is_empty() {
        response[7] = 1;
        response.extend_from_slice(&[0xc0, 12]);
        response.extend_from_slice(&request[end - 4..end]);
        response.extend_from_slice(&[0, 0, 0, 45, 0, data.len() as u8]);
        response.extend_from_slice(data);
    }
    assert!(net.udp_send_to(server, LOOP, port, &response));
    net.tcp_pump();
}

#[test]
fn concurrent_address_families_are_independent_and_consumed_once() {
    let mut net = NetworkStack::new();
    let server = net.udp_bind(LOOP, 5300).unwrap();
    let a = net
        .start_private_dns(NAME, DnsFamily::V4, profile())
        .unwrap();
    let aaaa = net
        .start_private_dns(NAME, DnsFamily::V6, profile())
        .unwrap();
    let mut other = NetworkStack::new();
    assert!(other.poll_private_dns(&a).is_err());
    assert_eq!(net.poll_private_dns(&a), Ok(None));
    let (first, v4) = receive(&mut net, server);
    let (second, v6) = receive(&mut net, server);
    let name = b"\x07address\x07example\x04test\x00";
    assert_eq!(&first[12..12 + name.len()], name);
    assert_eq!(&first[12 + name.len()..14 + name.len()], &[0, 1]);
    assert_eq!(&second[12 + name.len()..14 + name.len()], &[0, 28]);
    assert_ne!(v4, v6);
    answer(
        &mut net,
        server,
        &second,
        v6,
        0,
        &Ipv6Addr::LOCALHOST.octets(),
    );
    assert_eq!(net.poll_private_dns(&a), Ok(None));
    let reply = DnsAnswer::Address(IpAddr::V6(Ipv6Addr::LOCALHOST));
    assert_eq!(net.poll_private_dns(&aaaa), Ok(Some(reply)));
    assert!(net.poll_private_dns(&aaaa).is_err());
    answer(&mut net, server, &first, v4, 0, &LOOP.0);
    let reply = DnsAnswer::Address(IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(net.poll_private_dns(&a), Ok(Some(reply)));
    assert!(net.poll_private_dns(&a).is_err());
}

#[test]
fn no_data_is_not_nxdomain_and_never_falls_back_to_another_family() {
    let mut net = NetworkStack::new();
    let server = net.udp_bind(LOOP, 5300).unwrap();
    for (code, result) in [(0, DnsAnswer::Empty), (3, DnsAnswer::Missing)] {
        let req = net
            .start_private_dns(NAME, DnsFamily::V4, profile())
            .unwrap();
        let (packet, port) = receive(&mut net, server);
        answer(&mut net, server, &packet, port, code, &[]);
        assert_eq!(net.poll_private_dns(&req), Ok(Some(result)));
        net.tcp_pump();
        assert!(net.udp_recv(server, &mut [0; 512]).is_none());
    }
}

#[test]
fn cancellation_timeout_and_invalid_requests_do_not_borrow_a_server_socket() {
    let mut net = NetworkStack::new();
    let server = net.udp_bind(LOOP, 5300).unwrap();
    for input in [
        "",
        ".bad",
        "bad.",
        "no..host",
        "white space",
        "address:53",
        &"z".repeat(64),
    ] {
        assert!(
            net.start_private_dns(input, DnsFamily::V4, profile())
                .is_err()
        );
    }
    net.tcp_pump();
    assert!(net.udp_recv(server, &mut [0; 512]).is_none());
    let mut owners = Vec::new();
    for _ in 0..8 {
        let req = net
            .start_private_dns(NAME, DnsFamily::V4, profile())
            .unwrap();
        owners.push(req);
        let _ = receive(&mut net, server);
    }
    assert!(
        net.start_private_dns(NAME, DnsFamily::V6, profile())
            .is_err()
    );
    owners.pop();
    let next = net
        .start_private_dns(NAME, DnsFamily::V6, profile())
        .unwrap();
    let (wire, port) = receive(&mut net, server);
    net.tcp_tick(6_001);
    assert!(net.poll_private_dns(&next).is_err());
    assert!(owners.iter().all(|key| net.poll_private_dns(key).is_err()));
    assert!(net.udp_bind(LOOP, port).is_some());
    assert!(net.udp_bind(LOOP, 5300).is_none());
    assert_ne!(wire.len(), 0);
}

#[test]
fn unrelated_responses_cannot_satisfy_a_question_or_consume_its_slot() {
    let mut net = NetworkStack::new();
    let server = net.udp_bind(LOOP, 5300).unwrap();
    let other = net.udp_bind(LOOP, 5301).unwrap();
    let req = net
        .start_private_dns(NAME, DnsFamily::V4, profile())
        .unwrap();
    let (request, port) = receive(&mut net, server);
    answer(&mut net, other, &request, port, 0, &LOOP.0);
    assert_eq!(net.poll_private_dns(&req), Ok(None));
    for at in [0, 13] {
        let mut wrong = request.clone();
        wrong[at] ^= 1;
        answer(&mut net, server, &wrong, port, 0, &LOOP.0);
        assert_eq!(net.poll_private_dns(&req), Ok(None));
    }
    answer(&mut net, server, &request, port, 3, &[]);
    assert_eq!(net.poll_private_dns(&req), Ok(Some(DnsAnswer::Missing)));
}

#[test]
fn browser_still_falls_back_to_aaaa_while_private_a_queries_are_strict() {
    let mut net = NetworkStack::new();
    let server = net.udp_bind(LOOP, 5300).unwrap();
    let ticket = net
        .fetch_start("http://address.example.test/", Some((LOOP, 5300)))
        .unwrap();
    let (request, port) = receive(&mut net, server);
    let ty = request[12..].iter().position(|&c| c == 0).unwrap() + 14;
    assert_eq!(request[ty], 1);
    answer(&mut net, server, &request, port, 0, &[]);
    net.fetch_poll(ticket).unwrap();
    let (fallback, _) = receive(&mut net, server);
    assert_eq!(fallback[ty], 28);
    net.fetch_cancel(ticket);
}

#[test]
fn a_closed_fallback_remains_reserved_until_the_request_is_reaped() {
    use crate::tcp_state::TcpState;
    let mut net = NetworkStack::new();
    let udp = net.udp_bind(LOOP, 5300).unwrap();
    let dns = net.tcp_listen(5300);
    let web = net.tcp_listen(8080);
    let request = net.start_private_dns(NAME, DnsFamily::V4, profile()).unwrap();
    let (packet, port) = receive(&mut net, udp);
    answer(&mut net, udp, &packet, port, 0x200, &[]);
    assert_eq!(net.poll_private_dns(&request), Ok(None));
    net.tcp_pump();
    let peer = net.tcp_accept(dns).unwrap();
    let owned = (0..net.tcp.len()).find(|&id| net.http_owns_tcp(id)).unwrap();
    assert!(net.tcp_abort(peer));
    net.tcp_pump();
    assert_eq!(net.tcp_state(owned), TcpState::Closed);

    // A browser fetch started before the next DNS poll needs a separate
    // stream, even though the remote end has already released its socket.
    let job = net.fetch_start("http://127.0.0.1:8080/", None).unwrap();
    net.tcp_pump();
    let other = net.tcp_accept(web).unwrap();
    assert_eq!(net.tcp_state(owned), TcpState::Closed);
    drop(request);
    net.tcp_tick(1);
    net.tcp_pump();
    assert_eq!(net.tcp_state(other), TcpState::Established);
    net.fetch_cancel(job);
}
