//! Live interface inventory and native IPv4 socket operations.

use alloc::string::String;
#[allow(unused_imports)]
use alloc::vec;
use alloc::vec::Vec;
use core::net::Ipv4Addr;
use core::net::SocketAddrV4;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::abi::{self, nr};

/// One network interface as reported by the kernel.
#[derive(Debug, Clone)]
pub struct InterfaceInfo {
    /// One interface in kernel text format, decoded by [InterfaceAddress::parse].
    pub summary: String,
}

/// Numeric configuration of one interface from the kernel snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterfaceAddress<'a> {
    /// Kernel name, e.g. `eth-e1000`.
    pub name: &'a str,
    /// IPv4 address without a port.
    pub address: Ipv4Addr,
    /// Number of network bits in the IPv4 address.
    pub prefix: u8,
    /// Default IPv4 router, absent for local interfaces.
    pub gateway: Option<Ipv4Addr>,
    /// Interface state at the time of the snapshot.
    pub up: bool,
}

impl<'a> InterfaceAddress<'a> {
    /// Decode a single interface summary without probing the network.
    pub fn parse(summary: &'a str) -> Option<Self> {
        if summary.chars().any(char::is_control) {
            return None;
        }
        let mut words = summary.split_ascii_whitespace();
        let name = words.next()?;
        let (address, prefix) = words.next()?.split_once('/')?;
        let prefix: u8 = prefix.parse().ok()?;
        if prefix > 32 {
            return None;
        }
        let mut state = words.next()?;
        let gateway = if let Some(value) = state.strip_prefix("gw=") {
            state = words.next()?;
            Some(value.parse().ok()?)
        } else {
            None
        };
        let up = match state {
            "up" => true,
            "down" => false,
            _ => return None,
        };
        if words.next().is_some() {
            return None;
        }
        Some(Self {
            name,
            address: address.parse().ok()?,
            prefix,
            gateway,
            up,
        })
    }
}

fn parse_interfaces(report: &str) -> Option<Vec<InterfaceInfo>> {
    let report = report.trim_end_matches(['\n', '\r']);
    let mut interfaces = Vec::new();
    let mut push = |line: &str| {
        if line.is_empty() || line.chars().any(char::is_control) || line.contains(['[', ']']) {
            return None;
        }
        interfaces.push(InterfaceInfo {
            summary: String::from(line),
        });
        Some(())
    };
    if let Some(body) = report.strip_prefix("net: interfaces=") {
        // NetworkStack::summary writes all entries on one line. A second
        // syscall can race a size change. Never return a truncated snapshot.
        let (count, mut rest) = body.split_once(' ').unwrap_or((body, ""));
        let count = count.parse::<usize>().ok()?;
        while !rest.is_empty() {
            let (item, tail) = rest.strip_prefix('[')?.split_once(']')?;
            push(item)?;
            rest = tail.strip_prefix(' ').unwrap_or(tail);
        }
        if interfaces.len() != count {
            return None;
        }
    } else {
        for line in report.lines().filter(|line| !line.is_empty()) {
            push(line)?;
        }
    }
    Some(interfaces)
}

/// List the live network interfaces.
pub fn interfaces() -> Vec<InterfaceInfo> {
    let probe = abi::call(nr::NET_INTERFACES, 0, 0, 0, 0) as i64;
    if !(1..=65536).contains(&probe) {
        return Vec::new();
    }
    let mut buffer: Vec<u8> = vec![0u8; probe as usize];
    let filled = abi::call(
        nr::NET_INTERFACES,
        buffer.as_mut_ptr() as u64,
        buffer.len() as u64,
        0,
        0,
    ) as i64;
    if filled < 0 || filled > probe {
        return Vec::new();
    }
    core::str::from_utf8(&buffer[..filled as usize])
        .ok()
        .and_then(parse_interfaces)
        .unwrap_or_default()
}

/// Why a socket operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// Operation unavailable in this kernel.
    Unsupported,
    /// Malformed address (expected `ip:port`).
    BadAddress,
    /// Connect failed (no route / stack unavailable).
    ConnectFailed,
    /// No bytes or datagrams are currently ready.
    WouldBlock,
    /// The endpoint can no longer transmit.
    BrokenPipe,
    /// Invalid buffer size or endpoint.
    InvalidInput,
    /// The kernel could not queue or transfer data.
    Io,
}

/// A TCP connection over the kernel socket layer (ABI v2 syscalls).
///
/// v1: snapshot semantics — `read` returns whatever arrived (loopback
/// peers answer synchronously inside the syscall's service rounds).
#[derive(Debug)]
pub struct TcpStream {
    id: u64,
    closed: AtomicBool,
}

/// Directions to close on a connected TCP socket.
#[derive(Debug, Clone, Copy)]
#[repr(u64)]
pub enum Shutdown {
    /// Discard queued and future input.
    Read = 1,
    /// Send FIN and continue receiving.
    Write = 2,
    /// Shut down both directions.
    Both = 3,
}

fn parse_addr(address: &str) -> Option<(u32, u16)> {
    let addr = address.parse::<SocketAddrV4>().ok()?;
    (addr.port() != 0).then_some((u32::from(*addr.ip()), addr.port()))
}

fn transfer(raw: u64, capacity: usize) -> Result<usize, NetError> {
    match raw as i64 {
        -4 => Err(NetError::Unsupported),
        -5 => Err(NetError::InvalidInput),
        -6 => Err(NetError::BrokenPipe),
        -8 => Err(NetError::WouldBlock),
        n if n >= 0 && n as usize <= capacity => Ok(n as usize),
        _ => Err(NetError::Io),
    }
}

fn decode(raw: [u8; 6]) -> SocketAddrV4 {
    SocketAddrV4::new(
        Ipv4Addr::new(raw[0], raw[1], raw[2], raw[3]),
        u16::from_be_bytes([raw[4], raw[5]]),
    )
}

impl TcpStream {
    /// Connects to `ip:port` (dotted quad).
    pub fn connect(address: &str) -> Result<Self, NetError> {
        let Some((ip, port)) = parse_addr(address) else {
            return Err(NetError::BadAddress);
        };
        let ret = crate::abi::call(nr::SOCKET_CONNECT, ip as u64, port as u64, 0, 0) as i64;
        if ret < 0 {
            return Err(NetError::ConnectFailed);
        }
        Ok(Self {
            id: ret as u64,
            closed: AtomicBool::new(false),
        })
    }

    /// True once the handshake completed.
    pub fn is_open(&self) -> bool {
        crate::abi::call(nr::SOCKET_STATE, self.id, 0, 0, 0) == 1
    }

    /// Sends `data` (≤512 bytes per call, v1 limit).
    pub fn write(&self, data: &[u8]) -> Result<(), NetError> {
        if data.is_empty() {
            return Ok(());
        }
        if data.len() > 512 {
            return Err(NetError::InvalidInput);
        }
        let sent = transfer(
            abi::call(
                nr::SOCKET_SEND,
                self.id,
                data.as_ptr() as u64,
                data.len() as u64,
                0,
            ),
            data.len(),
        )?;
        if sent == data.len() {
            Ok(())
        } else {
            Err(NetError::Io)
        }
    }

    /// Stop receiving, sending, or both.
    pub fn shutdown(&self, how: Shutdown) -> Result<(), NetError> {
        transfer(abi::call(nr::SOCKET_SHUTDOWN, self.id, how as u64, 0, 0), 0).map(|_| ())
    }

    /// Read without blocking. An empty live queue yields WouldBlock.
    /// For nonempty buffers a zero count means EOF.
    pub fn try_read(&self, buf: &mut [u8]) -> Result<usize, NetError> {
        self.receive(buf, false)
    }

    /// Like try_read, retaining the bytes for the next read.
    pub fn peek(&self, buf: &mut [u8]) -> Result<usize, NetError> {
        self.receive(buf, true)
    }

    fn receive(&self, buf: &mut [u8], peek: bool) -> Result<usize, NetError> {
        transfer(
            abi::call(
                nr::SOCKET_READ,
                self.id,
                buf.as_mut_ptr() as u64,
                buf.len() as u64,
                peek as u64,
            ),
            buf.len(),
        )
    }

    /// Return the IPv4 endpoint chosen by the stack.
    pub fn local_addr(&self) -> Result<SocketAddrV4, NetError> {
        let mut raw = [0; 6];
        let n = transfer(
            abi::call(nr::SOCKET_LOCAL, self.id, raw.as_mut_ptr() as u64, 6, 0),
            6,
        )?;
        if n == 6 {
            Ok(decode(raw))
        } else {
            Err(NetError::Io)
        }
    }

    /// Copies up to 512 available bytes into `buf` without discarding any
    /// unread suffix. Empty buffers return `Ok(0)` and do not read.
    /// A nonempty buffer receiving `Ok(0)` means pending input or EOF. Use try_read to distinguish them.
    /// Errors from the guest socket layer are returned as `NetError`.
    ///
    /// Keep calling `read` with the remaining slice until the requested
    /// byte count is reached or an error or caller deadline occurs.
    pub fn read(&self, buf: &mut [u8]) -> Result<usize, NetError> {
        match self.try_read(buf) {
            Err(NetError::WouldBlock) => Ok(0),
            result => result,
        }
    }

    /// Closes the connection (FIN).
    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::Relaxed) {
            let _ = crate::abi::call(nr::SOCKET_CLOSE, self.id, 0, 0, 0);
        }
    }
}

impl Drop for TcpStream {
    fn drop(&mut self) {
        self.close();
    }
}

/// Bound IPv4 datagram endpoint. Dropping it releases its port.
#[derive(Debug)]
pub struct UdpSocket {
    id: u64,
}

impl UdpSocket {
    /// Bind to an IPv4 address and a nonzero port.
    pub fn bind(address: &str) -> Result<Self, NetError> {
        let (ip, port) = parse_addr(address).ok_or(NetError::BadAddress)?;
        let id = abi::call(nr::SOCKET_UDP_BIND, ip as u64, port as u64, 0, 0);
        transfer(id, usize::MAX).map(|_| Self { id })
    }

    /// Restrict incoming packets to this IPv4 endpoint.
    pub fn connect(&self, address: &str) -> Result<(), NetError> {
        let (ip, port) = parse_addr(address).ok_or(NetError::BadAddress)?;
        transfer(
            abi::call(nr::SOCKET_UDP_CONNECT, self.id, ip as u64, port as u64, 0),
            0,
        )
        .map(|_| ())
    }

    /// Queue one datagram, including zero-length datagrams.
    pub fn send_to(&self, data: &[u8], address: &str) -> Result<usize, NetError> {
        let (ip, port) = parse_addr(address).ok_or(NetError::BadAddress)?;
        if data.len() > 1472 {
            return Err(NetError::InvalidInput);
        }
        let mut raw = [0u8; 6];
        raw[..4].copy_from_slice(&ip.to_be_bytes());
        raw[4..].copy_from_slice(&port.to_be_bytes());
        transfer(
            abi::call(
                nr::SOCKET_UDP_SEND,
                self.id,
                data.as_ptr() as u64,
                data.len() as u64,
                raw.as_ptr() as u64,
            ),
            data.len(),
        )
    }

    /// Receive one datagram, truncating it to fit. Empty queues yield WouldBlock.
    pub fn recv_from(&self, buf: &mut [u8]) -> Result<(usize, SocketAddrV4), NetError> {
        self.receive(buf, nr::SOCKET_UDP_RECV)
    }

    /// Inspect the first datagram without removing it.
    pub fn peek_from(&self, buf: &mut [u8]) -> Result<(usize, SocketAddrV4), NetError> {
        self.receive(buf, nr::SOCKET_UDP_PEEK)
    }

    fn receive(&self, buf: &mut [u8], op: u64) -> Result<(usize, SocketAddrV4), NetError> {
        let mut raw = [0; 6];
        let count = abi::call(
            op,
            self.id,
            buf.as_mut_ptr() as u64,
            buf.len() as u64,
            raw.as_mut_ptr() as u64,
        );
        if count == u64::MAX {
            return Err(NetError::WouldBlock);
        }
        Ok((transfer(count, buf.len())?, decode(raw)))
    }
}

impl Drop for UdpSocket {
    fn drop(&mut self) {
        abi::call(nr::SOCKET_UDP_CLOSE, self.id, 0, 0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interfaces_follow_the_kernel_summary_and_legacy_line_format() {
        let local = "lo 127.0.0.1/8 up";
        let ether = "eth-e1000 10.0.2.15/24 gw=10.0.2.2 down";
        for report in [
            alloc::format!("net: interfaces=2 [{local}] [{ether}]"),
            alloc::format!("{local}\r\n{ether}\n"),
        ] {
            let items = parse_interfaces(&report).unwrap();
            assert_eq!(items.len(), 2);
            assert_eq!(items[0].summary, local);
            assert!(InterfaceAddress::parse(&items[0].summary).unwrap().up);
            assert_eq!(
                InterfaceAddress::parse(&items[1].summary),
                Some(InterfaceAddress {
                    name: "eth-e1000",
                    address: Ipv4Addr::new(10, 0, 2, 15),
                    prefix: 24,
                    gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
                    up: false,
                })
            );
        }
        assert!(parse_interfaces("net: interfaces=0").unwrap().is_empty());
    }

    #[test]
    fn snapshots_reject_truncated_or_ambiguous_information() {
        for report in [
            "net: interfaces=1 [eth0",
            "net: interfaces=1 [eth0]junk",
            "net: interfaces=2 [eth0]",
            "net: interfaces=1 [bad\nname]",
            "net: interfaces=1 [[eth0]",
            "net: interfaces=1 []",
            "net: interfaces=99999999999999999999",
        ] {
            assert!(parse_interfaces(report).is_none());
        }
        for summary in [
            "lo 127.0.0.1/33 up",
            "eth 0.0.0.0/0 gw=x down",
            "eth 0.0.0.0/24 up down",
            "eth 10.0.2.15/24 unknown",
            "eth 10.0.2.15/24\nup",
        ] {
            assert!(InterfaceAddress::parse(summary).is_none());
        }
    }

    #[test]
    fn socket_address_network_order() {
        let addr = decode([127, 0, 0, 1, 0xab, 0xcd]);
        assert_eq!(addr.port(), 0xabcd);
        assert_eq!(
            parse_addr("127.0.0.1:43981"),
            Some((0x7f000001, addr.port()))
        );
        for bad in ["127.0.0.1", "127.0.0.1:0", "256.1.1.1:4", "[::1]:5"] {
            assert_eq!(parse_addr(bad), None);
        }
    }

    #[test]
    fn socket_counts_do_not_alias_errors() {
        assert_eq!(transfer(0, 8), Ok(0));
        assert_eq!(transfer(8, 8), Ok(8));
        assert_eq!(transfer(9, 8), Err(NetError::Io));
        assert_eq!(transfer((-8i64) as u64, 8), Err(NetError::WouldBlock));
        assert_eq!(transfer((-6i64) as u64, 8), Err(NetError::BrokenPipe));
    }
}
