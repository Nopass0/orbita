//! TCP client and listener over the Orbita socket ABI.
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream};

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
    println!("upstream std: TcpStream connect, write, read and shutdown passed");
}
