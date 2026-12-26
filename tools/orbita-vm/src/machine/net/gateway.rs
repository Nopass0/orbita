//! Socket I/O belongs to the gateway thread. Dialling and resolver calls use
//! separate bounded pools so an unreachable peer cannot hold up DHCP or DNS.
use super::{
    DEPTH, DNS, Flow, MTU, Packet,
    dns::Question,
    tcp::{MAX_TCP, Router},
    wire::{self, Input},
};
use std::{
    collections::{HashMap, VecDeque},
    io,
    net::{Ipv4Addr, SocketAddrV4, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

const MAX_UDP: usize = 64;
const MAX_LOOKUPS: usize = 16;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const UDP_IDLE: Duration = Duration::from_secs(30);

struct Request {
    id: u64,
    syn: Packet,
    created: Instant,
}

enum Answer {
    Connected(Flow, u64, io::Result<TcpStream>),
    Resolved(Flow, Vec<u8>),
}

struct Datagram {
    socket: UdpSocket,
    last: Instant,
}

/// The worker may still be in a system call during VM shutdown. Dropping
/// the reply channel lets it exit after that call, without doing queued work.
fn pool<T: Send + 'static>(
    name: &str,
    size: usize,
    depth: usize,
    replies: &SyncSender<Answer>,
    run: fn(T) -> Answer,
) -> io::Result<SyncSender<T>> {
    let (send, receive) = mpsc::sync_channel(depth);
    let shared = Arc::new(Mutex::new(receive));
    for i in 0..size {
        let queue = shared.clone();
        let sender = replies.clone();
        thread::Builder::new()
            .name(format!("orbita-{name}-{i}"))
            .spawn(move || {
                loop {
                    let task = {
                        let Ok(lock) = queue.lock() else { break };
                        let Ok(task) = lock.recv() else { break };
                        task
                    };
                    if sender.send(run(task)).is_err() {
                        break;
                    }
                }
            })?;
    }
    Ok(send)
}

pub(super) struct Gateway {
    host_loopback: bool,
    pub(super) totals: super::Totals,
    tcp: Router,
    pending: HashMap<Flow, Request>,
    serial: u64,
    udp: HashMap<Flow, Datagram>,
    out: VecDeque<Packet>,
    dial: SyncSender<(Flow, u64, SocketAddrV4)>,
    resolve: SyncSender<(Flow, Question, bool)>,
    replies: Receiver<Answer>,
    jobs: usize,
    lookups: usize,
}

impl Gateway {
    pub(super) fn new(host_loopback: bool) -> io::Result<Self> {
        let (sender, replies) = mpsc::sync_channel(MAX_TCP + MAX_LOOKUPS);
        let resolve = pool(
            "dns",
            2,
            MAX_LOOKUPS,
            &sender,
            |(key, q, enabled): (_, Question, _)| Answer::Resolved(key, q.answer(enabled)),
        )?;
        let dial = pool(
            "dial",
            4,
            MAX_TCP,
            &sender,
            |(key, id, address): (_, _, SocketAddrV4)| {
                Answer::Connected(
                    key,
                    id,
                    TcpStream::connect_timeout(&address.into(), CONNECT_TIMEOUT),
                )
            },
        )?;
        Ok(Self {
            host_loopback,
            totals: super::Totals::default(),
            tcp: Router::new(),
            pending: HashMap::new(),
            serial: 0,
            udp: HashMap::new(),
            out: VecDeque::new(),
            dial,
            resolve,
            replies,
            jobs: 0,
            lookups: 0,
        })
    }

    pub(super) fn handle(&mut self, packet: Packet) {
        if self.out.len() >= DEPTH {
            return;
        }
        match wire::decode(&packet) {
            Some(Input::Reply(p)) => self.out.push_back(p),
            Some(Input::Udp(key, data)) => self.datagram(key, data),
            Some(Input::Tcp(key, syn, raw)) => {
                if self.tcp.contains(&key) {
                    self.tcp.incoming(raw, &mut self.out);
                } else if !syn {
                    self.pending.remove(&key);
                    self.tcp.incoming(raw, &mut self.out);
                } else if !self.pending.contains_key(&key) && !self.connect(key, raw) {
                    // A refused or disallowed destination gets a real TCP reset.
                    self.tcp.incoming(raw, &mut self.out);
                }
            }
            Some(Input::Control(raw)) => self.tcp.incoming(raw, &mut self.out),
            None => {}
        }
    }

    fn connect(&mut self, key: Flow, raw: &[u8]) -> bool {
        let Some(addr) = key.remote(self.host_loopback) else {
            self.totals.tcp_blocked = self.totals.tcp_blocked.saturating_add(1);
            return false;
        };
        if self.tcp.len() + self.pending.len() >= MAX_TCP || self.jobs - self.lookups >= MAX_TCP {
            return false;
        }
        self.serial = self.serial.wrapping_add(1);
        if self.dial.try_send((key, self.serial, addr)).is_err() {
            return false;
        }
        self.pending.insert(
            key,
            Request {
                id: self.serial,
                syn: raw.to_vec(),
                created: Instant::now(),
            },
        );
        self.jobs += 1;
        true
    }

    fn datagram(&mut self, key: Flow, data: &[u8]) {
        if key.destination == SocketAddrV4::new(DNS, 53) {
            if self.lookups < MAX_LOOKUPS
                && let Some(q) = Question::parse(data)
                && self.resolve.try_send((key, q, self.host_loopback)).is_ok()
            {
                self.jobs += 1;
                self.lookups += 1;
            }
            return;
        }
        let Some(addr) = key.remote(self.host_loopback) else {
            return;
        };
        let count = self.udp.len();
        let peer = match self.udp.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                if count >= MAX_UDP {
                    return;
                }
                let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else {
                    return;
                };
                if socket.set_nonblocking(true).is_err() || socket.connect(addr).is_err() {
                    return;
                }
                e.insert(Datagram {
                    socket,
                    last: Instant::now(),
                })
            }
        };
        if peer.socket.send(data).is_ok() {
            peer.last = Instant::now();
        }
    }

    fn receive_datagrams(&mut self) {
        let mut bytes = [0; MTU - 28 + 1];
        self.udp.retain(|&key, peer| {
            for _ in 0..8 {
                if self.out.len() >= DEPTH {
                    break;
                }
                match peer.socket.recv(&mut bytes) {
                    Ok(n) if n < bytes.len() => {
                        self.out.push_back(wire::udp(key, &bytes[..n]));
                        peer.last = Instant::now();
                    }
                    Ok(_) => continue, // Never deliver a truncated datagram.
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) =>
                    {
                        break;
                    }
                    Err(_) => return false,
                }
            }
            peer.last.elapsed() < UDP_IDLE
        });
    }

    fn completions(&mut self) {
        while self.out.len() < DEPTH
            && let Ok(answer) = self.replies.try_recv()
        {
            self.jobs -= 1;
            match answer {
                Answer::Resolved(key, data) => {
                    self.lookups -= 1;
                    self.totals.dns(&data);
                    self.out.push_back(wire::udp(key, &data));
                }
                Answer::Connected(key, id, result) => {
                    if self.pending.get(&key).is_some_and(|req| req.id == id) {
                        let req = self
                            .pending
                            .remove(&key)
                            .expect("checked pending connection");
                        if result.is_ok() {
                            self.totals.tcp_connected = self.totals.tcp_connected.saturating_add(1);
                        } else {
                            self.totals.tcp_failed = self.totals.tcp_failed.saturating_add(1);
                        }
                        self.tcp.connected(key, &req.syn, result, &mut self.out);
                    }
                }
            }
        }
        let before = self.pending.len();
        self.pending.retain(|_, request| {
            request.created.elapsed() < CONNECT_TIMEOUT + Duration::from_secs(1)
        });
        // A late completion has no matching request and cannot be counted twice.
        let expired = before - self.pending.len();
        self.totals.tcp_failed = self.totals.tcp_failed.saturating_add(expired as u64);
    }

    fn flush(&mut self, sink: &SyncSender<Packet>) {
        while let Some(data) = self.out.pop_front() {
            match sink.try_send(data) {
                Ok(()) => {}
                Err(TrySendError::Full(data)) => {
                    self.out.push_front(data);
                    break;
                }
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
    }

    pub(super) fn tick(&mut self, sink: &SyncSender<Packet>) -> Duration {
        self.flush(sink);
        self.completions();
        self.receive_datagrams();
        let active = self.tcp.tick(&mut self.out);
        self.flush(sink);
        if active || !self.out.is_empty() {
            Duration::from_millis(1)
        } else if self.jobs != 0 || self.tcp.len() != 0 || !self.udp.is_empty() {
            Duration::from_millis(4)
        } else {
            Duration::from_secs(30)
        }
    }
}
