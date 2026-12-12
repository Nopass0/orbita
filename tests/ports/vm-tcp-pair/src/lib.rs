use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

pub const SERVER: (Ipv4Addr, u16) = (Ipv4Addr::new(10, 77, 0, 1), 47411);
pub const CLIENT_IP: Ipv4Addr = Ipv4Addr::new(10, 77, 0, 2);
const QUERY: &[u8] = b"orbita-vm\0request\n";
const ANSWER: &[u8] = b"orbita-vm\0reply\n";
const IO_TIMEOUT: Duration = Duration::from_secs(3);

fn exchange(stream: &mut TcpStream, write: &[u8], expect: &[u8], first_write: bool) -> io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    if first_write {
        stream.write_all(write)?;
    }
    let mut bytes = [0; 32];
    stream.read_exact(&mut bytes[..expect.len()])?;
    if &bytes[..expect.len()] != expect {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected fixture bytes"));
    }
    if !first_write {
        stream.write_all(write)?;
    }
    Ok(())
}

pub fn accept_one(listener: &TcpListener, expected_ip: Ipv4Addr) -> io::Result<SocketAddr> {
    let (mut stream, peer) = listener.accept()?;
    if peer.ip() != expected_ip || stream.peer_addr()? != peer {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "accepted peer did not match isolated fixture"));
    }
    exchange(&mut stream, ANSWER, QUERY, false)?;
    Ok(peer)
}

pub fn connect_one(endpoint: SocketAddr) -> io::Result<()> {
    let mut stream = TcpStream::connect_timeout(&endpoint, IO_TIMEOUT)?;
    if stream.peer_addr()? != endpoint {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "connected peer did not match socket"));
    }
    exchange(&mut stream, QUERY, ANSWER, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_std_connections_exchange_exact_local_bytes() -> io::Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let server = std::thread::spawn(move || accept_one(&listener, Ipv4Addr::LOCALHOST));
        connect_one(addr)?;
        let peer = server.join().expect("fixture server was not panicked")?;
        assert_eq!(peer.ip(), Ipv4Addr::LOCALHOST);
        Ok(())
    }

    #[test]
    fn altered_message_is_not_reported_as_success() -> io::Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let server = std::thread::spawn(move || accept_one(&listener, Ipv4Addr::LOCALHOST));
        let mut client = TcpStream::connect_timeout(&addr, IO_TIMEOUT)?;
        let mut wrong = QUERY.to_vec();
        wrong[0] = b'x';
        client.write_all(&wrong)?;
        let failure = server.join().expect("fixture server was not panicked").unwrap_err();
        assert_eq!(failure.kind(), io::ErrorKind::InvalidData);
        Ok(())
    }
}
