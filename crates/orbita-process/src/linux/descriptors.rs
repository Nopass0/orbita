//! Per-process, memory-backed Unix stream pairs and Linux readiness events.
//! The table owns descriptions separately from descriptor numbers so closing
//! one duplicate never removes a sibling's registration.
pub(super) mod storage;
use super::{AGAIN, BAD_FD, FAULT, INVALID, Memory, NO_ENTRY, copyout, number, word};
use alloc::{collections::VecDeque, vec::Vec};

const CLOEXEC: u64 = 0x80000;
const NONBLOCK: u64 = 0x800;
const TOO_MANY: u64 = -24i64 as u64;
const CAPACITY: usize = 64 * 1024;
const MAX_FDS: usize = 256;
const IN: u32 = 1;
const OUT: u32 = 4;
const HUP: u32 = 16;
const EDGE: u32 = 1 << 31;
const ONESHOT: u32 = 1 << 30;

#[derive(Clone, Copy)]
struct Watch {
    id: u64,
    wanted: u32,
    data: u64,
    last: u32,
    enabled: bool,
}

enum Kind {
    // A stream is an open description, not the number of the slot that
    // currently refers to it. Payloads remain in the process console.
    Stream(u8),
    File(storage::Handle),
    Counter { count: u64, semaphore: bool },
    Pair { peer: u64, bytes: VecDeque<u8> },
    Queue(Vec<Watch>),
}

struct Object {
    id: u64,
    flags: u64,
    kind: Kind,
}

#[derive(Clone, Copy)]
struct Fd {
    id: u64,
    close: bool,
}

pub(super) struct Files {
    next: u64,
    slots: Vec<Option<Fd>>,
    objects: Vec<Object>,
}

impl Default for Files {
    fn default() -> Self {
        let mut files = Self {
            next: 0,
            slots: Vec::with_capacity(4),
            objects: Vec::with_capacity(4),
        };
        for stream in 0..3 {
            files.open(0, Kind::Stream(stream));
        }
        files
    }
}

pub(super) enum Result {
    Return(u64),
    Changed(u64),
    Wait(Option<u64>),
}

impl Files {
    fn slot(&self, fd: u64) -> Option<Fd> {
        *self.slots.get(usize::try_from(fd).ok()?)?
    }
    fn id(&self, fd: u64) -> Option<u64> {
        Some(self.slot(fd)?.id)
    }
    fn object(&self, id: u64) -> Option<&Object> {
        self.objects.iter().find(|f| f.id == id)
    }
    fn object_mut(&mut self, id: u64) -> Option<&mut Object> {
        self.objects.iter_mut().find(|f| f.id == id)
    }
    fn assign(&mut self, fd: Fd, minimum: u64) -> u64 {
        if minimum >= MAX_FDS as u64 {
            return INVALID;
        }
        let pos = (minimum as usize..MAX_FDS).find(|&i| self.slots.get(i).is_none_or(Option::is_none));
        let Some(pos) = pos else { return TOO_MANY };
        if self.slots.len() <= pos {
            self.slots.resize(pos + 1, None);
        }
        self.slots[pos] = Some(fd);
        pos as u64
    }
    fn open(&mut self, flags: u64, kind: Kind) -> u64 {
        self.next += 1;
        let fd = self.assign(
            Fd {
                id: self.next,
                close: flags & CLOEXEC != 0,
            },
            0,
        );
        if fd < MAX_FDS as u64 {
            self.objects.push(Object {
                id: self.next,
                kind,
                flags: flags & NONBLOCK,
            });
        }
        fd
    }
    pub(super) fn stream(&self, fd: u64) -> Option<u64> {
        match self.object(self.id(fd)?)?.kind {
            Kind::Stream(which) => Some(which as u64),
            _ => None,
        }
    }
    fn duplicate_to(&mut self, from: u64, to: u64, flags: u64, dup3: bool) -> u64 {
        if flags & !CLOEXEC != 0 || (dup3 && from == to) {
            return INVALID;
        }
        let Some(fd) = self.slot(from) else { return BAD_FD };
        if to >= MAX_FDS as u64 {
            return BAD_FD;
        }
        if from == to {
            return to;
        }
        // Validate the source before changing the target. The caller owns
        // the process table for the entire syscall, including replacement.
        if self.slots.len() <= to as usize {
            self.slots.resize(to as usize + 1, None);
        } else if self.slot(to).is_some() {
            self.close(to);
        }
        self.slots[to as usize] = Some(Fd { id: fd.id, close: flags & CLOEXEC != 0 });
        to
    }
    fn close(&mut self, fd: u64) -> u64 {
        let Some(id) = self.id(fd) else {
            return BAD_FD;
        };
        self.slots[fd as usize] = None;
        if !self.slots.iter().flatten().any(|f| f.id == id) {
            self.objects.retain(|f| f.id != id);
            for f in &mut self.objects {
                if let Kind::Queue(watches) = &mut f.kind {
                    watches.retain(|w| w.id != id);
                }
            }
        }
        0
    }

    fn pair(
        &mut self,
        mem: &mut impl Memory,
        domain: u64,
        flags: u64,
        protocol: u64,
        at: u64,
    ) -> u64 {
        if domain != 1 || protocol != 0 || flags & !(CLOEXEC | NONBLOCK) != 1 {
            return -97i64 as u64;
        }
        if !mem.writable(at, 8) {
            return FAULT;
        }
        let id = self.next + 1;
        let a = self.open(
            flags,
            Kind::Pair {
                peer: id + 1,
                bytes: VecDeque::new(),
            },
        );
        if a >= MAX_FDS as u64 {
            return a;
        }
        let b = self.open(
            flags,
            Kind::Pair {
                peer: id,
                bytes: VecDeque::new(),
            },
        );
        if b >= MAX_FDS as u64 {
            self.close(a);
            return b;
        }
        if !mem.write(at, &(a | b << 32).to_le_bytes()) {
            self.close(a);
            self.close(b);
            return FAULT;
        }
        0
    }

    fn fcntl(&mut self, fd: u64, op: u64, arg: u64) -> u64 {
        let Some(d) = self.slot(fd) else {
            return BAD_FD;
        };
        match op {
            0 | 1030 => self.assign(
                Fd {
                    id: d.id,
                    close: op == 1030,
                },
                arg,
            ),
            1 => u64::from(d.close),
            2 => {
                self.slots[fd as usize] = Some(Fd {
                    close: arg & 1 != 0,
                    ..d
                });
                0
            }
            3 => {
                let o = self.object(d.id).unwrap();
                match o.kind {
                    Kind::Stream(n) => o.flags | u64::from(n != 0),
                    Kind::File(_) => o.flags,
                    _ => o.flags | 2,
                }
            }
            4 => {
                let o = self.object_mut(d.id).unwrap();
                let mask = if matches!(o.kind, Kind::File(_)) {
                    NONBLOCK | 0x400
                } else {
                    NONBLOCK
                };
                o.flags = (o.flags & !mask) | (arg & mask);
                0
            }
            _ => INVALID,
        }
    }

    fn read(&mut self, mem: &mut impl Memory, fd: u64, at: u64, count: u64) -> u64 {
        let Some(id) = self.id(fd) else {
            return BAD_FD;
        };
        let result = match &mut self.object_mut(id).unwrap().kind {
            Kind::Queue(_) | Kind::File(_) | Kind::Stream(_) => INVALID,
            Kind::Counter {
                count: value,
                semaphore,
            } => {
                if count < 8 {
                    return INVALID;
                }
                if *value == 0 {
                    return AGAIN;
                }
                let n = if *semaphore { 1 } else { *value };
                if !mem.write(at, &n.to_le_bytes()) {
                    return FAULT;
                }
                *value -= n;
                8
            }
            Kind::Pair { peer, bytes } => {
                if count == 0 {
                    return 0;
                }
                if bytes.is_empty() {
                    let peer = *peer;
                    return if self.object(peer).is_none() {
                        0
                    } else {
                        AGAIN
                    };
                }
                let n = bytes.len().min(count as usize);
                if !mem.write(at, &bytes.make_contiguous()[..n]) {
                    return FAULT;
                }
                bytes.drain(..n);
                n as u64
            }
        };
        // Rearm edge-triggered input once a reader has drained the source.
        let ready = self.ready(id);
        for f in &mut self.objects {
            if let Kind::Queue(watches) = &mut f.kind {
                for w in watches.iter_mut().filter(|w| w.id == id) {
                    w.last &= ready;
                }
            }
        }
        result
    }

    fn write(&mut self, mem: &impl Memory, fd: u64, at: u64, count: u64) -> u64 {
        let Some(id) = self.id(fd) else {
            return BAD_FD;
        };
        match &mut self.object_mut(id).unwrap().kind {
            Kind::Queue(_) | Kind::File(_) | Kind::Stream(_) => INVALID,
            Kind::Counter { count: value, .. } => {
                if count != 8 {
                    return INVALID;
                }
                let Some(data) = mem.read(at, 8) else {
                    return FAULT;
                };
                let n = word(data);
                if n == u64::MAX {
                    return INVALID;
                }
                if u64::MAX - *value <= n {
                    return AGAIN;
                }
                *value += n;
                8
            }
            Kind::Pair { peer, .. } => {
                let peer = *peer;
                let Some(Object {
                    kind: Kind::Pair { bytes, .. },
                    ..
                }) = self.object_mut(peer)
                else {
                    return -32i64 as u64;
                };
                let n = (CAPACITY - bytes.len()).min(count as usize);
                if n == 0 {
                    return if count == 0 { 0 } else { AGAIN };
                }
                let Some(data) = mem.read(at, n) else {
                    return FAULT;
                };
                bytes.extend(data);
                n as u64
            }
        }
    }

    fn ready(&self, id: u64) -> u32 {
        match self.object(id).map(|o| &o.kind) {
            Some(Kind::Stream(0)) => IN,
            Some(Kind::Stream(_)) => OUT,
            Some(Kind::File(_)) => IN | OUT,
            Some(Kind::Counter { count, .. }) => {
                u32::from(*count != 0) * IN | u32::from(*count < u64::MAX - 1) * OUT
            }
            Some(Kind::Pair { peer, bytes }) => {
                let input = u32::from(!bytes.is_empty()) * IN;
                match self.object(*peer).map(|o| &o.kind) {
                    Some(Kind::Pair { bytes, .. }) => {
                        input | u32::from(bytes.len() < CAPACITY) * OUT
                    }
                    _ => input | HUP | IN | 0x2000,
                }
            }
            _ => 0,
        }
    }

    fn control(&mut self, mem: &impl Memory, epfd: u64, op: u64, fd: u64, at: u64) -> u64 {
        let (Some(ep), Some(id)) = (self.id(epfd), self.id(fd)) else {
            return BAD_FD;
        };
        if matches!(self.object(id).unwrap().kind, Kind::File(_)) {
            return -1i64 as u64;
        }
        if matches!(self.object(id).unwrap().kind, Kind::Queue(_)) {
            return INVALID;
        }
        let Kind::Queue(watches) = &mut self.object_mut(ep).unwrap().kind else {
            return INVALID;
        };
        let existing = watches.iter().position(|w| w.id == id);
        if op == 2 {
            if let Some(i) = existing {
                watches.remove(i);
                return 0;
            }
            return NO_ENTRY;
        }
        let Some(e) = mem.read(at, 12) else {
            return FAULT;
        };
        let w = Watch {
            id,
            wanted: number(e),
            data: word(&e[4..]),
            last: 0,
            enabled: true,
        };
        match (op, existing) {
            (1, None) => watches.push(w),
            (1, Some(_)) => return -17i64 as u64,
            (3, Some(i)) => watches[i] = w,
            (3, None) => return NO_ENTRY,
            _ => return INVALID,
        }
        0
    }

    fn events(
        &mut self,
        mem: &mut impl Memory,
        fd: u64,
        at: u64,
        max: u64,
        timeout: u64,
    ) -> Result {
        use Result::{Return, Wait};
        if (max as i32) <= 0 {
            return Return(INVALID);
        }
        let Some(id) = self.id(fd) else {
            return Return(BAD_FD);
        };
        let Kind::Queue(watches) = &self.object(id).unwrap().kind else {
            return Return(INVALID);
        };
        let mut events = Vec::new();
        let mut processed = Vec::new();
        for (i, w) in watches.iter().enumerate().filter(|(_, w)| w.enabled) {
            let ready = self.ready(w.id) & (w.wanted | HUP);
            let fresh = if w.wanted & EDGE == 0 {
                ready
            } else {
                ready & !w.last
            };
            processed.push((i, ready, fresh != 0));
            if fresh == 0 {
                continue;
            }
            events.extend_from_slice(&fresh.to_le_bytes());
            events.extend_from_slice(&w.data.to_le_bytes());
            if events.len() / 12 == max as usize {
                break;
            }
        }
        if !events.is_empty() && !mem.write(at, &events) {
            return Return(FAULT);
        }
        let Kind::Queue(watches) = &mut self.object_mut(id).unwrap().kind else {
            unreachable!()
        };
        for (i, ready, delivered) in processed {
            watches[i].last = ready;
            watches[i].enabled = !delivered || watches[i].wanted & ONESHOT == 0;
        }
        if events.is_empty() && timeout as i32 != 0 {
            let end = (timeout as i32 > 0).then(|| {
                mem.now()
                    .saturating_add(u64::from(timeout as u32) * 1_000_000)
            });
            return Wait(end);
        }
        Return((events.len() / 12) as u64)
    }

    fn poll(&self, mem: &mut impl Memory, at: u64, n: u64) -> u64 {
        if n > MAX_FDS as u64 {
            return INVALID;
        }
        if n == 0 {
            return 0;
        }
        let Some(data) = mem.read(at, n as usize * 8) else {
            return FAULT;
        };
        let mut entries = data.to_vec();
        let mut count = 0;
        for row in entries.chunks_exact_mut(8) {
            let fd = number(row) as i32;
            let mask = u16::from_le_bytes([row[4], row[5]]) as u32;
            let ready = match fd {
                ..0 => 0,
                _ => self
                    .id(fd as u64)
                    .map_or(32, |id| self.ready(id) & (mask | HUP)),
            };
            row[6..8].copy_from_slice(&(ready as u16).to_le_bytes());
            if ready != 0 {
                count += 1;
            }
        }
        if copyout(mem, at, &entries) == 0 {
            count
        } else {
            FAULT
        }
    }

    pub(super) fn call(
        &mut self,
        mem: &mut impl Memory,
        nr: u64,
        [a, b, c, d, e, _]: [u64; 6],
    ) -> Option<Result> {
        use Result::{Changed, Return};
        let changed = |n| {
            if (n as i64) < 0 {
                Return(n)
            } else {
                Changed(n)
            }
        };
        Some(match nr {
            0 | 1 | 20 if self.stream(a).is_some() => return None,
            0 => changed(self.read(mem, a, b, c)),
            1 => changed(self.write(mem, a, b, c)),
            // Never forward a reused slot to a historical console stream.
            20 => Return(if self.slot(a).is_none() { BAD_FD } else { super::NOSYS }),
            16 => Return(if self.slot(a).is_none() { BAD_FD } else { -25i64 as u64 }),
            3 => changed(self.close(a)),
            7 => Return(self.poll(mem, a, b)),
            32 => Return(self.fcntl(a, 0, 0)),
            33 => changed(self.duplicate_to(a, b, 0, false)),
            292 => changed(self.duplicate_to(a, b, c, true)),
            53 => Return(self.pair(mem, a, b, c, d)),
            72 => Return(self.fcntl(a, b, c)),
            213 if (a as i32) > 0 => Return(self.open(0, Kind::Queue(Vec::new()))),
            232 | 281 if nr == 232 || e == 0 => self.events(mem, a, b, c, d),
            233 => changed(self.control(mem, a, b, c, d)),
            284 | 290 => {
                let flags = if nr == 290 { b } else { 0 };
                Return(if flags & !(CLOEXEC | NONBLOCK | 1) != 0 {
                    INVALID
                } else {
                    self.open(
                        flags,
                        Kind::Counter {
                            count: u64::from(a as u32),
                            semaphore: flags & 1 != 0,
                        },
                    )
                })
            }
            291 => Return(if a & !CLOEXEC != 0 {
                INVALID
            } else {
                self.open(a, Kind::Queue(Vec::new()))
            }),
            _ => return None,
        })
    }
}
