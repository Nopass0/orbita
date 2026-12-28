//! Each thread retains one logical CPU through its registration, including
//! single entries between pairs. A signal or preemption can abort a sequence.
//! Linux uses a signed marker before the application-provided abort entry.
use super::{Machine, Registers, Result};
use crate::memory::Memory;

const SIZE: u64 = 32;
const UNREGISTER: u64 = 1;
const PREEMPT: u32 = 1;
const SIGNAL: u32 = 2;

#[derive(Clone, Copy)]
pub(in crate::runtime) struct Registration {
    at: u64,
    signature: u32,
}

fn cpu_ids(cpu: u32) -> u64 {
    u64::from(cpu) | (u64::from(cpu) << 32)
}

#[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
impl Registration {
    pub(super) fn idle(self, vm: &Memory, cpu: u32) -> bool {
        // Check the whole ABI record in a single stopped-root read. No
        // pointer to it is retained during entry. An active rseq_cs,
        // unreadable registration or altered ID keeps this turn serial.
        let mut data = [0; SIZE as usize];
        vm.copy_out_for_update(self.at, &mut data).is_ok()
            && data[..8] == cpu_ids(cpu).to_le_bytes()
            && data[8..16] == [0; 8]
            && data[20..28] == (u64::from(cpu) << 32).to_le_bytes()
    }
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
            // A retired registration must not expose a stale mm_cid.
            // Leave rseq_cs, flags and caller-owned padding alone.
            self.vm.put(at, u64::from(u32::MAX) << 32)?;
            #[cfg(all(feature = "parallel-quantum", not(feature = "tools")))]
            if self.parallel.enabled() {
                self.vm.put(at + 20, 0)?;
            }
            self.local.rseq = None;
            return Ok(0);
        }
        if flags != 0 {
            return Err(22);
        }
        self.vm.writable(at, SIZE as usize)?;
        // cpu_id_start and cpu_id agree. There is one NUMA node. Each
        // simultaneous thread has its own mm_cid, even on a serial turn.
        // Keep rseq_cs, flags and any caller-owned padding unchanged.
        let cpu = self.local.cpu_id();
        self.vm.put(at, cpu_ids(cpu))?;
        self.vm.put(at + 20, u64::from(cpu) << 32)?;
        self.local.rseq = Some(Registration { at, signature });
        Ok(0)
    }

    pub(in crate::runtime) fn interrupt_rseq(
        &mut self,
        r: &mut Registers,
        signal: bool,
    ) -> Result<()> {
        interrupt(&mut self.vm, self.local.rseq, r, signal)
    }
}

pub(super) fn interrupt(
    vm: &mut Memory,
    registration: Option<Registration>,
    r: &mut Registers,
    signal: bool,
) -> Result<()> {
    let Some(Registration { at, signature }) = registration else {
        return Ok(());
    };
    let cs = vm.word(at + 8)?;
    if cs == 0 {
        return Ok(());
    }
    if !cs.is_multiple_of(SIZE) {
        return Err(14);
    }
    vm.readable(cs, SIZE as usize)?;
    let read_u32 = |key| -> Result<u32> {
        let mut bytes = [0; 4];
        vm.copy_out(key, &mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    };
    let version = read_u32(cs)?;
    let flags = read_u32(cs + 4)? | read_u32(at + 16)?;
    let first = vm.word(cs + 8)?;
    let span = vm.word(cs + 16)?;
    let abort = vm.word(cs + 24)?;
    let end = first.checked_add(span).ok_or(14)?;
    if version != 0 || flags & !7 != 0 || (first..end).contains(&abort) {
        return Err(14);
    }
    if (first..end).contains(&r.rip) {
        if flags & (if signal { SIGNAL } else { PREEMPT }) != 0 {
            return Ok(());
        }
        let marker = abort.checked_sub(4).ok_or(14)?;
        if read_u32(marker)? != signature || !vm.executable_at(abort) {
            return Err(14);
        }
        vm.put(at + 8, 0)?;
        r.rip = abort;
    } else {
        // The critical section has not begun or already committed.
        vm.put(at + 8, 0)?;
    }
    Ok(())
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
