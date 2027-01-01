//! AF_UNIX socket pairs for local IPC in one ELF process family.
//! The two directions have independent backpressure and shutdown state.
//! Queues own data, never the guest's raw pointers or the peer endpoint.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{
    Machine, Memory, Result,
    process::pids::{Actor, Scope},
    events::{ERR, HUP, IN, OUT, Passed},
};
use core::cell::RefCell;
use alloc::collections::{BTreeSet, VecDeque};
use alloc::rc::{Rc, Weak};

#[cfg(all(any(feature = "syscall-tail", feature = "input-profile", feature = "frame-turn", feature = "initial-paint"), not(feature = "tools")))]
pub(super) mod receipt;
#[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
pub(super) mod observed;

/// Capacity in bytes of each independent direction of a local socket pair.
pub(super) const MAX_QUEUED: usize = 256 * 1024;
const MAX_PACKETS: usize = 1024;
const MAX_RIGHTS: usize = 253;
const MAX_IN_FLIGHT: usize = 1024;
const STREAM: u64 = 1;
const DGRAM: u64 = 2;
const SEQPACKET: u64 = 5;

// Whether the credentials were collected is decided when the sender
// queues the message. SO_PASSCRED on the receiving end can change later.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sender {
    Process(Actor),
    Anonymous,
}

struct Packet {
    bytes: Vec<u8>,
    rights: Vec<Passed>,
    sender: Sender,
}

#[derive(Default)]
struct Received {
    size: usize,
    truncated: usize,
    rights: Vec<Passed>,
    sender: Option<Sender>,
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    closed: bool,
}

impl Received {
    fn closed() -> Self {
        Self {
            #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
            closed: true,
            ..Self::default()
        }
    }
}

#[derive(Default)]
struct Inbox {
    #[cfg(all(any(feature = "syscall-tail", feature = "input-profile", feature = "frame-turn", feature = "initial-paint"), not(feature = "tools")))]
    delivery: Option<Rc<core::cell::Cell<receipt::Cursor>>>,
    packets: VecDeque<Packet>,
    // Shared by both endpoint descriptions, their dup aliases and forked
    // peers. A new message wakes readers even when older data is unread.
    arrivals: u64,
    releases: u64,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    service: u8,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    was_registered: bool,
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    was_polled: bool,
    offset: usize,
    bytes: usize,
    in_flight: usize,
    read_closed: bool,
    writer_closed: bool,
    passcred: bool,
}

pub(super) struct Local {
    pub(super) kind: u64,
    creator: Actor,
    inbox: Rc<RefCell<Inbox>>,
    remote: Weak<RefCell<Inbox>>,
    write_closed: bool,
}

impl Local {
    #[cfg(test)]
    fn pair(kind: u64) -> Result<(Self, Self)> {
        Self::pair_for(kind, 1)
    }

    pub(super) fn pair_for(kind: u64, creator: impl Into<Actor>) -> Result<(Self, Self)> {
        let creator = creator.into();
        Self::connection(kind, creator, creator)
    }

    pub(super) fn connection(kind: u64, client: impl Into<Actor>, server: impl Into<Actor>) -> Result<(Self, Self)> {
        if !matches!(kind, STREAM | DGRAM | SEQPACKET) {
            return Err(94);
        }
        let left = Rc::new(RefCell::new(Inbox::default()));
        let right = Rc::new(RefCell::new(Inbox::default()));
        let a = Self {
            kind,
            creator: server.into(),
            inbox: left.clone(),
            remote: Rc::downgrade(&right),
            write_closed: false,
        };
        let b = Self {
            kind,
            creator: client.into(),
            inbox: right,
            remote: Rc::downgrade(&left),
            write_closed: false,
        };
        Ok((a, b))
    }

    pub(super) fn set_passcred(&self, enabled: bool) {
        self.inbox.borrow_mut().passcred = enabled;
    }

    pub(super) fn passcred(&self) -> bool {
        self.inbox.borrow().passcred
    }

    pub(super) fn peer_credentials(&self, scope: Scope, ids: (u32, u32)) -> [u8; 12] {
        credentials(scope.visible(self.creator) as u32, ids)
    }

    // Linux SIOCINQ reports all unread bytes for stream and sequenced
    // packet sockets but only the first datagram for SOCK_DGRAM.
    pub(super) fn unread(&self) -> usize {
        let q = self.inbox.borrow();
        if self.kind == DGRAM {
            q.packets.front().map_or(0, |packet| packet.bytes.len())
        } else {
            q.bytes
        }
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    pub(super) fn poll_arrivals(&self) -> u64 {
        self.inbox.borrow().arrivals
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    pub(super) fn set_service(&self, service: u8) {
        self.inbox.borrow_mut().service = service;
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    pub(super) fn poll_service(&self) -> u8 {
        self.inbox.borrow().service
    }

    pub(super) fn ready(&self) -> u32 {
        self.readiness().0
    }

    // One upgrade observes both capacity and released packets. The peer
    // remains alive only for this check, even for an edge-triggered wait.
    #[inline]
    pub(super) fn readiness(&self) -> (u32, (u64, u64)) {
        let q = self.inbox.borrow();
        let mut releases = 0;
        let mut mask = if q.packets.is_empty() { 0 } else { IN };
        if q.writer_closed || q.read_closed {
            mask |= IN | 0x2000;
        }
        if let Some(peer) = self.remote.upgrade() {
            let p = peer.borrow();
            releases = p.releases;
            let shut = self.write_closed || p.read_closed;
            if shut {
                // AF_UNIX stream writes now complete immediately with EPIPE.
                // Writers polling solely for OUT must be able to observe it.
                mask |= if self.kind == DGRAM { ERR } else { OUT };
            } else if p.bytes < MAX_QUEUED && p.packets.len() < MAX_PACKETS {
                mask |= OUT;
            }
            if shut && (q.writer_closed || q.read_closed) {
                mask |= HUP;
            }
        } else {
            mask |= IN | HUP | 0x2000;
            if self.kind != DGRAM {
                mask |= OUT;
            }
        }
        (mask, (q.arrivals, releases))
    }

    pub(super) fn shutdown(&mut self, how: u64) -> Result<u64> {
        if how > 2 {
            return Err(22);
        }
        if how != 1 {
            // SHUT_RD rejects future sends. Already queued bytes and
            // rights, including a partially consumed packet, remain owned
            // by this open description until drained or finally closed.
            self.inbox.borrow_mut().read_closed = true;
        }
        if how != 0 {
            self.write_closed = true;
            // A datagram writer shutting down does not send an EOF to its
            // peer. Streams and sequenced packets do notify readers.
            if self.kind != DGRAM && let Some(peer) = self.remote.upgrade() {
                let mut peer = peer.borrow_mut();
                if !peer.writer_closed {
                    peer.writer_closed = true;
                    peer.arrivals = peer.arrivals.wrapping_add(1);
                }
            }
        }
        Ok(0)
    }

    #[cfg(test)]
    fn send(&self, bytes: &[u8]) -> Result<u64> {
        self.enqueue(bytes, vec![], self.creator)
    }

    pub(super) fn enqueue(&self, bytes: &[u8], rights: Vec<Passed>, pid: impl Into<Actor>) -> Result<u64> {
        self.enqueue_with_control(bytes, rights, pid.into(), false)
    }

    fn enqueue_with_control(
        &self,
        bytes: &[u8],
        rights: Vec<Passed>,
        pid: Actor,
        explicit: bool,
    ) -> Result<u64> {
        let peer = self.remote.upgrade().ok_or(32)?;
        if !rights.is_empty() {
            check_graph(&peer, &rights)?;
        }
        let mut q = peer.borrow_mut();
        if self.write_closed || q.read_closed {
            return Err(32);
        }
        if self.kind == STREAM && bytes.is_empty() {
            return Ok(0);
        }
        if self.kind != STREAM && bytes.len() > MAX_QUEUED {
            return Err(90);
        }
        let n = (MAX_QUEUED - q.bytes).min(bytes.len());
        if q.packets.len() >= MAX_PACKETS
            || (n == 0 && !bytes.is_empty())
            || (n < bytes.len() && self.kind != STREAM)
        {
            return Err(11);
        }
        if q.in_flight + rights.len() > MAX_IN_FLIGHT {
            return Err(109);
        }
        q.in_flight += rights.len();
        let sender = if explicit || q.passcred || self.passcred() {
            Sender::Process(pid)
        } else {
            Sender::Anonymous
        };
        q.packets.push_back(Packet {
            bytes: bytes[..n].to_vec(),
            rights,
            sender,
        });
        q.bytes += n;
        q.arrivals = q.arrivals.wrapping_add(1);
        #[cfg(all(any(feature = "syscall-tail", feature = "input-profile", feature = "frame-turn", feature = "initial-paint"), not(feature = "tools")))]
        if let Some(c) = &q.delivery {
            receipt::Cursor::sent(c, n);
        }
        Ok(n as u64)
    }

    pub(super) fn recv(&self, output: &mut [u8], peek: bool) -> Result<usize> {
        // A zero-length plain read never consumes ancillary data.
        if self.kind == STREAM && output.is_empty() {
            return Ok(0);
        }
        self.receive(output, peek).map(|r| r.size)
    }

    /// Receive rights in stream order without assigning a new guest fd.
    pub(super) fn receive_service(&self, bytes: &mut [u8]) -> Result<(usize, Vec<Passed>)> {
        // A service decodes untrusted protocol objects. Never let rights on a
        // later request satisfy an earlier, malformed descriptor reference.
        if self.kind == STREAM && bytes.is_empty() {
            return Ok((0, Vec::new()));
        }
        let msg = self.read_packets(bytes, false, true)?;
        Ok((msg.size, msg.rights))
    }

    fn receive(&self, output: &mut [u8], peek: bool) -> Result<Received> {
        self.read_packets(output, peek, false)
    }

    fn read_packets(&self, output: &mut [u8], peek: bool, service: bool) -> Result<Received> {
        let mut q = self.inbox.borrow_mut();
        let mut result = Received::default();
        if q.packets.is_empty() {
            return if q.read_closed || q.writer_closed || self.remote.upgrade().is_none() {
                Ok(Received::closed())
            } else {
                Err(11)
            };
        }
        let mut cleared = 0;
        let mut off = q.offset;
        let passcred = q.passcred;
        let peek_rights = peek && self.kind == STREAM && q.in_flight != 0;
        for packet in &mut q.packets {
            // Linux stream reads may include the plain prefix and the first
            // packet carrying SCM_RIGHTS. Stop *after* that packet below.
            // Splitting before it can strand the descriptor on a single
            // EPOLLET wake. Credentials and packet sockets keep boundaries.
            if service && result.size != 0 && !packet.rights.is_empty()
                || result.sender.is_some_and(|p| p != packet.sender)
            {
                break;
            }
            if passcred {
                result.sender = Some(packet.sender);
            }
            if !packet.rights.is_empty() {
                result.rights = if peek {
                    packet.rights.clone()
                } else {
                    core::mem::take(&mut packet.rights)
                };
            }
            let part = &packet.bytes;
            let n = (output.len() - result.size).min(part.len() - off);
            output[result.size..result.size + n].copy_from_slice(&part[off..off + n]);
            result.size += n;
            off += n;
            if self.kind != STREAM || off == part.len() {
                cleared += 1;
                result.truncated = part.len() - off;
                off = 0;
            }
            if self.kind != STREAM || !result.rights.is_empty() {
                break;
            }
            if result.size == output.len() {
                if !peek_rights {
                    break;
                }
                // Linux MSG_PEEK may supply a copy of the next SCM_RIGHTS
                // even if only prefix bytes fit. Look ahead for control
                // only, never crossing a sender boundary or mutating q.
                off = 0;
            }
        }
        if !peek {
            q.packets.drain(..cleared);
            // MSG_PEEK and a partial stream read do not release a packet.
            if cleared != 0 {
                q.releases = q.releases.wrapping_add(1);
            }
            q.offset = off;
            q.bytes -= result.size + result.truncated;
            #[cfg(all(any(feature = "syscall-tail", feature = "input-profile", feature = "frame-turn", feature = "initial-paint"), not(feature = "tools")))]
            if let Some(c) = &q.delivery {
                receipt::Cursor::drained(c, result.size);
            }
            q.in_flight -= result.rights.len();
        }
        Ok(result)
    }
}

// All endpoints belong to the same underlying 1000:1000 in this
// invocation. Translate those IDs in the observer's namespace at receive.
fn credentials(pid: u32, (uid, gid): (u32, u32)) -> [u8; 12] {
    let mut out = [0; 12];
    out[..4].copy_from_slice(&pid.to_le_bytes());
    out[4..8].copy_from_slice(&uid.to_le_bytes());
    out[8..].copy_from_slice(&gid.to_le_bytes());
    out
}

/// A packet retains each transferred endpoint even if its sender closes it.
/// Reject cycles and unbounded descriptor chains rather than leaking queues.
fn check_graph(destination: &Rc<RefCell<Inbox>>, rights: &[Passed]) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut work: Vec<_> = rights.iter().filter_map(Passed::socket).cloned().collect();
    while let Some(socket) = work.pop() {
        let socket = socket.try_borrow().map_err(|_| 40)?;
        // A listener may itself acquire queued endpoints after transfer.
        // Unconnected private endpoints cannot be represented in this graph.
        if socket.is_private_stream() && socket.pair().is_none() {
            return Err(95);
        }
        let Some(local) = socket.pair() else { continue };
        if Rc::ptr_eq(destination, &local.inbox) {
            return Err(40);
        }
        if !seen.insert(Rc::as_ptr(&local.inbox)) {
            continue;
        }
        if seen.len() > 64 {
            return Err(40);
        }
        for packet in &local.inbox.borrow().packets {
            work.extend(packet.rights.iter().filter_map(Passed::socket).cloned());
            if work.len() > MAX_IN_FLIGHT {
                return Err(40);
            }
        }
    }
    Ok(())
}

fn scatter(vm: &mut Memory, vectors: &[(u64, usize)], data: &[u8]) -> Result<()> {
    let mut offset = 0;
    for &(to, len) in vectors {
        let n = len.min(data.len() - offset);
        if n > 0 {
            vm.write(to, &data[offset..offset + n])?;
        }
        offset += n;
        if offset == data.len() {
            break;
        }
    }
    Ok(())
}

const MSG_CTRUNC: u32 = 0x08;
const MSG_TRUNC: u32 = 0x20;
const MSG_CMSG_CLOEXEC: u64 = 0x40000000;
const MAX_CONTROL: usize = 4096;

fn append_control(out: &mut Vec<u8>, capacity: usize, kind: u32, payload: &[u8]) {
    let len = 16 + payload.len();
    out.extend_from_slice(&(len as u64).to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // SOL_SOCKET
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(payload);
    out.resize((out.len() + 7 & !7).min(capacity), 0);
}

impl Machine<'_> {
    fn control_in(&self, addr: u64, size: u64) -> Result<(Vec<Passed>, bool)> {
        if size == 0 {
            return Ok((Vec::new(), false));
        }
        if size > MAX_CONTROL as u64 {
            return Err(90);
        }
        let data = self.vm.read(addr, size as usize)?;
        let mut rest = data.as_slice();
        let mut rights = Vec::new();
        let mut explicit = false;
        if rest.len() < 16 {
            return Err(22);
        }
        while rest.len() >= 16 {
            let n = u64::from_le_bytes(rest[..8].try_into().unwrap()) as usize;
            if !(16..=rest.len()).contains(&n) {
                return Err(22);
            }
            let level = i32::from_le_bytes(rest[8..12].try_into().unwrap());
            let kind = i32::from_le_bytes(rest[12..16].try_into().unwrap());
            let body = &rest[16..n];
            match (level, kind) {
                (1, 1) => {
                    if body.len() % 4 != 0 || rights.len() + body.len() / 4 > MAX_RIGHTS {
                        return Err(22);
                    }
                    for fd in body.chunks_exact(4) {
                        rights.push(self.capture(i32::from_le_bytes(fd.try_into().unwrap()))?);
                    }
                }
                (1, 2) if body.len() != 12 => return Err(22),
                (1, 2) => {
                    let ns = self.family.userns();
                    if ns.mapped(false).is_none() || ns.mapped(true).is_none()
                        || body != credentials(self.family.local_pid() as u32, ns.ids())
                    {
                        return Err(1);
                    }
                    explicit = true;
                }
                _ => return Err(95),
            }
            rest = rest.get(n + 7 & !7..).unwrap_or_default();
        }
        Ok((rights, explicit))
    }

    fn control_out(&mut self, received: Received, capacity: usize, flags: u64) -> (Vec<u8>, u32) {
        let mut out = Vec::new();
        let mut status = (flags & MSG_CMSG_CLOEXEC) as u32;
        if received.truncated != 0 {
            status |= MSG_TRUNC;
        }
        if let Some(sender) = received.sender {
            if capacity < 16 {
                return (out, status | MSG_CTRUNC);
            }
            let cred = match sender {
                Sender::Process(pid) => credentials(
                    self.family.scope().visible(pid) as u32,
                    self.family.userns().ids(),
                ),
                // Linux maps invalid IDs to the overflow user and group.
                Sender::Anonymous => credentials(0, (65534, 65534)),
            };
            // put_cmsg can copy a partial ucred when a complete cmsghdr
            // fits. SCM_RIGHTS below always needs a whole descriptor.
            let n = (capacity - 16).min(cred.len());
            append_control(&mut out, capacity, 2, &cred[..n]);
            if n != cred.len() {
                return (out, status | MSG_CTRUNC);
            }
        }
        if !received.rights.is_empty() {
            let available = capacity.saturating_sub(out.len() + 16) / 4;
            let mut ids = Vec::new();
            let count = received.rights.len();
            for passed in received.rights.into_iter().take(available) {
                let Ok(fd) = self.install(passed, flags & MSG_CMSG_CLOEXEC != 0) else {
                    break;
                };
                ids.extend_from_slice(&fd.to_le_bytes());
            }
            if ids.len() / 4 < count {
                status |= MSG_CTRUNC;
            }
            if !ids.is_empty() {
                append_control(&mut out, capacity, 1, &ids);
            }
        }
        (out, status)
    }

    /// Linux sendmmsg reports the number of complete sends. A later fault
    /// must not make the caller retransmit an already accepted DNS query.
    pub(super) fn send_many(&mut self, fd: i32, base: u64, count: u32, flags: u64) -> Result<u64> {
        let send = |vm: &mut Self, index: u64| -> Result<()> {
            // x86-64 mmsghdr = msghdr + 4-byte msg_len + alignment.
            let at = base.checked_add(index * 64).ok_or(14)?;
            let len = at.checked_add(56).ok_or(14)?;
            vm.vm.writable(len, 4)?;
            let bytes = vm.message(fd, at, flags, true)? as u32;
            vm.vm.write(len, &bytes.to_le_bytes())
        };
        let limit = u64::from(count.min(1024));
        for i in 0..limit {
            if let Err(e) = send(self, i) {
                return if i == 0 { Err(e) } else { Ok(i) };
            }
        }
        Ok(limit)
    }

    /// sendmsg and recvmsg with x86_64 iovecs. All scatter destinations are
    /// checked before reading any packet. Never discard unhandled control data.
    pub(super) fn message(&mut self, fd: i32, msg: u64, flags: u64, send: bool) -> Result<u64> {
        let socket = self.events.socket(fd).ok_or(9)?;
        if !send && flags & 0x2000 != 0 && flags & !0x2040 == 0 {
            self.vm.writable(msg, 56)?;
            let control = self.vm.word(msg + 32)?;
            let size = self.vm.word(msg + 40)?.min(32) as usize;
            if size > 0 {
                self.vm.writable(control, size)?;
            }
            let data = socket.borrow().extended_error()?;
            if size >= 16 {
                self.vm.write(control, &data[..size])?;
                self.vm.put(control, size as u64)?;
            }
            self.vm
                .put(msg + 40, if size < 16 { 0 } else { size as u64 })?;
            let status = 0x2000 | if size < 32 { MSG_CTRUNC } else { 0 };
            self.vm.write(msg + 48, &status.to_le_bytes())?;
            self.vm.write(msg + 8, &[0; 4])?;
            self.events.reset_edge(fd);
            return Ok(0);
        }
        if flags & !(2 | 0x20 | 0x40 | 0x80 | 0x4000 | 0x8000 | MSG_CMSG_CLOEXEC) != 0 {
            return Err(95);
        }
        let header = self.vm.read(msg, 56)?;
        let word = |at| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
        let count = word(24);
        if count > 1024 {
            return Err(90);
        }
        let local = socket.borrow().pair().is_some();
        if send && (local && word(0) != 0 || word(40) != 0 && !local) {
            return Err(95);
        }
        let destination = if send && word(0) != 0 {
            Some(super::sockets::parse(
                &self.vm,
                word(0),
                word(8) & 0xffff_ffff,
            )?)
        } else {
            None
        };
        let capacity = (word(40) as usize).min(MAX_CONTROL);
        if !send {
            self.vm.writable(msg, 56)?;
            if capacity > 0 {
                self.vm.writable(word(32), capacity)?;
            }
        }
        let table = self.vm.read(word(16), count as usize * 16)?;
        let mut list = Vec::with_capacity(count as usize);
        let mut total = 0usize;
        for v in table.chunks_exact(16) {
            let p = u64::from_le_bytes(v[..8].try_into().unwrap());
            let length = u64::from_le_bytes(v[8..].try_into().unwrap()) as usize;
            total = total
                .checked_add(length)
                .filter(|n| *n <= super::MAX_IO)
                .ok_or(90)?;
            if !send && length > 0 {
                self.vm.writable(p, length)?;
            }
            list.push((p, length));
        }
        let mut data = Vec::with_capacity(total);
        let result = if send {
            for &(p, len) in &list {
                if len != 0 {
                    data.extend_from_slice(&self.vm.read(p, len)?);
                }
            }
            let pid = self.family.actor();
            if local {
                let (rights, explicit) = self.control_in(word(32), word(40))?;
                socket.borrow().pair().unwrap().enqueue_with_control(&data, rights, pid, explicit)
            } else {
                socket.borrow_mut().write(&data, destination, pid)
            }
        } else {
            data.resize(total, 0);
            let peek = flags & 2 != 0;
            let packet = if local {
                socket.borrow().pair().unwrap().receive(&mut data, peek)?
            } else {
                Received {
                    size: socket.borrow_mut().read_into(&mut data, peek)?,
                    ..Default::default()
                }
            };
            let n = if flags & u64::from(MSG_TRUNC) != 0 {
                packet.size + packet.truncated
            } else {
                packet.size
            };
            scatter(&mut self.vm, &list, &data[..packet.size])?;
            #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
            let kind = (!packet.rights.is_empty(), packet.sender.is_some(), packet.closed);
            let (control, status) = self.control_out(packet, capacity, flags);
            if !control.is_empty() {
                self.vm.write(word(32), &control)?;
            }
            self.vm.write(msg + 8, &[0; 4])?;
            self.vm.put(msg + 40, control.len() as u64)?;
            self.vm.write(msg + 48, &status.to_le_bytes())?;
            #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
            if local {
                self.family.probe_received(
                    kind.0, kind.1, status & (MSG_CTRUNC | MSG_TRUNC) != 0, kind.2,
                );
            }
            Ok(n as u64)
        };
        self.events.reset_edge(fd);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[cfg(feature = "tools")]
    #[test]
    fn batched_udp_queries_update_lengths_and_stop_at_the_first_bad_message() {
        let mut fs = Store::new();
        let mut vm = Machine::new(&mut fs, false);
        let p = vm.vm.allocate(4096, 4096, 3).unwrap();
        let fd = vm.network(41, [2, 2, 0, 0, 0, 0]).unwrap() as i32;
        let question = b"\x00\x01\x01\0\0\x01\0\0\0\0\0\0\x03192\x010\x012\x011\0\0\x01\0\x01";
        let n = question.len() as u64;
        vm.vm
            .write(p + 640, b"\x02\0\0\x35\x7f\0\0\x35\0\0\0\0\0\0\0\0")
            .unwrap();
        vm.vm.write(p + 768, question).unwrap();
        vm.vm.put(p + 512, p + 768).unwrap();
        vm.vm.put(p + 520, n).unwrap();
        for item in [p, p + 64] {
            vm.vm.put(item, p + 640).unwrap();
            vm.vm.put(item + 8, 16).unwrap();
            vm.vm.put(item + 16, p + 512).unwrap();
            vm.vm.put(item + 24, 1).unwrap();
            vm.vm.put(item + 56, u64::MAX).unwrap();
        }
        vm.vm.put(p + 128 + 24, 1).unwrap(); // null iovec on the third send
        assert_eq!(vm.send_many(fd, p, 3, 0), Ok(2));
        for item in [p, p + 64] {
            assert_eq!(vm.vm.word(item + 56), Ok(n | 0xffff_ffff_0000_0000));
            assert_eq!(
                vm.network(45, [fd as u64, p + 1024, 512, 0, 0, 0]),
                Ok(n + 16)
            );
        }
        assert_eq!(vm.send_many(fd, p + 128, 1, 0), Err(14));
        assert_eq!(vm.send_many(fd, u64::MAX, 1, 0), Err(14));
    }

    fn setup<'a>(fs: &'a mut Store) -> (Machine<'a>, u64) {
        setup_pair(fs, SEQPACKET)
    }

    fn setup_pair(fs: &mut Store, kind: u64) -> (Machine<'_>, u64) {
        let mut m = Machine::new(fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.network(53, [1, kind, 0, p + 256, 0, 0]).unwrap();
        m.network(53, [1, 5, 0, p + 264, 0, 0]).unwrap();
        m.vm.put(p + 16, p + 128).unwrap();
        m.vm.put(p + 24, 1).unwrap();
        m.vm.put(p + 32, p + 64).unwrap();
        m.vm.put(p + 40, 24).unwrap();
        m.vm.put(p + 64, 20).unwrap();
        m.vm.put(p + 72, 1 | 1 << 32).unwrap();
        m.vm.put(p + 80, 5).unwrap();
        m.vm.put(p + 128, p + 144).unwrap();
        m.vm.put(p + 136, 4).unwrap();
        m.vm.write(p + 144, b"test").unwrap();
        (m, p)
    }

    mod control;
    mod rights;

    #[test]
    fn shutdown_read_keeps_previously_queued_rights_until_the_last_read() {
        for kind in [STREAM, SEQPACKET, DGRAM] {
            for how in [0, 2] {
                let mut fs = Store::new();
                let (mut m, p) = setup_pair(&mut fs, kind);
                let alias = m.files(32, [4, 0, 0, 0, 0, 0]).unwrap();
                assert_eq!(m.message(3, p, 0, true), Ok(4));
                m.files(3, [5, 0, 0, 0, 0, 0]).unwrap();
                assert_eq!(m.files(32, [1, 0, 0, 0, 0, 0]), Ok(5));
                assert_eq!(m.network(48, [alias, how, 0, 0, 0, 0]), Ok(0));
                assert_eq!(m.files(16, [alias, 0x541b, p + 288, 0, 0, 0]), Ok(0));
                assert_eq!(m.vm.word(p + 288), Ok(4));
                assert_eq!(m.events.write(3, b"more", 1), Err(32));
                assert_eq!(m.network(45, [alias, p + 200, 4, 2, 0, 0]), Ok(4));
                assert_eq!(&m.vm.read(p + 200, 4).unwrap(), b"test");

                // The original open description survives descriptor reuse.
                assert_eq!(m.message(4, p, MSG_CMSG_CLOEXEC, false), Ok(4));
                let passed = m.vm.word(p + 80).unwrap();
                assert_ne!(passed, 5);
                assert!(m.fds[&(passed as i32)].cloexec);
                assert_eq!(m.files(1, [passed, p + 144, 4, 0, 0, 0]), Ok(4));
                assert_eq!(m.files(0, [6, p + 200, 4, 0, 0, 0]), Ok(4));
                if kind != DGRAM {
                    assert_eq!(m.files(0, [alias, p + 200, 4, 0, 0, 0]), Ok(0));
                }
            }
        }
    }

    #[test]
    fn shutdown_read_allows_drain_of_a_partial_stream_without_accepting_new_bytes() {
        let (a, mut b) = Local::pair(STREAM).unwrap();
        a.send(b"hello").unwrap();
        a.send(b"!").unwrap();
        assert_eq!(b.recv(&mut [0; 3], false), Ok(3));
        b.shutdown(0).unwrap();
        b.shutdown(0).unwrap();
        assert_eq!(a.send(b"more"), Err(32));
        let mut bytes = [0; 4];
        assert_eq!(b.recv(&mut bytes, false), Ok(3));
        assert_eq!(&bytes[..3], b"lo!");
        assert_eq!(b.recv(&mut bytes, false), Ok(0));
        assert_eq!(b.send(b"ok"), Ok(2));
        assert_eq!(a.recv(&mut bytes, false), Ok(2));
        assert_eq!(&bytes[..2], b"ok");
    }

    #[test]
    fn receiver_obtains_a_new_socket_description_even_after_close_and_fd_reuse() {
        let mut fs = Store::new();
        let (mut m, p) = setup(&mut fs);
        assert_eq!(m.message(3, p, 0x80, true), Ok(4));
        m.files(3, [5, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(32, [1, 0, 0, 0, 0, 0]), Ok(5));
        assert_eq!(m.message(4, p, MSG_CMSG_CLOEXEC, false), Ok(4));
        assert_eq!(m.vm.word(p + 80).unwrap(), 7);
        assert!(m.fds[&7].cloexec);
        assert_eq!(m.files(5, [7, p + 512, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 512 + 24).unwrap() & 0o170000, 0o140000);
        assert_eq!(m.files(1, [7, p + 144, 4, 0, 0, 0]), Ok(4));
        assert_eq!(m.files(0, [6, p + 200, 4, 0, 0, 0]), Ok(4));
        assert_eq!(&m.vm.read(p + 200, 4).unwrap(), b"test");
    }

    #[test]
    fn invalid_control_is_atomic_and_rejects_descriptor_cycles() {
        let mut fs = Store::new();
        let (mut m, p) = setup(&mut fs);
        for (size, fd, error) in [(15, 5, 22), (25, 5, 22), (20, 77, 9), (20, 4, 40)] {
            m.vm.put(p + 64, size).unwrap();
            m.vm.put(p + 80, fd).unwrap();
            assert_eq!(m.message(3, p, 0, true), Err(error));
            assert_eq!(m.message(4, p, 0, false), Err(11));
        }
        m.vm.put(p + 80, 5).unwrap();
        assert_eq!(m.message(3, p, 0, true), Ok(4));
        m.vm.put(p + 80, 4).unwrap();
        assert_eq!(m.message(6, p, 0, true), Err(40));
        m.vm.put(p + 32, 0).unwrap();
        assert_eq!(m.message(4, p, 0, false), Err(14));
        m.vm.put(p + 32, p + 64).unwrap();
        m.vm.put(p + 40, 16).unwrap();
        assert_eq!(m.message(4, p, 0, false), Ok(4));
        assert_eq!(m.vm.word(p + 40).unwrap(), 0);
        assert_eq!(m.vm.word(p + 48).unwrap(), u64::from(MSG_CTRUNC));
        assert_eq!(m.fds.len(), 7);
    }

    #[test]
    fn peek_and_short_control_slots_only_install_fds_that_fit() {
        let mut fs = Store::new();
        let (mut m, p) = setup(&mut fs);
        m.vm.put(p + 64, 24).unwrap();
        m.vm.put(p + 80, 5 | (6 << 32)).unwrap();
        assert_eq!(m.message(3, p, 0, true), Ok(4));
        m.vm.put(p + 40, 20).unwrap();
        m.vm.put(p + 136, 2).unwrap();
        assert_eq!(m.message(4, p, 2 | 0x20, false), Ok(4));
        assert_eq!(m.vm.word(p + 80).unwrap() as u32, 7);
        assert_eq!(m.vm.word(p + 48).unwrap() as u32, MSG_CTRUNC | MSG_TRUNC);
        m.vm.put(p + 40, 24).unwrap();
        m.vm.put(p + 136, 4).unwrap();
        assert_eq!(m.message(4, p, 0, false), Ok(4));
        assert_eq!(m.vm.word(p + 80).unwrap(), 8 | (9 << 32));
        assert_eq!(m.vm.word(p + 48).unwrap(), 0);
        assert_eq!(m.message(4, p, 0, false), Err(11));
    }

    #[test]
    fn credentials_are_derived_from_guest_process_and_cannot_be_forged() {
        let mut fs = Store::new();
        let (mut m, p) = setup(&mut fs);
        m.vm.put(p + 192, 1).unwrap();
        m.network(54, [4, 1, 16, p + 192, 4, 0]).unwrap();
        m.vm.put(p + 192, 12).unwrap();
        m.network(55, [4, 1, 17, p + 200, p + 192, 0]).unwrap();
        assert_eq!(m.vm.read(p + 200, 12).unwrap(), credentials(1, (1000, 1000)));
        m.vm.put(p + 40, 32).unwrap();
        m.vm.put(p + 64, 28).unwrap();
        m.vm.put(p + 72, 1 | 2 << 32).unwrap();
        m.vm.write(p + 80, &credentials(8, (1000, 1000))).unwrap();
        assert_eq!(m.message(3, p, 0, true), Err(1));
        m.vm.write(p + 80, &credentials(1, (1000, 1000))).unwrap();
        assert_eq!(m.message(3, p, 0, true), Ok(4));
        m.vm.put(p + 80, 0).unwrap();
        assert_eq!(m.message(4, p, 0, false), Ok(4));
        assert_eq!(m.vm.read(p + 80, 12).unwrap(), credentials(1, (1000, 1000)));
    }

    #[test]
    fn waiting_task_retries_after_a_peer_write_unless_nonblocking() {
        let mut fs = Store::new();
        let (mut m, p) = setup(&mut fs);
        assert!(!m.defer_local_io(47, [4, p, 0x40, 0, 0, 0]));
        m.files(72, [4, 4, 0x800, 0, 0, 0]).unwrap();
        assert!(!m.defer_local_io(47, [4, p, 0, 0, 0, 0]));
        m.files(72, [4, 4, 0, 0, 0, 0]).unwrap();
        let mut regs = super::super::Registers {
            rax: 47,
            rdi: 4,
            rsi: p,
            ..Default::default()
        };
        assert_eq!(m.message(4, p, 0, false), Err(11));
        assert!(m.defer_local_io(47, [4, p, 0, 0, 0, 0]));
        assert_eq!(m.message(3, p, 0, true), Ok(4));
        m.rotate(&mut regs, false).unwrap();
        assert!(m.tasks.take_io_retry());
        assert!(!m.tasks.take_io_retry());
        assert_eq!(regs.rax, 47);
        assert_eq!(m.message(4, p, 0, false), Ok(4));
    }

    #[test]
    fn bidirectional_stream_and_half_close_keep_unread_data() {
        let (mut a, b) = Local::pair(STREAM).unwrap();
        let mut buf = [0; 5];
        assert_eq!(a.recv(&mut buf, false), Err(11));
        assert_eq!(a.ready(), OUT);
        a.send(b"abc").unwrap();
        a.send(b"def").unwrap();
        assert_eq!(b.recv(&mut buf, true), Ok(5));
        assert_eq!(&buf, b"abcde");
        assert_eq!(b.recv(&mut buf, false), Ok(5));
        a.shutdown(1).unwrap();
        assert_eq!(a.send(b"x"), Err(32));
        assert_eq!(b.recv(&mut buf, false), Ok(1));
        assert_eq!(buf[0], b'f');
        assert_eq!(b.recv(&mut buf, false), Ok(0));
        b.send(b"ok").unwrap();
        assert_eq!(a.recv(&mut buf, false), Ok(2));
        drop(a);
        assert_ne!(b.ready() & HUP, 0);
        assert_eq!(b.send(b""), Err(32));
    }

    #[test]
    fn stream_poll_reports_immediate_epipe_and_preserves_half_close() {
        for kind in [STREAM, SEQPACKET] {
            let (a, mut b) = Local::pair(kind).unwrap();
            b.shutdown(0).unwrap();
            assert_eq!(a.ready(), OUT);
            assert_eq!(a.send(b"x"), Err(32));
            b.send(b"ok").unwrap();
            assert_eq!(a.recv(&mut [0; 2], false), Ok(2));
            b.shutdown(1).unwrap();
            assert_eq!(a.ready(), IN | OUT | HUP | 0x2000);
            assert_eq!(a.recv(&mut [0; 1], false), Ok(0));
            drop(b);
            assert_eq!(a.ready(), IN | OUT | HUP | 0x2000);
            assert_eq!(a.send(b"x"), Err(32));
        }
    }

    #[test]
    fn packet_queues_are_atomic_bound_memory_and_drop_only_the_short_tail() {
        for kind in [DGRAM, SEQPACKET] {
            let (a, b) = Local::pair(kind).unwrap();
            a.send(b"hello").unwrap();
            a.send(b"second").unwrap();
            let mut buf = [0; 3];
            assert_eq!(b.recv(&mut buf, false), Ok(3));
            assert_eq!(&buf, b"hel");
            assert_eq!(b.recv(&mut buf, false), Ok(3));
            assert_eq!(&buf, b"sec");
            assert_eq!(a.send(&vec![9; MAX_QUEUED + 1]), Err(90));
            assert_eq!(a.send(&vec![9; MAX_QUEUED]), Ok(MAX_QUEUED as u64));
            assert_eq!(a.ready() & OUT, 0);
            assert_eq!(a.send(&[1]), Err(11));
            assert_eq!(b.recv(&mut buf, false), Ok(3));
            assert_eq!(a.ready() & OUT, OUT);
        }
    }

    #[test]
    fn socketpair_reports_its_actual_send_and_receive_capacity() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for kind in [STREAM, DGRAM, SEQPACKET] {
            m.network(53, [1, kind, 0, p, 0, 0]).unwrap();
            let pair = m.vm.word(p).unwrap();
            for (fd, option) in [(pair & 0xffff_ffff, 7), (pair >> 32, 8)] {
                m.vm.put(p + 16, 8).unwrap();
                m.vm.put(p + 24, u64::MAX).unwrap();
                assert_eq!(m.network(55, [fd, 1, option, p + 24, p + 16, 0]), Ok(0));
                assert_eq!(m.vm.word(p + 16).unwrap(), 4);
                assert_eq!(
                    m.vm.word(p + 24).unwrap(),
                    0xffff_ffff_0000_0000 | MAX_QUEUED as u64
                );
            }
        }
    }

    #[test]
    fn socketpair_and_iovecs_validate_before_consuming_or_allocating_descriptors() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(m.network(53, [1, 5, 0, 0, 0, 0]), Err(14));
        m.limits[7].0 = 4;
        assert_eq!(m.network(53, [1, 5, 0, p, 0, 0]), Err(24));
        assert_eq!(m.fds.keys().copied().collect::<Vec<_>>(), vec![0, 1, 2]);
        assert!(!m.events.has(3));
        m.limits[7].0 = 64;
        m.network(53, [1, 5, 0, p, 0, 0]).unwrap();
        assert_eq!(m.vm.word(p).unwrap(), 3 | (4 << 32));
        let msg = p + 32;
        m.vm.put(msg + 16, p + 128).unwrap();
        m.vm.put(msg + 24, 2).unwrap();
        m.vm.put(p + 128, p + 256).unwrap();
        m.vm.put(p + 136, 2).unwrap();
        m.vm.put(p + 144, p + 264).unwrap();
        m.vm.put(p + 152, 1).unwrap();
        m.vm.write(p + 256, b"ab").unwrap();
        m.vm.write(p + 264, b"c").unwrap();
        assert_eq!(m.message(3, msg, 0, true), Ok(3));
        m.vm.put(p + 144, 0).unwrap();
        assert_eq!(m.message(4, msg, 0, false), Err(14));
        m.vm.put(p + 144, p + 268).unwrap();
        assert_eq!(m.message(4, msg, 0, false), Ok(3));
        assert_eq!(m.vm.read(p + 268, 1).unwrap(), b"c");
    }
}
