//! Two authorities sharing the same address are routed per connection.
use super::*;
use crate::vpn::{Path, Rules};

fn with_rules(routes: &str, lines: &str) -> NetworkStack {
    let mut c = config(1, routes);
    c.set_rules(Rules::parse(lines).unwrap()).unwrap();
    let mut s = stack(1);
    s.vpn_connect(c, UTC).unwrap();
    s
}

fn exchange(left: &mut NetworkStack, right: &mut NetworkStack) {
    for _ in 0..12 {
        left.tcp_tick(left.tcp_now + 40);
        right.tcp_tick(right.tcp_now + 40);
        while let Some(frame) = left.take_tx_frame() {
            let eth = EthernetFrame::parse(&frame).unwrap();
            if eth.ether_type == EtherType::Ipv4 {
                let h = Ipv4Header::parse(eth.payload).unwrap();
                if h.protocol == crate::ipv4::protocol::UDP {
                    assert_eq!(h.destination, Ipv4Address([10, 0, 2, 16]));
                    continue;
                }
                assert_eq!(h.protocol, crate::ipv4::protocol::TCP);
                assert_eq!(h.source, left.interfaces[1].address);
                assert_eq!(h.destination, right.interfaces[1].address);
            }
            right.receive(&frame);
        }
        while let Some(frame) = right.take_tx_frame() {
            left.receive(&frame);
        }
    }
}

#[test]
fn same_cdn_address_can_be_direct_and_protected_at_the_same_time() {
    let mut client = with_rules(ALL, "direct .ru\ndirect .su\nvpn payments.example.ru");
    let mut public = stack(3);
    let dst = public.interfaces[1].address;
    let listener = public.tcp_listen_at(dst, 443).unwrap();
    assert!(client.vpn_routes(dst));
    let id = client
        .tcp_connect_origin(dst, 443, "cdn.example.ru")
        .unwrap();
    assert_eq!(
        client.tcp_local(id).unwrap().0,
        client.interfaces[1].address
    );
    exchange(&mut client, &mut public);
    assert_eq!(client.tcp_state(id), TcpState::Established);
    let server = public.tcp_accept(listener).unwrap();
    assert!(client.tcp_send(id, SECRET));
    exchange(&mut client, &mut public);
    let mut data = [0; 48];
    assert_eq!(public.tcp_read(server, &mut data), SECRET.len());
    assert_eq!(&data[..SECRET.len()], SECRET);
    assert!(public.tcp_send(server, b"ok"));
    exchange(&mut client, &mut public);
    assert_eq!(client.tcp_read(id, &mut data), 2);
    assert_eq!(&data[..2], b"ok");

    // No tunnel peer is online. A stream for another origin must never
    // use the direct peer, regardless of whether it can start a handshake.
    for host in [
        "cdn.example.com",
        "EXAMPLE.RU.invalid",
        "payments.example.ru",
    ] {
        if let Some(protected) = client.tcp_connect_origin(dst, 443, host) {
            assert_eq!(client.tcp_local(protected).unwrap().0, A);
        }
    }
    if let Some(protected) = client.tcp_connect(dst, 443) {
        assert_eq!(client.tcp_local(protected).unwrap().0, A);
    }
    exchange(&mut client, &mut public);
    assert!(public.tcp_accept(listener).is_none());
    assert!(client.vpn_disconnect());
    assert_eq!(client.tcp_state(id), TcpState::Closed);
}

#[test]
fn physical_exception_is_specific_to_the_tcp_tuple_and_never_fragments() {
    let mut client = with_rules(ALL, "direct .su");
    let mut server = stack(3);
    let dst = server.interfaces[1].address;
    server.tcp_listen_at(dst, 8443).unwrap();
    let id = client.tcp_connect_origin(dst, 8443, "media.su").unwrap();
    exchange(&mut client, &mut server);
    assert!(client.tcp_send(id, b"slide"));
    let frame = client
        .pending_tx
        .iter()
        .find(|raw| raw.windows(5).any(|b| b == b"slide"))
        .unwrap()
        .clone();
    assert!(!client.blocked_egress(&frame));
    for i in [14 + 20, 14 + 22] {
        let mut other = frame.clone();
        other[i] ^= 1;
        assert!(client.blocked_egress(&other));
    }
    let mut fragment = frame.clone();
    fragment[20] = 0x20;
    fragment[24..26].fill(0);
    let checksum = crate::ipv4::internet_checksum(&fragment[14..34]);
    fragment[24..26].copy_from_slice(&checksum.to_be_bytes());
    assert!(client.blocked_egress(&fragment));
    client.tcp[id].cb.state = TcpState::Closed;
    assert!(client.blocked_egress(&frame));
}

#[test]
fn resolver_cannot_be_reclassified_and_unsatisfied_rules_do_not_fall_back() {
    let mut split = with_rules(LAN, "direct .ru\nvpn app.example.ru");
    assert!(
        split
            .tcp_connect_origin(PUBLIC, 443, "app.example.ru")
            .is_none()
    );
    let plan = &split.vpn.as_ref().unwrap().plan;
    assert_eq!(plan.path(B, Some("dns.ru")), Path::Tunnel);
    assert_eq!(plan.path(A, Some("app.ru")), Path::Tunnel);
    let mut c = config(1, ALL);
    assert_eq!(
        c.set_rules(Rules::parse("direct 10.19.0.0/24").unwrap()),
        Err(Error::Dns)
    );
    assert!(c.plan().rules.is_empty());
    let mut c = config(1, LAN);
    assert_eq!(
        c.set_rules(Rules::parse("vpn 192.0.2.0/24").unwrap()),
        Err(Error::Routes)
    );
    assert!(c.plan().rules.is_empty());
}

#[test]
fn numeric_rules_precede_domain_rules_for_all_protocols() {
    let c = with_rules(
        ALL,
        "direct 192.0.2.0/24\nvpn 192.0.2.23\ndirect .ru\nvpn corp.ru",
    );
    let exception = Ipv4Address([192, 0, 2, 23]);
    let plan = &c.vpn.as_ref().unwrap().plan;
    assert!(!c.vpn_routes(PUBLIC));
    assert!(c.vpn_routes(exception));
    assert_eq!(plan.path(PUBLIC, Some("corp.ru")), Path::Direct);
    assert_eq!(plan.path(exception, Some("home.ru")), Path::Tunnel);
    assert_eq!(c.route(PUBLIC).unwrap().0.address, c.interfaces[1].address);
    assert_eq!(c.route(exception).unwrap().0.address, A);
}
#[test]
fn protected_dns_then_an_http_get_on_the_selected_direct_path() {
    use crate::stack::FetchProgress;
    let mut peer = stack(2);
    peer.vpn_connect(config(2, LAN), UTC).unwrap();
    let mut client = with_rules(ALL, "direct .ru\ndirect .su");
    pump(&mut client, &mut peer);
    let dns = peer.udp_bind(B, 53).unwrap();
    let mut site = stack(3);
    let server_ip = site.interfaces[1].address;
    let listener = site.tcp_listen_at(server_ip, 80).unwrap();
    let url = "http://pages.example.ru/guide";
    let request = client.fetch_start(url, Some((PUBLIC, 53))).unwrap();
    pump(&mut client, &mut peer);
    let mut data = [0; 1024];
    let (n, addr, port) = peer.udp_recv(dns, &mut data).unwrap();
    assert_eq!(addr, A);
    assert!(
        data[..n]
            .windows(17)
            .any(|w| w == b"\x05pages\x07example\x02ru")
    );
    let end = 17 + data[12..n].iter().position(|&b| b == 0).unwrap();
    let mut msg = data[..end].to_vec();
    msg[2..4].copy_from_slice(&0x8180_u16.to_be_bytes());
    msg[6..8].copy_from_slice(&1_u16.to_be_bytes());
    msg[10..12].fill(0);
    msg.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 30, 0, 4]);
    msg.extend_from_slice(&server_ip.0);
    assert!(peer.udp_send_to(dns, A, port, &msg));
    pump(&mut client, &mut peer);
    assert!(matches!(
        client.fetch_poll(request),
        Ok(FetchProgress::Receiving { .. })
    ));
    exchange(&mut client, &mut site);
    let accepted = site
        .tcp_accept(listener)
        .expect("the origin used its direct rule");
    assert!(matches!(
        client.fetch_poll(request),
        Ok(FetchProgress::Receiving { .. })
    ));
    exchange(&mut client, &mut site);
    let n = site.tcp_read(accepted, &mut data);
    let message = core::str::from_utf8(&data[..n]).unwrap();
    assert!(
        message.starts_with("GET /guide HTTP/1.1\r\nHost: pages.example.ru\r\n"),
        "{message}"
    );
    assert!(site.tcp_send(
        accepted,
        b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nread"
    ));
    exchange(&mut client, &mut site);
    let FetchProgress::Complete {
        url: actual, body, ..
    } = client.fetch_poll(request).unwrap()
    else {
        panic!("response not delivered");
    };
    assert_eq!(actual, url);
    assert_eq!(body, b"read");
    assert!(client.vpn_routes(server_ip));
}

#[test]
fn throughput_probe_uses_active_tunnel_and_excludes_all_outer_bytes() {
    use orbita_web::network::MeasureProgress;

    // The pair drains only ARP and tunnel UDP packets on the physical link.
    let (mut client, mut peer) = pair();
    let listener = peer.tcp_listen_at(B, 8080).unwrap();
    let started = client.tcp_now;
    let ticket = client
        .fetch_measure("http://10.19.0.2:8080/sample", None)
        .unwrap();
    pump(&mut client, &mut peer);
    let server = peer.tcp_accept(listener).unwrap();
    assert_eq!(peer.tcp_peer(server).unwrap().0, A);
    assert!(matches!(
        client.fetch_measure_poll(ticket),
        Ok(MeasureProgress::Receiving { .. })
    ));
    pump(&mut client, &mut peer);
    let request = peer.tcp_take_rx(server);
    assert!(request.starts_with(b"GET /sample HTTP/1.1\r\nHost: 10.19.0.2:8080\r\n"));
    assert!(peer.tcp_send(server, b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\n\r\n"));
    for _ in 0..8 {
        assert!(peer.tcp_send(server, &[0x7d; 512]));
        pump(&mut client, &mut peer);
    }
    let MeasureProgress::Complete(sample) = client.fetch_measure_poll(ticket).unwrap() else {
        panic!("incomplete tunnel sample");
    };
    assert_eq!(sample.bytes, 4096);
    assert_eq!(sample.elapsed_ms, client.tcp_now - started);
    assert!(sample.mean_kbps().is_some());
}
