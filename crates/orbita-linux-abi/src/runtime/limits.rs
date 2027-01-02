//! getrlimit, setrlimit and the current process form of prlimit64.
//! Only prlimit64 has optional pointers. The old and new pairs can alias.
use super::{Machine, Result};

impl Machine<'_> {
    pub(super) fn limit(&mut self, resource: u32, set: Option<u64>, get: Option<u64>) -> Result<u64> {
        // Linux first copies the whole request, even before checking the
        // resource number. No input error may modify the output buffer.
        let update = if let Some(address) = set {
            let mut pair = [[0u8; 8]; 2];
            self.vm.copy_out(address, pair.as_flattened_mut())?;
            Some(pair.map(u64::from_le_bytes))
        } else {
            None
        };
        let limit = self.limits.get_mut(resource as usize).ok_or(22)?;
        let previous = *limit;
        if let Some([soft, hard]) = update {
            if soft > hard {
                return Err(22);
            }
            if hard > previous.1 {
                return Err(1);
            }
            *limit = (soft, hard);
        }
        // A failed copy of the previous limits does not revoke a completed
        // update. Keep word-sized stores for a page boundary between them.
        if let Some(address) = get {
            self.vm.put(address, previous.0)?;
            self.vm.put(address.checked_add(8).ok_or(14)?, previous.1)?;
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Registers, Store};

    const FILES: u64 = 7;

    fn call(m: &mut Machine<'_>, number: u64, args: [u64; 4]) -> Result<u64> {
        let mut regs = Registers { rax: number, ..Default::default() };
        m.syscall(&mut regs, [args[0], args[1], args[2], args[3], 0, 0])
    }

    fn pair(m: &Machine<'_>, p: u64) -> [u64; 2] {
        [m.vm.word(p).unwrap(), m.vm.word(p + 8).unwrap()]
    }

    #[test]
    fn required_buffers_and_optional_prlimit_queries_match_linux() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(call(&mut m, 97, [FILES, 0, 0, 0]), Err(14));
        assert_eq!(call(&mut m, 160, [FILES, 0, 0, 0]), Err(14));
        assert_eq!(call(&mut m, 97, [16, 0, 0, 0]), Err(22));
        assert_eq!(call(&mut m, 160, [16, 0, 0, 0]), Err(14));
        assert_eq!(call(&mut m, 302, [0, FILES, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 302, [0, 16, 1, 0]), Err(14));
        assert_eq!(call(&mut m, 302, [0, 16, 0, 1]), Err(22));
        assert_eq!(call(&mut m, 302, [0, 16, 0, 0]), Err(22));
        assert_eq!(call(&mut m, 97, [(1 << 32) | FILES, p, 0, 0]), Ok(0));
        let (soft, hard) = m.limits[FILES as usize];
        assert_eq!(pair(&m, p), [soft, hard]);
        m.vm.put(p, soft - 1).unwrap();
        assert_eq!(call(&mut m, 160, [FILES, p, 0, 0]), Ok(0));
        assert_eq!(call(&mut m, 302, [1, FILES, 0, p + 16]), Ok(0));
        assert_eq!(pair(&m, p + 16), [soft - 1, hard]);
    }

    #[test]
    fn shared_or_partly_overlapping_prlimit_buffers_preserve_the_request() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap() + 3;
        let (soft, hard) = m.limits[FILES as usize];
        m.vm.put(p, soft - 1).unwrap();
        m.vm.put(p + 8, hard).unwrap();
        assert_eq!(call(&mut m, 302, [0, FILES, p, p]), Ok(0));
        assert_eq!(pair(&m, p), [soft, hard]);
        assert_eq!(m.limits[FILES as usize], (soft - 1, hard));
        m.vm.put(p, soft - 2).unwrap();
        assert_eq!(call(&mut m, 302, [0, FILES, p, p + 8]), Ok(0));
        assert_eq!(pair(&m, p + 8), [soft - 1, hard]);
        assert_eq!(m.limits[FILES as usize], (soft - 2, hard));
    }

    #[test]
    fn prlimit_input_errors_leave_the_old_pair_and_output_untouched() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (soft, hard) = m.limits[FILES as usize];
        m.vm.put(p, 222).unwrap();
        m.vm.put(p + 8, 333).unwrap();
        for (new_soft, new_hard, errno) in [(hard + 1, hard, 22), (soft, hard + 1, 1)] {
            m.vm.put(p + 16, new_soft).unwrap();
            m.vm.put(p + 24, new_hard).unwrap();
            assert_eq!(call(&mut m, 302, [0, FILES, p + 16, p]), Err(errno));
        }
        for address in [1, p + 4088, u64::MAX] {
            assert_eq!(call(&mut m, 302, [0, FILES, address, p]), Err(14));
        }
        assert_eq!(pair(&m, p), [222, 333]);
        assert_eq!(m.limits[FILES as usize], (soft, hard));
    }

    #[test]
    fn a_fault_writing_old_prlimit_data_preserves_the_completed_update() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (soft, hard) = m.limits[FILES as usize];
        m.vm.put(p, soft - 1).unwrap();
        m.vm.put(p + 8, hard).unwrap();
        assert_eq!(call(&mut m, 302, [0, FILES, p, p + 4088]), Err(14));
        assert_eq!(m.vm.word(p + 4088), Ok(soft));
        assert_eq!(m.limits[FILES as usize], (soft - 1, hard));
    }
}
