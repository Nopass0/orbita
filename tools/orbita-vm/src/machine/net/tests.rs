use super::*;
use orbita_proto::vm::NET_MAC;
use smoltcp::{phy::ChecksumCapabilities, wire::*};
use std::{
    io::{Read, Write},
    net::{TcpListener, UdpSocket},
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(5);
const CLIENT: EthernetAddress = EthernetAddress(NET_MAC);
const HOST: EthernetAddress = EthernetAddress([0x52, 0x54, 0, 0x4f, 0x52, 2]);

fn from_client(mut packet: Packet) -> Packet {
    let mut frame = EthernetFrame::new_unchecked(&mut packet);
    frame.set_src_addr(CLIENT);
    frame.set_dst_addr(HOST);
    packet
}

fn receive(port: &mut Port) -> Packet {
    let start = Instant::now();
    while port.status() & 2 == 0 {
        assert!(start.elapsed() < LIMIT, "guest did not receive a frame");
        thread::yield_now();
    }
    // Repeated status reads must not consume the pending response.
    assert_ne!(port.status() & 2, 0);
    let pkt = port.receive().unwrap();
    let eth = EthernetFrame::new_checked(&pkt).unwrap();
    assert!(eth.dst_addr() == CLIENT || eth.dst_addr().is_broadcast());
    assert_eq!(eth.src_addr(), HOST);
    pkt
}

fn udp(frame: &[u8], src: Ipv4Addr, dst: Ipv4Addr, sport: u16, dport: u16) -> &[u8] {
    let ip = Ipv4Packet::new_checked(&frame[14..]).unwrap();
    let caps = ChecksumCapabilities::default();
    let repr = Ipv4Repr::parse(&ip, &caps).unwrap();
    assert_eq!((repr.src_addr, repr.dst_addr), (src, dst));
    let datagram = UdpPacket::new_checked(ip.payload()).unwrap();
    let ports = UdpRepr::parse(&datagram, &src.into(), &dst.into(), &caps).unwrap();
    assert_eq!((ports.src_port, ports.dst_port), (sport, dport));
    datagram.payload()
}

#[test]
fn frame_and_peer_boundaries() {
    let port = Port::open(false).unwrap();
    assert!(!port.send(&[0; 13]));
    assert!(!port.send(&[0; MTU + 19]));
    let mut sample = from_client(wire::datagram(GUEST, 5050, ROUTER, 12345, b"payload"));
    assert!(matches!(
        wire::decode(&sample),
        Some(wire::Input::Udp(_, b"payload"))
    ));
    for at in [0, 10, 14, 15, 22, 24, 34, 42, 48] {
        sample[at] ^= 1;
        assert!(wire::decode(&sample).is_none(), "byte {at}");
        sample[at] ^= 1;
    }
    for end in 0..sample.len() {
        assert!(wire::decode(&sample[..end]).is_none());
    }
    let peer = |ip, port| Flow {
        guest_port: 1010,
        destination: SocketAddrV4::new(ip, port),
    };
    for ip in [
        "0.0.0.0",
        "10.0.0.1",
        "127.42.0.2",
        "100.64.0.1",
        "169.254.169.254",
        "172.16.3.3",
        "192.168.50.1",
        "198.19.0.1",
        "224.0.0.1",
        "255.255.255.255",
    ] {
        assert!(peer(ip.parse().unwrap(), 80).remote(true).is_none());
    }
    assert!(peer(ROUTER, 80).remote(false).is_none());
    assert!(peer(DNS, 53).remote(true).is_none());
    assert!(peer(ROUTER, 0).remote(true).is_none());
    assert_eq!(
        peer(ROUTER, 8080).remote(true).unwrap(),
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 8080)
    );
    let public = peer(Ipv4Addr::new(93, 184, 216, 34), 443);
    assert_eq!(public.remote(false), Some(public.destination));
}

#[test]
fn arp_identifies_only_the_two_addresses_on_our_lan() {
    let mut port = Port::open(false).unwrap();
    for target in [DNS, ROUTER, GUEST] {
        let req = ArpRepr::EthernetIpv4 {
            operation: ArpOperation::Request,
            source_hardware_addr: CLIENT,
            source_protocol_addr: GUEST,
            target_hardware_addr: EthernetAddress([0; 6]),
            target_protocol_addr: target,
        };
        let mut pkt = from_client(wire::tcp_frame(req.buffer_len()));
        let mut eth = EthernetFrame::new_unchecked(&mut pkt);
        eth.set_ethertype(EthernetProtocol::Arp);
        eth.set_dst_addr(EthernetAddress::BROADCAST);
        req.emit(&mut ArpPacket::new_unchecked(eth.payload_mut()));
        if target == GUEST {
            assert!(wire::decode(&pkt).is_none());
        } else {
            assert!(port.send(&pkt));
            let reply = receive(&mut port);
            let arp = ArpPacket::new_checked(&reply[14..]).unwrap();
            assert_eq!(arp.operation(), ArpOperation::Reply);
            assert_eq!(arp.source_protocol_addr(), target.octets());
        }
    }
}

#[test]
fn discover_request_and_host_name_on_virtual_lan() {
    let mut port = Port::open(true).unwrap();
    assert_eq!(port.status(), 5);
    let mut bootp = vec![0; 236];
    bootp[..4].copy_from_slice(&[1, 1, 6, 0]);
    bootp[4..8].copy_from_slice(&0x98762301u32.to_be_bytes());
    bootp[28..34].copy_from_slice(&NET_MAC);
    bootp.extend_from_slice(&[99, 130, 83, 99, 53, 1, 1, 255]);
    for expected in [DhcpMessageType::Offer, DhcpMessageType::Ack] {
        let pkt = from_client(wire::datagram(
            Ipv4Addr::UNSPECIFIED,
            68,
            Ipv4Addr::BROADCAST,
            67,
            &bootp,
        ));
        assert!(port.send(&pkt));
        let reply = receive(&mut port);
        let dhcp =
            DhcpPacket::new_checked(udp(&reply, ROUTER, Ipv4Addr::BROADCAST, 67, 68)).unwrap();
        let lease = DhcpRepr::parse(&dhcp).unwrap();
        assert_eq!(lease.message_type, expected);
        assert_eq!(lease.transaction_id, 0x98762301);
        assert_eq!(lease.your_ip, GUEST);
        assert_eq!(lease.router, Some(ROUTER));
        assert_eq!(lease.dns_servers.unwrap().as_slice(), &[DNS]);
        bootp.truncate(242);
        bootp.extend_from_slice(&[3, 50, 4, 10, 0, 2, 15, 54, 4, 10, 0, 2, 2, 255]);
    }
    let q = b"\x57\x61\x01\0\0\x01\0\0\0\0\0\0\x04host\x06orbita\x04test\0\0\x01\0\x01";
    assert!(port.send(&from_client(wire::datagram(GUEST, 4022, DNS, 53, q))));
    let reply = receive(&mut port);
    let dns = udp(&reply, DNS, GUEST, 53, 4022);
    assert_eq!(dns[..2], q[..2]);
    assert_eq!(dns[dns.len() - 4..], ROUTER.octets());
    let totals = port.shutdown().unwrap();
    assert_eq!(totals.dns_replies, 1);
    assert_eq!(totals.dns_with_address, 1);
    assert_eq!(totals.dns_errors, 0);
    assert!(port.shutdown().is_none());
}

#[test]
fn network_totals_count_replies_without_recording_names() {
    let mut totals = Totals::default();
    let mut reply = vec![0; 12];
    totals.dns(&reply[..10]);
    totals.dns(&reply); // NOERROR without address records
    reply[7] = 3;
    reply.extend_from_slice(b"host.orbita.test");
    totals.dns(&reply); // count one reply, not three records
    reply[3] = 0x83;
    reply[7] = 0;
    totals.dns(&reply);
    reply[3] = 0x82;
    totals.dns(&reply);
    assert_eq!(
        totals.to_string(),
        "dns_replies=4 dns_with_address=1 dns_errors=2 tcp_connected=0 tcp_failed=0 tcp_blocked=0"
    );
}

#[test]
fn datagrams_reuse_the_connected_socket() {
    let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    server.set_read_timeout(Some(LIMIT)).unwrap();
    let destination = server.local_addr().unwrap().port();
    let mut port = Port::open(true).unwrap();
    let mut previous = None;
    for data in [&b"short"[..], &b""[..], &[0xaa; MTU - 28][..]] {
        assert!(port.send(&from_client(wire::datagram(
            GUEST,
            6123,
            ROUTER,
            destination,
            data
        ))));
        let mut buf = [0; MTU];
        let (n, addr) = server.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], data);
        if let Some(peer) = previous {
            assert_eq!(peer, addr);
        }
        previous = Some(addr);
        server.send_to(&buf[..n], addr).unwrap();
        assert_eq!(
            udp(&receive(&mut port), ROUTER, GUEST, destination, 6123),
            data
        );
    }
}

fn segment(
    dport: u16,
    seq: i32,
    ack: Option<TcpSeqNumber>,
    control: TcpControl,
    data: &[u8],
) -> Packet {
    let tcp = TcpRepr {
        src_port: 32109,
        dst_port: dport,
        control,
        seq_number: TcpSeqNumber(seq),
        ack_number: ack,
        window_len: 16384,
        window_scale: None,
        max_seg_size: None,
        sack_permitted: false,
        sack_ranges: [None; 3],
        timestamp: None,
        payload: data,
    };
    let ip = Ipv4Repr {
        src_addr: GUEST,
        dst_addr: ROUTER,
        next_header: IpProtocol::Tcp,
        payload_len: tcp.buffer_len(),
        hop_limit: 64,
    };
    let mut packet = from_client(wire::tcp_frame(ip.buffer_len() + tcp.buffer_len()));
    let mut ip_pkt = Ipv4Packet::new_unchecked(&mut packet[14..]);
    let caps = ChecksumCapabilities::default();
    ip.emit(&mut ip_pkt, &caps);
    tcp.emit(
        &mut TcpPacket::new_unchecked(ip_pkt.payload_mut()),
        &GUEST.into(),
        &ROUTER.into(),
        &caps,
    );
    packet
}

fn reply(frame: &[u8]) -> TcpRepr<'_> {
    let ip = Ipv4Packet::new_checked(&frame[14..]).unwrap();
    let caps = ChecksumCapabilities::default();
    let repr = Ipv4Repr::parse(&ip, &caps).unwrap();
    assert_eq!(repr.src_addr, ROUTER);
    assert_eq!(repr.dst_addr, GUEST);
    TcpRepr::parse(
        &TcpPacket::new_checked(ip.payload()).unwrap(),
        &ROUTER.into(),
        &GUEST.into(),
        &caps,
    )
    .unwrap()
}

#[test]
fn router_refuses_local_tcp_by_default() {
    let mut port = Port::open(false).unwrap();
    let syn = segment(5555, 400, None, TcpControl::Syn, b"");
    assert!(port.send(&syn));
    let packet = receive(&mut port);
    let rst = reply(&packet);
    assert_eq!(rst.control, TcpControl::Rst);
    assert_eq!(rst.ack_number, Some(TcpSeqNumber(401)));
    assert_eq!(
        port.shutdown().unwrap(),
        Totals {
            tcp_blocked: 1,
            ..Totals::default()
        }
    );
}

#[test]
fn tcp_guest_half_close_keeps_large_host_response_intact() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let dest = listener.local_addr().unwrap().port();
    let mut port = Port::open(true).unwrap();
    let syn = segment(dest, 100, None, TcpControl::Syn, b"");
    assert!(port.send(&syn));
    let pkt = receive(&mut port);
    let sa = reply(&pkt);
    assert_eq!(sa.control, TcpControl::Syn);
    assert_eq!(sa.ack_number, Some(TcpSeqNumber(101)));
    let mut next = sa.seq_number + 1;
    let (mut server, _) = listener.accept().unwrap();
    server.set_read_timeout(Some(LIMIT)).unwrap();
    server.set_write_timeout(Some(LIMIT)).unwrap();
    assert!(port.send(&segment(dest, 101, Some(next), TcpControl::None, b"")));
    assert!(port.send(&segment(dest, 101, Some(next), TcpControl::Psh, b"request")));
    assert!(port.send(&segment(dest, 108, Some(next), TcpControl::Fin, b"")));
    let mut req = Vec::new();
    server.read_to_end(&mut req).unwrap();
    assert_eq!(&req, b"request");
    let body: Vec<u8> = (0..148_103).map(|i| (i % 251) as u8).collect();
    let writer = thread::spawn(move || server.write_all(&body).map(|_| body).unwrap());
    let mut got = Vec::new();
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < LIMIT);
        let pkt = receive(&mut port);
        let data = reply(&pkt);
        assert_ne!(data.control, TcpControl::Rst);
        if data.payload.is_empty() && data.control != TcpControl::Fin {
            continue;
        }
        assert_eq!(data.seq_number, next);
        got.extend_from_slice(data.payload);
        next += data.payload.len() + usize::from(data.control == TcpControl::Fin);
        assert!(port.send(&segment(dest, 109, Some(next), TcpControl::None, b"")));
        if data.control == TcpControl::Fin {
            break;
        }
    }
    assert_eq!(got, writer.join().unwrap());
    assert_eq!(
        port.shutdown().unwrap(),
        Totals {
            tcp_connected: 1,
            ..Totals::default()
        }
    );
}

#[test]
fn guarded_mailboxes_do_not_replay_or_overwrite_frames() {
    use orbita_proto::vm::*;
    let mut ram = vec![0x5a; NET_RX_BUFFER as usize + 4096];
    let mut offline = Adapter::new(false, true).unwrap();
    offline.write(NET_TX, 14, &mut ram);
    for reg in [NET_RX, NET_TX, NET_STATUS] {
        assert_eq!(offline.read(reg), 0);
    }
    let mut nic = Adapter::new(true, true).unwrap();
    let q = b"\x57\x61\x01\0\0\x01\0\0\0\0\0\0\x04host\x06orbita\x04test\0\0\x01\0\x01";
    let frame = from_client(wire::datagram(GUEST, 4022, DNS, 53, q));
    let len = frame.len() as u32;
    ram[adapter::tx_range(len).unwrap()].copy_from_slice(&frame);
    nic.write(NET_TX, len, &mut ram);
    assert_eq!(nic.read(NET_TX), 1);
    for bad in [0, 13, 1519, u32::MAX] {
        nic.write(NET_TX, bad, &mut ram);
        assert_eq!(nic.read(NET_TX), 0);
    }
    nic.write(NET_TX, len, &mut ram[..32]);
    assert_eq!(nic.read(NET_TX), 0);
    let start = Instant::now();
    while nic.read(NET_STATUS) & 2 == 0 {
        assert!(start.elapsed() < LIMIT);
        thread::yield_now();
    }
    nic.write(NET_RX, 2, &mut ram);
    assert_eq!(nic.read(NET_RX), 0);
    assert_ne!(nic.read(NET_STATUS) & 2, 0);
    nic.write(NET_RX, 1, &mut ram);
    let range = nic.received();
    assert_eq!(range.len(), nic.read(NET_RX) as usize);
    assert_eq!(ram[range.start - 1], 0x5a);
    assert_eq!(ram[range.end], 0x5a);
    assert_eq!(&udp(&ram[range], DNS, GUEST, 53, 4022)[..2], &q[..2]);
    nic.write(NET_RX, 1, &mut ram);
    assert_eq!(nic.read(NET_RX), 0);
}
