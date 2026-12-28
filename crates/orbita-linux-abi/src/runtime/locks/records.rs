//! POSIX byte-range locks in the ELF family. They are owned by a process,
//! independent of BSD flock. A successful replacement splits only ranges
//! held by that process. The exclusive upper bound can represent EOF.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Lease, Result};
const EOF: u64 = 1 << 63;
const LIMIT: usize = 1024;
const READ: u16 = 0;
const WRITE: u16 = 1;
const UNLOCK: u16 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::runtime) struct Record {
    owner: u64,
    kind: u16,
    from: u64,
    until: u64,
}

impl Record {
    pub(in crate::runtime) fn parse(
        raw: &[u8; 32],
        owner: u64,
        pos: usize,
        size: usize,
        access: u64,
        query: bool,
    ) -> Result<Self> {
        let kind = u16::from_le_bytes([raw[0], raw[1]]);
        if kind > UNLOCK || query && kind == UNLOCK {
            return Err(22);
        }
        if !query && (kind == WRITE && access & 3 == 0 || kind == READ && access & 3 == 1) {
            return Err(9);
        }
        let base = match u16::from_le_bytes([raw[2], raw[3]]) {
            0 => 0,
            1 => pos as i128,
            2 => size as i128,
            _ => return Err(22),
        };
        let start = base + i64::from_le_bytes(raw[8..16].try_into().unwrap()) as i128;
        let length = i64::from_le_bytes(raw[16..24].try_into().unwrap()) as i128;
        let (from, until) = match length {
            0 => (start, EOF as i128),
            n if n > 0 => (start, start + n),
            n => (start + n, start),
        };
        if from < 0 {
            return Err(22);
        }
        if start >= i128::from(EOF) || until > i128::from(EOF) {
            return Err(75);
        }
        Ok(Self {
            owner,
            kind,
            from: from as u64,
            until: until as u64,
        })
    }
    fn overlaps(self, peer: Self) -> bool {
        self.from < peer.until && peer.from < self.until
    }
    fn conflict(self, records: &[Self]) -> Option<Self> {
        records.iter().copied().find(|r| {
            r.owner != self.owner
                && self.kind != UNLOCK
                && (r.kind == WRITE || self.kind == WRITE)
                && self.overlaps(*r)
        })
    }
}

impl Lease {
    pub(in crate::runtime) fn query(
        &self,
        wanted: Record,
        buf: &mut [u8; 32],
        visible: impl FnOnce(u64) -> u64,
    ) {
        if let Some(lock) = wanted.conflict(&self.state.borrow().records) {
            let len = if lock.until == EOF {
                0
            } else {
                lock.until - lock.from
            };
            buf[..2].copy_from_slice(&lock.kind.to_le_bytes());
            buf[2..4].fill(0);
            buf[8..16].copy_from_slice(&lock.from.to_le_bytes());
            buf[16..24].copy_from_slice(&len.to_le_bytes());
            buf[24..28].copy_from_slice(&(visible(lock.owner) as i32).to_le_bytes());
        } else {
            buf[..2].copy_from_slice(&UNLOCK.to_le_bytes());
        }
    }

    pub(in crate::runtime) fn release_pid(&self, owner: u64) {
        self.state.borrow_mut().records.retain(|r| r.owner != owner);
    }

    pub(in crate::runtime) fn record(&self, mut wanted: Record) -> Result<u64> {
        let mut state = self.state.borrow_mut();
        let held = &mut state.records;
        if wanted.conflict(held).is_some() {
            return Err(11);
        }
        if held.is_empty() {
            if wanted.kind != UNLOCK {
                held.push(wanted);
            }
            return Ok(0);
        }
        let mut next = Vec::with_capacity(held.len() + 2);
        for &r in held.iter() {
            if r.owner == wanted.owner
                && r.kind == wanted.kind
                && wanted.from <= r.until
                && r.from <= wanted.until
            {
                wanted.from = wanted.from.min(r.from);
                wanted.until = wanted.until.max(r.until);
            } else if r.owner == wanted.owner && wanted.overlaps(r) {
                if r.from < wanted.from {
                    next.push(Record {
                        until: wanted.from,
                        ..r
                    });
                }
                if r.until > wanted.until {
                    next.push(Record {
                        from: wanted.until,
                        ..r
                    });
                }
            } else {
                next.push(r);
            }
        }
        if wanted.kind != UNLOCK {
            next.push(wanted);
        }
        if next.len() > LIMIT {
            return Err(37);
        }
        next.sort_unstable_by_key(|r| r.from);
        *held = next;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Machine, Store, locks::Registry};

    fn request(kind: u16, origin: u16, start: i64, len: i64) -> [u8; 32] {
        let mut buf = [0; 32];
        buf[..2].copy_from_slice(&kind.to_le_bytes());
        buf[2..4].copy_from_slice(&origin.to_le_bytes());
        buf[8..16].copy_from_slice(&start.to_le_bytes());
        buf[16..24].copy_from_slice(&len.to_le_bytes());
        buf
    }

    #[test]
    fn relative_reverse_and_unbounded_ranges_are_checked_before_locking() {
        let rec = |origin, start, len| {
            Record::parse(&request(WRITE, origin, start, len), 9, 3, 10, 2, false)
        };
        assert_eq!(
            rec(2, 0, -7),
            Ok(Record {
                owner: 9,
                kind: WRITE,
                from: 3,
                until: 10
            })
        );
        assert_eq!(rec(1, -3, 0).unwrap().until, EOF);
        assert_eq!(rec(4, 0, 0), Err(22));
        assert_eq!(rec(1, 0, -4), Err(22));
        assert_eq!(rec(0, i64::MAX, 2), Err(75));
        assert_eq!(rec(1, i64::MAX, -1), Err(75));
        assert_eq!(
            Record::parse(&request(WRITE, 0, 0, 0), 2, 0, 0, 0, false),
            Err(9)
        );
    }

    #[test]
    fn range_conversion_only_splits_the_callers_records() {
        let mut reg = Registry::default();
        let a = reg.open("/a");
        let b = reg.open("/a");
        let r = |owner, kind, from, until| Record {
            owner,
            kind,
            from,
            until,
        };
        assert_eq!(a.record(r(1, READ, 0, EOF)), Ok(0));
        assert_eq!(b.record(r(2, READ, 0, 10)), Ok(0));
        assert_eq!(a.record(r(1, WRITE, 9, 20)), Err(11));
        assert_eq!(a.record(r(1, WRITE, 10, 20)), Ok(0));
        assert_eq!(b.record(r(2, READ, 10, 12)), Err(11));
        assert_eq!(a.record(r(1, UNLOCK, 12, 14)), Ok(0));
        assert_eq!(b.record(r(2, READ, 12, 14)), Ok(0));
        assert_eq!(b.record(r(2, WRITE, 9, 10)), Err(11));
        a.release_pid(1);
        assert_eq!(b.record(r(2, READ, 10, 12)), Ok(0));
        assert_eq!(b.state.borrow().records, vec![r(2, READ, 0, 14)]);
    }

    #[test]
    fn fcntl_reports_pid_and_closing_a_different_fd_releases_process_locks() {
        let mut fs = Store::new();
        fs.insert("/home/cache", vec![]);
        let mut m = Machine::new(&mut fs, false);
        let buf = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(buf, b"cache\0").unwrap();
        let a = m.files(2, [buf, 2, 0, 0, 0, 0]).unwrap();
        let b = m.files(2, [buf, 2, 0, 0, 0, 0]).unwrap();
        let peer = m.locks.open("/home/cache");
        let constraint = Record {
            owner: 42,
            kind: WRITE,
            from: 10,
            until: EOF,
        };
        peer.record(constraint).unwrap();
        m.vm.write(buf, &request(READ, 0, 0, 20)).unwrap();
        assert_eq!(m.files(72, [a, 6, buf, 0, 0, 0]), Err(11));
        assert_eq!(m.files(72, [a, 5, buf, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(buf + 8).unwrap(), 10);
        assert_eq!(m.vm.word(buf + 16).unwrap(), 0);
        assert_eq!(m.vm.word(buf + 24).unwrap(), 42);
        peer.release_pid(42);
        assert_eq!(m.files(72, [a, 7, buf, 0, 0, 0]), Ok(0));
        assert_eq!(peer.record(constraint), Err(11));
        assert_eq!(m.files(3, [b, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(peer.record(constraint), Ok(0));
        assert_eq!(m.files(72, [a, 5, buf + 4070, 0, 0, 0]), Err(14));
    }
}
