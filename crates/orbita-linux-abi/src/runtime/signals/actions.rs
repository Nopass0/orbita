//! The x86-64 kernel ABI takes a 32-bit signal number and operation.
//! Both operations copy in before mutation and copy out after it succeeds.
use super::{Action, IMMUTABLE, Machine, Result, bit};

impl Machine<'_> {
    pub(super) fn rt_action(&mut self, number: u32, set: u64, get: u64) -> Result<u64> {
        let request = if set == 0 {
            None
        } else {
            // One checked copy of the entire input, even for overlapping
            // buffers. No address is followed from the supplied action.
            let mut words = [[0u8; 8]; 4];
            self.vm.copy_out(set, words.as_flattened_mut())?;
            let [handler, flags, restorer, mask] = words.map(u64::from_le_bytes);
            Some(Action { handler, flags, restorer, mask: mask & !IMMUTABLE })
        };
        let signal = bit(u64::from(number))?;
        if request.is_some() && signal & IMMUTABLE != 0 {
            return Err(22);
        }
        let current = &mut self.dispositions[number as usize - 1];
        let previous = *current;
        if let Some(action) = request {
            *current = action;
        }
        // Linux does not undo an installed disposition on copy-out fault.
        if get != 0 {
            let words = [previous.handler, previous.flags, previous.restorer, previous.mask];
            for (i, value) in words.into_iter().enumerate() {
                self.vm.put(get.checked_add(i as u64 * 8).ok_or(14)?, value)?;
            }
        }
        Ok(0)
    }

    pub(super) fn rt_mask(&mut self, how: u32, set: u64, get: u64) -> Result<u64> {
        let previous = self.local.mask;
        if set != 0 {
            let bits = self.vm.word(set)?;
            let next = match how {
                0 => previous | bits,
                1 => previous & !bits,
                2 => bits,
                _ => return Err(22),
            };
            self.local.mask = next & !IMMUTABLE;
        }
        if get != 0 {
            self.vm.put(get, previous)?;
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Registers, Store};

    const USR2: u64 = 12;
    const HIGH: u64 = 1 << 32;

    fn call(m: &mut Machine<'_>, n: u64, args: [u64; 4]) -> Result<u64> {
        let mut r = Registers { rax: n, ..Default::default() };
        m.syscall(&mut r, [args[0], args[1], args[2], args[3], 0, 0])
    }

    #[test]
    fn action_checks_the_size_then_input_then_signal_before_any_output() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.put(p, 1).unwrap();
        assert_eq!(call(&mut m, 13, [0, 1, p, 4]), Err(22));
        assert_eq!(call(&mut m, 13, [0, 1, p, 8]), Err(14));
        assert_eq!(call(&mut m, 13, [65, p, p, 8]), Err(22));
        assert_eq!(call(&mut m, 13, [USR2, p + 4088, p, 8]), Err(14));
        for signal in [9, 19, HIGH | 9, HIGH | 19] {
            assert_eq!(call(&mut m, 13, [signal, 1, p, 8]), Err(14));
            assert_eq!(call(&mut m, 13, [signal, p, 1, 8]), Err(22));
            assert_eq!(call(&mut m, 13, [signal, 0, p + 32, 8]), Ok(0));
            assert_eq!(m.vm.read(p + 32, 32).unwrap(), [0; 32]);
        }
        assert_eq!(m.vm.word(p), Ok(1));
        assert_eq!(call(&mut m, 13, [USR2, 0, p, 8]), Ok(0));
        assert_eq!(m.vm.read(p, 32).unwrap(), [0; 32]);
    }

    #[test]
    fn accepted_action_survives_fault_and_overlapping_copy_uses_complete_input() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap() + 1;
        m.vm.put(p, 1).unwrap();
        m.vm.put(p + 24, u64::MAX).unwrap();
        assert_eq!(call(&mut m, 13, [HIGH | USR2, p, 1, 8]), Err(14));
        assert_eq!(call(&mut m, 13, [USR2, 0, p + 64, 8]), Ok(0));
        assert_eq!(m.vm.word(p + 64), Ok(1));
        assert_eq!(m.vm.word(p + 88), Ok(!IMMUTABLE));
        m.vm.write(p, &[0; 32]).unwrap();
        m.vm.put(p + 24, 2).unwrap();
        assert_eq!(call(&mut m, 13, [USR2, p, p + 8, 8]), Ok(0));
        assert_eq!(m.vm.word(p + 8), Ok(1));
        assert_eq!(call(&mut m, 13, [USR2, 0, p, 8]), Ok(0));
        assert_eq!(m.vm.word(p), Ok(0));
        assert_eq!(m.vm.word(p + 24), Ok(2));
    }

    #[test]
    fn mask_is_thread_local_and_immutable_bits_stay_clear_on_copy_out_fault() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let selected = 1 << (USR2 - 1);
        m.vm.put(p, selected | IMMUTABLE).unwrap();
        assert_eq!(call(&mut m, 14, [HIGH, p, 1, 8]), Err(14));
        assert_eq!(m.local.mask, selected);
        assert_eq!(call(&mut m, 14, [77, 0, p, 8]), Ok(0));
        assert_eq!(m.vm.word(p), Ok(selected));
        assert_eq!(call(&mut m, 14, [7, p, p, 8]), Err(22));
        assert_eq!(call(&mut m, 14, [1, u64::MAX, p, 8]), Err(14));
        assert_eq!(m.local.mask, selected);
        assert_eq!(call(&mut m, 14, [HIGH | 1, p, p, 8]), Ok(0));
        assert_eq!(m.local.mask, 0);
        assert_eq!(m.vm.word(p), Ok(selected));
    }
}
