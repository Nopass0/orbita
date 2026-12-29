//! x86-64 rt_tgsigqueueinfo, scoped to the running process.
//! The sender supplies data, never an authority to access another process.
use super::{Family, KILL, Local, Machine, Result, STOP, bit};

// The x86-64 kernel's first real-time signal is 32 (libc reserves two).
const REALTIME: u64 = 32;
const LIMIT: usize = 128;
const SI_TKILL: i32 = -6;

impl Local {
    // Each record is private to the target. Signal numbers are normalized
    // by the sender, so byte zero is always in 1..=64 on this little-endian ABI.
    pub(in super::super) fn stage(&mut self, sig: u64, info: &[u8; 128]) -> Result<()> {
        let mask = bit(sig)?;
        if self.pending & mask != 0 && sig < REALTIME {
            return Ok(());
        }
        if self.queued.len() >= LIMIT {
            return Err(11);
        }
        self.queued.try_reserve(1).map_err(|_| 11)?;
        self.queued.push(*info);
        Ok(())
    }

    pub(super) fn queued_info(&self, sig: u64) -> Option<&[u8; 128]> {
        self.queued.iter().find(|bytes| u64::from(bytes[0]) == sig)
    }

    pub(super) fn remove_info(&mut self, sig: u64) {
        if let Some(idx) = self
            .queued
            .iter()
            .position(|bytes| u64::from(bytes[0]) == sig)
        {
            self.queued.remove(idx);
        }
        if sig >= REALTIME && self.queued_info(sig).is_some() {
            self.pending |= 1 << (sig - 1);
        }
    }

    // Keep a parent's real-time signal in the same FIFO as messages
    // directed to this thread. Standard signals use the first sender.
    pub(in super::super) fn parent_info(&mut self, bit: u64, sender: u64, uid: u32) -> Result<()> {
        let sig = u64::from(bit.trailing_zeros()) + 1;
        if sig >= REALTIME {
            return self.stage(sig, &Self::encode_info(sig, sender, uid, None));
        }
        self.record_sender(bit, sender);
        Ok(())
    }

    pub(super) fn regular_info(sig: u64, family: &Family) -> [u8; 128] {
        Self::encode_info(sig, family.local_pid(), family.userns().uid(), None)
    }
}

impl Machine<'_> {
    #[cold]
    pub(super) fn queue_info(&mut self, a: u64, b: u64, c: u64, address: u64) -> Result<u64> {
        // Copy all bytes before changing a pending bit or waking a receiver.
        let mut info = [0; 128];
        self.vm.copy_out(address, &mut info)?;
        let pid = (a as u32) as u64;
        let tid = (b as u32) as u64;
        let sig = (c as u32) as u64;
        if !(1..=i32::MAX as u64).contains(&pid)
            || !(1..=i32::MAX as u64).contains(&tid)
            || sig > 64
        {
            return Err(22);
        }
        if pid != self.family.local_pid() || (tid != self.tid && !self.tasks.exists(tid)) {
            return Err(3);
        }
        let code = i32::from_le_bytes(info[8..12].try_into().unwrap());
        if (code >= 0 || code == SI_TKILL) && tid != self.tid {
            return Err(1);
        }
        if sig == 0 {
            return Ok(0);
        }
        if sig == STOP {
            return Err(95);
        }
        if sig == KILL {
            self.terminate_signal(sig);
            return Ok(0);
        }
        if self.dispositions[sig as usize - 1].handler == 1 {
            return Ok(0);
        }
        info[..4].copy_from_slice(&(sig as u32).to_le_bytes());
        if code == SI_TKILL {
            info[8..12].fill(0);
        }
        let posted = self.post_info(tid, sig, &info);
        #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
        if sig == 5 && tid == self.tid && posted.is_ok()
            && let Some(stats) = &mut self.metrics
            && !stats.breakpoints.origin.is_empty()
        {
            stats.breakpoints.queued_self = stats.breakpoints.queued_self.saturating_add(1);
        }
        posted
    }

    pub(super) fn post_info(&mut self, tid: u64, sig: u64, info: &[u8; 128]) -> Result<u64> {
        let mask = bit(sig)?;
        if tid == self.tid {
            self.local.stage(sig, info)?;
            self.local.queue(mask);
        } else {
            self.tasks.notify_info(tid, sig, mask, info)?;
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests;
