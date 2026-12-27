//! Changes to the Ethernet lease while a tunnel is active.
use super::*;

// Exercise the DHCP parser and lease update without running a timer tick
// between ACK and the first application send.
fn apply_lease_mtu(client: &mut NetworkStack, mtu: u16) {
    use crate::dhcp::{DhcpOp, build_message};

    assert!(client.dhcp_start());
    let xid = client.dhcp.as_ref().unwrap().transaction_id();
    for op in [DhcpOp::Offer, DhcpOp::Ack] {
        let request = client.take_tx_frame().unwrap();
        let frame = EthernetFrame::parse(&request).unwrap();
        let ip = Ipv4Header::parse(frame.payload).unwrap();
        let udp =
            UdpDatagram::parse(ip.payload(frame.payload), ip.source, ip.destination, true).unwrap();
        assert_eq!((udp.source_port, udp.destination_port), (68, 67));
        let mut reply = [0; 320];
        let nic = &client.interfaces[1];
        let n = build_message(op, xid, nic.mac.0, None, nic.gateway, &mut reply).unwrap();
        reply[0] = 2;
        reply[16..20].copy_from_slice(&nic.address.0);
        let mut packet = reply[..n - 1].to_vec();
        packet.extend_from_slice(&[3, 4]);
        packet.extend_from_slice(&nic.gateway.unwrap().0);
        packet.extend_from_slice(&[26, 2]);
        packet.extend_from_slice(&mtu.to_be_bytes());
        packet.push(255);
        client.dhcp_input(&packet);
    }
    assert!(client.dhcp_bound);
    assert_eq!(client.interfaces[1].ipv4_mtu, mtu);
}

#[test]
fn loss_of_the_peer_route_stops_sends_even_with_an_up_ethernet_link() {
    let (mut client, mut peer) = pair();
    let tx = client.udp_bind(A, 4800).unwrap();
    let rx = peer.udp_bind(B, 4801).unwrap();
    // Keep an address on a live NIC, but lose the route to the endpoint.
    client.interfaces[1].prefix = 32;
    client.interfaces[1].gateway = None;
    assert_eq!(client.default_transport(), None);
    assert_eq!(client.vpn_state(), Some(State::Waiting));
    assert_eq!(client.vpn_status().unwrap().state, State::Waiting);
    assert!(!client.udp_send_to(tx, B, 4801, SECRET));
    assert_eq!(client.vpn_status().unwrap().sent, 0);
    assert!(client.take_tx_frame().is_none());
    assert!(client.vpn_routes(PUBLIC));

    client.interfaces[1].prefix = 24;
    assert_eq!(client.vpn_state(), Some(State::Waiting));
    client.tcp_tick(client.tcp_now + 6001);
    assert_eq!(client.vpn_state(), Some(State::Connecting));
    pump(&mut client, &mut peer);
    assert_eq!(client.default_transport(), Some(InterfaceKind::Tunnel));
    assert!(peer.udp_recv(rx, &mut [0; 128]).is_none());
    assert!(client.udp_send_to(tx, B, 4801, SECRET));
    pump(&mut client, &mut peer);
    assert_eq!(
        peer.udp_recv(rx, &mut [0; 128]),
        Some((SECRET.len(), A, 4800))
    );
}

#[test]
fn lease_mtu_is_applied_before_accepting_the_first_datagram() {
    let (mut client, mut peer) = pair();
    let tx = client.udp_bind(A, 4800).unwrap();
    let rx = peer.udp_bind(B, 4801).unwrap();
    // 636 = 60 bytes of tunnel overhead + 28 bytes IPv4/UDP + 548 bytes.
    apply_lease_mtu(&mut client, 636);
    assert_eq!(client.vpn_status().unwrap().plan.mtu, 576);
    assert!(!client.udp_send_to(tx, B, 4801, &[1; 549]));
    let status = client.vpn_status().unwrap();
    assert_eq!(status.plan.mtu, 576);
    assert_eq!(status.sent, 0);
    assert!(client.take_tx_frame().is_none());
    assert_eq!(client.route(B).unwrap().0.ipv4_mtu, 576);
    assert!(client.udp_send_to(tx, B, 4801, &[1; 548]));
    assert_eq!(client.pending_tx.front().unwrap().len(), 14 + 636);
    pump(&mut client, &mut peer);
    assert_eq!(peer.udp_recv(rx, &mut [0; 548]), Some((548, A, 4800)));
    assert_eq!(client.vpn_status().unwrap().sent, 576);
    assert_eq!(peer.vpn_status().unwrap().received, 576);
}

#[test]
fn peer_traffic_obeys_the_new_limit_before_a_local_send_or_tick() {
    let (mut client, mut peer) = pair();
    let tx = peer.udp_bind(B, 4800).unwrap();
    let rx = client.udp_bind(A, 4801).unwrap();
    // Both datagrams left the remote interface under its original MTU.
    assert!(peer.udp_send_to(tx, A, 4801, &[1; 549]));
    assert!(peer.udp_send_to(tx, A, 4801, &[2; 548]));
    client.interfaces[1].ipv4_mtu = 636;
    drain(&mut peer, &mut client, &mut Vec::new());
    let mut buffer = [0; 549];
    assert_eq!(client.udp_recv(rx, &mut buffer), Some((548, B, 4800)));
    assert_eq!(&buffer[..548], &[2; 548]);
    assert!(client.udp_recv(rx, &mut buffer).is_none());
    assert_eq!(client.vpn_status().unwrap().received, 576);
}

#[test]
fn larger_interface_mtu_never_overrides_a_smaller_peer_path() {
    use crate::ipv4::{internet_checksum, protocol};

    let (mut client, _) = pair();
    let tx = client.udp_bind(A, 4800).unwrap();
    assert!(client.udp_send_to(tx, B, 4801, &[1; 1000]));
    let sent = client.take_tx_frame().unwrap();
    let frame = EthernetFrame::parse(&sent).unwrap();
    let ip = Ipv4Header::parse(frame.payload).unwrap();
    // ICMP "fragmentation needed" quotes the physical IPv4 + UDP headers.
    // A quote for a different destination port must have no effect.
    for (other_port, expected) in [(true, 1280), (false, 840)] {
        let mut reply = [0; 14 + 20 + 36];
        EthernetFrame::build(
            frame.source,
            frame.destination,
            EtherType::Ipv4,
            &[],
            &mut reply,
        )
        .unwrap();
        Ipv4Header::build(
            ip.destination,
            ip.source,
            protocol::ICMP,
            36,
            1,
            64,
            &mut reply[14..],
        )
        .unwrap();
        let msg = &mut reply[34..];
        msg[..2].copy_from_slice(&[3, 4]);
        msg[6..8].copy_from_slice(&900u16.to_be_bytes());
        msg[8..].copy_from_slice(&frame.payload[..28]);
        if other_port {
            msg[8 + 22] ^= 1;
        }
        let checksum = internet_checksum(msg);
        msg[2..4].copy_from_slice(&checksum.to_be_bytes());
        client.receive(&reply);
        assert_eq!(client.vpn_status().unwrap().plan.mtu, expected);
    }

    apply_lease_mtu(&mut client, 1200);
    client.tcp_tick(client.tcp_now + 1);
    assert_eq!(client.vpn_status().unwrap().plan.mtu, 840);
    assert!(!client.udp_send_to(tx, B, 4801, &[1; 813]));
    assert!(client.take_tx_frame().is_none());
}

#[test]
fn an_endpoint_address_conflict_preserves_only_the_unprotected_split_path() {
    let (peer, mut client) = pair();
    client.interfaces[1].address = peer.interfaces[1].address;
    client.tcp_tick(client.tcp_now + 1);
    assert_eq!(client.vpn_state(), Some(State::Waiting));
    assert_eq!(client.default_transport(), Some(InterfaceKind::Ethernet));
    assert!(client.vpn_routes(A));
    let tx = client.udp_bind(Ipv4Address::ZERO, 4800).unwrap();
    assert!(!client.udp_send_to(tx, A, 4801, SECRET));
    assert!(client.take_tx_frame().is_none());

    let gate = MacAddress([2, 0, 0, 0, 0, 3]);
    client.arp.insert([10, 0, 2, 2], gate);
    assert!(client.udp_send_to(tx, PUBLIC, 4801, b"lan"));
    let sent = client.take_tx_frame().unwrap();
    let frame = EthernetFrame::parse(&sent).unwrap();
    assert_eq!(frame.destination, gate);
    assert_eq!(
        Ipv4Header::parse(frame.payload).unwrap().destination,
        PUBLIC
    );
}

#[test]
fn tick_rechecks_the_mtu_before_draining_handshake_traffic() {
    let mut client = stack(1);
    let mut peer = stack(2);
    client.vpn_connect(config(1, ALL), UTC).unwrap();
    peer.vpn_connect(config(2, LAN), UTC).unwrap();
    let tx = client.udp_bind(A, 4800).unwrap();
    let rx = peer.udp_bind(B, 4801).unwrap();
    assert!(client.udp_send_to(tx, B, 4801, &[1; 549]));
    assert!(client.udp_send_to(tx, B, 4801, SECRET));
    client.interfaces[1].ipv4_mtu = 636;
    pump(&mut client, &mut peer);
    assert_eq!(
        peer.udp_recv(rx, &mut [0; 600]),
        Some((SECRET.len(), A, 4800))
    );
    assert!(peer.udp_recv(rx, &mut [0; 600]).is_none());
    assert_eq!(
        client.vpn_status().unwrap().sent,
        (28 + SECRET.len()) as u64
    );
}

#[test]
fn unusable_mtu_blocks_the_tunnel_without_freeing_its_routes() {
    let (mut client, _) = pair();
    client.interfaces[1].ipv4_mtu = 635;
    client.tcp_tick(client.tcp_now + 1);
    assert_eq!(client.vpn_state(), Some(State::Blocked));
    assert_eq!(client.default_transport(), None);
    assert!(client.vpn_routes(PUBLIC));
    assert!(!client.send_icmp_echo_request(B, 1, 1));
    assert!(client.take_tx_frame().is_none());
    client.interfaces[1].ipv4_mtu = 1500;
    client.tcp_tick(client.tcp_now + 60_000);
    assert_eq!(client.vpn_state(), Some(State::Blocked));
    assert!(client.vpn_disconnect());
    assert_eq!(client.default_transport(), Some(InterfaceKind::Ethernet));
}
