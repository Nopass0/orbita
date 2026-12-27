//! Process-local priority-inheritance futexes. Only one guest thread can
//! run between scheduler stops, so modifying both the owner word and ready
//! queue in one syscall is atomic with respect to other guest threads.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Block, Instant, Machine, Result};

pub(super) const TID: u32 = 0x3fff_ffff;
pub(super) const OWNER_DIED: u32 = 1 << 30;
pub(super) const WAITERS: u32 = 1 << 31;

impl Machine<'_> {
    pub(super) fn pi_futex(&mut self, key: u64, op: u64, at: u64, realtime: bool) -> Result<u64> {
        if realtime && op != 13 {
            return Err(38);
        }
        let timeout = if matches!(op, 6 | 13) && at != 0 {
            Some(self.deadline(at, true, op == 6 || realtime)?)
        } else {
            None
        };
        self.vm.writable(key, 4)?;
        let word = self.u32_at(key)?;
        let owner = word & TID;
        let me = self.tid as u32;
        if self
            .tasks
            .pending
            .iter()
            .any(|t| matches!(t.wait, Some(Block::Futex { key: k, .. }) if k == key))
        {
            return Err(22);
        }
        if op == 7 {
            if owner != me {
                return Err(1);
            }
            return self.handoff(key, false);
        }
        if owner == 0 {
            self.vm
                .write(key, &(me | (word & OWNER_DIED)).to_le_bytes())?;
            return Ok(0);
        }
        if owner == me {
            return Err(35);
        }
        let end = self.pi_owner(owner)?;
        if op == 8 {
            return Err(11);
        }
        if timeout.is_some_and(|t| t <= Instant::now()) {
            return Err(110);
        }
        self.vm.write(key, &(word | WAITERS).to_le_bytes())?;
        self.tasks.wait = Some(Block::Pi { key, timeout });
        // All threads have the same baseline priority. Give the next
        // quantum to the runnable owner at the end of the chain without
        // disturbing FIFO order among blocked waiters.
        if self.tasks.pending[end].wait.is_none() {
            let t = self.tasks.pending.remove(end).unwrap();
            self.tasks.pending.push_front(t);
        }
        Ok(0)
    }

    fn pi_owner(&self, mut owner: u32) -> Result<usize> {
        for _ in 0..self.tasks.pending.len() {
            let i = self
                .tasks
                .pending
                .iter()
                .position(|t| t.tid == u64::from(owner))
                .ok_or(3)?;
            let Some(Block::Pi { key, .. }) = self.tasks.pending[i].wait else {
                return Ok(i);
            };
            owner = self.u32_at(key)? & TID;
            if owner == self.tid as u32 {
                return Err(35);
            }
        }
        if self.tasks.pending.is_empty() {
            Err(3)
        } else {
            Err(35)
        }
    }

    fn handoff(&mut self, key: u64, died: bool) -> Result<u64> {
        let now = Instant::now();
        let mut queued = self.tasks.pending.iter().enumerate().filter(|(_, t)| {
            matches!(t.wait, Some(Block::Pi {key:k,timeout})
                if k == key && timeout.is_none_or(|when| when > now))
        });
        let Some((i, t)) = queued.next() else {
            let unowned = if died { OWNER_DIED } else { 0 };
            self.vm.write(key, &unowned.to_le_bytes())?;
            return Ok(0);
        };
        let mut owner = t.tid as u32;
        if died {
            owner |= OWNER_DIED;
        }
        if queued.next().is_some() {
            owner |= WAITERS;
        }
        self.vm.write(key, &owner.to_le_bytes())?;
        let mut next = self.tasks.pending.remove(i).unwrap();
        next.wait = None;
        next.regs.rax = 0;
        self.tasks.pending.push_front(next);
        Ok(0)
    }

    pub(super) fn release_pi(&mut self) {
        // A userspace fast path can acquire a lock without any syscall.
        // Discover contended locks from their wait queues at thread exit.
        let mut keys = Vec::new();
        for t in &self.tasks.pending {
            if let Some(Block::Pi { key, .. }) = t.wait
                && !keys.contains(&key)
                && self
                    .u32_at(key)
                    .is_ok_and(|word| word & TID == self.tid as u32)
            {
                keys.push(key);
            }
        }
        for key in keys {
            if self.handoff(key, true).is_err() {
                for t in &mut self.tasks.pending {
                    if matches!(t.wait, Some(Block::Pi {key:k,..}) if key == k) {
                        t.wait = None;
                        t.regs.rax = (-14i64) as u64;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{runtime::Registers, store::Store};

    fn task(m: &mut Machine<'_>, stack: u64) -> u64 {
        m.thread(&Registers::default(), [0x10100, stack, 0, 0, 0, 0])
            .unwrap()
    }

    #[test]
    fn lock_validates_owner_and_releases_only_from_the_owner() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(m.futex([0, 6, 0, 0, 0, 0]), Err(14));
        assert_eq!(m.futex([p + 1, 6, 0, 0, 0, 0]), Err(22));
        assert_eq!(m.futex([p, 7, 0, 0, 0, 0]), Err(1));
        assert_eq!(m.futex([p, 6, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.u32_at(p), Ok(1));
        assert_eq!(m.futex([p, 8, 0, 0, 0, 0]), Err(35));
        assert_eq!(m.futex([p, 7, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.u32_at(p), Ok(0));
        m.vm.write(p, &77u32.to_le_bytes()).unwrap();
        assert_eq!(m.futex([p, 134, 0, 0, 0, 0]), Err(3));
        assert_eq!(m.u32_at(p), Ok(77));
    }

    #[test]
    fn owner_runs_before_unrelated_threads_and_transfers_in_fifo_order() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(12288, 4096, 3).unwrap();
        let mut r = Registers::default();
        let first = task(&mut m, p + 8192);
        let second = task(&mut m, p + 12288);
        assert_eq!(m.futex([p, 134, 0, 0, 0, 0]), Ok(0));
        for id in [first, second] {
            m.rotate(&mut r, true).unwrap();
            assert_eq!(m.tid, id);
            assert_eq!(m.futex([p, 135, 0, 0, 0, 0]), Err(1));
            assert_eq!(m.futex([p, 136, 0, 0, 0, 0]), Err(11));
            assert_eq!(m.futex([p, 13, 0, p + 16, 0, 0]), Err(110));
            assert_eq!(m.futex([p, 134, 0, 0, 0, 0]), Ok(0));
            m.rotate(&mut r, false).unwrap();
            assert_eq!(m.tid, 1);
            assert_eq!(m.u32_at(p), Ok(1 | WAITERS));
            assert_eq!(m.futex([p, 1, 1, 0, 0, 0]), Err(22));
        }
        for (next, flags) in [(first, WAITERS), (second, 0)] {
            assert_eq!(m.futex([p, 135, 0, 0, 0, 0]), Ok(0));
            assert_eq!(m.u32_at(p), Ok(next as u32 | flags));
            m.rotate(&mut r, true).unwrap();
            assert_eq!((m.tid, r.rax), (next, 0));
        }
        assert_eq!(m.futex([p, 135, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.u32_at(p), Ok(0));
    }

    #[test]
    fn pi_chain_rejects_deadlock_and_notifies_waiter_of_owner_death() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let mut r = Registers::default();
        let child = task(&mut m, p + 8192);
        assert_eq!(m.futex([p, 6, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.futex([p + 4, 8, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.futex([p, 13 | 256, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.futex([p + 4, 6, 0, 0, 0, 0]), Err(35));
        m.exit_thread(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, child);
        assert_eq!(m.u32_at(p), Ok(child as u32 | OWNER_DIED));
        assert_eq!(m.futex([p, 7, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.u32_at(p), Ok(0));
    }

    #[test]
    fn expired_waiter_cannot_inherit_or_block_a_subsequent_unlock() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        let mut r = Registers::default();
        let child = task(&mut m, p + 8192);
        assert_eq!(m.futex([p, 6, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.futex([p, 6, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        m.tasks.pending.front_mut().unwrap().wait = Some(Block::Pi {
            key: p,
            timeout: Some(Instant::now()),
        });
        assert_eq!(m.futex([p, 7, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.u32_at(p), Ok(0));
        m.rotate(&mut r, true).unwrap();
        assert_eq!((m.tid, r.rax as i64), (child, -110));
    }
}
