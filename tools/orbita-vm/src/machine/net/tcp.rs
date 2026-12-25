//! The guest TCP state machine terminates on the private link. The host
//! side uses one nonblocking stream per connection. Partial reads/writes
//! progress only by the byte count actually accepted by the other endpoint.
use super::{DEPTH, Flow, MTU, Packet, ROUTER, wire::tcp_frame};
use smoltcp::{
    iface::{Config, Interface, SocketHandle, SocketSet},
    phy::{self, Device, DeviceCapabilities, Medium},
    socket::tcp::{Socket, SocketBuffer, State},
    time::{Duration as Interval, Instant as Timestamp},
    wire::{HardwareAddress, IpCidr, IpListenEndpoint},
};
use std::{
    collections::{HashMap, VecDeque},
    hash::{BuildHasher, RandomState},
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    time::{Duration, Instant},
};

pub(super) const MAX_TCP: usize = 64;
const FLIGHT: usize = 64 * 1024;

struct Tx<'a>(&'a mut VecDeque<Packet>);
struct Rx<'a>(&'a [u8]);

impl phy::TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut packet = tcp_frame(len);
        let result = f(&mut packet[14..]);
        self.0.push_back(packet);
        result
    }
}
impl phy::RxToken for Rx<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(self.0)
    }
}

struct PrivateLink<'a> {
    incoming: Option<&'a [u8]>,
    outgoing: &'a mut VecDeque<Packet>,
}
impl Device for PrivateLink<'_> {
    type RxToken<'a>
        = Rx<'a>
    where
        Self: 'a;
    type TxToken<'a>
        = Tx<'a>
    where
        Self: 'a;
    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = MTU;
        caps
    }
    fn receive(&mut self, _: Timestamp) -> Option<(Rx<'_>, Tx<'_>)> {
        if self.outgoing.len() >= DEPTH {
            return None;
        }
        Some((Rx(self.incoming.take()?), Tx(self.outgoing)))
    }
    fn transmit(&mut self, _: Timestamp) -> Option<Tx<'_>> {
        (self.outgoing.len() < DEPTH).then_some(Tx(self.outgoing))
    }
}

struct Bridge {
    handle: SocketHandle,
    host: TcpStream,
    sent_fin: bool,
    guest_fin: bool,
    activity: Instant,
}

fn transferred(result: io::Result<usize>) -> (usize, io::Result<usize>) {
    (result.as_ref().copied().unwrap_or(0), result)
}

fn busy(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

impl Bridge {
    fn pump(&mut self, guest: &mut Socket<'_>) -> bool {
        if matches!(guest.state(), State::Listen | State::SynReceived) {
            return false;
        }
        let mut progress = false;
        // Bound per-connection work so a video download cannot starve UI fetches.
        for _ in 0..4 {
            if !guest.can_recv() {
                break;
            }
            match guest.recv(|bytes| transferred(self.host.write(bytes))) {
                Ok(Err(e)) if busy(&e) => break,
                Ok(Ok(n)) if n > 0 => progress = true,
                _ => {
                    guest.abort();
                    return progress;
                }
            }
        }
        if !self.guest_fin && !guest.may_recv() {
            self.guest_fin = true;
            let _ = self.host.shutdown(Shutdown::Write);
        }
        for _ in 0..4 {
            if self.sent_fin || !guest.can_send() {
                break;
            }
            match guest.send(|bytes| transferred(self.host.read(bytes))) {
                Ok(Err(e)) if busy(&e) => break,
                Ok(Ok(0)) => {
                    guest.close();
                    self.sent_fin = true;
                    progress = true;
                    break;
                }
                Ok(Ok(_)) => progress = true,
                _ => {
                    guest.abort();
                    return progress;
                }
            }
        }
        if progress {
            self.activity = Instant::now();
        }
        progress
    }
}

pub(super) struct Router {
    iface: Interface,
    sockets: SocketSet<'static>,
    connections: HashMap<Flow, Bridge>,
    epoch: Instant,
}

impl Router {
    pub(super) fn new() -> Self {
        let mut config = Config::new(HardwareAddress::Ip);
        config.random_seed = RandomState::new().hash_one(ROUTER);
        let mut iface = Interface::new(
            config,
            &mut PrivateLink {
                incoming: None,
                outgoing: &mut VecDeque::new(),
            },
            Timestamp::from_millis(0),
        );
        iface.update_ip_addrs(|ips| {
            ips.push(IpCidr::new(ROUTER.into(), 24))
                .expect("one interface")
        });
        iface
            .routes_mut()
            .add_default_ipv4_route(ROUTER)
            .expect("one route");
        iface.set_any_ip(true);
        Self {
            iface,
            sockets: SocketSet::new(Vec::new()),
            connections: HashMap::new(),
            epoch: Instant::now(),
        }
    }
    pub(super) fn len(&self) -> usize {
        self.connections.len()
    }
    pub(super) fn contains(&self, key: &Flow) -> bool {
        self.connections.contains_key(key)
    }
    fn clock(&self) -> Timestamp {
        Timestamp::from_micros(self.epoch.elapsed().as_micros() as i64)
    }
    pub(super) fn incoming(&mut self, packet: &[u8], out: &mut VecDeque<Packet>) {
        let mut link = PrivateLink {
            incoming: Some(packet),
            outgoing: out,
        };
        self.iface
            .poll_ingress_single(self.clock(), &mut link, &mut self.sockets);
    }

    /// Do not acknowledge the SYN to the guest until the host connection
    /// succeeds. On failure the stack itself sends a correctly sequenced RST.
    pub(super) fn connected(
        &mut self,
        key: Flow,
        syn: &[u8],
        host: io::Result<TcpStream>,
        out: &mut VecDeque<Packet>,
    ) {
        if out.len() >= DEPTH || self.contains(&key) {
            return;
        }
        let mut handle = None;
        if let Ok(host) = host
            && self.len() < MAX_TCP
            && host.set_nonblocking(true).is_ok()
        {
            let _ = host.set_nodelay(true);
            let mut socket = Socket::new(
                SocketBuffer::new(vec![0; FLIGHT]),
                SocketBuffer::new(vec![0; FLIGHT]),
            );
            socket.set_ack_delay(None);
            socket.set_nagle_enabled(false);
            socket.set_timeout(Some(Interval::from_secs(90)));
            let dest = key.destination;
            if socket
                .listen(IpListenEndpoint {
                    addr: Some((*dest.ip()).into()),
                    port: dest.port(),
                })
                .is_ok()
            {
                let h = self.sockets.add(socket);
                self.connections.insert(
                    key,
                    Bridge {
                        handle: h,
                        host,
                        sent_fin: false,
                        guest_fin: false,
                        activity: Instant::now(),
                    },
                );
                handle = Some(h);
            }
        }
        self.incoming(syn, out);
        if let Some(h) = handle
            && !matches!(
                self.sockets.get::<Socket>(h).state(),
                State::SynReceived | State::Established
            )
        {
            self.connections.remove(&key);
            self.sockets.remove(h);
        }
    }

    pub(super) fn tick(&mut self, out: &mut VecDeque<Packet>) -> bool {
        let mut progress = false;
        for entry in self.connections.values_mut() {
            let socket = self.sockets.get_mut::<Socket>(entry.handle);
            if entry.activity.elapsed() > Duration::from_secs(90) {
                socket.abort();
            } else {
                progress |= entry.pump(socket);
            }
        }
        let mut link = PrivateLink {
            incoming: None,
            outgoing: out,
        };
        self.iface
            .poll_egress(self.clock(), &mut link, &mut self.sockets);
        self.connections.retain(|_, entry| {
            let socket = self.sockets.get::<Socket>(entry.handle);
            if matches!(socket.state(), State::Closed | State::TimeWait) {
                self.sockets.remove(entry.handle);
                false
            } else {
                true
            }
        });
        progress
    }
}
