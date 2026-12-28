//! Restartable sequences on the private single-CPU scheduler. A migration
//! cannot occur, but another thread or a signal can interrupt a sequence.
//! Linux uses a signed marker before the application-provided abort entry.
use super::{Machine, Registers, Result};

const SIZE: u64 = 32;
const UNREGISTER: u64 = 1;
const PREEMPT: u32 = 1;
const SIGNAL: u32 = 2;

#[derive(Clone, Copy)]
pub(in crate::runtime) struct Registration {
    at: u64,
    signature: u32,
}

impl Machine<'_> {
    pub(in crate::runtime) fn check_fork_rseq(&self) -> Result<()> {
        if let Some(record) = self.local.rseq {
            self.vm.fork_writable(record.at, SIZE as usize)?;
        }
        Ok(())
    }

    pub(in crate::runtime) fn rseq(
        &mut self,
        at: u64,
        len: u64,
        flags: u64,
        signature: u32,
    ) -> Result<u64> {
        if !at.is_multiple_of(SIZE) || len != SIZE || flags & !UNREGISTER != 0 {
            return Err(22);
        }
        if let Some(old) = self.local.rseq {
            if old.at != at {
                return Err(22);
            }
            if old.signature != signature {
                return Err(1);
            }
            if flags == 0 {
                return Err(16);
            }
            // Reset the current CPU ID. Other fields belong to the caller.
            self.vm.put(at, u64::from(u32::MAX) << 32)?;
            self.local.rseq = None;
            return Ok(0);
        }
        if flags != 0 {
            return Err(22);
        }
        self.vm.writable(at, SIZE as usize)?;
        // CPU and node zero identify the single execution domain. Keep
        // rseq_cs, flags and any caller-owned padding unchanged.
        self.vm.put(at, 0)?;
        self.vm.put(at + 20, 0)?;
        self.local.rseq = Some(Registration { at, signature });
        Ok(0)
    }

    pub(in crate::runtime) fn interrupt_rseq(
        &mut self,
        r: &mut Registers,
        signal: bool,
    ) -> Result<()> {
        let Some(Registration { at, signature }) = self.local.rseq else {
            return Ok(());
        };
        let cs = self.vm.word(at + 8)?;
        if cs == 0 {
            return Ok(());
        }
        if !cs.is_multiple_of(SIZE) {
            return Err(14);
        }
        self.vm.readable(cs, SIZE as usize)?;
        let version = self.u32_at(cs)?;
        let flags = self.u32_at(cs + 4)? | self.u32_at(at + 16)?;
        let first = self.vm.word(cs + 8)?;
        let span = self.vm.word(cs + 16)?;
        let abort = self.vm.word(cs + 24)?;
        let end = first.checked_add(span).ok_or(14)?;
        if version != 0 || flags & !7 != 0 || (first..end).contains(&abort) {
            return Err(14);
        }
        if (first..end).contains(&r.rip) {
            if flags & (if signal { SIGNAL } else { PREEMPT }) != 0 {
                return Ok(());
            }
            let marker = abort.checked_sub(4).ok_or(14)?;
            if self.u32_at(marker)? != signature || !self.vm.executable_at(abort) {
                return Err(14);
            }
            self.vm.put(at + 8, 0)?;
            r.rip = abort;
        } else {
            // The critical section has not begun or already committed.
            self.vm.put(at + 8, 0)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    const SIG: u32 = 0x5305_3053;

    #[test]
    fn register_rejects_bad_size_and_unregistration_checks_identity() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let at = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(m.rseq(at + 1, 32, 0, SIG), Err(22));
        assert_eq!(m.rseq(at, 16, 0, SIG), Err(22));
        assert_eq!(m.rseq(at, 32, 1, SIG), Err(22));
        assert_eq!(m.rseq(at, 32, 0, SIG), Ok(0));
        assert_eq!(m.vm.word(at), Ok(0));
        assert!(m.local.child().rseq.is_none());
        assert_eq!(m.rseq(at, 32, 0, SIG), Err(16));
        assert_eq!(m.rseq(at, 32, 1, SIG + 1), Err(1));
        assert_eq!(m.rseq(at, 32, 1, SIG), Ok(0));
        assert_eq!(m.vm.word(at), Ok(0xffff_ffff_0000_0000));
        assert!(m.local.rseq.is_none());
    }

    #[test]
    fn preemption_redirects_only_uncommitted_sequences_to_a_verified_rx_target() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let at = m.vm.allocate(8192, 4096, 3).unwrap();
        let cs = at + 128;
        let code = at + 4096;
        let abort = code + 128;
        let mut r = Registers {
            rip: code + 6,
            ..Default::default()
        };
        m.rseq(at, 32, 0, SIG).unwrap();
        for (addr, v) in [
            (at + 8, cs),
            (cs + 8, code),
            (cs + 16, 16),
            (cs + 24, abort),
        ] {
            m.vm.put(addr, v).unwrap();
        }
        assert_eq!(m.interrupt_rseq(&mut r, false), Err(14));
        assert_eq!(r.rip, code + 6);
        m.vm.write(abort - 4, &SIG.to_le_bytes()).unwrap();
        assert_eq!(m.interrupt_rseq(&mut r, false), Err(14));
        m.vm.protect(code, 4096, 5).unwrap();
        assert_eq!(m.interrupt_rseq(&mut r, false), Ok(()));
        assert_eq!(r.rip, abort);
        assert_eq!(m.vm.word(at + 8), Ok(0));
        m.vm.put(at + 8, cs).unwrap();
        r.rip = code + 16;
        m.interrupt_rseq(&mut r, true).unwrap();
        assert_eq!(r.rip, code + 16);
        assert_eq!(m.vm.word(at + 8), Ok(0));
        m.vm.put(at + 8, cs).unwrap();
        m.vm.put(cs, u64::from(PREEMPT) << 32).unwrap();
        r.rip = code;
        m.interrupt_rseq(&mut r, false).unwrap();
        assert_eq!(m.vm.word(at + 8), Ok(cs));
        m.interrupt_rseq(&mut r, true).unwrap();
        assert_eq!(r.rip, abort);
        assert_eq!(m.vm.word(at + 8), Ok(0));
    }
}
