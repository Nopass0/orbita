//! AF_UNIX socket pairs for local IPC in one ELF process family.
//! The two directions have independent backpressure and shutdown state.
//! Queues own data, never the guest's raw pointers or the peer endpoint.
use super::{
    Machine, Memory, Result,
    events::{ERR, HUP, IN, OUT},
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::{Rc, Weak},
};

/// Capacity in bytes of each independent direction of a local socket pair.
pub(super) const MAX_QUEUED: usize = 256 * 1024;
const MAX_PACKETS: usize = 1024;
const STREAM: u64 = 1;
const DGRAM: u64 = 2;
const SEQPACKET: u64 = 5;

#[derive(Default)]
struct Inbox {
    packets: VecDeque<Vec<u8>>,
    offset: usize,
    bytes: usize,
    read_closed: bool,
    writer_closed: bool,
}

pub(super) struct Local {
    pub(super) kind: u64,
    inbox: Rc<RefCell<Inbox>>,
    remote: Weak<RefCell<Inbox>>,
    write_closed: bool,
}

impl Local {
    pub(super) fn pair(kind: u64) -> Result<(Self, Self)> {
        if !matches!(kind, STREAM | DGRAM | SEQPACKET) {
            return Err(94);
        }
        let left = Rc::new(RefCell::new(Inbox::default()));
        let right = Rc::new(RefCell::new(Inbox::default()));
        let a = Self {
            kind,
            inbox: left.clone(),
            remote: Rc::downgrade(&right),
            write_closed: false,
        };
        let b = Self {
            kind,
            inbox: right,
            remote: Rc::downgrade(&left),
            write_closed: false,
        };
        Ok((a, b))
    }

    pub(super) fn ready(&self) -> u32 {
        let q = self.inbox.borrow();
        let mut mask = if q.packets.is_empty() { 0 } else { IN };
        if q.writer_closed || q.read_closed {
            mask |= IN | 0x2000;
        }
        if let Some(peer) = self.remote.upgrade() {
            let p = peer.borrow();
            if self.write_closed || p.read_closed {
                mask |= ERR;
            } else if p.bytes < MAX_QUEUED && p.packets.len() < MAX_PACKETS {
                mask |= OUT;
            }
            if self.write_closed && q.writer_closed {
                mask |= HUP;
            }
        } else {
            mask |= IN | HUP | 0x2000;
        }
        mask
    }

    pub(super) fn shutdown(&mut self, how: u64) -> Result<u64> {
        if how > 2 {
            return Err(22);
        }
        if how != 1 {
            let mut q = self.inbox.borrow_mut();
            q.read_closed = true;
            q.bytes = 0;
            q.offset = 0;
            q.packets.clear();
        }
        if how != 0 {
            self.write_closed = true;
            if let Some(peer) = self.remote.upgrade() {
                peer.borrow_mut().writer_closed = true;
            }
        }
        Ok(0)
    }

    pub(super) fn send(&self, bytes: &[u8]) -> Result<u64> {
        let peer = self.remote.upgrade().ok_or(32)?;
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
        q.packets.push_back(bytes[..n].to_vec());
        q.bytes += n;
        Ok(n as u64)
    }

    pub(super) fn recv(&self, output: &mut [u8], peek: bool) -> Result<usize> {
        let mut q = self.inbox.borrow_mut();
        if q.read_closed || (self.kind == STREAM && output.is_empty()) {
            return Ok(0);
        }
        if q.packets.is_empty() {
            return if q.writer_closed || self.remote.upgrade().is_none() {
                Ok(0)
            } else {
                Err(11)
            };
        }
        let mut used = 0;
        let mut cleared = 0;
        let mut discarded = 0;
        let mut off = q.offset;
        for part in &q.packets {
            let n = (output.len() - used).min(part.len() - off);
            output[used..used + n].copy_from_slice(&part[off..off + n]);
            used += n;
            off += n;
            if self.kind != STREAM || off == part.len() {
                cleared += 1;
                discarded = part.len() - off;
                off = 0;
            }
            if used == output.len() || self.kind != STREAM {
                break;
            }
        }
        if !peek {
            q.packets.drain(..cleared);
            q.offset = off;
            q.bytes -= used + discarded;
        }
        Ok(used)
    }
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

impl Machine<'_> {
    /// sendmsg and recvmsg with x86_64 iovecs. All scatter destinations are
    /// checked before reading any packet. Never discard unhandled control data.
    pub(super) fn message(&mut self, fd: i32, msg: u64, flags: u64, send: bool) -> Result<u64> {
        let socket = self.events.socket(fd).ok_or(9)?;
        if flags & !(2 | 0x40 | 0x4000 | 0x8000 | 0x40000000) != 0 {
            return Err(95);
        }
        let header = self.vm.read(msg, 56)?;
        let word = |at| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
        let count = word(24);
        if count > 1024 {
            return Err(90);
        }
        if send && (word(0) != 0 || word(40) != 0) {
            return Err(95);
        }
        if !send {
            self.vm.writable(msg, 56)?;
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
            socket.borrow_mut().write(&data, None)
        } else {
            data.resize(total, 0);
            let n = socket.borrow_mut().read_into(&mut data, flags & 2 != 0)?;
            scatter(&mut self.vm, &list, &data[..n])?;
            self.vm.write(msg + 8, &[0; 4])?;
            self.vm.put(msg + 40, 0)?;
            self.vm.write(msg + 48, &[0; 4])?;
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
