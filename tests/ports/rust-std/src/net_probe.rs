//! TCP client and listener over the Orbita socket ABI.
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, SocketAddrV6, TcpListener, TcpStream};

#[path = "half_close.rs"]
mod half_close;
use half_close::verify_half_close;

pub(crate) fn verify() {
    let mut stream = TcpStream::connect("10.0.2.2:47321").expect("host echo server");
    stream.write_all(b"orbita-net").unwrap();
    let mut buffer = [0u8; 10];
    stream.read_exact(&mut buffer).unwrap();
    assert_eq!(&buffer, b"orbita-net");
    assert_eq!(stream.peer_addr().unwrap().port(), 47321);
    stream.shutdown(Shutdown::Both).unwrap();
    // Numeric lookup only: a host name has no resolver and must fail fast.
    assert!(TcpStream::connect("orbita.invalid:80").is_err());
    println!("upstream std: TcpStream connect, write, read and shutdown passed");

    verify_half_close();
    println!("upstream std: TCP half-close, cloned endpoints and EOF passed");

    // The loopback interface exercises bind/listen/accept without a NIC.
    let listener = TcpListener::bind("127.0.0.1:47400").expect("bind loopback");
    assert_eq!(listener.local_addr().unwrap().port(), 47400);
    let mut client = TcpStream::connect("127.0.0.1:47400").expect("loopback connect");
    let (mut server, peer) = listener.accept().expect("accept loopback");
    assert_eq!(peer.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    client.write_all(b"ping").unwrap();
    let mut exchange = [0u8; 4];
    server.read_exact(&mut exchange).unwrap();
    assert_eq!(&exchange, b"ping");
    server.write_all(b"pong").unwrap();
    client.read_exact(&mut exchange).unwrap();
    assert_eq!(&exchange, b"pong");
    server.shutdown(Shutdown::Both).unwrap();
    client.shutdown(Shutdown::Both).unwrap();
    println!("upstream std: TcpListener bind, accept and loopback exchange passed");

    use std::net::UdpSocket;
    let server = UdpSocket::bind("127.0.0.1:47401").expect("udp bind");
    let client = UdpSocket::bind("127.0.0.1:47402").expect("udp client bind");
    assert_eq!(server.local_addr().unwrap().port(), 47401);
    client.send_to(b"datagram", "127.0.0.1:47401").unwrap();
    let mut datagram = [0u8; 16];
    let alias = server.try_clone().unwrap();
    let (short, sender) = alias.peek_from(&mut datagram[..3]).unwrap();
    assert_eq!(&datagram[..short], b"dat");
    assert_eq!(sender.port(), 47402);
    let full = server.peek(&mut datagram).unwrap();
    assert_eq!(&datagram[..full], b"datagram");
    let (count, source) = server.recv_from(&mut datagram).unwrap();
    assert_eq!(&datagram[..count], b"datagram");
    assert_eq!(source.port(), 47402);
    assert_eq!(sender, source);
    alias.set_nonblocking(true).unwrap();
    drop(alias);
    assert_eq!(server.peek(&mut datagram).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    server.set_nonblocking(false).unwrap();
    server.send_to(b"reply", source).unwrap();
    let (count, source2) = client.recv_from(&mut datagram).unwrap();
    assert_eq!(&datagram[..count], b"reply");
    assert_eq!(source2.port(), 47401);
    client.connect("127.0.0.1:47401").unwrap();
    assert_eq!(client.peer_addr().unwrap().port(), 47401);
    client.send(b"connected").unwrap();
    let (count, _) = server.recv_from(&mut datagram).unwrap();
    assert_eq!(&datagram[..count], b"connected");
    let sdk = orbita_sdk::sys::net::UdpSocket::bind("127.0.0.1:47403").unwrap();
    sdk.connect("127.0.0.1:47402").unwrap();
    sdk.send_to(b"other", "127.0.0.1:47402").unwrap();
    server.send_to(b"", source).unwrap();
    client.set_nonblocking(true).unwrap();
    assert_eq!(client.peek(&mut datagram).unwrap(), 0);
    assert_eq!(client.recv(&mut datagram).unwrap(), 0);
    assert_eq!(client.recv(&mut datagram).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    server.send_to(b"other", "127.0.0.1:47403").unwrap();
    client.send_to(b"sdk", "127.0.0.1:47403").unwrap();
    assert_eq!(sdk.peek_from(&mut datagram).unwrap().0, 3);
    let (len, sender) = sdk.recv_from(&mut datagram).unwrap();
    assert_eq!(&datagram[..len], b"sdk");
    assert_eq!(sender.port(), 47402);
    assert_eq!(sdk.recv_from(&mut datagram), Err(orbita_sdk::sys::net::NetError::WouldBlock));
    println!("upstream std: UdpSocket bind, send_to, recv_from and connect passed");

    // Non-blocking, timeout and peek paths on the loopback listener.
    let listener = TcpListener::bind("127.0.0.1:47405").expect("bind options");
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    listener.set_nonblocking(false).unwrap();
    let mut peer = TcpStream::connect("127.0.0.1:47405").expect("options connect");
    let (mut server, _) = listener.accept().expect("options accept");
    peer.write_all(b"peek").unwrap();
    let mut seen = [0u8; 8];
    assert_eq!(server.peek(&mut seen).unwrap(), 4);
    assert_eq!(&seen[..4], b"peek");
    assert_eq!(server.read(&mut seen).unwrap(), 4);
    assert_eq!(&seen[..4], b"peek");
    server.set_read_timeout(Some(std::time::Duration::from_millis(1))).unwrap();
    assert_eq!(server.read_timeout().unwrap(), Some(std::time::Duration::from_millis(1)));
    assert_eq!(server.read(&mut seen).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    peer.set_nonblocking(true).unwrap();
    assert_eq!(peer.read(&mut seen).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    println!("upstream std: socket timeouts, nonblocking and peek passed");
    peer.set_ttl(42).unwrap();
    assert_eq!(peer.ttl().unwrap(), 42);
    let udp_ttl = UdpSocket::bind("127.0.0.1:47406").unwrap();
    udp_ttl.set_ttl(43).unwrap();
    assert_eq!(udp_ttl.ttl().unwrap(), 43);
    println!("upstream std: socket TTL options passed");
    let group: Ipv4Addr = "224.0.0.251".parse().unwrap();
    let receiver = UdpSocket::bind("0.0.0.0:47410").unwrap();
    receiver.join_multicast_v4(&group, &Ipv4Addr::UNSPECIFIED).unwrap();
    let sender = UdpSocket::bind("0.0.0.0:47411").unwrap();
    sender.send_to(b"multicast", (group, 47410)).unwrap();
    let mut packet = [0u8; 16];
    let (count, source) = receiver.recv_from(&mut packet).unwrap();
    assert_eq!(&packet[..count], b"multicast");
    assert_eq!(source.port(), 47411);
    assert!(receiver.multicast_loop_v4().unwrap());
    receiver.set_multicast_loop_v4(false).unwrap();
    assert!(!receiver.multicast_loop_v4().unwrap());
    receiver.set_multicast_ttl_v4(5).unwrap();
    assert_eq!(receiver.multicast_ttl_v4().unwrap(), 5);
    receiver.leave_multicast_v4(&group, &Ipv4Addr::UNSPECIFIED).unwrap();
    println!("upstream std: UdpSocket multicast join, send and receive passed");

    use std::net::ToSocketAddrs;
    let numeric = ("127.0.0.1", 47400).to_socket_addrs().unwrap().next().unwrap();
    assert_eq!(numeric.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(numeric.port(), 47400);
    println!("upstream std: numeric host lookup passed");
    unsafe extern "C" {
        fn orb_socket_resolve_at(name: *const u8, length: usize, address: u32, port: u16) -> i64;
        fn orb_socket_resolve(name: *const u8, length: usize) -> i64;
    }
    // AF_INET6 loopback uses the same Rust UdpSocket surface.
    let server6 = UdpSocket::bind("[::1]:47420").expect("udp6 bind");
    let client6 = UdpSocket::bind("[::1]:47421").expect("udp6 client bind");
    assert_eq!(server6.local_addr().unwrap().port(), 47420);
    client6.send_to(b"ipv6", "[::1]:47420").unwrap();
    let mut datagram6 = [0u8; 16];
    let (count6, source6) = server6.recv_from(&mut datagram6).unwrap();
    assert_eq!(&datagram6[..count6], b"ipv6");
    assert_eq!(source6.port(), 47421);
    server6.send_to(b"reply6", source6).unwrap();
    let (count6, _) = client6.recv_from(&mut datagram6).unwrap();
    assert_eq!(&datagram6[..count6], b"reply6");
    client6.connect("[::1]:47420").unwrap();
    client6.send(b"connected6").unwrap();
    let (count6, _) = server6.recv_from(&mut datagram6).unwrap();
    assert_eq!(&datagram6[..count6], b"connected6");
    println!("upstream std: UdpSocket IPv6 bind, send, recv and connect passed");

    let listener6 = TcpListener::bind("[::1]:47430").expect("tcp6 bind");
    assert_eq!(listener6.local_addr().unwrap().port(), 47430);
    let mut client6 = TcpStream::connect("[::1]:47430").expect("tcp6 connect");
    let (mut server6, peer6) = listener6.accept().expect("tcp6 accept");
    assert!(peer6.is_ipv6());
    client6.write_all(b"ping6").unwrap();
    let mut exchange6 = [0u8; 5];
    server6.read_exact(&mut exchange6).unwrap();
    assert_eq!(&exchange6, b"ping6");
    server6.write_all(b"pong6").unwrap();
    client6.read_exact(&mut exchange6).unwrap();
    assert_eq!(&exchange6, b"pong6");
    server6.shutdown(Shutdown::Both).unwrap();
    client6.shutdown(Shutdown::Both).unwrap();
    println!("upstream std: TcpListener/TcpStream IPv6 loopback passed");

    unsafe extern "C" {
        fn orb_ipv6_link_local(address: *mut u8) -> i64;
    }
    let mut link_raw = [0u8; 16];
    assert_eq!(unsafe { orb_ipv6_link_local(link_raw.as_mut_ptr()) }, 1);
    let link = Ipv6Addr::from(link_raw);
    let multicast_local = SocketAddr::V6(SocketAddrV6::new(link, 47440, 0, 0));
    let multicast = UdpSocket::bind(multicast_local).expect("ipv6 multicast bind");
    let group: Ipv6Addr = "ff02::1234".parse().unwrap();
    multicast.join_multicast_v6(&group, 0).expect("join v6");
    multicast.send_to(b"mcast6", (group, 47440)).unwrap();
    let mut packet6 = [0u8; 16];
    let (count6, source6) = multicast.recv_from(&mut packet6).unwrap();
    assert_eq!(&packet6[..count6], b"mcast6");
    assert!(source6.is_ipv6());
    multicast.leave_multicast_v6(&group, 0).expect("leave v6");
    println!("upstream std: UdpSocket IPv6 multicast join/send/recv/leave passed");

    let link_listen = SocketAddr::V6(SocketAddrV6::new(link, 47450, 0, 0));
    let link_listener = TcpListener::bind(link_listen).expect("link-local tcp bind");
    let mut link_client = TcpStream::connect(link_listen).expect("link-local tcp connect");
    let (mut link_server, link_peer) = link_listener.accept().expect("link-local accept");
    assert!(link_peer.is_ipv6());
    link_client.write_all(b"ll6").unwrap();
    let mut link_exchange = [0u8; 3];
    link_server.read_exact(&mut link_exchange).unwrap();
    assert_eq!(&link_exchange, b"ll6");
    link_server.write_all(b"ok6").unwrap();
    let mut reply6 = [0u8; 3];
    link_client.read_exact(&mut reply6).unwrap();
    assert_eq!(&reply6, b"ok6");
    link_server.shutdown(Shutdown::Both).unwrap();
    link_client.shutdown(Shutdown::Both).unwrap();
    println!("upstream std: TCP IPv6 link-local connect/accept passed");
    // Deterministic DNS check against the host responder on 10.0.2.2:5353.
    let resolved =
        unsafe { orb_socket_resolve_at(b"orbita.test".as_ptr(), 11, 0x0a00_0202, 5399) };
    assert_eq!(resolved, 0x0a00_0202);
    println!("upstream std: DNS name resolution passed");
    std::fs::create_dir_all("/etc").unwrap();
    std::fs::write(
        "/etc/resolv.conf",
        b"nameserver 10.0.2.2:5399\nsearch lab.test\noptions ndots:1\n",
    )
    .unwrap();
    let config = std::fs::read_to_string("/etc/resolv.conf").unwrap();
    assert!(config.contains("10.0.2.2"));
    let via_std = unsafe { orb_socket_resolve(b"orbita.test".as_ptr(), 11) };
    assert_eq!(via_std, 0x0a00_0202);
    println!("upstream std: resolv.conf nameserver and lookup_host passed");
    let looked: Vec<SocketAddr> = ("orbita.test", 80).to_socket_addrs().unwrap().collect();
    assert!(looked.iter().any(|a| a.ip() == IpAddr::V4(Ipv4Addr::new(10, 0, 2, 2))));
    assert!(looked.iter().any(|a| a.ip() == IpAddr::V6("2001:db8::2".parse::<Ipv6Addr>().unwrap())));
    let searched: Vec<SocketAddr> = ("orbita", 80).to_socket_addrs().unwrap().collect();
    assert!(searched.iter().any(|a| a.ip() == IpAddr::V4(Ipv4Addr::new(10, 0, 2, 7))));
    assert!(searched.iter().any(|a| a.ip() == IpAddr::V6("2001:db8::7".parse::<Ipv6Addr>().unwrap())));
    let absolute: Vec<SocketAddr> = ("absolute", 80).to_socket_addrs().unwrap().collect();
    assert!(absolute.iter().any(|a| a.ip() == IpAddr::V4(Ipv4Addr::new(10, 0, 2, 8))));
    let ordered: Vec<SocketAddr> = ("order.test", 80).to_socket_addrs().unwrap().collect();
    assert!(ordered.iter().any(|a| a.ip() == IpAddr::V4(Ipv4Addr::new(10, 0, 2, 20))));
    let tcp: Vec<SocketAddr> = ("tcp.test", 80).to_socket_addrs().unwrap().collect();
    assert!(tcp.iter().any(|a| a.ip() == IpAddr::V4(Ipv4Addr::new(10, 0, 2, 40))));
    assert!(tcp.iter().any(|a| a.ip() == IpAddr::V6("2001:db8::40".parse::<Ipv6Addr>().unwrap())));
    println!("upstream std: lookup_host AAAA, search/ndots and TCP fallback passed");
}
