//! A nonblocking stream from the process owner's TCP service. A blocking
//! syscall parks only the calling task in the existing I/O wait queue.
use super::{Endpoint, Result, Socket, SocketAddr, options::Options};
use crate::{
    kernel::tcp::{Connect, Stream},
    prelude::*,
    runtime::events::{ERR, HUP, IN, OUT},
    time::{Duration, Instant},
};

pub(super) struct Client {
    stream: Option<Box<dyn Stream>>,
    remote: SocketAddr,
    deadline: Option<Instant>,
    waiting: Option<u64>,
    error: Option<i32>,
}

impl Client {
    fn fail(&mut self, code: i32) {
        self.stream = None;
        self.deadline = None;
        self.error = Some(code);
    }

    pub(super) fn ready(&mut self) -> u32 {
        if let Some(stream) = &mut self.stream {
            match stream.ready() {
                Ok(state) if state.connected => {
                    self.deadline = None;
                    let mut mask = 0;
                    if state.readable {
                        mask |= IN;
                    }
                    if state.writable {
                        mask |= OUT;
                    }
                    if state.priority {
                        mask |= 2;
                    }
                    if state.eof {
                        mask |= IN | 0x2000;
                    }
                    return mask;
                }
                Ok(_) if self.deadline.is_some_and(|d| d > Instant::now()) => return 0,
                Ok(_) => self.fail(110),
                Err(code) => self.fail(code),
            }
        }
        HUP | OUT | if self.error.is_some() { ERR } else { 0 }
    }

    pub(super) fn take_error(&mut self) -> u32 {
        self.ready();
        self.error.take().unwrap_or(0) as u32
    }

    fn result(&mut self) -> Result<()> {
        self.ready();
        if self.deadline.is_some() {
            return Err(115);
        }
        if self.stream.is_none() {
            return Err(self.error.unwrap_or(107));
        }
        Ok(())
    }

    pub(super) fn peer(&mut self) -> Result<SocketAddr> {
        self.result().map_err(|_| 107)?;
        Ok(self.remote)
    }

    fn connected(&mut self) -> Result<&mut Box<dyn Stream>> {
        self.result()
            .map_err(|code| if code == 115 { 11 } else { code })?;
        self.stream.as_mut().ok_or(107)
    }

    pub(super) fn options(&mut self, old: Options, next: Options) -> Result<()> {
        next.apply(old, self.stream.as_deref_mut().ok_or(107)?)
    }

    pub(super) fn shutdown(&mut self, how: u64) -> Result<u64> {
        if how > 2 {
            return Err(22);
        }
        self.connected()?.shutdown(how != 1, how != 0)?;
        Ok(0)
    }

    pub(super) fn read(&mut self, bytes: &mut [u8], peek: bool, epoch: &mut u64) -> Result<usize> {
        let n = self.connected()?.read(bytes, peek)?;
        if n > bytes.len() {
            return Err(5);
        }
        if !peek && n != 0 {
            *epoch = epoch.wrapping_add(1);
        }
        Ok(n)
    }

    pub(super) fn write(&mut self, bytes: &[u8]) -> Result<u64> {
        let n = self.connected()?.write(bytes)?;
        if n > bytes.len() {
            return Err(5);
        }
        Ok(n as u64)
    }
}

impl Socket {
    pub(super) fn dial(
        &mut self,
        peer: SocketAddr,
        destination: SocketAddr,
        connect: Connect,
        nonblocking: bool,
        tid: u64,
    ) -> Result<u64> {
        if self.udp || self.named.is_some() || self.local.is_ipv4() != peer.is_ipv4() {
            return Err(97);
        }
        if let Endpoint::Tcp(stream) = &mut self.connected {
            let status = stream.result();
            if stream.waiting == Some(tid) && stream.remote == peer {
                if status == Err(115) {
                    return Err(11);
                }
                stream.waiting = None;
                return status.map(|_| 0);
            }
            return match status {
                Ok(()) => Err(106),
                Err(115) => Err(114),
                Err(code) => Err(code),
            };
        }
        if !matches!(self.connected, Endpoint::New) {
            return Err(106);
        }
        let (local, mut stream) = connect(destination)?;
        self.options.apply(Options::default(), stream.as_mut())?;
        self.local = self.local_address(local)?;
        let mut client = Client {
            stream: Some(stream),
            remote: peer,
            deadline: Some(Instant::now() + Duration::from_secs(8)),
            error: None,
            waiting: None,
        };
        let mut result = client.result();
        if !nonblocking && result == Err(115) {
            client.waiting = Some(tid);
            result = Err(11);
        }
        self.connected = Endpoint::Tcp(client);
        result.map(|_| 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        kernel::tcp::stack::{self, Access, Event},
        runtime::{Machine, ip},
        store::Store,
    };
    use core::cell::RefCell;
    use orbita_net::NetworkStack;

    // Real TCP on one in-memory network, no host sockets or global services.
    std::thread_local! {
        static NET: RefCell<NetworkStack> = RefCell::new(NetworkStack::new());
        static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    }
    struct Owner;
    impl Access for Owner {
        fn apply<T>(op: impl FnOnce(&mut NetworkStack) -> Result<T>) -> Result<T> {
            NET.with_borrow_mut(op)
        }
        fn allow(_: &NetworkStack, remote: SocketAddr) -> bool {
            remote.ip().is_loopback() && remote.port() == 8080
        }
        fn count(event: Event) {
            EVENTS.with_borrow_mut(|e| e.push(event));
        }
    }

    fn task(store: &mut Store) -> (Machine<'_>, u64) {
        NET.with_borrow_mut(|n| *n = NetworkStack::new());
        EVENTS.with_borrow_mut(Vec::clear);
        let mut m = Machine::new(store, false);
        m.metrics = Some(Box::default());
        m.ip = ip::Policy::Client;
        m.dial = Some(stack::connect::<Owner>);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, &[2, 0, 0x1f, 0x90, 127, 0, 0, 1]).unwrap();
        (m, p)
    }

    #[test]
    fn direct_tcp_handles_nonblocking_poll_dup_peek_and_both_half_closes() {
        let mut fs = Store::new();
        let (mut m, p) = task(&mut fs);
        let listener = NET.with_borrow_mut(|n| n.tcp_listen(8080));
        let fd = m.network(41, [2, 0x80801, 6, 0, 0, 0]).unwrap();
        m.vm.put(p + 40, 1).unwrap();
        assert_eq!(m.network(54, [fd, 6, 1, p + 40, 4, 0]), Ok(0));
        assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(115));
        assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(114));
        let source = m.events.local_endpoint(fd as i32).unwrap();
        assert_eq!(m.events.local_ready(fd as i32, source), Some(0));
        let server = NET.with_borrow_mut(|n| {
            n.tcp_pump();
            n.tcp_accept(listener).unwrap()
        });
        assert_eq!(m.events.local_ready(fd as i32, source), Some(OUT));
        assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(106));
        m.vm.put(p + 40, 16).unwrap();
        assert_eq!(m.network(52, [fd, p + 64, p + 40, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(p + 64, 16).unwrap(), m.vm.read(p, 16).unwrap());
        assert_eq!(m.network(51, [fd, p + 64, p + 40, 0, 0, 0]), Ok(0));
        let duplicate = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.events.local_ready(fd as i32, source), None);
        assert_eq!(m.events.local_ready(duplicate as i32, source), Some(OUT));
        m.vm.write(p + 128, b"request").unwrap();
        assert_eq!(m.network(44, [duplicate, p + 128, 7, 0x4000, 0, 0]), Ok(7));
        assert_eq!(m.network(48, [duplicate, 1, 0, 0, 0, 0]), Ok(0));
        NET.with_borrow_mut(|n| {
            n.tcp_pump();
            assert_eq!(n.tcp_take_rx(server), b"request");
            assert_eq!(n.tcp_eof(server), Some(true));
            assert!(n.tcp_send(server, b"answer"));
            n.tcp_close(server);
            n.tcp_pump();
        });
        // Invalid memory, MSG_PEEK and a second read all precede EOF.
        assert_eq!(m.network(45, [duplicate, 0, 10, 0, 0, 0]), Err(14));
        assert_eq!(m.network(45, [duplicate, p + 128, 10, 2, 0, 0]), Ok(6));
        assert_eq!(m.network(45, [duplicate, p + 128, 10, 0, 0, 0]), Ok(6));
        assert_eq!(m.vm.read(p + 128, 6).unwrap(), b"answer");
        assert_eq!(m.network(45, [duplicate, p + 128, 10, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(3, [duplicate, 0, 0, 0, 0, 0]), Ok(0));
        EVENTS.with_borrow(|e| {
            assert_eq!(
                &e[..],
                [
                    Event::Started,
                    Event::Connected,
                    Event::Sent(7),
                    Event::Received(6)
                ]
            )
        });
    }

    #[test]
    fn blocking_connect_waits_in_the_guest_scheduler_and_preserves_flags() {
        let mut fs = Store::new();
        let (mut m, p) = task(&mut fs);
        let listener = NET.with_borrow_mut(|n| n.tcp_listen(8080));
        let fd = m.network(41, [2, 1, 0, 0, 0, 0]).unwrap();
        let args = [fd, p, 16, 0, 0, 0];
        assert_eq!(m.network(42, args), Err(11));
        assert!(m.defer_local_io(42, args));
        let server = NET.with_borrow_mut(|n| {
            n.tcp_pump();
            n.tcp_accept(listener).unwrap()
        });
        assert_eq!(m.network(42, args), Ok(0));
        let read = [fd, p + 80, 2, 0x40, 0, 0];
        assert_eq!(m.network(45, read), Err(11));
        assert!(!m.defer_local_io(45, read));
        assert!(m.defer_local_io(0, [fd, p + 80, 2, 0, 0, 0]));
        NET.with_borrow_mut(|n| {
            assert!(n.tcp_send(server, b"ok"));
            n.tcp_pump();
        });
        assert_eq!(m.files(0, [fd, p + 80, 2, 0, 0, 0]), Ok(2));
        assert_eq!(m.vm.read(p + 80, 2).unwrap(), b"ok");
        drop(m);
        NET.with_borrow_mut(|n| {
            n.tcp_tick(100);
            n.tcp_pump();
            assert_eq!(n.tcp_eof(server), Some(true));
        });
    }

    #[test]
    fn destination_denial_happens_before_syn_and_cannot_open_a_listener() {
        let mut fs = Store::new();
        let (mut m, p) = task(&mut fs);
        let fd = m.network(41, [2, 0x801, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.network(41, [2, 2, 0, 0, 0, 0]), Err(97));
        assert_eq!(m.network(41, [10, 3, 0, 0, 0, 0]), Err(97));
        assert_eq!(m.network(49, [fd, p, 16, 0, 0, 0]), Err(13));
        assert_eq!(m.network(50, [fd, 10, 0, 0, 0, 0]), Err(13));
        m.vm.write(p + 2, &[0, 80]).unwrap();
        assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(13));
        m.vm.write(p + 4, &[224, 1, 2, 3]).unwrap();
        assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(13));
        assert_eq!(m.network(41, [16, 3, 0, 0, 0, 0]), Err(97));
        let _ = m.files(16, [fd, 0x8912, p, 0, 0, 0]);
        let stats = m.metrics.as_ref().unwrap().ip;
        assert_eq!(stats.streams, 1);
        assert_eq!(stats.datagrams, 1);
        assert_eq!(stats.netlink, 1);
        assert_eq!(stats.interfaces, 1);
        assert_eq!(stats.connect, 2);
        assert_eq!(stats.connect_error, 13);
        assert_eq!(stats.bind_errors, 1);
        NET.with_borrow(|n| assert!(n.tcp.is_empty()));
        EVENTS.with_borrow(|e| assert_eq!(&e[..], [Event::Denied]));
    }

    #[test]
    fn connection_failure_survives_efault_and_so_error_drains_it_once() {
        let mut fs = Store::new();
        let (mut m, p) = task(&mut fs);
        let listener = NET.with_borrow_mut(|n| n.tcp_listen(8080));
        let fd = m.network(41, [2, 0x801, 6, 0, 0, 0]).unwrap();
        assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(115));
        let source = m.events.local_endpoint(fd as i32).unwrap();
        // The peer resets before poll observes a successful handshake.
        NET.with_borrow_mut(|n| {
            n.tcp_pump();
            let server = n.tcp_accept(listener).unwrap();
            assert!(n.tcp_abort(server));
            n.tcp_pump();
        });
        assert_eq!(
            m.events.local_ready(fd as i32, source),
            Some(HUP | OUT | ERR)
        );
        m.vm.put(p + 40, 4).unwrap();
        assert_eq!(m.network(55, [fd, 1, 4, 0, p + 40, 0]), Err(14));
        assert_eq!(
            m.events.local_ready(fd as i32, source),
            Some(HUP | OUT | ERR)
        );
        for value in [111u32, 0] {
            assert_eq!(m.network(55, [fd, 1, 4, p + 64, p + 40, 0]), Ok(0));
            assert_eq!(m.vm.read(p + 64, 4).unwrap(), value.to_le_bytes());
            assert_eq!(m.events.local_ready(fd as i32, source), Some(HUP | OUT));
        }
    }

    #[test]
    fn ipv6_peer_address_survives_partial_reads_and_truncated_sockaddr() {
        let mut fs = Store::new();
        let (mut m, p) = task(&mut fs);
        m.vm.write(p, &[10, 0, 0x1f, 0x90, 0, 0, 0, 0]).unwrap();
        m.vm.write(p + 23, &[1]).unwrap();
        let local = core::net::Ipv6Addr::LOCALHOST;
        let listener = NET.with_borrow_mut(|n| n.tcp6_listen_at(local, 8080).unwrap());
        let fd = m.network(41, [10, 0x801, 6, 0, 0, 0]).unwrap();
        assert_eq!(m.network(42, [fd, p, 28, 0, 0, 0]), Err(115));
        NET.with_borrow_mut(|n| {
            n.tcp_pump();
            let server = n.tcp_accept(listener).unwrap();
            assert!(n.tcp_send(server, b"IPv6"));
            n.tcp_pump();
        });
        m.vm.put(p + 40, 4).unwrap();
        m.vm.write(p + 68, b"keep").unwrap();
        assert_eq!(m.network(45, [fd, p + 128, 1, 0, p + 64, p + 40]), Ok(1));
        assert_eq!(m.vm.read(p + 64, 8).unwrap(), b"\x0a\0\x1f\x90keep");
        assert_eq!(m.vm.read(p + 40, 4).unwrap(), 28u32.to_le_bytes());
        assert_eq!(m.network(45, [fd, p + 129, 10, 0, p + 64, p + 40]), Ok(3));
        assert_eq!(m.vm.read(p + 64, 28).unwrap(), m.vm.read(p, 28).unwrap());
        assert_eq!(m.vm.read(p + 128, 4).unwrap(), b"IPv6");
        assert_eq!(m.network(45, [fd, p + 128, 4, 0, 0, 0]), Err(11));
    }

    #[test]
    fn stream_options_are_applied_before_connect_and_shared_by_dup() {
        let mut fs = Store::new();
        let (mut m, p) = task(&mut fs);
        let listener = NET.with_borrow_mut(|n| n.tcp_listen(8080));
        let fd = m.network(41, [2, 0x801, 6, 0, 0, 0]).unwrap();
        let duplicate = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        for (level, key, initial, reported) in [
            (1, 7, 3000, 6000u32),
            (1, 8, 0, 2304),
            (1, 9, 1, 1),
            (6, 4, 17, 17),
            (6, 5, 3, 3),
            (6, 6, 2, 2),
            (6, 1, 1, 1),
        ] {
            m.vm.put(p + 48, initial).unwrap();
            assert_eq!(m.network(54, [fd, level, key, p + 48, 4, 0]), Ok(0));
            m.vm.put(p + 40, 4).unwrap();
            assert_eq!(
                m.network(55, [duplicate, level, key, p + 48, p + 40, 0]),
                Ok(0)
            );
            assert_eq!(m.vm.read(p + 48, 4).unwrap(), reported.to_le_bytes());
        }
        // An invalid update leaves the last accepted value intact.
        for (key, value) in [(4, 0), (5, 32768), (6, 128)] {
            m.vm.put(p + 48, value).unwrap();
            assert_eq!(m.network(54, [duplicate, 6, key, p + 48, 4, 0]), Err(22));
        }
        assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(115));
        let server = NET.with_borrow_mut(|n| {
            n.tcp_pump();
            n.tcp_accept(listener).unwrap()
        });
        assert_eq!(m.network(55, [fd, 6, 6, p + 48, p + 40, 0]), Ok(0));
        assert_eq!(m.vm.read(p + 48, 4).unwrap(), 2u32.to_le_bytes());
        m.vm.put(p + 48, u32::MAX.into()).unwrap();
        assert_eq!(m.network(54, [fd, 1, 7, p + 48, 4, 0]), Ok(0));
        assert_eq!(m.network(55, [duplicate, 1, 7, p + 48, p + 40, 0]), Ok(0));
        assert_eq!(m.vm.read(p + 48, 4).unwrap(), 65535u32.to_le_bytes());
        m.vm.put(p + 48, 0).unwrap();
        assert_eq!(m.network(54, [duplicate, 1, 9, p + 48, 4, 0]), Ok(0));
        assert_eq!(m.network(54, [duplicate, 6, 1, p + 48, 4, 0]), Ok(0));
        assert_eq!(m.network(54, [duplicate, 41, 26, p + 48, 4, 0]), Err(92));
        let stats = &m.metrics.as_ref().unwrap().ip;
        assert_eq!(stats.option_errors, 4);
        assert!(stats.rejected[0].setting);
        assert_eq!(stats.rejected[0].name, 4);
        assert_eq!(stats.rejected[0].errno, 22);
        // Warm up the sender so that the receive window, not congestion
        // control, becomes the effective limit. The limit set before
        // connect must affect the first data exchange.
        NET.with_borrow_mut(|n| {
            assert_eq!(n.tcp_send_space(server), 2048);
            for _ in 0..4 {
                assert!(n.tcp_send(server, &[0x78; 512]));
            }
            n.tcp_pump();
            assert_eq!(n.tcp_send_space(server), 2304 - 2048);
        });
        // Re-announcing the receive window does not lose queued data.
        m.vm.put(p + 48, 1500).unwrap();
        assert_eq!(m.network(54, [duplicate, 1, 8, p + 48, 4, 0]), Ok(0));
        NET.with_borrow_mut(|n| {
            n.tcp_pump();
            assert_eq!(n.tcp_send_space(server), 3000 - 2048);
        });
        assert_eq!(m.network(45, [fd, p + 128, 3000, 0, 0, 0]), Ok(2048));
        assert_eq!(m.vm.read(p + 128, 2048).unwrap(), [0x78; 2048]);
        NET.with_borrow_mut(|n| {
            n.tcp_pump();
            assert_eq!(n.tcp_send_space(server), 3000);
        });
    }

    #[test]
    fn ipv4_mapped_ipv6_uses_ipv4_policy_and_preserves_the_original_socket_family() {
        let mut fs = Store::new();
        let (mut m, p) = task(&mut fs);
        let listener = NET.with_borrow_mut(|n| n.tcp_listen(8080));
        let fd = m.network(41, [10, 0x801, 6, 0, 0, 0]).unwrap();
        let mapped = core::net::Ipv4Addr::LOCALHOST.to_ipv6_mapped().octets();
        m.vm.write(p, &[10, 0, 0x1f, 0x90, 0, 0, 0, 0]).unwrap();
        m.vm.write(p + 8, &mapped).unwrap();
        m.vm.put(p + 40, 1).unwrap();
        assert_eq!(m.network(54, [fd, 41, 26, p + 40, 4, 0]), Ok(0));
        assert_eq!(m.network(42, [fd, p, 28, 0, 0, 0]), Err(101));
        m.vm.put(p + 40, 0).unwrap();
        assert_eq!(m.network(54, [fd, 41, 26, p + 40, 4, 0]), Ok(0));
        // Mapped addresses cannot avoid the grant, including the port check.
        m.vm.write(p + 2, &[0, 80]).unwrap();
        assert_eq!(m.network(42, [fd, p, 28, 0, 0, 0]), Err(13));
        m.vm.write(p + 2, &[0x1f, 0x90]).unwrap();
        assert_eq!(m.network(42, [fd, p, 28, 0, 0, 0]), Err(115));
        assert_eq!(m.network(54, [fd, 41, 26, p + 40, 4, 0]), Err(22));
        NET.with_borrow_mut(|n| {
            n.tcp_pump();
            n.tcp_accept(listener).unwrap()
        });
        m.vm.put(p + 40, 28).unwrap();
        assert_eq!(m.network(52, [fd, p + 64, p + 40, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(p + 64, 28).unwrap(), m.vm.read(p, 28).unwrap());
        assert_eq!(m.network(51, [fd, p + 64, p + 40, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(p + 64, 2).unwrap(), [10, 0]);
        assert_eq!(m.vm.read(p + 72, 16).unwrap(), mapped);
    }

    #[test]
    fn inline_urgent_data_is_visible_to_normal_reads_and_dup_can_turn_it_off() {
        let mut fs = Store::new();
        let (mut m, p) = task(&mut fs);
        let listener = NET.with_borrow_mut(|n| n.tcp_listen(8080));
        let fd = m.network(41, [2, 0x801, 6, 0, 0, 0]).unwrap();
        let duplicate = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        m.vm.put(p + 48, 1).unwrap();
        assert_eq!(m.network(54, [fd, 1, 10, p + 48, 4, 0]), Ok(0));
        assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(115));
        let server = NET.with_borrow_mut(|n| {
            n.tcp_pump();
            let server = n.tcp_accept(listener).unwrap();
            assert!(n.tcp_send_flags(server, b"abc!", true));
            n.tcp_pump();
            server
        });
        let source = m.events.local_endpoint(fd as i32).unwrap();
        assert_eq!(m.events.local_ready(fd as i32, source), Some(IN | OUT | 2));
        let read = [fd, p + 128, 12, 0, 0, 0];
        assert_eq!(m.network(45, read), Ok(3));
        assert_eq!(m.vm.read(p + 128, 3).unwrap(), b"abc");
        assert_eq!(m.network(45, [duplicate, p + 128, 12, 2, 0, 0]), Ok(1));
        assert_eq!(m.vm.read(p + 128, 1).unwrap(), b"!");
        assert_eq!(m.events.local_ready(fd as i32, source), Some(IN | OUT | 2));
        assert_eq!(m.network(45, read), Ok(1));
        assert_eq!(m.vm.read(p + 128, 1).unwrap(), b"!");
        assert_eq!(m.events.local_ready(fd as i32, source), Some(OUT));
        m.vm.put(p + 40, 4).unwrap();
        m.vm.put(p + 48, 0).unwrap();
        assert_eq!(m.network(55, [duplicate, 1, 10, p + 48, p + 40, 0]), Ok(0));
        assert_eq!(m.vm.read(p + 48, 4).unwrap(), 1u32.to_le_bytes());
        m.vm.put(p + 48, 0).unwrap();
        assert_eq!(m.network(54, [duplicate, 1, 10, p + 48, 4, 0]), Ok(0));
        NET.with_borrow_mut(|n| {
            assert!(n.tcp_send_flags(server, b"?", true));
            n.tcp_pump();
        });
        assert_eq!(m.events.local_ready(fd as i32, source), Some(OUT | 2));
        assert_eq!(m.network(45, read), Err(11));
        assert_eq!(m.metrics.as_ref().unwrap().ip.option_errors, 0);
    }
}
