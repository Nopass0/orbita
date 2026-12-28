//! Linux capability requests for a process that has no capabilities.
//! An application may discard its existing sets. A request for any bit
//! always fails, including for a UID mapped to zero in a child namespace.
use super::{Machine, Result};

const V1: u32 = 0x1998_0330;
const V2: u32 = 0x2007_1026;
const V3: u32 = 0x2008_0522;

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
        let mut words = [0; 24];
        let sets = &mut words[..len];
        if set {
            if !current {
                return Err(1);
            }
            self.vm.copy_out(data, sets)?;
            if sets.iter().any(|&b| b != 0) {
                return Err(1);
            }
        } else {
            if (tid as i32) < 0 {
                return Err(22);
            }
            if !current && !self.tasks.exists(u64::from(tid)) {
                return Err(3);
            }
            if data != 0 {
                self.vm.write(data, sets)?;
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
