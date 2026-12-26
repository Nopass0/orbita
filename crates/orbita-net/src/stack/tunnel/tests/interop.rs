//! Independent Linux peer. All frames stay in memory. No stored keys.
use super::*;
use crate::ipv4::protocol;
use boringtun::{
    noise::{Tunn, TunnResult},
    x25519,
};
use zeroize::Zeroizing;

fn deliver(net: &mut NetworkStack, bytes: &[u8]) {
    let mut frame = alloc::vec![0;42+bytes.len()];
    let peer = Ipv4Address([10, 0, 2, 16]);
    let local = net.interfaces[1].address;
    let n = UdpDatagram::build(peer, 51820, local, 51820, bytes, &mut frame[34..]).unwrap();
    Ipv4Header::build(peer, local, protocol::UDP, n, 7, 64, &mut frame[14..]).unwrap();
    EthernetFrame::build(
        net.interfaces[1].mac,
        MacAddress([2, 0, 0, 0, 0, 2]),
        EtherType::Ipv4,
        &[],
        &mut frame[..14],
    )
    .unwrap();
    net.receive(&frame);
}

fn key() -> Zeroizing<[u8; 32]> {
    let mut raw = Zeroizing::new([0; 32]);
    getrandom::getrandom(&mut raw[..]).unwrap();
    raw
}

#[test]
fn independent_boringtun_peer_handshake_and_bidirectional_payload() {
    let (local, remote, psk) = (key(), key(), key());
    let remote_secret = x25519::StaticSecret::from(*remote);
    let local_pk = x25519::PublicKey::from(&x25519::StaticSecret::from(*local));
    let remote_pk = x25519::PublicKey::from(&remote_secret);
    let mut peer = Tunn::new(remote_secret, local_pk, Some(*psk), None, 41, None);
    let profile = Zeroizing::new(format!(
        "[Interface]\nAddress=10.19.0.1/32\nPrivateKey={}\n[Peer]\nPublicKey={}\nPresharedKey={}\nEndpoint=10.0.2.16:51820\nAllowedIPs=10.19.0.2/32\n",
        encode(&local[..]),
        encode(remote_pk.as_bytes()),
        encode(&psk[..])
    ));
    let mut os = stack(1);
    os.arp
        .insert([10, 0, 2, 16], MacAddress([2, 0, 0, 0, 0, 2]));
    os.vpn_connect(Config::parse(profile.as_bytes()).unwrap(), UTC)
        .unwrap();
    // A datagram queued before the handshake must arrive once after setup.
    let id = os.udp_bind(A, 6050).unwrap();
    assert!(os.udp_send_to(id, B, 7050, SECRET));
    let mut out = [0u8; 2048];
    let mut count = 0;
    for ms in [1, 30, 60, 150, 500, 1000] {
        os.tcp_tick(ms);
        while let Some(frame) = os.take_tx_frame() {
            let ethernet = EthernetFrame::parse(&frame).unwrap();
            let ip = Ipv4Header::parse(ethernet.payload).unwrap();
            let payload = UdpDatagram::parse(
                ip.payload(ethernet.payload),
                ip.source,
                ip.destination,
                true,
            )
            .unwrap();
            let addr = core::net::IpAddr::V4(ip.source.0.into());
            match peer.decapsulate(Some(addr), payload.payload, &mut out) {
                TunnResult::WriteToNetwork(wire) => deliver(&mut os, wire),
                TunnResult::WriteToTunnelV4(inner, src) => {
                    assert_eq!(src.octets(), A.0);
                    let h = Ipv4Header::parse(inner).unwrap();
                    assert_eq!(h.destination, B);
                    let data = UdpDatagram::parse(h.payload(inner), A, B, true).unwrap();
                    assert_eq!((data.source_port, data.destination_port), (6050, 7050));
                    assert_eq!(data.payload, SECRET);
                    count += 1;
                }
                TunnResult::Done => (),
                _ => panic!("reference peer rejected handshake or data"),
            }
        }
    }
    assert_eq!(count, 1);
    let mut inner = [0u8; 128];
    let size = UdpDatagram::build(B, 7050, A, 6050, b"peer reply", &mut inner[20..]).unwrap();
    Ipv4Header::build(B, A, protocol::UDP, size, 9, 64, &mut inner[..20]).unwrap();
    let TunnResult::WriteToNetwork(reply) = peer.encapsulate(&inner[..20 + size], &mut out) else {
        panic!("independent peer has no established session")
    };
    deliver(&mut os, reply);
    let mut buffer = [0u8; 40];
    assert_eq!(os.udp_recv(id, &mut buffer), Some((10, B, 7050)));
    assert_eq!(&buffer[..10], b"peer reply");
    assert_eq!(os.vpn_status().unwrap().state, State::Connected);
}
