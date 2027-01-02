//! IP descriptors backed by Orbita's TCP and UDP stack, and family-local
//! Unix-domain sockets backed by the private endpoint registry.
//! Never pass a guest buffer to std::net. Check the complete destination
//! first so a bad pointer cannot consume bytes from the socket.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
#[cfg(not(feature = "tools"))]
mod client;
#[cfg(not(feature = "tools"))]
mod options;
use super::{
    MAX_IO, Machine, Memory, Result,
    domain::{Address, Named},
    process::pids::Actor,
};
#[cfg(feature = "tools")]
use super::{
    events::{ERR, HUP, IN, OUT},
    resolver::{ADDRESS, Resolver},
};
use core::cell::RefCell;
#[cfg(feature = "tools")]
use std::io::{self, Read, Write};
use core::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
#[cfg(feature = "tools")]
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use alloc::rc::Rc;
#[cfg(feature = "tools")]
use crate::time::Duration;

#[cfg(feature = "tools")]
fn errno(e: io::Error) -> i32 {
    use io::ErrorKind::*;
    match e.kind() {
        WouldBlock => 11,
        TimedOut => 110,
        NotConnected => 107,
        AddrInUse => 98,
        AddrNotAvailable => 99,
        PermissionDenied => 13,
        ConnectionRefused => 111,
        ConnectionReset => 104,
        BrokenPipe => 32,
        NetworkUnreachable => 101,
        HostUnreachable => 113,
        ConnectionAborted => 103,
        InvalidInput | InvalidData => 22,
        Unsupported => 95,
        Interrupted => 4,
        _ => 5,
    }
}

fn integer(vm: &Memory, at: u64) -> Result<u32> {
    let mut bytes = [0; 4];
    vm.copy_out(at, &mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

pub(super) fn parse(vm: &Memory, at: u64, size: u64) -> Result<SocketAddr> {
    if size < 4 {
        return Err(22);
    }
    let mut header = [0; 4];
    vm.copy_out(at, &mut header)?;
    let port = u16::from_be_bytes([header[2], header[3]]);
    match u16::from_le_bytes([header[0], header[1]]) {
        2 if size >= 16 => {
            vm.readable(at, 16)?;
            let mut ip = [0; 4];
            vm.copy_out(at + 4, &mut ip)?;
            Ok((Ipv4Addr::from(ip), port).into())
        }
        10 if size >= 28 => {
            vm.readable(at, 28)?;
            let mut ip = [0; 16];
            vm.copy_out(at + 8, &mut ip)?;
            Ok(SocketAddr::V6(SocketAddrV6::new(
                ip.into(),
                port,
                integer(vm, at + 4)?.swap_bytes(),
                integer(vm, at + 24)?,
            )))
        }
        2 | 10 => Err(22),
        _ => Err(97),
    }
}

fn output(vm: &mut Memory, at: u64, len: u64, addr: SocketAddr) -> Result<()> {
    let mut buf = [0; 28];
    buf[2..4].copy_from_slice(&addr.port().to_be_bytes());
    let size = match addr {
        SocketAddr::V4(v) => {
            buf[0] = 2;
            buf[4..8].copy_from_slice(&v.ip().octets());
            16
        }
        SocketAddr::V6(v) => {
            buf[0] = 10;
            buf[4..8].copy_from_slice(&v.flowinfo().to_be_bytes());
            buf[8..24].copy_from_slice(&v.ip().octets());
            buf[24..].copy_from_slice(&v.scope_id().to_le_bytes());
            28
        }
    };
    let n = integer(vm, len)? as usize;
    vm.writable(len, 4)?;
    vm.write(at, &buf[..size.min(n)])?;
    vm.write(len, &(size as u32).to_le_bytes())
}

#[cfg(feature = "tools")]
fn ready(result: io::Result<usize>, udp: bool) -> u32 {
    match result {
        Ok(0) if !udp => IN | HUP | 0x2000,
        Ok(_) => IN,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => 0,
        Err(_) => ERR,
    }
}
enum Endpoint {
    New,
    Local(super::unix::Local),
    #[cfg(not(feature = "tools"))]
    Tcp(client::Client),
    #[cfg(all(feature = "source-tool-network", not(feature = "tools")))]
    Resolver(Box<super::resolver::Endpoint>),
    #[cfg(feature = "tools")]
    Control(super::driver::Listener),
    #[cfg(feature = "tools")]
    Client(super::driver::Peer),
    #[cfg(feature = "tools")]
    Stream(TcpStream),
    #[cfg(target_os = "orbita")]
    Outbound(super::outbound::Tcp),
    #[cfg(feature = "tools")]
    Listener(TcpListener, Option<(TcpStream, SocketAddr)>),
    #[cfg(feature = "tools")]
    Datagram(UdpSocket),
}
pub(super) struct Socket {
    // Shared by dup, fork and descriptor passing. An EAGAIN is itself
    // evidence of an edge even if another packet arrives before a poll.
    pub(super) stalled: (u64, u64),
    local: SocketAddr,
    named: Option<Named>,
    udp: bool,
    connected: Endpoint,
    reuse: bool,
    receive_errors: bool,
    #[cfg(not(feature = "tools"))]
    options: options::Options,
    #[cfg(feature = "tools")]
    resolver: Resolver,
}
pub(super) type Shared = Rc<RefCell<Socket>>;

// Every IP connection requires an explicit process-owned transport.
// Offline tasks can only use their private domain sockets.
#[cfg(not(feature = "tools"))]
impl Socket {
    pub(super) fn ready(&mut self) -> u32 {
        match &mut self.connected {
            Endpoint::Tcp(client) => client.ready(),
            #[cfg(feature = "source-tool-network")]
            Endpoint::Resolver(socket) => socket.ready(),
            Endpoint::New => self.named.as_ref().map_or(0, Named::ready),
            Endpoint::Local(pair) => pair.ready(),
        }
    }

    pub(super) fn extended_error(&self) -> Result<[u8; 32]> {
        Err(11)
    }

    pub(super) fn is_private_stream(&self) -> bool {
        #[cfg(feature = "source-tool-network")]
        if matches!(self.connected, Endpoint::Resolver(_)) {
            return true;
        }
        self.named.is_some() || self.connecting()
    }

    pub(super) fn connecting(&self) -> bool {
        matches!(self.connected, Endpoint::Tcp(_))
    }

    pub(super) fn read_into(&mut self, dst: &mut [u8], peek: bool) -> Result<usize> {
        if let Endpoint::Tcp(stream) = &mut self.connected {
            return stream.read(dst, peek, &mut self.stalled.0);
        }
        #[cfg(feature = "source-tool-network")]
        if let Endpoint::Resolver(socket) = &mut self.connected {
            return socket.read(dst, peek, &mut self.stalled.0);
        }
        self.pair().ok_or(107)?.recv(dst, peek)
    }

    pub(super) fn write(&mut self, data: &[u8], addr: Option<SocketAddr>, pid: impl Into<Actor>) -> Result<u64> {
        #[cfg(feature = "source-tool-network")]
        if let Endpoint::Resolver(socket) = &mut self.connected {
            return socket.write(data, addr);
        }
        if addr.is_some() {
            return Err(97);
        }
        if let Endpoint::Tcp(stream) = &mut self.connected {
            return stream.write(data);
        }
        self.pair().ok_or(107)?.enqueue(data, Vec::new(), pid)
    }
}

impl Socket {
    // The SDK exports a pending socket error, without a packet or ICMP
    // metadata. Return a local sock_extended_err. Private resolver errors
    // are reported in the DNS response itself.
    #[cfg(feature = "tools")]
    pub(super) fn extended_error(&self) -> Result<[u8; 32]> {
        if !self.udp || !self.receive_errors {
            return Err(11);
        }
        let Endpoint::Datagram(udp) = &self.connected else {
            return Err(11);
        };
        let error = udp.take_error().map_err(errno)?.ok_or(11)?;
        let mut control = [0; 32];
        control[..8].copy_from_slice(&32u64.to_le_bytes());
        control[8] = if self.local.is_ipv4() { 0 } else { 41 };
        control[12] = if self.local.is_ipv4() { 11 } else { 25 };
        control[16..20].copy_from_slice(&errno(error).to_le_bytes());
        control[20] = 1;
        Ok(control)
    }

    #[cfg(feature = "tools")]
    pub(super) fn is_private_stream(&self) -> bool {
        self.named.is_some() || matches!(self.connected, Endpoint::Control(_) | Endpoint::Client(_))
    }

    pub(super) fn unread(&self) -> Result<usize> {
        match &self.connected {
            Endpoint::Local(pair) => Ok(pair.unread()),
            Endpoint::New if self.named.as_ref().is_some_and(Named::listening) => Err(22),
            Endpoint::New if self.named.is_some() => Ok(0),
            _ => Err(25),
        }
    }

    // Sample local readiness and the matching generations together.
    pub(super) fn local_readiness(&self) -> Option<(u32, (u64, u64))> {
        match &self.connected {
            Endpoint::Local(pair) => Some(pair.readiness()),
            Endpoint::New => self.named.as_ref().map(Named::readiness),
            _ => None,
        }
    }

    pub(super) fn pair(&self) -> Option<&super::unix::Local> {
        match &self.connected {
            Endpoint::Local(pair) => Some(pair),
            _ => None,
        }
    }

    fn new(domain: u64, kind: u64, protocol: u64) -> Result<Self> {
        #[cfg(not(feature = "tools"))]
        if domain != 1 && (!matches!(domain, 2 | 10) || kind & !0x80800 != 1) {
            return Err(97);
        }
        let local = match domain {
            1 | 2 => (Ipv4Addr::UNSPECIFIED, 0).into(),
            10 => (Ipv6Addr::UNSPECIFIED, 0).into(),
            _ => return Err(97),
        };
        let named = if domain == 1 {
            if protocol != 0 {
                return Err(93);
            }
            Some(Named::new(kind & !0x80800)?)
        } else {
            None
        };
        let udp = match (kind & !0x80800, protocol) {
            (_, _) if named.is_some() => false,
            (1, 0 | 6) => false,
            (2, 0 | 17) => true,
            _ => return Err(93),
        };
        Ok(Self {
            stalled: (0, 0),
            local,
            named,
            udp,
            connected: Endpoint::New,
            reuse: false,
            receive_errors: false,
            #[cfg(not(feature = "tools"))]
            options: options::Options::default(),
            #[cfg(feature = "tools")]
            resolver: Resolver::default(),
        })
    }
    #[cfg(feature = "tools")]
    pub(super) fn ready(&mut self) -> u32 {
        if self.resolver.readable() {
            return IN | OUT;
        }
        if self.resolver.connected {
            return OUT;
        }
        let mut byte = [0];
        match &mut self.connected {
            Endpoint::New => self.named.as_ref().map_or(0, Named::ready),
            Endpoint::Local(pair) => pair.ready(),
            Endpoint::Control(listener) => listener.ready(),
            Endpoint::Client(client) => client.ready(),
            Endpoint::Stream(stream) => OUT | ready(stream.peek(&mut byte), false),
            #[cfg(target_os = "orbita")]
            Endpoint::Outbound(stream) => stream.ready(),
            Endpoint::Datagram(udp) => OUT | ready(udp.peek_from(&mut byte).map(|p| p.0), true),
            Endpoint::Listener(listener, next) => {
                if next.is_none() {
                    match listener.accept() {
                        Ok(peer) => *next = Some(peer),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return 0,
                        Err(_) => return ERR,
                    }
                }
                IN
            }
        }
    }
    #[cfg(feature = "tools")]
    fn accept(&mut self) -> Result<(Self, SocketAddr)> {
        if let Endpoint::Control(listener) = &self.connected {
            let peer = listener.accept(self.local)?;
            let remote = peer.remote;
            return Ok((
                Self {
                    stalled: (0, 0),
                    local: self.local,
                    named: None,
                    udp: false,
                    connected: Endpoint::Client(peer),
                    reuse: self.reuse,
                    receive_errors: false,
                    resolver: Resolver::default(),
                },
                remote,
            ));
        }
        let Endpoint::Listener(listener, next) = &mut self.connected else {
            return Err(22);
        };
        let (stream, peer) = match next.take() {
            Some(p) => p,
            None => listener.accept().map_err(errno)?,
        };
        stream.set_nonblocking(true).map_err(errno)?;
        Ok((
            Self {
                stalled: (0, 0),
                local: self.local,
                named: None,
                udp: false,
                connected: Endpoint::Stream(stream),
                reuse: self.reuse,
                receive_errors: false,
                resolver: Resolver::default(),
            },
            peer,
        ))
    }
    #[cfg(feature = "tools")]
    fn bind(&mut self, addr: SocketAddr) -> Result<()> {
        if !matches!(self.connected, Endpoint::New) || addr.is_ipv4() != self.local.is_ipv4() {
            return Err(22);
        }
        if self.udp {
            let udp = UdpSocket::bind(addr).map_err(errno)?;
            udp.set_nonblocking(true).map_err(errno)?;
            self.local = udp.local_addr().map_err(errno)?;
            self.connected = Endpoint::Datagram(udp)
        } else {
            let listener = TcpListener::bind(addr).map_err(errno)?;
            listener.set_nonblocking(true).map_err(errno)?;
            self.local = listener.local_addr().map_err(errno)?;
            self.connected = Endpoint::Listener(listener, None)
        }
        Ok(())
    }
    #[cfg(feature = "tools")]
    fn connect(&mut self, addr: SocketAddr, _nonblocking: bool) -> Result<()> {
        if addr.is_ipv4() != self.local.is_ipv4() {
            return Err(97);
        }
        if self.udp {
            self.resolver.connected = addr == ADDRESS;
            if self.resolver.connected {
                return Ok(());
            }
            if matches!(self.connected, Endpoint::New) {
                self.bind(self.local)?;
            }
            let Endpoint::Datagram(s) = &self.connected else {
                return Err(22);
            };
            return s.connect(addr).map_err(errno);
        }
        #[cfg(target_os = "orbita")]
        if let Endpoint::Outbound(stream) = &mut self.connected {
            return match stream.connected() {
                Err(115) => Err(114),
                Ok(()) => Err(106),
                Err(e) => Err(e),
            };
        }
        if !matches!(self.connected, Endpoint::New) {
            return Err(106);
        }
        #[cfg(target_os = "orbita")]
        if _nonblocking {
            let (mut stream, local) = super::outbound::Tcp::open(addr)?;
            self.local = local;
            let handshake = stream.connected();
            self.connected = Endpoint::Outbound(stream);
            return handshake;
        }
        let s = TcpStream::connect_timeout(&addr, Duration::from_secs(8)).map_err(errno)?;
        s.set_nonblocking(true).map_err(errno)?;
        self.local = s.local_addr().map_err(errno)?;
        self.connected = Endpoint::Stream(s);
        Ok(())
    }
    #[cfg(feature = "tools")]
    fn peer(&mut self) -> Result<SocketAddr> {
        if self.resolver.connected {
            return Ok(ADDRESS);
        }
        match &mut self.connected {
            Endpoint::Stream(s) => s.peer_addr().map_err(errno),
            #[cfg(target_os = "orbita")]
            Endpoint::Outbound(s) => s.peer(),
            Endpoint::Client(client) => Ok(client.remote),
            Endpoint::Datagram(s) => s.peer_addr().map_err(errno),
            _ => Err(107),
        }
    }
    #[cfg(feature = "tools")]
    pub(super) fn read_into(&mut self, bytes: &mut [u8], peek: bool) -> Result<usize> {
        if self.resolver.readable() || self.resolver.connected {
            return self.resolver.read(bytes, peek);
        }
        match &mut self.connected {
            Endpoint::Local(pair) => pair.recv(bytes, peek),
            Endpoint::Client(client) => client.read(bytes, peek),
            #[cfg(target_os = "orbita")]
            Endpoint::Outbound(stream) => stream.read(bytes, peek, &mut self.stalled.0),
            Endpoint::Stream(s) => if peek { s.peek(bytes) } else { s.read(bytes) }.map_err(errno),
            Endpoint::Datagram(s) => if peek {
                s.peek_from(bytes)
            } else {
                s.recv_from(bytes)
            }
            .map(|(n, _)| n)
            .map_err(errno),
            _ => Err(107),
        }
    }

    pub(super) fn read(
        &mut self,
        vm: &mut Memory,
        p: u64,
        n: usize,
        peek: bool,
        peer: Option<(u64, u64)>,
    ) -> Result<u64> {
        let size = n.min(if matches!(self.connected, Endpoint::Local(_)) {
            MAX_IO
        } else {
            65536
        });
        vm.writable(p, size)?;
        if let Some((at, len)) = peer {
            vm.writable(len, 4)?;
            vm.writable(
                at,
                (integer(vm, len)? as usize).min(if self.local.is_ipv4() { 16 } else { 28 }),
            )?;
        }
        let mut buf = vec![0; size];
        #[cfg(feature = "tools")]
        if self.resolver.readable() || self.resolver.connected {
            let count = self.resolver.read(&mut buf, peek)?;
            if let Some((at, len)) = peer {
                output(vm, at, len, ADDRESS)?;
            }
            vm.write(p, &buf[..count])?;
            return Ok(count as u64);
        }
        let count = match &mut self.connected {
            #[cfg(feature = "tools")]
            Endpoint::Client(client) => {
                if let Some((at, len)) = peer {
                    output(vm, at, len, client.remote)?;
                }
                client.read(&mut buf, peek)?
            }
            Endpoint::Local(pair) => {
                if let Some((_, len)) = peer {
                    vm.write(len, &0u32.to_le_bytes())?;
                }
                pair.recv(&mut buf, peek)?
            }
            #[cfg(all(feature = "source-tool-network", not(feature = "tools")))]
            Endpoint::Resolver(socket) => {
                let count = socket.read(&mut buf, peek, &mut self.stalled.0)?;
                if let Some((at, len)) = peer {
                    output(vm, at, len, super::resolver::ADDRESS)?;
                }
                count
            }
            #[cfg(not(feature = "tools"))]
            Endpoint::Tcp(stream) => {
                if let Some((at, len)) = peer {
                    output(vm, at, len, stream.peer()?)?;
                }
                stream.read(&mut buf, peek, &mut self.stalled.0)?
            }
            #[cfg(target_os = "orbita")]
            Endpoint::Outbound(stream) => stream.read(&mut buf, peek, &mut self.stalled.0)?,
            #[cfg(feature = "tools")]
            Endpoint::Stream(s) => if peek {
                s.peek(&mut buf)
            } else {
                s.read(&mut buf)
            }
            .map_err(errno)?,
            #[cfg(feature = "tools")]
            Endpoint::Datagram(s) => {
                let (count, addr) = if peek {
                    s.peek_from(&mut buf)
                } else {
                    s.recv_from(&mut buf)
                }
                .map_err(errno)?;
                if let Some((at, len)) = peer {
                    output(vm, at, len, addr)?;
                }
                count
            }
            _ => return Err(107),
        };
        vm.write(p, &buf[..count])?;
        Ok(count as u64)
    }
    #[cfg(feature = "tools")]
    pub(super) fn write(&mut self, data: &[u8], addr: Option<SocketAddr>, pid: impl Into<Actor>) -> Result<u64> {
        if self.udp
            && self.local.is_ipv4()
            && (addr == Some(ADDRESS) || addr.is_none() && self.resolver.connected)
        {
            return self.resolver.request(data);
        }
        if self.udp && matches!(self.connected, Endpoint::New) {
            self.bind(self.local)?;
        }
        let count = match &mut self.connected {
            Endpoint::Local(pair) if addr.is_none() => return pair.enqueue(data, Vec::new(), pid),
            Endpoint::Client(client) => return client.write(data),
            #[cfg(target_os = "orbita")]
            Endpoint::Outbound(stream) => return stream.write(data),
            Endpoint::Stream(s) => s.write(data),
            Endpoint::Datagram(s) => {
                if let Some(peer) = addr {
                    s.send_to(data, peer)
                } else {
                    s.send(data)
                }
            }
            _ => return Err(107),
        }
        .map_err(errno)?;
        Ok(count as u64)
    }
}

impl Machine<'_> {
    fn named_call(&mut self, s: &mut Socket, n: u64, b: u64, c: u64, d: u64) -> Result<u64> {
        if self.family.root_owner().is_some() {
            // Keep already connected streams and unnamed socket pairs.
            // Named AF_UNIX lookup never consults the original tree.
            return Err(13);
        }
        let named = s.named.as_mut().ok_or(97)?;
        let pid = self.family.actor();
        let output_name = |vm: &mut Memory, raw: &[u8]| -> Result<()> {
            let length = (integer(vm, c)? as usize).min(raw.len());
            vm.writable(c, 4)?;
            if length != 0 {
                vm.write(b, &raw[..length])?;
            }
            vm.write(c, &(raw.len() as u32).to_le_bytes())
        };
        match n {
            42 => {
                let dest = Address::read(&self.vm, &self.fs, &self.cwd, b, c, false)?;
                if let Some(path) = dest.path()
                    && self.domain.contains(path)
                {
                    // Connecting to a pathname socket requires write access.
                    self.socket_access(path, 2)?;
                }
                let stream = named.connect(&self.domain, dest, pid)?;
                s.connected = Endpoint::Local(stream);
                Ok(0)
            }
            49 => {
                let addr = Address::read(&self.vm, &self.fs, &self.cwd, b, c, true)?;
                // Linux creates a pathname socket under the caller's umask.
                // Abstract addresses create no inode or directory event.
                let path = addr.path().map(String::from);
                if let Some(name) = path.as_deref() {
                    self.socket_access(crate::store::parent(name), 3)?;
                }
                let result = named.bind(&mut self.domain, addr, pid)?;
                if let Some(name) = path {
                    self.changes.created(&name, false);
                    self.fs.modes.insert(name, self.family.mode(0o777));
                }
                Ok(result)
            }
            // Linux AF_UNIX refuses a new connection when the queue
            // already exceeds the backlog, leaving one slot at zero.
            50 => named.listen((b as u32).saturating_add(1), pid),
            43 | 288 => {
                let flags = if n == 43 { 0 } else { d };
                if flags & !0x80800 != 0 {
                    return Err(22);
                }
                let (host, pair) = named.accept(|raw| {
                    if b != 0 {
                        output_name(&mut self.vm, raw)?;
                    }
                    Ok(())
                })?;
                let mut socket = Socket::new(1, host.kind, 0)?;
                socket.named = Some(host);
                socket.connected = Endpoint::Local(pair);
                self.add_socket(socket, flags)
            }
            51 | 52 => output_name(&mut self.vm, named.name(n == 52)?).map(|_| 0),
            _ => Err(38),
        }
    }

    fn add_socket(&mut self, socket: Socket, flags: u64) -> Result<u64> {
        #[cfg(feature = "tools")]
        let socket = {
            let mut socket = socket;
            socket.resolver.trace = self.trace;
            socket
        };
        self.socket_event(Rc::new(RefCell::new(socket)), flags & 0x80800 | 2)
    }
    pub(super) fn network(&mut self, n: u64, args: [u64; 6]) -> Result<u64> {
        let result = self.network_call(n, args);
        #[cfg(not(feature = "tools"))]
        if let Some(stats) = &mut self.metrics {
            let calls = &mut stats.ip;
            match (n, args[0], args[1] & !0x80800) {
                (41, 2 | 10, 1) => {
                    calls.streams += 1;
                    if let Err(code) = result { calls.open_error = code; }
                }
                (41, 2 | 10, 2) => calls.datagrams += 1,
                (41, 16, _) => calls.netlink += 1,
                (42 | 49 | 54 | 55, fd, _) if self.events.socket(fd as i32).is_some_and(|s| {
                    let s = s.borrow();
                    s.named.is_none() && s.pair().is_none()
                }) => {
                    match (n, result) {
                        (42, r) => {
                            calls.connect += 1;
                            if let Err(code) = r && !matches!(code, 11 | 114 | 115) {
                                calls.connect_error = code;
                            }
                        }
                        (49, Err(_)) => calls.bind_errors += 1,
                        (54 | 55, Err(code)) => {
                            calls.rejected(n == 54, args[1] as u32, args[2] as u32, code);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        result
    }

    fn network_call(&mut self, n: u64, [a, b, c, d, e, f]: [u64; 6]) -> Result<u64> {
        let fd = a as i32;
        if n == 53 {
            if a != 1 {
                return Err(97);
            }
            if c != 0 {
                return Err(93);
            }
            self.vm.writable(d, 8)?;
            let (left, right) = super::unix::Local::pair_for(b & !0x80800, self.family.actor())?;
            let local_socket = |pair| Socket {
                stalled: (0, 0),
                local: (Ipv4Addr::UNSPECIFIED, 0).into(),
                named: None,
                udp: false,
                connected: Endpoint::Local(pair),
                reuse: false,
                receive_errors: false,
                #[cfg(not(feature = "tools"))]
                options: options::Options::default(),
                #[cfg(feature = "tools")]
                resolver: Resolver::default(),
            };
            let x = self.add_socket(local_socket(left), b)?;
            let y = match self.add_socket(local_socket(right), b) {
                Ok(id) => id,
                Err(e) => {
                    self.events.close(x as i32);
                    self.fds.remove(&(x as i32));
                    return Err(e);
                }
            };
            self.vm.put(d, x | (y << 32))?;
            return Ok(0);
        }
        if n == 41 {
            // The optional private DNS descriptor is scoped to this
            // admitted client. It cannot bind or send a raw UDP packet.
            #[cfg(all(feature = "source-tool-network", not(feature = "tools")))]
            if self.ip == super::ip::Policy::Client
                && a == 2 && b & !0x80800 == 2 && matches!(c, 0 | 17)
                && let Some(owner) = &self.resolver
            {
                let socket = Socket {
                    stalled: (0, 0),
                    local: (Ipv4Addr::UNSPECIFIED, 0).into(),
                    named: None,
                    udp: true,
                    connected: Endpoint::Resolver(super::resolver::Endpoint::open(owner)?),
                    reuse: false,
                    receive_errors: false,
                    options: options::Options::default(),
                };
                return self.add_socket(socket, b);
            }
            if !self.ip.socket(a, b, c) {
                return Err(97);
            }
            return self.add_socket(Socket::new(a, b, c)?, b);
        }
        let shared = self
            .events
            .socket(fd)
            .ok_or(if self.fds.contains_key(&fd) { 88 } else { 9 })?;
        let mut s = shared.borrow_mut();
        let answer = match n {
            42 | 43 | 49..=52 | 288 if s.named.is_some() => self.named_call(&mut s, n, b, c, d),
            #[cfg(not(feature = "tools"))]
            43 | 49 | 50 | 288 => Err(13),
            #[cfg(not(feature = "tools"))]
            42 => {
                let address = parse(&self.vm, b, c)?;
                #[cfg(feature = "source-tool-network")]
                if let Endpoint::Resolver(socket) = &mut s.connected {
                    return socket.connect(address);
                }
                let destination = s.destination(address)?;
                if !self.ip.destination(destination) { return Err(13); }
                let nonblocking = self.fds.get(&fd).is_some_and(|d| d.status() & 0x800 != 0);
                s.dial(address, destination, self.dial.ok_or(13)?, nonblocking, self.tid)
            }
            #[cfg(feature = "tools")]
            43 | 49 | 50 | 288 if self.ip != super::ip::Policy::Online => Err(13),
            #[cfg(feature = "tools")]
            42 => {
                let address = parse(&self.vm, b, c)?;
                if !self.ip.destination(address) {
                    return Err(13);
                }
                let nonblocking = self.fds.get(&fd).is_some_and(|d| d.status() & 0x800 != 0);
                let result = s.connect(address, nonblocking);
                if self.trace {
                    let kind = if s.udp { "UDP" } else { "TCP" };
                    println!("elf: {kind} connect {address} -> {result:?}");
                }
                result.map(|_| 0)
            }
            #[cfg(feature = "tools")]
            43 | 288 => {
                let flags = if n == 43 { 0 } else { d };
                if flags & !0x80800 != 0 {
                    return Err(22);
                }
                if b != 0 {
                    self.vm.writable(c, 4)?;
                    self.vm.writable(
                        b,
                        (integer(&self.vm, c)? as usize).min(if s.local.is_ipv4() {
                            16
                        } else {
                            28
                        }),
                    )?;
                }
                let (conn, peer) = s.accept()?;
                if b != 0 {
                    output(&mut self.vm, b, c, peer)?;
                }
                self.add_socket(conn, flags)
            }
            44 => {
                if d & !(0x40 | 0x4000 | 0x8000) != 0 {
                    return Err(95);
                }
                let target = if e == 0 {
                    None
                } else {
                    Some(parse(&self.vm, e, f)?)
                };
                if target.is_some_and(|addr| !self.ip.destination(addr)) {
                    return Err(13);
                }
                if s.udp && c > 65535 {
                    return Err(90);
                }
                let bytes = self.vm.read(b, (c as usize).min(MAX_IO))?;
                s.write(&bytes, target, self.family.actor())
            }
            45 => {
                if d & !(2 | 0x40 | 0x100) != 0 {
                    return Err(95);
                }
                s.read(
                    &mut self.vm,
                    b,
                    c as usize,
                    d & 2 != 0,
                    (e != 0).then_some((e, f)),
                )
            }
            #[cfg(not(feature = "tools"))]
            48 if matches!(s.connected, Endpoint::Tcp(_)) => {
                let Endpoint::Tcp(stream) = &mut s.connected else { unreachable!() };
                stream.shutdown(b)
            }
            #[cfg(target_os = "orbita")]
            48 if matches!(s.connected, Endpoint::Outbound(_)) => {
                let Endpoint::Outbound(stream) = &mut s.connected else {
                    unreachable!()
                };
                stream.shutdown(b)
            }
            48 if matches!(s.connected, Endpoint::Local(_)) => {
                let Endpoint::Local(pair) = &mut s.connected else {
                    unreachable!()
                };
                pair.shutdown(b)
            }
            #[cfg(feature = "tools")]
            48 => {
                if let Endpoint::Client(client) = &s.connected {
                    return client.shutdown(b);
                }
                let what = match b {
                    0 => Shutdown::Read,
                    1 => Shutdown::Write,
                    2 => Shutdown::Both,
                    _ => return Err(22),
                };
                let Endpoint::Stream(stream) = &s.connected else {
                    return Err(107);
                };
                stream.shutdown(what).map_err(errno).map(|_| 0)
            }
            #[cfg(feature = "tools")]
            49 if !s.udp && self.driver.is_some() => {
                let address = parse(&self.vm, b, c)?;
                if !matches!(s.connected, Endpoint::New) || s.local.is_ipv4() != address.is_ipv4() {
                    return Err(22);
                }
                let listener = self.driver.as_ref().ok_or(13)?.bind(address)?;
                s.local = address;
                s.connected = Endpoint::Control(listener);
                Ok(0)
            }
            #[cfg(feature = "tools")]
            49 => s.bind(parse(&self.vm, b, c)?).map(|_| 0),
            #[cfg(feature = "tools")]
            50 => {
                if s.udp {
                    return Err(95);
                }
                if matches!(s.connected, Endpoint::New) {
                    if self.driver.is_some() {
                        return Err(13);
                    }
                    let local = s.local;
                    s.bind(local)?;
                }
                if !matches!(s.connected, Endpoint::Listener(..) | Endpoint::Control(_)) {
                    return Err(22);
                }
                Ok(0)
            }
            51 | 52 if matches!(s.connected, Endpoint::Local(_)) => {
                let length = integer(&self.vm, c)?.min(2);
                self.vm.writable(c, 4)?;
                if length != 0 {
                    self.vm.write(b, &1u16.to_le_bytes()[..length as usize])?;
                }
                self.vm.write(c, &2u32.to_le_bytes())?;
                Ok(0)
            }
            #[cfg(not(feature = "tools"))]
            51 | 52 => {
                let addr = if n == 51 {
                    s.local
                } else {
                    match &mut s.connected {
                        Endpoint::Tcp(stream) => stream.peer()?,
                        #[cfg(feature = "source-tool-network")]
                        Endpoint::Resolver(socket) => socket.peer()?,
                        _ => return Err(107),
                    }
                };
                output(&mut self.vm, b, c, addr).map(|_| 0)
            }
            #[cfg(feature = "tools")]
            51 | 52 => {
                let addr = if n == 51 { s.local } else { s.peer()? };
                output(&mut self.vm, b, c, addr).map(|_| 0)
            }
            54 => {
                if e < 4 {
                    return Err(22);
                }
                let value = integer(&self.vm, d)?;
                let enabled = value != 0;
                match (b, c) {
                    (1, 2) => s.reuse = enabled,
                    (0, 11) if s.udp && s.local.is_ipv4() => s.receive_errors = enabled,
                    (41, 25) if s.udp && s.local.is_ipv6() => s.receive_errors = enabled,
                    (1, 16) if s.pair().is_some() => {
                        s.pair().unwrap().set_passcred(enabled);
                    }
                    (1, 16) if s.named.is_some() => s.named.as_mut().unwrap().passcred = enabled,
                    #[cfg(not(feature = "tools"))]
                    _ if s.ip_stream() => s.set_ip_option(b, c, value)?,
                    // A control stream delivers each write immediately.
                    #[cfg(feature = "tools")]
                    (6, 1) if matches!(s.connected, Endpoint::Client(_)) => {}
                    #[cfg(target_os = "orbita")]
                    (6, 1) if matches!(s.connected, Endpoint::Outbound(_)) => {
                        let Endpoint::Outbound(stream) = &mut s.connected else {
                            unreachable!()
                        };
                        stream.nodelay(enabled)?;
                    }
                    #[cfg(feature = "tools")]
                    (6, 1) => {
                        let Endpoint::Stream(stream) = &s.connected else {
                            return Err(107);
                        };
                        stream.set_nodelay(enabled).map_err(errno)?;
                    }
                    _ => return Err(92),
                }
                Ok(0)
            }
            55 => {
                // SO_ERROR drains a pending error. Validate both destinations
                // before consuming it so a failed copy can be retried.
                if (b, c) == (1, 4) {
                    let len = integer(&self.vm, e)?.min(4);
                    self.vm.writable(e, 4)?;
                    self.vm.writable(d, len as usize)?;
                }
                let value: u32 = match (b, c) {
                    (1, 3) if s.named.is_some() => s.named.as_ref().unwrap().kind as u32,
                    (1, 30) if s.named.is_some() => {
                        u32::from(s.named.as_ref().unwrap().listening())
                    }
                    (1, 38) if s.named.is_some() => 0,
                    (1, 39) if s.named.is_some() => 1,
                    (1, 2) => s.reuse as u32,
                    (0, 11) if s.udp && s.local.is_ipv4() => s.receive_errors as u32,
                    (41, 25) if s.udp && s.local.is_ipv6() => s.receive_errors as u32,
                    (1, 3) => {
                        if let Endpoint::Local(pair) = &s.connected {
                            pair.kind as u32
                        } else if s.udp {
                            2
                        } else {
                            1
                        }
                    }
                    (1, 4) => match &mut s.connected {
                        #[cfg(not(feature = "tools"))]
                        Endpoint::Tcp(stream) => stream.take_error(),
                        #[cfg(target_os = "orbita")]
                        Endpoint::Outbound(stream) => stream.take_error(),
                        #[cfg(feature = "tools")]
                        Endpoint::Stream(stream) => {
                            stream.take_error().map_err(errno)?.map_or(0, errno) as u32
                        }
                        #[cfg(feature = "tools")]
                        Endpoint::Datagram(udp) => {
                            udp.take_error().map_err(errno)?.map_or(0, errno) as u32
                        }
                        _ => 0,
                    },
                    // SO_SNDBUF and SO_RCVBUF describe capacity, not currently free bytes.
                    (1, 7 | 8)
                        if s.named.is_some() || matches!(s.connected, Endpoint::Local(_)) =>
                    {
                        super::unix::MAX_QUEUED as u32
                    }
                    (1, 16) if s.pair().is_some() => s.pair().unwrap().passcred() as u32,
                    (1, 16) if s.named.is_some() => s.named.as_ref().unwrap().passcred as u32,
                    (1, 17) if s.pair().is_some() => {
                        let len = integer(&self.vm, e)?.min(12);
                        self.vm.writable(e, 4)?;
                        let credentials = s.pair().unwrap().peer_credentials(self.family.scope(), self.family.userns().ids());
                        self.vm.write(d, &credentials[..len as usize])?;
                        self.vm.write(e, &len.to_le_bytes())?;
                        return Ok(0);
                    }
                    #[cfg(not(feature = "tools"))]
                    (1, 30) => 0,
                    #[cfg(feature = "tools")]
                    (1, 30) => u32::from(matches!(
                        s.connected,
                        Endpoint::Listener(..) | Endpoint::Control(_)
                    )),
                    (1, 38) if matches!(s.connected, Endpoint::Local(_)) => 0,
                    (1, 38) => {
                        if s.udp {
                            17
                        } else {
                            6
                        }
                    }
                    (1, 39) if matches!(s.connected, Endpoint::Local(_)) => 1,
                    (1, 39) => {
                        if s.local.is_ipv4() {
                            2
                        } else {
                            10
                        }
                    }
                    #[cfg(not(feature = "tools"))]
                    _ if s.ip_stream() => s.ip_option(b, c)?,
                    _ => return Err(92),
                };
                let len = integer(&self.vm, e)?.min(4);
                self.vm.writable(e, 4)?;
                self.vm.write(d, &value.to_le_bytes()[..len as usize])?;
                self.vm.write(e, &len.to_le_bytes())?;
                Ok(0)
            }
            _ => Err(38),
        };
        drop(s);
        self.events.reset_edge(fd);
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn offline_blocks_both_ip_families_before_opening_descriptors_but_keeps_ipc() {
        let mut fs = Store::new();
        let mut vm = Machine::new(&mut fs, false);
        vm.ip = crate::runtime::ip::Policy::Offline;
        for domain in [2, 10] {
            for kind in [1, 2, 0x80801, 0x80802] {
                assert_eq!(vm.network(41, [domain, kind, 0, 0, 0, 0]), Err(97));
            }
        }
        assert_eq!(vm.fds.len(), 3);
        let p = vm.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(vm.network(53, [1, 1, 0, p, 0, 0]), Ok(0));
        assert_eq!(vm.fds.len(), 5);
    }

    #[cfg(feature = "tools")]
    #[test]
    fn resolver_socket_signals_readiness_and_returns_the_source_to_recvfrom() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = m.network(41, [2, 0x80802, 0, 0, 0, 0]).unwrap();
        m.vm.put(p, 1).unwrap();
        assert_eq!(m.network(54, [fd, 0, 11, p, 4, 0]), Ok(0));
        assert_eq!(m.network(54, [fd, 41, 25, p, 4, 0]), Err(92));
        m.vm.put(p + 8, 4).unwrap();
        assert_eq!(m.network(55, [fd, 0, 11, p + 16, p + 8, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 16), Ok(1));
        assert_eq!(m.message(fd as i32, p + 32, 0x2040, false), Err(11));
        m.vm.put(p, 16).unwrap();
        output(&mut m.vm, p + 8, p, ADDRESS).unwrap();
        m.network(42, [fd, p + 8, 16, 0, 0, 0]).unwrap();
        let socket = m.events.socket(fd as i32).unwrap();
        assert_eq!(socket.borrow_mut().ready(), OUT);
        // Numeric address takes the local ToSocketAddrs path on the host.
        let query = b"\x9a\x18\x01\0\0\x01\0\0\0\0\0\0\x03192\x010\x012\x011\0\0\x01\0\x01";
        m.vm.write(p + 64, query).unwrap();
        let n = query.len() as u64;
        assert_eq!(m.network(44, [fd, p + 64, n, 0, 0, 0]), Ok(n));
        assert_eq!(socket.borrow_mut().ready(), IN | OUT);
        for flags in [2, 0] {
            assert_eq!(
                m.network(45, [fd, p + 128, 512, flags, p + 32, p]),
                Ok(n + 16)
            );
            assert_eq!(parse(&m.vm, p + 32, 16), Ok(ADDRESS));
            assert_eq!(m.vm.read(p + 128 + n + 12, 4).unwrap(), [192, 0, 2, 1]);
        }
        assert_eq!(socket.borrow_mut().ready(), OUT);
    }

    #[test]
    fn sockaddr_in_and_v6_preserve_network_byte_order_and_lengths() {
        let mut vm = Memory::default();
        let p = vm.allocate(4096, 4096, 3).unwrap();
        let v4: SocketAddr = "192.0.2.5:443".parse().unwrap();
        let v6 = SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 4321, 123, 7));
        for (addr, n) in [(v4, 16), (v6, 28)] {
            vm.put(p, 64).unwrap();
            output(&mut vm, p + 8, p, addr).unwrap();
            assert_eq!(vm.word(p).unwrap(), n);
            assert_eq!(parse(&vm, p + 8, n), Ok(addr));
            assert_eq!(parse(&vm, p + 8, n - 1), Err(22));
        }
        vm.put(p, 2).unwrap();
        vm.put(p + 8, !0).unwrap();
        output(&mut vm, p + 8, p, v4).unwrap();
        assert_eq!(vm.word(p).unwrap(), 16);
        assert_eq!(vm.word(p + 8).unwrap(), 0xffff_ffff_ffff_0002);
        assert_eq!(parse(&vm, 0, 16), Err(14));
    }

    #[cfg(feature = "tools")]
    #[test]
    fn tcp_nonblocking_poll_and_read_after_peer_shutdown() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.put(p, 16).unwrap();
        output(&mut m.vm, p + 8, p, "127.0.0.1:0".parse().unwrap()).unwrap();
        let server = m.network(41, [2, 0x80801, 0, 0, 0, 0]).unwrap();
        m.network(49, [server, p + 8, 16, 0, 0, 0]).unwrap();
        m.network(50, [server, 8, 0, 0, 0, 0]).unwrap();
        m.network(51, [server, p + 8, p, 0, 0, 0]).unwrap();
        let client = m.network(41, [2, 0x801, 6, 0, 0, 0]).unwrap();
        m.network(42, [client, p + 8, 16, 0, 0, 0]).unwrap();
        let accepted = m.network(288, [server, 0, 0, 0x80800, 0, 0]).unwrap();
        assert_eq!(m.network(45, [accepted, p + 64, 32, 0, 0, 0]), Err(11));
        m.vm.write(p + 64, b"orbita").unwrap();
        assert_eq!(m.network(44, [client, p + 64, 6, 0x4000, 0, 0]), Ok(6));
        assert_eq!(m.network(48, [client, 1, 0, 0, 0, 0]), Ok(0));
        let ready = m.events.socket(accepted as i32).unwrap();
        let until = crate::time::Instant::now() + Duration::from_secs(3);
        while ready.borrow_mut().ready() & IN == 0 {
            assert!(crate::time::Instant::now() < until);
            std::thread::yield_now();
        }
        assert_eq!(m.network(45, [accepted, 0, 32, 0, 0, 0]), Err(14));
        for flags in [2, 0] {
            assert_eq!(m.network(45, [accepted, p + 128, 32, flags, 0, 0]), Ok(6));
            assert_eq!(m.vm.read(p + 128, 6).unwrap(), b"orbita");
        }
    }
}
