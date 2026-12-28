//! Linux capability requests never grant host rights. A private task
//! may retain a pre-existing namespace credential or irreversibly drop
//! it. Mapping a UID to zero does not confer any capability.
use super::{Machine, Result};

mod private;
mod sets;
pub(super) use private::Private;
pub(super) use sets::prctl;
use sets::EMPTY;

const V1: u32 = 0x1998_0330;
const V2: u32 = 0x2007_1026;
const V3: u32 = 0x2008_0522;

// A child may explicitly try to retain one permission after confinement.
// Keep only exact categories, never the masks, PID or guest addresses.
#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rejected {
    SysAdminOnly,
    SysChrootOnly,
    OtherBits,
    OtherTask,
}

#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
impl Rejected {
    fn classify(words: &[u8]) -> Self {
        // Linux v1/v2/v3 start with low effective, permitted and
        // inheritable words. A second record holds bits 32..63.
        if words[..4] == words[4..8] && words[8..].iter().all(|&b| b == 0) {
            let low = u32::from_le_bytes([words[0], words[1], words[2], words[3]]);
            if low == 1 << 21 {
                return Self::SysAdminOnly;
            }
            if low == 1 << 18 {
                return Self::SysChrootOnly;
            }
        }
        Self::OtherBits
    }
}

impl Machine<'_> {
    pub(super) fn capabilities(&mut self, set: bool, header: u64, data: u64) -> Result<u64> {
        let mut version = [0; 4];
        self.vm.copy_out(header, &mut version)?;
        let len = match u32::from_le_bytes(version) {
            V1 => 12,
            V2 | V3 => 24,
            _ => {
                self.vm.write(header, &V3.to_le_bytes())?;
                // A null capget buffer is a version negotiation.
                return if !set && data == 0 { Ok(0) } else { Err(22) };
            }
        };
        let mut id = [0; 4];
        self.vm
            .copy_out(header.checked_add(4).ok_or(14)?, &mut id)?;
        let tid = u32::from_le_bytes(id);
        let current = tid == 0 || u64::from(tid) == self.tid;
        if set {
            if !current {
                #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                self.family.probe_capset(Rejected::OtherTask);
                return Err(1);
            }
            let mut words = [0; 24];
            let sets = &mut words[..len];
            self.vm.copy_out(data, sets)?;
            if !self.local.private.restrict(&self.family, sets) {
                #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
                self.family.probe_capset(Rejected::classify(sets));
                return Err(1);
            }
        } else {
            if (tid as i32) < 0 {
                return Err(22);
            }
            let task = if current {
                &self.local
            } else {
                self.tasks.inactive_local(u64::from(tid)).ok_or(3)?
            };
            if data != 0 {
                let words = task.private.grants(&self.family).record();
                self.vm.write(data, &words[..len])?;
            }
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{runtime::Registers, store::Store};

    fn call(m: &mut Machine<'_>, nr: u64, h: u64, data: u64) -> Result<u64> {
        let mut regs = Registers {
            rax: nr,
            ..Default::default()
        };
        m.syscall(&mut regs, [h, data, 0, 0, 0, 0])
    }

    #[test]
    fn capset_accepts_only_empty_sets_with_the_exact_abi_width() {
        let mut tree = Store::new();
        let mut m = Machine::new(&mut tree, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for (version, width) in [(V1, 12), (V2, 24), (V3, 24)] {
            let data = p + 4096 - width;
            m.vm.put(p, u64::from(version)).unwrap();
            m.vm.write(data, &[255; 24][..width as usize]).unwrap();
            assert_eq!(call(&mut m, 125, p, data), Ok(0));
            assert_eq!(call(&mut m, 126, p, data), Ok(0));
            for offset in 0..width {
                m.vm.write(data + offset, &[1]).unwrap();
                assert_eq!(call(&mut m, 126, p, data), Err(1));
                assert_eq!(call(&mut m, 125, p, data), Ok(0));
                assert_eq!(call(&mut m, 126, p, data), Ok(0));
            }
            assert_eq!(call(&mut m, 126, p, data + 1), Err(14));
            assert_eq!(call(&mut m, 126, p, 0), Err(14));
        }
    }

    #[test]
    fn versions_and_targets_are_checked_before_changing_any_set() {
        let mut tree = Store::new();
        let mut m = Machine::new(&mut tree, false);
        let p = m.vm.allocate(8192, 4096, 3).unwrap();
        m.vm.put(p, 0).unwrap();
        assert_eq!(call(&mut m, 125, p, 0), Ok(0));
        assert_eq!(m.vm.word(p), Ok(u64::from(V3)));
        m.vm.put(p, 0).unwrap();
        assert_eq!(call(&mut m, 126, p, p + 32), Err(22));
        assert_eq!(m.vm.word(p), Ok(u64::from(V3)));
        let mut regs = Registers::default();
        let peer = m.thread(&regs, [0x10100, p + 8192, 0, 0, 0, 0]).unwrap();
        m.vm.put(p, u64::from(V3) | (peer << 32)).unwrap();
        assert_eq!(call(&mut m, 125, p, p + 32), Ok(0));
        assert_eq!(call(&mut m, 126, p, p + 32), Err(1));
        m.rotate(&mut regs, true).unwrap();
        assert_eq!(call(&mut m, 126, p, p + 32), Ok(0));
        m.exit_thread(0);
        m.rotate(&mut regs, false).unwrap();
        assert_eq!(call(&mut m, 125, p, p + 32), Err(3));
        m.vm.put(p, u64::from(V3) | (u64::from(u32::MAX) << 32))
            .unwrap();
        assert_eq!(call(&mut m, 125, p, p + 32), Err(22));
        assert_eq!(call(&mut m, 126, p, p + 32), Err(1));
    }
}

#[cfg(all(test, feature = "syscall-tail", not(feature = "tools")))]
mod diagnostics {
    use super::*;
    use crate::{runtime::Registers, store::Store};
    use alloc::string::ToString;

    #[test]
    fn only_a_matching_effective_and_permitted_pair_has_a_single_label() {
        for (bit, expected) in [(21, Rejected::SysAdminOnly), (18, Rejected::SysChrootOnly)] {
            let mut words = [0; 24];
            for off in [0, 4] {
                words[off..off + 4].copy_from_slice(&(1u32 << bit).to_le_bytes());
            }
            assert_eq!(Rejected::classify(&words[..12]), expected);
            assert_eq!(Rejected::classify(&words), expected);
            for byte in 0..24 {
                words[byte] ^= 1;
                assert_eq!(Rejected::classify(&words), Rejected::OtherBits);
                words[byte] ^= 1;
            }
        }
    }

    #[test]
    fn classification_is_local_to_the_first_fault_and_cannot_change_rights() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.put(p, u64::from(V3)).unwrap();
        let data = p + 64;
        for bit in [21, 18] {
            m.fork_process(&r, [17, 0, 0, 0, 0, 0]).unwrap();
            m.rotate(&mut r, false).unwrap();
            assert_eq!(m.capabilities(false, p, data), Ok(0));
            m.vm.put(data, (1u64 << bit) | (1u64 << (bit + 32)))
                .unwrap();
            assert_eq!(m.capabilities(true, p, data), Err(1));
            assert_eq!(m.capabilities(false, p, data), Ok(0));
            assert_eq!(m.vm.read(data, 24).unwrap(), [0; 24]);
            assert!(m.retire_faulted_child(&mut r).unwrap());
            assert_eq!(
                m.tail.child.unwrap().to_string(),
                "none capset_denied=SysAdminOnly"
            );
        }
    }
}
