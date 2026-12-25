//! Common TCP contract for the native host and Orbita.
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::Duration;

#[cfg_attr(test, test)]
pub fn verify_half_close() {
    fn shared<T: Send + Sync>() {}
    shared::<TcpStream>();
    shared::<TcpListener>();
    let listener = TcpListener::bind("127.0.0.1:47404").unwrap();
    let alias = listener.try_clone().unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let timeout = Some(Duration::from_secs(3));
    let mut client = TcpStream::connect_timeout(&addr, timeout.unwrap()).unwrap();
    let (mut server, peer) = alias.accept().unwrap();
    drop(alias);
    assert!(TcpStream::connect_timeout(&addr, Duration::ZERO).is_err());
    assert_eq!(peer, client.local_addr().unwrap());
    assert_eq!(server.local_addr().unwrap(), addr);
    server.set_read_timeout(timeout).unwrap();
    let mut writer = client.try_clone().unwrap();
    assert!(writer.set_write_timeout(Some(Duration::ZERO)).is_err());
    writer.set_read_timeout(timeout).unwrap();
    assert_eq!(writer.read_timeout().unwrap(), timeout);
    // Winsock keeps timeouts on individual handles.
    #[cfg(windows)]
    client.set_read_timeout(timeout).unwrap();
    assert_eq!(client.read_timeout().unwrap(), timeout);
    writer.write_all(b"request").unwrap();
    writer.shutdown(Shutdown::Write).unwrap();
    assert!(client.write(b"late").is_err());
    drop(writer);
    let mut request = Vec::new();
    server.read_to_end(&mut request).unwrap();
    assert_eq!(request, b"request");
    let mut bytes = [0; 8];
    assert_eq!(server.peek(&mut bytes).unwrap(), 0);
    server.write_all(b"reply").unwrap();
    server.shutdown(Shutdown::Write).unwrap();
    let mut response = Vec::new();
    client.read_to_end(&mut response).unwrap();
    assert_eq!(response, b"reply");
    assert_eq!(client.read(&mut bytes).unwrap(), 0);
}
