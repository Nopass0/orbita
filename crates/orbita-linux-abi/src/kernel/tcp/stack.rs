//! Direct access to the Orbita stack. The kernel supplies a synchronous
//! borrow valid only during the stopped process's scheduler slice.
use super::{Ready, Result, Setting, Stream};
use alloc::boxed::Box;
use core::{marker::PhantomData, net::SocketAddr};
use orbita_net::{
    NetworkStack,
    stack::{ConnectError, PrivateTcp},
    tcp_state::TcpState,
};

/// Access to the live network owner or to an isolated loopback test stack.
pub trait Access: 'static {
    /// Reject requests outside the owning task. The stack cannot be retained
    /// by the handler and must not be borrowed recursively.
    fn apply<T>(op: impl FnOnce(&mut NetworkStack) -> Result<T>) -> Result<T>;

    /// Mandatory per-destination policy, checked before allocating any slot.
    fn allow(net: &NetworkStack, remote: SocketAddr) -> bool;

    /// Optional per-application totals. No addresses or payload are exposed.
    fn count(_event: Event) {}
}

/// Network diagnostics. Data bytes exclude retransmissions and MSG_PEEK.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// A valid route accepted a new request.
    Started,
    /// SYN-ACK observed for the first time.
    Connected,
    /// Bytes consumed by the application.
    Received(usize),
    /// Bytes queued for transmission.
    Sent(usize),
    /// Destination policy denied the request.
    Denied,
}

struct Connection<A> {
    lease: PrivateTcp,
    established: bool,
    owner: PhantomData<A>,
}

/// Create one private socket and immediately return to the application.
pub fn connect<A: Access>(peer: SocketAddr) -> Result<(SocketAddr, Box<dyn Stream>)> {
    let (lease, local) = A::apply(|net| {
        if !A::allow(net, peer) {
            return Err(13);
        }
        net.connect_private_tcp(peer).map_err(|why| match why {
            ConnectError::Invalid => 22,
            ConnectError::NoRoute => 101,
            ConnectError::Full => 24,
        })
    })
    .inspect_err(|&err| {
        if err == 13 {
            A::count(Event::Denied)
        }
    })?;
    A::count(Event::Started);
    let stream = Connection::<A> {
        lease,
        established: false,
        owner: PhantomData,
    };
    Ok((local, Box::new(stream)))
}

impl<A: Access> Connection<A> {
    fn apply<T>(&self, action: impl FnOnce(&mut NetworkStack, usize) -> Result<T>) -> Result<T> {
        A::apply(|net| {
            let id = self.lease.endpoint(net).ok_or(104)?;
            if net.tcp_timed_out(id) {
                return Err(110);
            }
            if net.tcp_reset(id) {
                return Err(if self.established { 104 } else { 111 });
            }
            action(net, id)
        })
    }
}

impl<A: Access> Stream for Connection<A> {
    fn ready(&mut self) -> Result<Ready> {
        let ready = self.apply(|net, id| match net.tcp_state(id) {
            TcpState::SynSent | TcpState::SynReceived => Ok(Ready::default()),
            TcpState::Closed if !self.established => Err(111),
            TcpState::Closed => Ok(Ready {
                connected: true,
                readable: true,
                eof: true,
                ..Ready::default()
            }),
            _ => {
                let state = net.tcp_readiness(id).ok_or(107)?;
                Ok(Ready {
                    connected: true,
                    readable: state.readable,
                    writable: state.writable,
                    eof: state.hangup,
                    priority: state.priority,
                })
            }
        })?;
        if ready.connected && !self.established {
            self.established = true;
            A::count(Event::Connected);
        }
        Ok(ready)
    }

    fn read(&mut self, data: &mut [u8], peek: bool) -> Result<usize> {
        let n = self.apply(|net, id| {
            let n = if peek {
                net.tcp_peek(id, data)
            } else {
                net.tcp_read(id, data)
            };
            if n == 0 && !data.is_empty() && net.tcp_eof(id) != Some(true) {
                return Err(11);
            }
            Ok(n)
        })?;
        if !peek && n != 0 {
            A::count(Event::Received(n));
        }
        Ok(n)
    }

    fn write(&mut self, data: &[u8]) -> Result<usize> {
        let n = self.apply(|net, id| {
            if !net.tcp_state(id).can_send_data() {
                return Err(32);
            }
            let mut n = 0;
            // Keep the syscall bounded even for megabyte writes. Orbita
            // packetizes at most 512 bytes per segment on the send path.
            for _ in 0..32 {
                let left = (data.len() - n).min(net.tcp_send_space(id)).min(512);
                if left == 0 || !net.tcp_send(id, &data[n..n + left]) {
                    break;
                }
                n += left;
            }
            if n == 0 && !data.is_empty() {
                return Err(11);
            }
            Ok(n)
        })?;
        if n != 0 {
            A::count(Event::Sent(n));
        }
        Ok(n)
    }

    fn shutdown(&mut self, read: bool, write: bool) -> Result<()> {
        self.apply(|net, id| net.tcp_shutdown(id, read, write).then_some(()).ok_or(107))
    }

    fn configure(&mut self, setting: Setting) -> Result<()> {
        self.apply(|net, id| {
            let set = match setting {
                Setting::SendLimit(bytes) => net.tcp_set_send_limit(id, bytes as usize),
                Setting::ReceiveLimit(bytes) => net.tcp_receive_limit(id, bytes),
                Setting::Inline(enabled) => net.tcp_inline(id, enabled),
                Setting::Keepalive {
                    idle,
                    interval,
                    count,
                } => net.tcp_keepalive(id, idle, interval, count),
            };
            set.then_some(()).ok_or(22)
        })
    }

    fn nodelay(&mut self, value: bool) -> Result<()> {
        self.apply(|net, id| net.tcp_nodelay(id, value).then_some(()).ok_or(107))
    }
}
