//! TCP client over the Orbita socket ABI.
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};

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
}
