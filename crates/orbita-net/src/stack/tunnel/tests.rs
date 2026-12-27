//! Entirely local network. No provider, external addresses or stored keys.
use crate::stack::tests::stack_with_nic;
use crate::tcp_state::TcpState;
use crate::udp::UdpDatagram;
use crate::vpn::{Config, Error, State};
use crate::{
    EtherType, EthernetFrame, InterfaceKind, Ipv4Address, Ipv4Header, MacAddress, NetworkStack,
    StackEvent,
};
use alloc::{format, string::String, vec::Vec};
use base64ct::{Base64, Encoding};
use wireguard_sans_io::StaticSecret;

const UTC: u64 = 1_798_000_000;
const A: Ipv4Address = Ipv4Address([10, 19, 0, 1]);
const B: Ipv4Address = Ipv4Address([10, 19, 0, 2]);
const PUBLIC: Ipv4Address = Ipv4Address([192, 0, 2, 1]);
const SECRET: &[u8] = b"Orbita local tunnel payload";
const ALL: &str = "0.0.0.0/0";
const LAN: &str = "10.19.0.0/24";

fn encode(data: &[u8]) -> String {
    let mut text = [0u8; 44];
    Base64::encode(data, &mut text).unwrap().into()
}

fn profile(n: u8, routes: &str) -> String {
    let other = 3 - n;
    let mut local = [n; 32];
    local[7] = n + 4;
    let mut key = [other; 32];
    key[7] = other + 4;
    let public = StaticSecret::from_bytes(key).public_key();
    format!(
        "[Interface]\nPrivateKey = {}\nAddress=10.19.0.{n}/24\nDNS=10.19.0.{other}\n[Peer]\nPublicKey={}\nEndpoint=10.0.2.{}:51820\nAllowedIPs = {routes}\nPersistentKeepalive = 20\n",
        encode(&local),
        encode(public.as_bytes()),
        14 + other
    )
}

fn config(n: u8, routes: &str) -> Config {
    Config::parse(profile(n, routes).as_bytes()).unwrap()
}

fn stack(n: u8) -> NetworkStack {
    let mut s = stack_with_nic();
    s.interfaces[1].address.0[3] = 14 + n;
    s.interfaces[1].mac = MacAddress([2, 0, 0, 0, 0, n]);
    s
}

fn drain(left: &mut NetworkStack, right: &mut NetworkStack, events: &mut Vec<StackEvent>) {
    while let Some(frame) = left.take_tx_frame() {
        let parsed = EthernetFrame::parse(&frame).unwrap();
        if parsed.ether_type != EtherType::Arp {
            let ip = Ipv4Header::parse(parsed.payload).unwrap();
            assert_eq!(ip.protocol, crate::ipv4::protocol::UDP);
            assert_eq!(ip.source, left.interfaces[1].address);
            assert_eq!(ip.destination, right.interfaces[1].address);
            let udp =
                UdpDatagram::parse(ip.payload(parsed.payload), ip.source, ip.destination, true)
                    .unwrap();
            assert_eq!((udp.source_port, udp.destination_port), (51820, 51820));
            assert!(!frame.windows(SECRET.len()).any(|s| s == SECRET));
        }
        events.extend(right.receive(&frame));
    }
}

fn pump(a: &mut NetworkStack, b: &mut NetworkStack) -> Vec<StackEvent> {
    let mut events = Vec::new();
    for _ in 0..14 {
        a.tcp_tick(a.tcp_now + 35);
        b.tcp_tick(b.tcp_now + 35);
        drain(a, b, &mut events);
        drain(b, a, &mut events);
    }
    events
}

fn pair() -> (NetworkStack, NetworkStack) {
    let mut a = stack(1);
    let mut b = stack(2);
    b.vpn_connect(config(2, LAN), UTC).unwrap();
    a.vpn_connect(config(1, ALL), UTC).unwrap();
    assert_eq!(a.vpn_status().unwrap().state, State::Connecting);
    pump(&mut a, &mut b);
    assert_eq!(a.vpn_status().unwrap().state, State::Connected);
    assert_eq!(b.vpn_status().unwrap().state, State::Connected);
    (a, b)
}

#[test]
fn default_transport_excludes_unconfigured_links_and_unavailable_full_tunnels() {
    let mut direct = stack(1);
    assert_eq!(direct.default_transport(), Some(InterfaceKind::Ethernet));
    direct.interfaces[1].gateway = None;
    assert_eq!(direct.default_transport(), None);
    direct.interfaces[1].ipv6_global = Some(("2001:db8::3".parse().unwrap(), 64));
    direct.interfaces[1].ipv6_router = Some("fe80::1".parse().unwrap());
    direct.interfaces[1].ipv6_router_lifetime = 15;
    assert_eq!(direct.default_transport(), Some(InterfaceKind::Ethernet));
    direct.interfaces[1].up = false;
    assert_eq!(direct.default_transport(), None);

    let mut joining = stack(1);
    joining.vpn_connect(config(1, ALL), UTC).unwrap();
    assert_eq!(joining.default_transport(), None);
    let (mut full, split) = pair();
    assert_eq!(full.default_transport(), Some(InterfaceKind::Tunnel));
    assert_eq!(split.default_transport(), Some(InterfaceKind::Ethernet));
    full.interfaces[1].up = false;
    assert_eq!(full.default_transport(), None);
    full.interfaces[1].up = true;
    full.suspend_tunnel();
    assert_eq!(full.default_transport(), None);
    assert!(full.vpn_disconnect());
    assert_eq!(full.default_transport(), Some(InterfaceKind::Ethernet));
}

#[test]
fn profile_has_one_peer_no_hooks_and_no_cleartext_dns_fallback() {
    let base = profile(1, ALL);
    for (source, error) in [
        (base.replace("DNS=10.19.0.2", ""), Error::Dns),
        (base.replace("DNS=10.19.0.2", "DNS=127.0.0.1"), Error::Dns),
        (base.replace(ALL, "192.0.2.0/24"), Error::Dns),
        (base.replace(ALL, "192.0.2.23/24"), Error::Routes),
        (
            base.replace("10.0.2.16:51820", "peer.example:51820"),
            Error::Endpoint,
        ),
        (
            base.replace("10.0.2.16:51820", "10.0.2.16:0"),
            Error::Endpoint,
        ),
        (
            base.replace("Address=", "PostUp = tool\nAddress="),
            Error::Unsupported,
        ),
        (base.replace("Address=", "MTU=1421\nAddress="), Error::Mtu),
        (
            base.replace("Address=", "ListenPort=80\nAddress="),
            Error::Endpoint,
        ),
        (
            base.replace("Address=", "Address=10.0.0.1/32\nAddress="),
            Error::Duplicate,
        ),
        (base.replace("[Peer]", "[Peer]\n[Peer]"), Error::Unsupported),
        (
            base.replace("PrivateKey = ", "PrivateKey = malformed"),
            Error::Key,
        ),
        (base.replace("PublicKey=", "PublicKey=bad"), Error::Key),
        (
            base.replace("Address=", "Address=127.0.0.1/8\nAddress="),
            Error::Address,
        ),
        (base.replace(ALL, "2001:db8::/32"), Error::Routes),
        (base.repeat(100), Error::TooLarge),
    ] {
        assert_eq!(Config::parse(source.as_bytes()).err(), Some(error));
    }
    let valid = base
        .replace("[Peer]", "MTU=1380\r\n[Peer]")
        .replace("20\n", "20 # Note\n");
    let plan = Config::parse(valid.as_bytes()).unwrap();
    assert_eq!(plan.plan().mtu, 1380);
    let preview = format!("{:?}", plan.plan());
    assert!(!preview.contains("PrivateKey"));
    assert!(!preview.contains(base.lines().nth(1).unwrap().split(" = ").nth(1).unwrap()));
}

#[test]
fn activation_is_atomic_and_a_missing_peer_does_not_enable_plain_egress() {
    let mut a = stack(1);
    assert_eq!(a.vpn_connect(config(1, ALL), 0), Err(Error::Clock));
    assert!(a.vpn_status().is_none());
    let used = a.udp_bind(Ipv4Address::ZERO, 51820).unwrap();
    assert_eq!(a.vpn_connect(config(1, ALL), UTC), Err(Error::InUse));
    a.udp_close(used);
    let id = a.udp_bind(Ipv4Address::ZERO, 4100).unwrap();
    assert!(a.udp_send_to(id, PUBLIC, 80, SECRET));
    assert!(!a.pending_arp.is_empty());
    a.vpn_connect(config(1, ALL), UTC).unwrap();
    assert_eq!(a.vpn_connect(config(1, ALL), UTC), Err(Error::Busy));
    assert!(a.pending_arp.is_empty());
    assert!(a.udp_bind(Ipv4Address::ZERO, 51820).is_none());
    assert!(a.vpn_routes(PUBLIC));
    assert!(!a.vpn_routes(Ipv4Address::LOCALHOST));
    assert_eq!(a.route(PUBLIC).unwrap().0.address, A);
    assert!(a.udp_send_to(id, PUBLIC, 80, SECRET));
    let endpoint = Ipv4Address([10, 0, 2, 16]);
    assert!(a.udp_send_to(id, endpoint, 51820, SECRET));
    assert!(!a.send_arp_request(PUBLIC));
    for m in [1000, 7000, 90_000, 250_000, 500_000] {
        a.tcp_tick(m);
        while let Some(packet) = a.take_tx_frame() {
            let f = EthernetFrame::parse(&packet).unwrap();
            assert_eq!(f.ether_type, EtherType::Arp);
            assert_eq!(
                crate::arp::ArpPacket::parse(f.payload).unwrap().target_ip,
                endpoint.0
            );
        }
    }
    assert_eq!(a.route(PUBLIC).unwrap().0.kind, InterfaceKind::Tunnel);
    assert_eq!(a.vpn_status().unwrap().sent, 0);
    assert!(a.vpn.as_ref().unwrap().pending.is_empty());
    assert!(a.vpn_disconnect());
    assert!(!a.vpn_disconnect());
    assert_eq!(a.route(PUBLIC).unwrap().0.kind, InterfaceKind::Ethernet);
}

#[test]
fn encapsulates_udp_with_split_return_path_and_tunnel_ping() {
    let (mut a, mut b) = pair();
    assert!(!b.vpn_routes(PUBLIC));
    let source = a.udp_bind(Ipv4Address::ZERO, 5000).unwrap();
    let dest = b.udp_bind(B, 5500).unwrap();
    assert!(a.udp_send_to(source, B, 5500, SECRET));
    pump(&mut a, &mut b);
    let mut output = [0; 64];
    assert_eq!(b.udp_recv(dest, &mut output), Some((SECRET.len(), A, 5000)));
    assert_eq!(&output[..SECRET.len()], SECRET);
    assert!(b.udp_send_to(dest, A, 5000, b"response"));
    assert!(a.send_icmp_echo_request(B, 9, 17));
    let events = pump(&mut a, &mut b);
    assert_eq!(a.udp_recv(source, &mut output), Some((8, B, 5500)));
    assert!(events.iter().any(|e| matches!(
        e,
        StackEvent::IcmpEchoReply {
            source: B,
            sequence: 17
        }
    )));
    assert!(a.vpn_status().unwrap().sent > 0);
    assert_eq!(
        a.vpn_status().unwrap().sent,
        b.vpn_status().unwrap().received
    );
    assert_eq!(
        b.vpn_status().unwrap().sent,
        a.vpn_status().unwrap().received
    );
}

#[test]
fn tcp_uses_tunnel_source_and_disconnect_aborts_old_handles() {
    let (mut a, mut b) = pair();
    let listener = b.tcp_listen_at(B, 8443).unwrap();
    let client = a.tcp_connect(B, 8443).unwrap();
    pump(&mut a, &mut b);
    assert_eq!(a.tcp_state(client), TcpState::Established);
    let server = b.tcp_accept(listener).unwrap();
    assert_eq!(b.tcp_peer(server).unwrap().0, A);
    assert!(a.tcp_send(client, SECRET));
    pump(&mut a, &mut b);
    let mut out = [0; 80];
    assert_eq!(b.tcp_read(server, &mut out), SECRET.len());
    assert_eq!(&out[..SECRET.len()], SECRET);
    assert!(a.tcp_send(client, SECRET));
    a.vpn_disconnect();
    assert_eq!(a.tcp_state(client), TcpState::Closed);
    a.tcp_tick(400_000);
    assert!(a.take_tx_frame().is_none());
}

#[cfg(target_os = "linux")]
mod interop;
#[test]
fn default_split_into_two_routes_still_requires_private_dns_and_blocks_ipv6() {
    let routes = "128.0.0.0/1, 0.0.0.0/1";
    let bare = profile(1, routes).replace("DNS=10.19.0.2", "");
    assert_eq!(Config::parse(bare.as_bytes()).err(), Some(Error::Dns));
    let mut a = stack(1);
    a.vpn_connect(config(1, routes), UTC).unwrap();
    let mut bytes = [0; 128];
    let n = EthernetFrame::build(
        MacAddress::BROADCAST,
        a.interfaces[1].mac,
        EtherType::Ipv6,
        &[0; 40],
        &mut bytes,
    )
    .unwrap();
    assert!(!a.enqueue_bytes(&bytes[..n]));
    assert!(!a.enqueue_tx(bytes[..n].to_vec()));
    a.vpn_disconnect();
    assert!(a.enqueue_bytes(&bytes[..n]));
}

#[test]
fn profile_dns_precedes_host_override_and_stale_data_is_not_released_on_link_loss() {
    let (mut a, mut b) = pair();
    let dns = b.udp_bind(B, 53).unwrap();
    let ticket = a
        .fetch_start("http://intranet.example/", Some((PUBLIC, 53)))
        .unwrap();
    pump(&mut a, &mut b);
    let mut buf = [0; 512];
    let (size, src, _) = b
        .udp_recv(dns, &mut buf)
        .expect("expected a question over the tunnel");
    assert_eq!(src, A);
    assert!(buf[..size].windows(8).any(|s| s == b"intranet"));
    a.fetch_cancel(ticket);
    let udp = a.udp_bind(A, 4700).unwrap();
    assert!(a.udp_send_to(udp, B, 4710, SECRET));
    a.ethernet_carrier(false);
    assert_eq!(a.vpn_status().unwrap().state, State::Waiting);
    assert!(a.vpn_routes(PUBLIC));
    assert!(!a.udp_send_to(udp, B, 4710, SECRET));
    assert!(a.take_tx_frame().is_none());
    a.tcp_tick(80_000);
    assert!(a.take_tx_frame().is_none());
    a.ethernet_carrier(true);
    assert!(a.vpn_routes(PUBLIC));
    assert_eq!(a.vpn_status().unwrap().state, State::Waiting);
}

#[test]
fn recover_link_only_after_the_peer_has_confirmed_the_session() {
    let (mut a, mut b) = pair();
    a.suspend_tunnel();
    let now = a.tcp_now;
    let client = a.vpn.as_mut().unwrap();
    assert!(client.receive(now, &[0; 64]).is_none());
    assert_eq!(client.state, State::Waiting);
    a.tcp_tick(now + 6001);
    let client = a.vpn.as_mut().unwrap();
    assert_eq!(client.state, State::Connecting);
    assert!(client.receive(now + 6001, &[0; 64]).is_none());
    assert_eq!(client.state, State::Connecting);
    let rx = b.udp_bind(B, 4710).unwrap();
    let tx = a.udp_bind(A, 4700).unwrap();
    assert!(a.udp_send_to(tx, B, 4710, SECRET));
    assert_eq!(a.vpn.as_ref().unwrap().pending.len(), 1);
    pump(&mut a, &mut b);
    assert_eq!(a.vpn_status().unwrap().state, State::Connected);
    assert!(a.vpn.as_ref().unwrap().pending.is_empty());
    let mut buf = [0; 128];
    let (n, src, _) = b.udp_recv(rx, &mut buf).unwrap();
    assert_eq!((&buf[..n], src), (SECRET, A));
}

#[test]
fn public_split_routes_remain_on_the_lan_and_oversized_packets_never_escape() {
    let (mut a, mut b) = pair();
    let udp = b.udp_bind(Ipv4Address::ZERO, 4700).unwrap();
    let gate = MacAddress([2, 0, 0, 0, 0, 3]);
    b.arp.insert([10, 0, 2, 2], gate);
    assert!(b.udp_send_to(udp, PUBLIC, 4710, b"lan"));
    let sent = b.take_tx_frame().unwrap();
    let ethernet = EthernetFrame::parse(&sent).unwrap();
    assert_eq!(ethernet.destination, gate);
    let ip = Ipv4Header::parse(ethernet.payload).unwrap();
    assert_eq!(ip.destination, PUBLIC);
    assert_eq!(ip.source, b.interfaces[1].address);
    assert!(!b.udp_send_to(udp, A, 4710, &[0; 1253]));
    assert!(b.take_tx_frame().is_none());
    let listener = a.udp_bind(A, 4710).unwrap();
    assert!(b.udp_send_to(udp, A, 4710, &[1; 1252]));
    pump(&mut a, &mut b);
    assert_eq!(a.udp_recv(listener, &mut [0; 1252]), Some((1252, B, 4700)));
}

#[test]
fn tunnel_timers_maintain_an_idle_pair_and_keep_payload_counters_exact() {
    let (mut a, mut b) = pair();
    for _ in 0..9 {
        a.tcp_tick(a.tcp_now + 20_000);
        b.tcp_tick(b.tcp_now + 20_000);
        pump(&mut a, &mut b);
    }
    for os in [&a, &b] {
        let status = os.vpn_status().unwrap();
        assert_eq!(status.state, State::Connected);
        assert_eq!((status.received, status.sent), (0, 0));
    }
    assert!(a.send_icmp_echo_request(B, 11, 42));
    assert!(pump(&mut a, &mut b).iter().any(|e| matches!(
        e,
        StackEvent::IcmpEchoReply {
            source: B,
            sequence: 42
        }
    )));
}

mod path;
mod rules;
