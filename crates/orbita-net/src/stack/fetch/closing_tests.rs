//! Real loopback HTTP/1.1 framing and FIN handshakes. No external transport.
use super::*;
use alloc::vec;

const URL: &str = "http://localhost:8080/asset.js";

fn short_request(net: &mut NetworkStack, listener: usize, number: u8) -> (usize, usize) {
    let ticket = net.fetch_start(URL, None)
        .unwrap_or_else(|why| panic!("request {} failed: {why}", u16::from(number) + 1));
    let peer = tests::request(net, listener, ticket, "/asset.js");
    let Endpoint::Tcp(id) = net.fetch.jobs[0].endpoint else { panic!() };
    let mut first = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n".to_vec();
    first.push(number);
    assert!(net.tcp_send(peer, &first));
    net.tcp_pump();
    assert!(matches!(
        net.fetch_poll(ticket),
        Ok(FetchProgress::Receiving { received: 1, total: Some(2) })
    ));
    assert!(net.tcp_send(peer, &[number ^ 0x55]));
    net.tcp_pump();
    let Ok(FetchProgress::Complete { status, body, .. }) = net.fetch_poll(ticket) else { panic!() };
    assert_eq!(status, 200);
    assert_eq!(body, [number, number ^ 0x55]);
    net.tcp_pump();
    net.tcp_tick(net.tcp_now + 1);
    assert_eq!(net.tcp_state(id), TcpState::FinWait2);
    assert_eq!(net.tcp_state(peer), TcpState::CloseWait);
    (id, peer)
}

#[test]
fn consecutive_closed_responses_keep_their_own_tcp_tuples_and_full_timers() {
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    let mut retired = vec![];
    for i in 0..160 {
        let (id, peer) = short_request(&mut net, listener, i);
        assert!(net.tcp_close(peer));
        net.tcp_pump();
        net.tcp_tick(net.tcp_now + 1);
        assert_eq!(net.tcp_state(id), TcpState::TimeWait);
        let port = net.tcp[id].local_port;
        assert!(!retired.iter().any(|&(slot, old)| slot == id || port == old));
        retired.push((id, port));
    }
    assert!(net.fetch.jobs.is_empty());
    assert!(net.fetch.closing.is_empty());
    assert_eq!(net.fetch.tcp.len(), 160);
    assert!(net.fetch_start(URL, None).is_err());
    for &(id, port) in &retired {
        assert!(net.http_owns_tcp(id));
        assert_eq!(net.tcp[id].local_port, port);
        assert_eq!(net.tcp_state(id), TcpState::TimeWait);
        assert!(net.tcp[id].read_shutdown);
        assert!(net.tcp[id].rx.is_empty());
    }
    net.tcp_tick(59_999);
    assert!(net.fetch_start(URL, None).is_err());
    net.tcp_tick(61_000);
    assert!(retired.iter().all(|&(id, _)| net.tcp_state(id) == TcpState::Closed));
    let (slot, _) = short_request(&mut net, listener, 0);
    assert_eq!(slot, retired[0].0);
    assert_eq!(net.fetch.tcp.len(), 160);
}

#[test]
fn late_peer_fin_does_not_drop_the_next_scripts_or_raise_the_live_limit() {
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    let mut peers = vec![];
    for i in 0..111 {
        peers.push(short_request(&mut net, listener, i));
    }
    assert_eq!(net.fetch.closing.len(), 111);
    assert!(peers.iter().all(|&(slot, _)| net.tcp_state(slot) == TcpState::FinWait2));
    // Keep new connects outstanding. Deferred FINs cannot buy more than
    // the original active allowance, even when table space remains.
    for _ in 0..32 {
        net.fetch_socket(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080).unwrap();
    }
    assert!(net.fetch_socket(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080).is_err());
    assert_eq!(net.fetch.tcp.len(), 143);
    let (id, peer) = peers[0];
    assert!(net.tcp_close(peer));
    net.tcp_pump();
    net.tcp_tick(net.tcp_now + 1);
    assert_eq!(net.tcp_state(id), TcpState::TimeWait);
    assert_eq!(net.fetch.closing.len(), 110);
    net.tcp_tick(net.tcp_now + IDLE_MS);
    assert_eq!(net.tcp_state(id), TcpState::TimeWait);
    assert!(net.fetch.closing.is_empty());
    assert!(peers[1..].iter().all(|&(slot, _)| net.tcp_state(slot) == TcpState::Closed));
}

#[test]
fn closed_slot_reuse_waits_for_its_owner_and_drops_the_retired_fin_deadline() {
    let mut net = NetworkStack::new();
    let listener = net.tcp_listen(8080);
    let (first, _) = short_request(&mut net, listener, 0);
    for i in 1..32 {
        short_request(&mut net, listener, i);
    }
    // A reset arrives between timer passes. The old close record still
    // exists when the next request is admitted under slot pressure.
    assert!(net.tcp_abort(first));
    assert_eq!(net.tcp_state(first), TcpState::Closed);
    assert!(net.fetch.closing.iter().any(|&(id, _)| id == first));
    let ticket = net.fetch_start(URL, None).unwrap();
    let Endpoint::Tcp(reused) = net.fetch.jobs[0].endpoint else { panic!() };
    assert_eq!(reused, first);
    assert!(!net.fetch.closing.iter().any(|&(id, _)| id == first));
    tests::request(&mut net, listener, ticket, "/asset.js");
    net.tcp_tick(net.tcp_now + IDLE_MS);
    assert_eq!(net.tcp_state(reused), TcpState::Established);

    // Even a closed endpoint still belongs to the pending ticket. Its
    // cleanup must never cancel a different request using the same slot.
    assert!(net.tcp_abort(reused));
    let address = IpAddr::V4(Ipv4Addr::LOCALHOST);
    assert_ne!(net.fetch_socket(address, 8080).unwrap(), reused);
    net.fetch_cancel(ticket);
    assert!(net.fetch_poll(ticket).is_err());
    assert_eq!(net.fetch_socket(address, 8080).unwrap(), reused);
}
